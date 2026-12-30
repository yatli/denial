// Nonblocking newline-JSON server for `$XDG_RUNTIME_DIR/denial/gamepad.sock`.
use crate::protocol::{parse_client_line, ClientMsg};
use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
pub const MAX_LINE: usize = 4096;
pub const MAX_CLIENTS: usize = 32;
const MAX_OUTBUF: usize = 64 * 1024;
const MAX_READ_PER_CALL: usize = 8 * 1024;
pub struct PeerCred {
    pub uid: u32,
    pub pid: u32,
}
pub fn peer_cred(stream: &UnixStream) -> io::Result<PeerCred> {
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let r = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut _ as *mut libc::c_void,
            &mut len,
        )
    };
    if r < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(PeerCred {
        uid: cred.uid,
        pid: cred.pid.max(0) as u32,
    })
}
pub fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}
struct Client {
    id: u64,
    uid: u32,
    pid: u32,
    stream: UnixStream,
    inbuf: Vec<u8>,
    outbuf: Vec<u8>,
    close_after_flush: bool,
}
pub enum ServerEvent {
    Message {
        id: u64,
        uid: u32,
        pid: u32,
        msg: ClientMsg,
    },
    Malformed {
        id: u64,
        error: String,
    },
    Closed {
        id: u64,
    },
}
pub struct Server {
    path: PathBuf,
    dev: u64,
    ino: u64,
    listener: UnixListener,
    clients: Vec<Client>,
    next_id: u64,
}
impl Server {
    pub fn bind(path: &Path) -> io::Result<Server> {
        if let Some(raw_dir) = path.parent() {
            let dir = if raw_dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                raw_dir
            };
            match fs::symlink_metadata(dir) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("socket directory {} is a symlink", dir.display()),
                    ));
                }
                Ok(meta) if !meta.is_dir() => {
                    return Err(io::Error::new(
                        io::ErrorKind::NotADirectory,
                        format!("socket parent {} is not a directory", dir.display()),
                    ));
                }
                Ok(meta) => {
                    // Only tighten the standard per-user `denial` directory; never chmod an
                    // arbitrary pre-existing parent.
                    let euid = unsafe { libc::geteuid() };
                    if dir.file_name().is_some_and(|n| n == "denial") && meta.uid() == euid {
                        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    let mut builder = fs::DirBuilder::new();
                    builder.recursive(true).mode(0o700);
                    builder.create(dir)?;
                    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
                }
                Err(e) => return Err(e),
            }
        }
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_socket() => {
                fs::remove_file(path)?;
            }
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} exists and is not a socket", path.display()),
                ));
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let old_umask = unsafe { libc::umask(0o077) };
        let bound = UnixListener::bind(path);
        unsafe { libc::umask(old_umask) };
        let listener = bound?;
        listener.set_nonblocking(true)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        let meta = fs::symlink_metadata(path)?;
        Ok(Server {
            path: path.to_path_buf(),
            dev: meta.dev(),
            ino: meta.ino(),
            listener,
            clients: Vec::new(),
            next_id: 1,
        })
    }
    pub fn listener_fd(&self) -> RawFd {
        self.listener.as_raw_fd()
    }
    pub fn client_ids(&self) -> Vec<u64> {
        self.clients.iter().map(|c| c.id).collect()
    }
    pub fn client_fds(&self) -> Vec<RawFd> {
        self.clients.iter().map(|c| c.stream.as_raw_fd()).collect()
    }
    pub fn accept_ready(&mut self) -> Vec<u64> {
        let mut ids = Vec::new();
        loop {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if self.clients.len() >= MAX_CLIENTS {
                        drop(stream);
                        continue;
                    }
                    let cred = match peer_cred(&stream) {
                        Ok(c) => c,
                        Err(_) => continue,
                    };
                    let euid = unsafe { libc::geteuid() };
                    if cred.uid != euid && cred.uid != 0 {
                        continue;
                    }
                    if stream.set_nonblocking(true).is_err() {
                        continue;
                    }
                    let id = self.next_id;
                    self.next_id += 1;
                    self.clients.push(Client {
                        id,
                        uid: cred.uid,
                        pid: cred.pid,
                        stream,
                        inbuf: Vec::new(),
                        outbuf: Vec::new(),
                        close_after_flush: false,
                    });
                    ids.push(id);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        ids
    }
    pub fn read_client(&mut self, id: u64) -> Vec<ServerEvent> {
        let Some(idx) = self.clients.iter().position(|c| c.id == id) else {
            return Vec::new();
        };
        let uid = self.clients[idx].uid;
        let pid = self.clients[idx].pid;
        let mut events = Vec::new();
        let mut closed = false;
        let mut buf = [0u8; 1024];
        let mut read_total = 0usize;
        loop {
            if read_total >= MAX_READ_PER_CALL {
                break;
            }
            let want = (MAX_READ_PER_CALL - read_total).min(buf.len());
            match self.clients[idx].stream.read(&mut buf[..want]) {
                Ok(0) => {
                    closed = true;
                    break;
                }
                Ok(n) => {
                    read_total += n;
                    self.clients[idx].inbuf.extend_from_slice(&buf[..n]);
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    events.push(ServerEvent::Malformed {
                        id,
                        error: sanitize(&format!("read: {e}")),
                    });
                    closed = true;
                    break;
                }
            }
            while let Some(pos) = self.clients[idx].inbuf.iter().position(|&b| b == b'\n') {
                if pos > MAX_LINE {
                    events.push(ServerEvent::Malformed {
                        id,
                        error: "line exceeds maximum length".to_string(),
                    });
                    self.clients[idx].inbuf.clear();
                    closed = true;
                    break;
                }
                let raw: Vec<u8> = self.clients[idx].inbuf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw[..pos]);
                let line = line.trim_end_matches('\r');
                if line.trim().is_empty() {
                    continue;
                }
                match parse_client_line(line) {
                    Ok(msg) => events.push(ServerEvent::Message { id, uid, pid, msg }),
                    Err(error) => events.push(ServerEvent::Malformed {
                        id,
                        error: sanitize(&error),
                    }),
                }
            }
            if closed {
                break;
            }
            if self.clients[idx].inbuf.len() > MAX_LINE {
                events.push(ServerEvent::Malformed {
                    id,
                    error: "line exceeds maximum length".to_string(),
                });
                self.clients[idx].inbuf.clear();
                closed = true;
                break;
            }
        }
        if closed {
            if !self.clients[idx].inbuf.is_empty() {
                events.push(ServerEvent::Malformed {
                    id,
                    error: "unterminated message at end of stream".to_string(),
                });
            }
            self.clients.remove(idx);
            events.push(ServerEvent::Closed { id });
        }
        events
    }
    /// Queue an outbound line for a client.
    pub fn push_line(&mut self, id: u64, line: &str) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
            if line.len() > MAX_OUTBUF || c.outbuf.len() + line.len() > MAX_OUTBUF {
                // Slow/stuck client: drop queued output and close after flush.
                c.outbuf.clear();
                c.close_after_flush = true;
            } else {
                c.outbuf.extend_from_slice(line.as_bytes());
            }
        }
    }
    pub fn close_after_flush(&mut self, id: u64) {
        if let Some(c) = self.clients.iter_mut().find(|c| c.id == id) {
            c.close_after_flush = true;
        }
    }
    /// Flush queued output; returns ids of clients dropped or closed. Closing clients are
    /// removed after their pending output is written.
    pub fn flush(&mut self) -> Vec<u64> {
        let mut drop_ids: BTreeSet<u64> = BTreeSet::new();
        let mut close_ids: Vec<u64> = Vec::new();
        for c in &mut self.clients {
            while !c.outbuf.is_empty() {
                match c.stream.write(&c.outbuf) {
                    Ok(0) => {
                        drop_ids.insert(c.id);
                        break;
                    }
                    Ok(n) => {
                        c.outbuf.drain(..n);
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        drop_ids.insert(c.id);
                        break;
                    }
                }
            }
            if c.outbuf.len() > MAX_OUTBUF {
                drop_ids.insert(c.id);
            }
            if c.close_after_flush && c.outbuf.is_empty() {
                c.close_after_flush = false;
                close_ids.push(c.id);
            }
        }
        if !drop_ids.is_empty() {
            self.clients.retain(|c| !drop_ids.contains(&c.id));
        }
        for id in &close_ids {
            self.clients.retain(|c| c.id != *id);
        }
        for id in close_ids {
            drop_ids.insert(id);
        }
        drop_ids.into_iter().collect()
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(meta) = fs::symlink_metadata(&self.path) {
            if meta.dev() == self.dev && meta.ino() == self.ino {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;
    fn tmp_socket(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "denial-gamepad-srv-{tag}-{}-{}/denial/gamepad.sock",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ))
    }
    fn connect(path: &Path) -> (Server, UnixStream, u64) {
        let mut srv = Server::bind(path).unwrap();
        let stream = UnixStream::connect(path).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        let mut id = 0;
        for _ in 0..100 {
            let ids = srv.accept_ready();
            if !ids.is_empty() {
                id = ids[0];
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(id != 0);
        (srv, stream, id)
    }
    #[test]
    fn bind_permissions_stale_symlink_relative_and_sanitize() {
        let path = tmp_socket("perm");
        let srv = Server::bind(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o700
        );
        drop(srv);
        assert!(!path.exists());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let stale = UnixListener::bind(&path).unwrap();
        drop(stale);
        let srv = Server::bind(&path).unwrap();
        assert!(path.exists());
        drop(srv);
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
        // non-socket file refused
        let dir = path.parent().unwrap().parent().unwrap().join("non");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("gamepad.sock");
        fs::write(&file, b"x").unwrap();
        assert!(matches!(Server::bind(&file), Err(e) if e.kind() == io::ErrorKind::AlreadyExists));
        assert_eq!(fs::read(&file).unwrap(), b"x");
        // pre-existing parent mode preserved; symlink parent refused
        let real = dir.join("real");
        fs::create_dir_all(&real).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o755)).unwrap();
        let srv = Server::bind(&real.join("gamepad.sock")).unwrap();
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o755
        );
        drop(srv);
        let link = dir.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(
            matches!(Server::bind(&link.join("x.sock")), Err(e) if e.kind() == io::ErrorKind::AlreadyExists)
        );
        // bare relative name works
        let rel = format!("denial-gamepad-rel-{}-{}.sock", std::process::id(), {
            static N: AtomicUsize = AtomicUsize::new(0);
            N.fetch_add(1, Ordering::SeqCst)
        });
        let rp = PathBuf::from(&rel);
        let srv = Server::bind(&rp).unwrap();
        assert!(rp.exists());
        drop(srv);
        assert!(!rp.exists());
        let _ = fs::remove_file(&rp);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(sanitize("a\nb\x01c"), "a?b?c");
    }
    #[test]
    fn declare_display_outbound_and_oversized_close() {
        let path = tmp_socket("e2e");
        let (mut srv, stream, id) = connect(&path);
        let _keep = stream.try_clone().unwrap();
        let mut wr = stream.try_clone().unwrap();
        let mut rd = std::io::BufReader::new(stream);
        wr.write_all(b"{\"v\":1,\"type\":\"declare\",\"app\":\"org.denialwm.Settings\",\"role\":\"ui\",\"capabilities\":[\"focus\"]}\n{\"v\":1,\"type\":\"display\",\"on\":false}\nbad json\n").unwrap();
        let mut events = Vec::new();
        for _ in 0..100 {
            events.extend(srv.read_client(id));
            if events.len() >= 3 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            matches!(&events[0], ServerEvent::Message { id: ev_id, msg: ClientMsg::Declare(d), .. } if *ev_id == id && d.app == "org.denialwm.Settings")
        );
        assert!(matches!(
            &events[1],
            ServerEvent::Message {
                msg: ClientMsg::Display { on: false },
                ..
            }
        ));
        assert!(matches!(&events[2], ServerEvent::Malformed { .. }));
        srv.push_line(id, "hello\n");
        srv.close_after_flush(id);
        assert_eq!(srv.flush(), vec![id]);
        let mut line = String::new();
        rd.read_line(&mut line).unwrap();
        assert_eq!(line, "hello\n");
        assert!(srv.client_ids().is_empty());
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
        // oversized line closes; outbuf cap drops queued output and closes after flush
        let path = tmp_socket("big");
        let (mut srv, _stream, id) = connect(&path);
        let _keep = _stream.try_clone().unwrap();
        let mut wr = _stream.try_clone().unwrap();
        let big = format!("{}\n", "x".repeat(MAX_LINE + 10));
        let _ = wr.write_all(big.as_bytes());
        let mut malformed = Vec::new();
        for _ in 0..100 {
            malformed.extend(srv.read_client(id));
            if !malformed.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(matches!(malformed[0], ServerEvent::Malformed { .. }));
        let _ = wr.write_all(&vec![b'y'; MAX_LINE + 10]);
        let _ = wr.write_all(b"\n");
        for _ in 0..50 {
            let _ = srv.read_client(id);
        }
        assert!(srv.flush().contains(&id) || !srv.client_ids().contains(&id));
        let path = tmp_socket("cap");
        let (mut srv, _s, id) = connect(&path);
        srv.push_line(id, &"z".repeat(MAX_OUTBUF));
        srv.push_line(id, "overflow\n");
        assert!(srv.flush().contains(&id));
        let _ = fs::remove_dir_all(path.parent().unwrap().parent().unwrap());
    }
}
