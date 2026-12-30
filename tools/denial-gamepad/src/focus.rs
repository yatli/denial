// Denial compositor focus client: subscribes to `gamepad.focus.subscribe` (falling back to
// polling `gamepad.focus.get`), verifies same-uid source, reconnects with backoff, and pushes
// snapshots to the runtime over a channel + wake pipe.
use crate::protocol::{
    focus_get_request, focus_subscribe_request, parse_focus_event, parse_focus_response,
    FocusSnapshot,
};
use crate::server::peer_cred;
use crate::util::{create_wake_pipe, drain_wake_fd, notify_wake, sleep_interruptible};
use serde_json::Value;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
const POLL_MS: u64 = 250;
const MAX_LINE: usize = 8192;
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const INITIAL_RESPONSE_TIMEOUT: Duration = Duration::from_secs(3);
const BACKOFF_MIN_MS: u64 = 250;
const BACKOFF_MAX_MS: u64 = 2000;
pub fn socket_owner_uid(path: &Path) -> Option<u32> {
    fs::metadata(path).ok().map(|m| m.uid())
}
fn connect_verified(path: &Path, euid: u32) -> Result<UnixStream, String> {
    let owner = socket_owner_uid(path).ok_or_else(|| format!("{}: unavailable", path.display()))?;
    if owner != euid {
        return Err(format!(
            "{}: owner uid {owner} does not match session uid {euid}",
            path.display()
        ));
    }
    let stream = UnixStream::connect(path).map_err(|e| format!("connect: {e}"))?;
    let cred = peer_cred(&stream).map_err(|e| format!("peer credentials: {e}"))?;
    if cred.uid != euid {
        return Err(format!(
            "peer uid {} does not match session uid {euid}",
            cred.uid
        ));
    }
    Ok(stream)
}
enum LineRead {
    Line(String),
    Idle,
    Eof,
    TooLong,
    Io(String),
}
/// Accumulate raw bytes until a newline across idle timeouts (WouldBlock/TimedOut keeps the
/// partial buffer and does not disconnect), then decode UTF-8 once per complete line.
fn read_line_accum<R: BufRead>(reader: &mut R, buf: &mut Vec<u8>) -> LineRead {
    loop {
        match reader.fill_buf() {
            Ok([]) => return LineRead::Eof,
            Ok(chunk) => {
                if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
                    if buf.len() + pos + 1 > MAX_LINE {
                        return LineRead::TooLong;
                    }
                    buf.extend_from_slice(&chunk[..=pos]);
                    reader.consume(pos + 1);
                    let bytes = std::mem::take(buf);
                    return match String::from_utf8(bytes) {
                        Ok(line) => LineRead::Line(line),
                        Err(_) => LineRead::Io("line is not valid UTF-8".to_string()),
                    };
                }
                if buf.len() + chunk.len() > MAX_LINE {
                    return LineRead::TooLong;
                }
                buf.extend_from_slice(chunk);
                let n = chunk.len();
                reader.consume(n);
            }
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut =>
            {
                return LineRead::Idle;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return LineRead::Io(e.to_string()),
        }
    }
}
fn read_line_with_deadline<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
    deadline: Instant,
    stop: Option<&AtomicBool>,
) -> LineRead {
    loop {
        match read_line_accum(reader, buf) {
            LineRead::Idle => {
                if stop.is_some_and(|s| s.load(Ordering::SeqCst)) || Instant::now() >= deadline {
                    return LineRead::Idle;
                }
            }
            other => return other,
        }
    }
}
fn is_ok_false(line: &str) -> bool {
    serde_json::from_str::<Value>(line)
        .ok()
        .and_then(|v| v.get("ok").and_then(Value::as_bool))
        .is_some_and(|ok| !ok)
}
pub struct FocusClient {
    rx: Receiver<FocusSnapshot>,
    wake_read: OwnedFd,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}
impl FocusClient {
    pub fn spawn(path: std::path::PathBuf, euid: u32) -> io::Result<FocusClient> {
        let (tx, rx) = mpsc::channel::<FocusSnapshot>();
        let (wake_read, wake_write) = create_wake_pipe()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stop2 = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("focus-client".to_string())
            .spawn(move || {
                run_focus_loop(path, euid, tx, wake_write.as_raw_fd(), &stop2);
            })?;
        Ok(FocusClient {
            rx,
            wake_read,
            stop,
            handle: Some(handle),
        })
    }
    pub fn wake_fd(&self) -> RawFd {
        self.wake_read.as_raw_fd()
    }
    pub fn drain_wake(&self) {
        drain_wake_fd(self.wake_read.as_raw_fd());
    }
    /// Latest snapshot received since the last call (drains the channel).
    pub fn latest(&self) -> Option<FocusSnapshot> {
        let mut last = None;
        while let Ok(snap) = self.rx.try_recv() {
            last = Some(snap);
        }
        last
    }
}
impl Drop for FocusClient {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Finite read timeouts and interruptible sleeps bound teardown; join so no thread
        // keeps running after the client is dropped.
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}
struct FocusLog {
    last: Option<String>,
}
impl FocusLog {
    fn new() -> FocusLog {
        FocusLog { last: None }
    }
    fn note(&mut self, msg: String) {
        if self.last.as_deref() != Some(msg.as_str()) {
            eprintln!("denial-gamepad: focus: {msg}");
            self.last = Some(msg);
        }
    }
    fn clear(&mut self) {
        self.last = None;
    }
}
fn emit(
    tx: &Sender<FocusSnapshot>,
    wake_fd: RawFd,
    last_sent: &mut Option<FocusSnapshot>,
    snap: FocusSnapshot,
) {
    if last_sent.as_ref() == Some(&snap) {
        return;
    }
    *last_sent = Some(snap.clone());
    if tx.send(snap).is_ok() {
        notify_wake(wake_fd);
    }
}
fn emit_default(tx: &Sender<FocusSnapshot>, wake_fd: RawFd, last_sent: &mut Option<FocusSnapshot>) {
    emit(tx, wake_fd, last_sent, FocusSnapshot::default());
}
fn run_focus_loop(
    path: std::path::PathBuf,
    euid: u32,
    tx: Sender<FocusSnapshot>,
    wake_fd: RawFd,
    stop: &AtomicBool,
) {
    let mut last_sent: Option<FocusSnapshot> = None;
    let mut log = FocusLog::new();
    let mut backoff_ms = BACKOFF_MIN_MS;
    while !stop.load(Ordering::SeqCst) {
        let stream = match connect_verified(&path, euid) {
            Ok(s) => s,
            Err(e) => {
                log.note(e);
                emit_default(&tx, wake_fd, &mut last_sent);
                sleep_interruptible(backoff_ms, stop);
                backoff_ms = (backoff_ms * 2).min(BACKOFF_MAX_MS);
                continue;
            }
        };
        match run_subscribe(stream, &tx, wake_fd, &mut last_sent, &mut log, stop) {
            SubscribeOutcome::Unsupported => {
                run_poll_loop(&path, euid, &tx, wake_fd, &mut last_sent, &mut log, stop);
                return;
            }
            SubscribeOutcome::Disconnected => {
                emit_default(&tx, wake_fd, &mut last_sent);
                sleep_interruptible(backoff_ms, stop);
                backoff_ms = (backoff_ms * 2).min(BACKOFF_MAX_MS);
            }
            SubscribeOutcome::Connected => {
                // Connection succeeded at some point; reset backoff after a session ends.
                backoff_ms = BACKOFF_MIN_MS;
                emit_default(&tx, wake_fd, &mut last_sent);
                sleep_interruptible(backoff_ms, stop);
            }
        }
    }
}
enum SubscribeOutcome {
    Unsupported,
    Disconnected,
    Connected,
}
fn run_subscribe(
    mut stream: UnixStream,
    tx: &Sender<FocusSnapshot>,
    wake_fd: RawFd,
    last_sent: &mut Option<FocusSnapshot>,
    log: &mut FocusLog,
    stop: &AtomicBool,
) -> SubscribeOutcome {
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    if let Err(e) = stream.write_all(focus_subscribe_request().as_bytes()) {
        log.note(format!("subscribe write: {e}"));
        return SubscribeOutcome::Disconnected;
    }
    let mut reader = BufReader::new(stream);
    let mut line_buf = Vec::new();
    let initial_deadline = Instant::now() + INITIAL_RESPONSE_TIMEOUT;
    let line =
        match read_line_with_deadline(&mut reader, &mut line_buf, initial_deadline, Some(stop)) {
            LineRead::Line(l) => l,
            LineRead::Idle => {
                if stop.load(Ordering::SeqCst) {
                    return SubscribeOutcome::Connected;
                }
                log.note("subscribe initial response timeout".to_string());
                return SubscribeOutcome::Disconnected;
            }
            LineRead::Eof => {
                log.note("subscribe: empty response".to_string());
                return SubscribeOutcome::Disconnected;
            }
            LineRead::TooLong => {
                log.note("subscribe response too long".to_string());
                return SubscribeOutcome::Disconnected;
            }
            LineRead::Io(e) => {
                log.note(format!("subscribe read: {e}"));
                return SubscribeOutcome::Disconnected;
            }
        };
    match parse_focus_response(&line) {
        Ok(snap) => {
            log.clear();
            emit(tx, wake_fd, last_sent, snap);
        }
        Err(e) => {
            // An explicit JSON ok:false means subscribe is not supported by this compositor;
            // fall back to polling gamepad.focus.get.
            if is_ok_false(&line) {
                log.note(format!(
                    "subscribe unavailable ({e}); polling gamepad.focus.get"
                ));
                return SubscribeOutcome::Unsupported;
            }
            log.note(format!("subscribe response: {e}"));
            return SubscribeOutcome::Disconnected;
        }
    }
    let mut line_buf = Vec::new();
    loop {
        if stop.load(Ordering::SeqCst) {
            return SubscribeOutcome::Connected;
        }
        match read_line_accum(&mut reader, &mut line_buf) {
            LineRead::Idle => continue,
            LineRead::Eof => {
                log.note("subscription closed by compositor".to_string());
                return SubscribeOutcome::Connected;
            }
            LineRead::TooLong => {
                log.note("focus event line too long".to_string());
                return SubscribeOutcome::Disconnected;
            }
            LineRead::Io(e) => {
                log.note(format!("subscription read: {e}"));
                return SubscribeOutcome::Connected;
            }
            LineRead::Line(line) => {
                if line.trim().is_empty() {
                    continue;
                }
                match parse_focus_event(&line) {
                    Ok(Some(snap)) => {
                        log.clear();
                        emit(tx, wake_fd, last_sent, snap);
                    }
                    Ok(None) => {}
                    Err(e) => log.note(format!("focus event: {e}")),
                }
            }
        }
    }
}
fn run_poll_loop(
    path: &Path,
    euid: u32,
    tx: &Sender<FocusSnapshot>,
    wake_fd: RawFd,
    last_sent: &mut Option<FocusSnapshot>,
    log: &mut FocusLog,
    stop: &AtomicBool,
) {
    let mut backoff_ms = BACKOFF_MIN_MS;
    while !stop.load(Ordering::SeqCst) {
        match poll_once(path, euid) {
            Ok(snap) => {
                log.clear();
                backoff_ms = BACKOFF_MIN_MS;
                emit(tx, wake_fd, last_sent, snap);
                sleep_interruptible(POLL_MS, stop);
            }
            Err(e) => {
                log.note(e);
                emit_default(tx, wake_fd, last_sent);
                sleep_interruptible(backoff_ms, stop);
                backoff_ms = (backoff_ms * 2).min(BACKOFF_MAX_MS);
            }
        }
    }
}
fn poll_once(path: &Path, euid: u32) -> Result<FocusSnapshot, String> {
    let mut stream = connect_verified(path, euid)?;
    let timeout = Some(READ_TIMEOUT);
    stream
        .set_read_timeout(timeout)
        .map_err(|e| format!("set timeout: {e}"))?;
    stream
        .set_write_timeout(Some(Duration::from_millis(500)))
        .map_err(|e| format!("set timeout: {e}"))?;
    stream
        .write_all(focus_get_request().as_bytes())
        .map_err(|e| format!("get write: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut buf = Vec::new();
    let deadline = Instant::now() + READ_TIMEOUT;
    let line = match read_line_with_deadline(&mut reader, &mut buf, deadline, None) {
        LineRead::Line(l) => l,
        LineRead::Idle => return Err("get: read timeout".to_string()),
        LineRead::Eof => return Err("get: empty response".to_string()),
        LineRead::TooLong => return Err("get: line too long".to_string()),
        LineRead::Io(e) => return Err(format!("get read: {e}")),
    };
    if line.trim().is_empty() {
        return Err("get: empty response".to_string());
    }
    parse_focus_response(&line)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::net::UnixListener;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;
    fn tmp_dir(tag: &str) -> std::path::PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "denial-gamepad-focus-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn wait(client: &FocusClient, count: usize) -> Vec<FocusSnapshot> {
        let mut out = Vec::new();
        let end = Instant::now() + Duration::from_millis(2000);
        while out.len() < count && Instant::now() < end {
            while let Ok(s) = client.rx.try_recv() {
                out.push(s);
            }
            if out.len() < count {
                thread::sleep(Duration::from_millis(10));
            }
        }
        out
    }
    #[test]
    fn socket_owner_uid_and_missing_socket_defaults() {
        let dir = tmp_dir("uid");
        let path = dir.join("control.sock");
        let _l = UnixListener::bind(&path).unwrap();
        let euid = unsafe { libc::geteuid() };
        assert_eq!(socket_owner_uid(&path), Some(euid));
        assert!(connect_verified(&path, euid.wrapping_add(1)).is_err());
        assert_eq!(
            peer_cred(&UnixStream::connect(&path).unwrap()).unwrap().uid,
            euid
        );
        let _ = fs::remove_dir_all(&dir);
        // missing socket: client emits default snapshot and keeps retrying
        let dir = tmp_dir("miss");
        let c = FocusClient::spawn(dir.join("control.sock"), euid).unwrap();
        let snaps = wait(&c, 1);
        assert_eq!(snaps, vec![FocusSnapshot::default()]);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn subscribe_stream_initial_update_and_idle_keeps_stream() {
        let dir = tmp_dir("sub");
        let path = dir.join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let seen = Arc::new(Mutex::new(Vec::<String>::new()));
        let seen2 = Arc::clone(&seen);
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            seen2.lock().unwrap().push(l);
            s.write_all((json!({"version":1,"id":1,"ok":true,"result":{"locked":false,"shell_surface":"none","client":{"pid":1234,"window_id":"2"}}}).to_string()+"\n").as_bytes()).unwrap();
            s.flush().unwrap();
            thread::sleep(Duration::from_millis(900)); // > READ_TIMEOUT idle must not emit default/disconnect
            s.write_all((json!({"version":1,"type":"gamepad.focus","focus":{"locked":false,"shell_surface":"home","client":null}}).to_string()+"\n").as_bytes()).unwrap();
            s.flush().unwrap();
            thread::sleep(Duration::from_millis(100));
        });
        let euid = unsafe { libc::geteuid() };
        let client = FocusClient::spawn(path.clone(), euid).unwrap();
        let first = wait(&client, 1);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].client.as_ref().unwrap().pid, 1234);
        thread::sleep(Duration::from_millis(650));
        let mut idle = Vec::new();
        while let Ok(s) = client.rx.try_recv() {
            idle.push(s);
        }
        assert!(idle.is_empty(), "idle produced snapshots: {idle:?}");
        let later = wait(&client, 1);
        assert_eq!(later[0].shell_surface, crate::protocol::ShellSurface::Home);
        server.join().unwrap();
        assert_eq!(seen.lock().unwrap()[0], focus_subscribe_request());
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn subscribe_unsupported_falls_back_to_get_polling() {
        let dir = tmp_dir("fb");
        let path = dir.join("control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut l = String::new();
            r.read_line(&mut l).unwrap();
            s.write_all(b"{\"version\":1,\"id\":1,\"ok\":false,\"error\":{\"code\":\"unknown_method\",\"message\":\"no\"}}\n").unwrap();
            let (mut s, _) = listener.accept().unwrap();
            let mut l = String::new();
            BufReader::new(s.try_clone().unwrap())
                .read_line(&mut l)
                .unwrap();
            assert!(l.contains("gamepad.focus.get"));
            s.write_all((json!({"version":1,"id":1,"ok":true,"result":{"locked":false,"shell_surface":"osk","client":null}}).to_string()+"\n").as_bytes()).unwrap();
            thread::sleep(Duration::from_millis(100));
        });
        let c = FocusClient::spawn(path.clone(), unsafe { libc::geteuid() }).unwrap();
        let snaps = wait(&c, 1);
        assert_eq!(snaps[0].shell_surface, crate::protocol::ShellSurface::Osk);
        server.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn line_reader_bounds_utf8_and_ok_false() {
        assert!(is_ok_false(
            r#"{"version":1,"ok":false,"error":{"code":"x"}}"#
        ));
        assert!(is_ok_false(r#"{ "ok" : false }"#));
        assert!(!is_ok_false(r#"{"ok":true}"#));
        assert!(!is_ok_false("not json ok:false"));
        let mut buf: Vec<u8> = Vec::new();
        let ok = b"{\"ok\":true}\n";
        let mut r = std::io::BufReader::new(&ok[..]);
        assert!(
            matches!(read_line_accum(&mut r, &mut buf), LineRead::Line(l) if l == "{\"ok\":true}\n")
        );
        let long = vec![b'a'; MAX_LINE + 10];
        let mut r = std::io::BufReader::new(&long[..]);
        buf.clear();
        assert!(matches!(
            read_line_accum(&mut r, &mut buf),
            LineRead::TooLong
        ));
        // multi-byte UTF-8 split across idle chunks decodes once per completed line
        enum Step {
            Data(&'static [u8]),
            Idle,
            Eof,
        }
        struct Mock {
            steps: Vec<Step>,
            i: usize,
            p: usize,
        }
        impl std::io::Read for Mock {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                let avail = self.fill_buf()?;
                if avail.is_empty() {
                    return Ok(0);
                }
                let n = avail.len().min(out.len());
                out[..n].copy_from_slice(&avail[..n]);
                self.consume(n);
                Ok(n)
            }
        }
        impl BufRead for Mock {
            fn fill_buf(&mut self) -> io::Result<&[u8]> {
                loop {
                    match self.steps.get(self.i) {
                        None => return Ok(&[]),
                        Some(Step::Data(d)) => {
                            if self.p < d.len() {
                                return Ok(&d[self.p..]);
                            }
                            self.i += 1;
                            self.p = 0;
                        }
                        Some(Step::Idle) => {
                            self.i += 1;
                            self.p = 0;
                            return Err(io::Error::new(io::ErrorKind::WouldBlock, "idle"));
                        }
                        Some(Step::Eof) => return Ok(&[]),
                    }
                }
            }
            fn consume(&mut self, n: usize) {
                self.p += n;
            }
        }
        let mut m = Mock {
            steps: vec![
                Step::Data(b"{\"s\":\"\xC3"),
                Step::Idle,
                Step::Data(b"\xA9\xE2\x82"),
                Step::Idle,
                Step::Data(b"\xAC\"}\n"),
                Step::Eof,
            ],
            i: 0,
            p: 0,
        };
        let mut buf = Vec::new();
        assert!(matches!(read_line_accum(&mut m, &mut buf), LineRead::Idle));
        assert_eq!(buf, b"{\"s\":\"\xC3");
        assert!(matches!(read_line_accum(&mut m, &mut buf), LineRead::Idle));
        assert!(
            matches!(read_line_accum(&mut m, &mut buf), LineRead::Line(l) if l == "{\"s\":\"é€\"}\n")
        );
        assert!(buf.is_empty());
    }
}
