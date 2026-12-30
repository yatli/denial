// denial-gamepad: generic Denial gamepad service.
//
// Owns all standard Linux evdev gamepads, uinput keyboard/mouse, gamepad.json mapping,
// gamepad-aware declaration/focus routing and foreground passthrough policy.
mod config;
mod focus;
mod input;
mod keycodes;
mod mapping;
mod notify;
mod protocol;
mod server;
mod service;
mod util;
use config::MappingConfig;
use focus::FocusClient;
use input::{
    decode_abs, decode_key, list_event_names, process_tree_holds, watched_nodes, DeviceManager,
    LinuxOutput, EV_ABS, EV_KEY, EV_SYN, SYN_DROPPED,
};
use mapping::OutputAction;
use notify::Inotify;
use protocol::{declared_err_line, declared_ok_line, event_line, state_line, ClientMsg, Role};
use server::{Server, ServerEvent};
use service::{Declaration, Effect, GamepadService, ServiceStatus};
use std::fs;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use util::{create_wake_pipe, drain_wake_fd, notify_wake, sleep_interruptible};
const SYSFS: &str = "/sys";
const DEV_INPUT: &str = "/dev/input";
/// Holder scanning is the one intentional non-notify poll: `/proc/<pid>/fd` opens have no
/// kernel notification, so the off-loop holder worker rescans only the active focused
/// non-aware pid on this cadence (plus immediate requests on focus/declaration/device changes).
const HOLDER_SCAN_INTERVAL: Duration = Duration::from_millis(250);
const GRAB_RETRY: Duration = Duration::from_millis(250);
const DISPLAY_MIN_INTERVAL: Duration = Duration::from_millis(50);
const RUMBLE_DEBOUNCE: Duration = Duration::from_millis(300);
const RUMBLE_STRONG: u16 = 0x8000;
const RUMBLE_WEAK: u16 = 0x4000;
const MAX_CONFIG_BYTES: usize = 1024 * 1024;
struct Paths {
    config: PathBuf,
    gamepad_socket: PathBuf,
    control_socket: PathBuf,
}
fn runtime_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    PathBuf::from(format!("/run/user/{}", unsafe { libc::geteuid() }))
}
fn parse_paths(args: &[String]) -> Paths {
    let mut cfg: Option<PathBuf> = std::env::var_os("DENIAL_GAMEPAD_CONFIG").map(PathBuf::from);
    let mut sock: Option<PathBuf> = std::env::var_os("DENIAL_GAMEPAD_SOCKET").map(PathBuf::from);
    let mut ctrl: Option<PathBuf> = std::env::var_os("DENIAL_CONTROL_SOCKET")
        .or_else(|| std::env::var_os("DENIAL_SOCKET"))
        .map(PathBuf::from);
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" if i + 1 < args.len() => {
                cfg = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--socket" if i + 1 < args.len() => {
                sock = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--control-socket" if i + 1 < args.len() => {
                ctrl = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            _ => i += 1,
        }
    }
    let rt = runtime_dir();
    let config = cfg.unwrap_or_else(|| {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/nonexistent".into()))
                    .join(".config")
            });
        base.join("denial/gamepad.json")
    });
    let gamepad_socket = sock.unwrap_or_else(|| rt.join("denial/gamepad.sock"));
    let control_socket = ctrl.unwrap_or_else(|| rt.join("denial/control.sock"));
    Paths {
        config,
        gamepad_socket,
        control_socket,
    }
}
fn status_identity(connected: bool, mode: &str, latches: &[&str]) -> String {
    format!("{connected}|{mode}|{}", latches.join(","))
}
fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}
fn setup_signalfd() -> Option<OwnedFd> {
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    let mut old: libc::sigset_t = unsafe { std::mem::zeroed() };
    unsafe {
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGTERM);
        libc::sigaddset(&mut set, libc::SIGINT);
    }
    if unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old) } != 0 {
        return None;
    }
    let fd = unsafe { libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) };
    if fd < 0 {
        // Restore the previous mask so SIGTERM/SIGINT are not left blocked.
        unsafe {
            libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
        }
        None
    } else {
        Some(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}
fn declare_uid_allowed(uid: u32, euid: u32) -> bool {
    uid == euid
}
fn display_uid_allowed(uid: u32, euid: u32) -> bool {
    uid == euid || uid == 0
}
#[derive(Default)]
struct DisplayLimiter {
    last: Option<Instant>,
}
impl DisplayLimiter {
    fn allow(&mut self, now: Instant) -> bool {
        if let Some(t) = self.last {
            if now.saturating_duration_since(t) < DISPLAY_MIN_INTERVAL {
                return false;
            }
        }
        self.last = Some(now);
        true
    }
}
fn read_config_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let mut bytes = Vec::new();
    file.take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(format!(
            "read {}: file exceeds {} bytes",
            path.display(),
            MAX_CONFIG_BYTES
        ));
    }
    Ok(Some(bytes))
}
struct ConfigWatcher {
    path: PathBuf,
    last_bytes: Option<Vec<u8>>,
    last_err: Option<String>,
}
impl ConfigWatcher {
    fn new(path: PathBuf) -> ConfigWatcher {
        ConfigWatcher {
            path,
            last_bytes: None,
            last_err: None,
        }
    }
    fn initial(&mut self) -> MappingConfig {
        match read_config_bytes(&self.path) {
            Ok(Some(bytes)) => {
                self.last_bytes = Some(bytes.clone());
                match MappingConfig::parse(&String::from_utf8_lossy(&bytes)) {
                    Ok(cfg) => {
                        eprintln!("denial-gamepad: loaded config {}", self.path.display());
                        cfg
                    }
                    Err(e) => {
                        eprintln!(
                            "denial-gamepad: config {} invalid ({e}); using built-in defaults",
                            self.path.display()
                        );
                        self.last_err = Some(e);
                        MappingConfig::default()
                    }
                }
            }
            Ok(None) => {
                self.last_bytes = None;
                MappingConfig::default()
            }
            Err(msg) => {
                eprintln!("denial-gamepad: config {msg}; using built-in defaults");
                MappingConfig::default()
            }
        }
    }
    #[cfg(test)]
    fn poll(&mut self) -> Option<MappingConfig> {
        match read_config_bytes(&self.path) {
            Ok(bytes) => self.apply_bytes(bytes),
            Err(msg) => {
                if self.last_err.as_deref() != Some(msg.as_str()) {
                    eprintln!("denial-gamepad: config: {msg}");
                    self.last_err = Some(msg);
                }
                None
            }
        }
    }
    /// Apply bytes read by the config worker; same validation/logging as polling in-process.
    fn apply_bytes(&mut self, bytes: Option<Vec<u8>>) -> Option<MappingConfig> {
        if bytes == self.last_bytes {
            return None;
        }
        self.last_bytes = bytes.clone();
        match bytes {
            None => {
                eprintln!("denial-gamepad: config removed; using built-in defaults");
                self.last_err = None;
                Some(MappingConfig::default())
            }
            Some(b) => match MappingConfig::parse(&String::from_utf8_lossy(&b)) {
                Ok(cfg) => {
                    eprintln!("denial-gamepad: config reloaded");
                    self.last_err = None;
                    Some(cfg)
                }
                Err(e) => {
                    if self.last_err.as_deref() != Some(e.as_str()) {
                        eprintln!("denial-gamepad: config error (keeping previous): {e}");
                        self.last_err = Some(e);
                    }
                    None
                }
            },
        }
    }
}
// ---- background workers (off the input/poll event loop) ----
#[derive(Debug)]
enum BgEvent {
    EventNames(Result<Vec<String>, String>),
    HolderResult { seq: u64, pid: u32, held: bool },
    Config(Option<Vec<u8>>),
    ConfigError(String),
}
struct HolderRequest {
    seq: u64,
    pid: u32,
    event_names: Vec<String>,
}
/// Event-driven hotplug worker: watches `/sys/class/input` and `/dev/input` with inotify,
/// sends one initial `/sys/class/input/event*` snapshot, then rescans only on inotify events
/// (or an explicit trigger after a device read error). No periodic scan.
fn add_hotplug_watches(
    ino: &Option<Inotify>,
    dirs: &[PathBuf],
    mask: u32,
    wds: &mut [i32],
    logged: &mut bool,
) -> bool {
    let Some(ino) = ino else {
        return false;
    };
    let mut added = false;
    for (i, dir) in dirs.iter().enumerate() {
        if wds[i] == 0 && dir.is_dir() {
            match ino.add_watch(dir, mask) {
                Ok(wd) => {
                    wds[i] = wd;
                    added = true;
                }
                Err(e) => {
                    if !*logged {
                        eprintln!("denial-gamepad: inotify watch {}: {e}", dir.display());
                        *logged = true;
                    }
                }
            }
        }
    }
    added
}
fn run_hotplug_worker(
    sysfs: PathBuf,
    watch_dirs: Vec<PathBuf>,
    tx: Sender<BgEvent>,
    wake_fd: i32,
    stop: Arc<AtomicBool>,
    trigger_read_fd: i32,
    work_delay: Duration,
) {
    let mask = notify::IN_CREATE
        | notify::IN_DELETE
        | notify::IN_MOVED_FROM
        | notify::IN_MOVED_TO
        | notify::IN_ATTRIB
        | notify::IN_DELETE_SELF
        | notify::IN_MOVE_SELF
        | notify::IN_ONLYDIR;
    let mut ino = match Inotify::new() {
        Ok(i) => Some(i),
        Err(e) => {
            eprintln!("denial-gamepad: hotplug inotify unavailable: {e}");
            None
        }
    };
    let mut wds = vec![0i32; watch_dirs.len()];
    let mut watch_logged = false;
    add_hotplug_watches(&ino, &watch_dirs, mask, &mut wds, &mut watch_logged);
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if !work_delay.is_zero() {
            sleep_interruptible(work_delay.as_millis() as u64, &stop);
        }
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let res = list_event_names(&sysfs)
            .map_err(|e| format!("scan {}: {e}", sysfs.join("class/input").display()));
        if tx.send(BgEvent::EventNames(res)).is_err() {
            break;
        }
        notify_wake(wake_fd);
        // Wait for an inotify hotplug event or an explicit rescan trigger.
        loop {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let mut pfds: Vec<libc::pollfd> = Vec::new();
            let ino_idx = ino.as_ref().map(|i| {
                let idx = pfds.len();
                pfds.push(libc::pollfd {
                    fd: i.fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
                idx
            });
            let trig_idx = pfds.len();
            pfds.push(libc::pollfd {
                fd: trigger_read_fd,
                events: libc::POLLIN,
                revents: 0,
            });
            let r = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, 250) };
            if r < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return;
            }
            if r == 0 {
                // Watch recovery: retry inotify creation and any missing/failed watches.
                if ino.is_none() {
                    if let Ok(i) = Inotify::new() {
                        ino = Some(i);
                        watch_logged = false;
                    }
                }
                if add_hotplug_watches(&ino, &watch_dirs, mask, &mut wds, &mut watch_logged) {
                    break;
                }
                continue;
            }
            let mut fired = false;
            if let Some(idx) = ino_idx {
                if pfds[idx].revents != 0 {
                    if let Some(i) = &ino {
                        if let Ok(evs) = i.read_events() {
                            for ev in evs {
                                if ev.mask & notify::IN_Q_OVERFLOW != 0 {
                                    break;
                                }
                                if ev.mask & notify::IN_IGNORED != 0 {
                                    if let Some(pos) = wds.iter().position(|&w| w == ev.wd) {
                                        wds[pos] = 0;
                                    }
                                }
                            }
                        }
                    }
                    fired = true;
                }
            }
            if pfds[trig_idx].revents != 0 {
                drain_wake_fd(trigger_read_fd);
                fired = true;
            }
            if fired {
                break;
            }
        }
    }
}
/// Foreground holder worker: computes watched paths (sysfs companion hidraw lookup + canonicalize)
/// and scans `/proc/<focused pid>/fd` off the main loop. Coalesces queued requests to the latest.
/// This is the deliberate polling exception: fd opens in `/proc/<pid>/fd` have no notification.
fn run_holder_worker(
    proc_root: PathBuf,
    sysfs: PathBuf,
    dev_input: PathBuf,
    rx: Receiver<HolderRequest>,
    tx: Sender<BgEvent>,
    wake_fd: i32,
    stop: Arc<AtomicBool>,
) {
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let first = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let mut req = first;
        while let Ok(newer) = rx.try_recv() {
            req = newer;
        }
        let watched = watched_nodes(&sysfs, &dev_input, &req.event_names);
        let held = process_tree_holds(&proc_root, Path::new("/sys/fs/cgroup"), req.pid, &watched);
        if tx
            .send(BgEvent::HolderResult {
                seq: req.seq,
                pid: req.pid,
                held,
            })
            .is_err()
        {
            break;
        }
        notify_wake(wake_fd);
    }
}
fn config_dir(path: &Path) -> PathBuf {
    match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    }
}
fn nearest_existing_dir(path: &Path) -> PathBuf {
    let mut p = path;
    loop {
        if p.is_dir() {
            return p.to_path_buf();
        }
        match p.parent() {
            Some(parent) => p = parent,
            None => return PathBuf::from("/"),
        }
    }
}
struct ConfigWatchState {
    watched_path: Option<PathBuf>,
    wd: Option<i32>,
}
impl ConfigWatchState {
    fn new() -> ConfigWatchState {
        ConfigWatchState {
            watched_path: None,
            wd: None,
        }
    }
    /// Watch the config directory; if it does not exist yet, watch its nearest existing
    /// ancestor so the creation of the directory is noticed and the watch moves down.
    fn ensure(&mut self, ino: &Inotify, config_path: &Path) -> std::io::Result<()> {
        let dir = config_dir(config_path);
        let target = if dir.is_dir() {
            dir
        } else {
            nearest_existing_dir(&dir)
        };
        if self.watched_path.as_deref() == Some(target.as_path()) {
            return Ok(());
        }
        if let Some(wd) = self.wd.take() {
            ino.rm_watch(wd);
        }
        let mask = notify::IN_CREATE
            | notify::IN_DELETE
            | notify::IN_MOVED_FROM
            | notify::IN_MOVED_TO
            | notify::IN_CLOSE_WRITE
            | notify::IN_MODIFY
            | notify::IN_ATTRIB
            | notify::IN_DELETE_SELF
            | notify::IN_MOVE_SELF
            | notify::IN_ONLYDIR;
        let wd = ino.add_watch(&target, mask)?;
        self.watched_path = Some(target);
        self.wd = Some(wd);
        Ok(())
    }
}
/// Event-driven config watcher worker: inotify watch on the config directory/file (handles
/// create, in-place writes, delete and atomic rename/replace); reads file bytes only on a
/// relevant event and sends them to the main loop when the content changed. No periodic read.
fn emit_config_if_changed(
    path: &Path,
    last_bytes: &mut Option<Vec<u8>>,
    last_err: &mut Option<String>,
    tx: &Sender<BgEvent>,
    wake_fd: i32,
) -> bool {
    match read_config_bytes(path) {
        Ok(bytes) => {
            *last_err = None;
            if bytes != *last_bytes {
                *last_bytes = bytes.clone();
                if tx.send(BgEvent::Config(bytes)).is_err() {
                    return false;
                }
                notify_wake(wake_fd);
            }
        }
        Err(msg) => {
            if last_err.as_deref() != Some(msg.as_str()) {
                *last_err = Some(msg.clone());
                if tx.send(BgEvent::ConfigError(msg)).is_err() {
                    return false;
                }
                notify_wake(wake_fd);
            }
        }
    }
    true
}
fn run_config_worker(
    path: PathBuf,
    mut last_bytes: Option<Vec<u8>>,
    tx: Sender<BgEvent>,
    wake_fd: i32,
    stop: Arc<AtomicBool>,
) {
    let mut ino: Option<Inotify> = None;
    let mut watch = ConfigWatchState::new();
    let mut watch_err: Option<String> = None;
    let mut last_err: Option<String> = None;
    let mut ino_err: Option<String> = None;
    let mut needs_verify = true;
    let dir = config_dir(&path);
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let log_watch_err = |watch_err: &mut Option<String>, e: std::io::Error| {
        let msg = format!("watch {}: {e}", dir.display());
        if watch_err.as_deref() != Some(msg.as_str()) {
            eprintln!("denial-gamepad: config: {msg}");
            *watch_err = Some(msg);
        }
    };
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        if ino.is_none() {
            match Inotify::new() {
                Ok(i) => {
                    ino = Some(i);
                    ino_err = None;
                    needs_verify = true;
                }
                Err(e) => {
                    let msg = format!("config inotify unavailable: {e}");
                    if ino_err.as_deref() != Some(msg.as_str()) {
                        ino_err = Some(msg.clone());
                        if tx.send(BgEvent::ConfigError(msg)).is_err() {
                            break;
                        }
                        notify_wake(wake_fd);
                    }
                    sleep_interruptible(250, &stop);
                    continue;
                }
            }
        }
        let ino_ref = ino.as_ref().expect("inotify initialized above");
        if watch.wd.is_none() {
            match watch.ensure(ino_ref, &path) {
                Ok(()) => {
                    watch_err = None;
                    needs_verify = true;
                }
                Err(e) => {
                    log_watch_err(&mut watch_err, e);
                }
            }
        }
        if needs_verify && watch.wd.is_some() {
            needs_verify = false;
            if !emit_config_if_changed(&path, &mut last_bytes, &mut last_err, &tx, wake_fd) {
                break;
            }
        }
        let mut pfd = libc::pollfd {
            fd: ino_ref.fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let r = unsafe { libc::poll(&mut pfd, 1, 250) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if r == 0 {
            // Watch recovery: retry establishing the watch (e.g. missing config dir/parent).
            if watch.wd.is_none() {
                match watch.ensure(ino_ref, &path) {
                    Ok(()) => {
                        watch_err = None;
                        if !emit_config_if_changed(
                            &path,
                            &mut last_bytes,
                            &mut last_err,
                            &tx,
                            wake_fd,
                        ) {
                            break;
                        }
                    }
                    Err(e) => log_watch_err(&mut watch_err, e),
                }
            }
            continue;
        }
        let events = match ino_ref.read_events() {
            Ok(ev) => ev,
            Err(_) => continue,
        };
        let watched_was_dir = watch
            .watched_path
            .as_deref()
            .is_some_and(|w| w == dir.as_path());
        let mut relevant = false;
        for ev in &events {
            if ev.mask & notify::IN_Q_OVERFLOW != 0 {
                relevant = true;
                continue;
            }
            if ev.mask & notify::IN_IGNORED != 0 {
                watch.wd = None;
                watch.watched_path = None;
                relevant = true;
                continue;
            }
            if Some(ev.wd) != watch.wd {
                continue;
            }
            if watched_was_dir {
                if ev.name == file_name
                    || ev.mask & (notify::IN_DELETE_SELF | notify::IN_MOVE_SELF) != 0
                {
                    relevant = true;
                }
                if ev.mask & (notify::IN_DELETE_SELF | notify::IN_MOVE_SELF) != 0 {
                    watch.wd = None;
                    watch.watched_path = None;
                }
            } else {
                // Watching an ancestor while the config dir does not exist yet.
                relevant = true;
            }
        }
        if !relevant {
            continue;
        }
        if let Err(e) = watch.ensure(ino_ref, &path) {
            log_watch_err(&mut watch_err, e);
        } else {
            watch_err = None;
        }
        if !emit_config_if_changed(&path, &mut last_bytes, &mut last_err, &tx, wake_fd) {
            break;
        }
    }
}
struct BgWorkers {
    rx: Receiver<BgEvent>,
    wake_read: OwnedFd,
    _wake_write: OwnedFd,
    stop: Arc<AtomicBool>,
    scan_trigger_write: OwnedFd,
    _scan_trigger_read: OwnedFd,
    holder_tx: Sender<HolderRequest>,
    _handles: Vec<JoinHandle<()>>,
}
impl BgWorkers {
    fn start(
        config_path: PathBuf,
        initial_config_bytes: Option<Vec<u8>>,
    ) -> std::io::Result<BgWorkers> {
        let (tx, rx) = mpsc::channel();
        let (wake_read, wake_write) = create_wake_pipe()?;
        let (scan_trigger_read, scan_trigger_write) = create_wake_pipe()?;
        let stop = Arc::new(AtomicBool::new(false));
        let (holder_tx, holder_rx) = mpsc::channel::<HolderRequest>();
        let wfd = wake_write.as_raw_fd();
        let mut handles = Vec::new();
        {
            let tx = tx.clone();
            let stop = Arc::clone(&stop);
            let trigger_fd = scan_trigger_read.as_raw_fd();
            handles.push(thread::Builder::new().name("hotplug-worker".into()).spawn(
                move || {
                    run_hotplug_worker(
                        PathBuf::from(SYSFS),
                        vec![
                            PathBuf::from(SYSFS).join("class/input"),
                            PathBuf::from(DEV_INPUT),
                        ],
                        tx,
                        wfd,
                        stop,
                        trigger_fd,
                        Duration::ZERO,
                    )
                },
            )?);
        }
        {
            let tx = tx.clone();
            let stop = Arc::clone(&stop);
            handles.push(
                thread::Builder::new()
                    .name("holder-worker".into())
                    .spawn(move || {
                        run_holder_worker(
                            PathBuf::from("/proc"),
                            PathBuf::from(SYSFS),
                            PathBuf::from(DEV_INPUT),
                            holder_rx,
                            tx,
                            wfd,
                            stop,
                        )
                    })?,
            );
        }
        {
            let tx = tx.clone();
            let stop = Arc::clone(&stop);
            handles.push(
                thread::Builder::new()
                    .name("config-worker".into())
                    .spawn(move || {
                        run_config_worker(config_path, initial_config_bytes, tx, wfd, stop)
                    })?,
            );
        }
        drop(tx);
        Ok(BgWorkers {
            rx,
            wake_read,
            _wake_write: wake_write,
            stop,
            scan_trigger_write,
            _scan_trigger_read: scan_trigger_read,
            holder_tx,
            _handles: handles,
        })
    }
    fn wake_fd(&self) -> i32 {
        self.wake_read.as_raw_fd()
    }
    fn drain_wake(&self) {
        drain_wake_fd(self.wake_read.as_raw_fd());
    }
    fn events(&self) -> Vec<BgEvent> {
        self.rx.try_iter().collect()
    }
    fn trigger_scan(&self) {
        notify_wake(self.scan_trigger_write.as_raw_fd());
    }
    fn request_holder(&self, seq: u64, pid: u32, event_names: Vec<String>) {
        let _ = self.holder_tx.send(HolderRequest {
            seq,
            pid,
            event_names,
        });
    }
}
impl Drop for BgWorkers {
    fn drop(&mut self) {
        // Stop workers and join them before any shared fd fields are closed (workers use raw
        // fd numbers for wake/trigger pipes).
        self.stop.store(true, Ordering::SeqCst);
        notify_wake(self.scan_trigger_write.as_raw_fd());
        for h in self._handles.drain(..) {
            let _ = h.join();
        }
    }
}
#[derive(Default)]
struct LogLimiter {
    last: Option<String>,
    last_at: Option<Instant>,
    suppressed: u64,
}
impl LogLimiter {
    /// Allow the same message at most once per second; count suppressed duplicates.
    fn allow(&mut self, now: Instant, msg: String) -> Option<String> {
        let same = self.last.as_deref() == Some(msg.as_str());
        if same
            && self
                .last_at
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(1))
        {
            self.suppressed += 1;
            return None;
        }
        let mut out = msg.clone();
        if same && self.suppressed > 0 {
            out.push_str(&format!(" ({} similar suppressed)", self.suppressed));
        }
        self.last = Some(msg);
        self.last_at = Some(now);
        self.suppressed = 0;
        Some(out)
    }
}
struct StatusLog {
    last: ServiceStatus,
}
impl StatusLog {
    fn new(st: &ServiceStatus) -> StatusLog {
        StatusLog { last: st.clone() }
    }
    fn update(&mut self, st: &ServiceStatus) {
        if self.last == *st {
            return;
        }
        eprintln!(
            "denial-gamepad: phase {} -> {} (mode {:?}, target {}, grab {}, passthrough {}, locked {}, display {})",
            self.last.phase.as_str(),
            st.phase.as_str(),
            st.mode,
            st.target
                .as_ref()
                .map(|t| t.describe())
                .unwrap_or_else(|| "-".to_string()),
            st.grab,
            st.passthrough,
            st.locked,
            if st.display_on { "on" } else { "off" }
        );
        self.last = st.clone();
    }
}
struct GrabController {
    desired: bool,
    grabbed: bool,
    last_err: Option<String>,
    retry_at: Option<Instant>,
}
impl GrabController {
    fn new() -> GrabController {
        GrabController {
            desired: false,
            grabbed: false,
            last_err: None,
            retry_at: None,
        }
    }
    fn sync(&mut self, devices: &mut DeviceManager, desired: bool, now: Instant) {
        if self.desired != desired {
            self.desired = desired;
            self.retry_at = None;
            self.last_err = None;
        }
        if !desired {
            if self.grabbed || devices.devices().iter().any(|d| d.is_grabbed()) {
                let _ = devices.set_grab(false);
                self.grabbed = false;
            }
            return;
        }
        if devices.devices().is_empty() {
            if self.grabbed {
                let _ = devices.set_grab(false);
                self.grabbed = false;
            }
            return;
        }
        if self.grabbed && devices.all_grabbed() {
            return;
        }
        if self.retry_at.is_some_and(|t| now < t) {
            return;
        }
        match devices.set_grab(true) {
            Ok(()) => {
                devices.drain_grabbed();
                self.grabbed = devices.all_grabbed();
                self.last_err = None;
                self.retry_at = None;
                eprintln!("denial-gamepad: gamepads grabbed");
            }
            Err(e) => {
                let _ = devices.set_grab(false);
                self.grabbed = false;
                if self.last_err.as_deref() != Some(e.as_str()) {
                    eprintln!("denial-gamepad: grab failed: {e} (retrying)");
                    self.last_err = Some(e);
                }
                self.retry_at = Some(now + GRAB_RETRY);
            }
        }
    }
}
enum OutputBackend {
    Uinput(LinuxOutput),
    Disabled,
}
impl OutputBackend {
    fn create() -> OutputBackend {
        match LinuxOutput::create() {
            Ok(o) => OutputBackend::Uinput(o),
            Err(e) => {
                eprintln!("denial-gamepad: uinput unavailable: {e} (running without virtual keyboard/mouse)");
                OutputBackend::Disabled
            }
        }
    }
    fn apply(&mut self, action: &OutputAction) -> bool {
        match self {
            OutputBackend::Uinput(o) => o.apply(action),
            OutputBackend::Disabled => true,
        }
    }
    fn tick(&mut self) {
        if let OutputBackend::Uinput(o) = self {
            o.tick();
        }
    }
    fn has_pending_taps(&self) -> bool {
        matches!(self, OutputBackend::Uinput(o) if o.has_pending_taps())
    }
}
/// Ask the holder worker to re-check whether the focused non-aware pid holds a gamepad node.
/// Non-blocking: the result comes back as `BgEvent::HolderResult` on the background wake pipe.
fn request_holder_scan(
    svc: &GamepadService,
    devices: &DeviceManager,
    bg: &BgWorkers,
    seq: &mut u64,
) {
    if let Some(pid) = svc.holder_scan_pid() {
        *seq += 1;
        let event_names: Vec<String> = devices.devices().iter().map(|d| d.name.clone()).collect();
        bg.request_holder(*seq, pid, event_names);
    }
}
/// Debounce rapid mode-switch cues: at most one haptic play per RUMBLE_DEBOUNCE window.
fn rumble_allowed(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= RUMBLE_DEBOUNCE)
}
fn apply_effects(
    effects: &mut Vec<Effect>,
    svc: &mut GamepadService,
    server: &mut Server,
    output: &mut OutputBackend,
    devices: &mut DeviceManager,
    last_rumble: &mut Option<Instant>,
    status_log: &mut StatusLog,
) {
    loop {
        for e in effects.drain(..) {
            match e {
                Effect::Output(a) => {
                    let _ = output.apply(&a);
                }
                Effect::Rumble { duration_ms } => {
                    let now = Instant::now();
                    if rumble_allowed(*last_rumble, now) {
                        *last_rumble = Some(now);
                        let _ = devices.rumble(duration_ms, RUMBLE_STRONG, RUMBLE_WEAK);
                    }
                }
                Effect::SendEvent {
                    conn_id,
                    action,
                    surface,
                } => {
                    server.push_line(conn_id, &event_line(&action, surface));
                }
            }
        }
        let dropped = server.flush();
        if dropped.is_empty() {
            break;
        }
        for id in dropped {
            eprintln!("denial-gamepad: connection {id} dropped");
            svc.disconnect(id, effects);
        }
        if effects.is_empty() {
            break;
        }
    }
    status_log.update(svc.status());
}
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = parse_paths(&args);
    let euid = unsafe { libc::geteuid() };
    // Install the signal mask before spawning any threads so every worker inherits it.
    let signal_fd = setup_signalfd();
    let mut watcher = ConfigWatcher::new(paths.config.clone());
    let mut cfg = watcher.initial();
    let mut svc = GamepadService::new(cfg.clone());
    let mut server = match Server::bind(&paths.gamepad_socket) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "denial-gamepad: cannot bind {}: {e}",
                paths.gamepad_socket.display()
            );
            std::process::exit(1);
        }
    };
    let focus = match FocusClient::spawn(paths.control_socket.clone(), euid) {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("denial-gamepad: focus client unavailable: {e}");
            None
        }
    };
    let mut output = OutputBackend::create();
    let mut devices = DeviceManager::new();
    let mut grab = GrabController::new();
    let mut display_limiter = DisplayLimiter::default();
    let mut last_rumble: Option<Instant> = None;
    let mut status_log = StatusLog::new(svc.status());
    // The UDS `role:"status"` observer stream is the only status channel; remove any stale
    // file left by an older build (best-effort, harmless if absent).
    let stale_state_file = runtime_dir().join("denial/gamepad-state.json");
    let _ = fs::remove_file(&stale_state_file);
    let mut last_status_identity: Option<String> = None;
    let bg = match BgWorkers::start(paths.config.clone(), watcher.last_bytes.clone()) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("denial-gamepad: background workers unavailable: {e}");
            std::process::exit(1);
        }
    };
    let mut holder_seq: u64 = 0;
    let mut holder_applied_seq: u64 = 0;
    let mut last_scan_err: Option<String> = None;
    let mut malformed_log = LogLimiter::default();
    let mut last_config_err: Option<String> = None;
    let mut last_holder_scan = Instant::now() - HOLDER_SCAN_INTERVAL;
    let mut last_tick = Instant::now();
    eprintln!(
        "denial-gamepad: starting (socket {}, control {}, config {})",
        paths.gamepad_socket.display(),
        paths.control_socket.display(),
        paths.config.display()
    );
    status_log.update(svc.status());
    loop {
        let mut fx: Vec<Effect> = Vec::new();
        // --- build poll set ---
        let mut fds: Vec<libc::pollfd> = Vec::new();
        let focus_idx = focus.as_ref().map(|f| {
            let i = fds.len();
            fds.push(libc::pollfd {
                fd: f.wake_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            i
        });
        let listener_idx = {
            let i = fds.len();
            fds.push(libc::pollfd {
                fd: server.listener_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            i
        };
        let signal_idx = signal_fd.as_ref().map(|fd| {
            let i = fds.len();
            fds.push(libc::pollfd {
                fd: fd.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            i
        });
        let bg_idx = {
            let i = fds.len();
            fds.push(libc::pollfd {
                fd: bg.wake_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            i
        };
        let client_ids = server.client_ids();
        let client_base = fds.len();
        for fd in server.client_fds() {
            fds.push(libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            });
        }
        // Poll all device fds even while ungrabbed: Normal m/k reads ungrab to let a focused
        // non-aware app open the device, and passthrough reads ungrab only for the raw mode chord.
        let dev_fds = devices.all_fds();
        let dev_base = fds.len();
        for (_, fd) in &dev_fds {
            fds.push(libc::pollfd {
                fd: *fd,
                events: libc::POLLIN,
                revents: 0,
            });
        }
        let timeout_ms: i32 = if svc.needs_tick() || output.has_pending_taps() {
            8
        } else {
            100
        };
        let r = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout_ms) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            eprintln!("denial-gamepad: poll: {e}");
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        if let Some(idx) = signal_idx {
            if fds[idx].revents != 0 {
                break;
            }
        }
        // --- focus snapshot updates ---
        if let (Some(f), Some(idx)) = (focus.as_ref(), focus_idx) {
            if fds[idx].revents != 0 {
                f.drain_wake();
                if let Some(snap) = f.latest() {
                    svc.set_focus(snap, &mut fx);
                    request_holder_scan(&svc, &devices, &bg, &mut holder_seq);
                }
            }
        }
        // --- background worker events (hotplug scan, holder scan, config changes) ---
        if fds[bg_idx].revents != 0 {
            bg.drain_wake();
            for ev in bg.events() {
                match ev {
                    BgEvent::EventNames(Ok(names)) => {
                        last_scan_err = None;
                        let outcome = devices.apply_event_names(Path::new(DEV_INPUT), &names);
                        let changed = !outcome.added.is_empty() || !outcome.removed.is_empty();
                        for (id, name, kind) in outcome.added {
                            eprintln!(
                                "denial-gamepad: gamepad /dev/input/{name} (id {id}, axis layout {})",
                                kind.as_str()
                            );
                        }
                        for id in outcome.removed {
                            eprintln!("denial-gamepad: gamepad id {id} disappeared");
                            svc.reset_device(id, &mut fx);
                        }
                        if changed {
                            request_holder_scan(&svc, &devices, &bg, &mut holder_seq);
                        }
                    }
                    BgEvent::EventNames(Err(msg)) => {
                        if last_scan_err.as_deref() != Some(msg.as_str()) {
                            eprintln!("denial-gamepad: {msg}");
                            last_scan_err = Some(msg);
                        }
                    }
                    BgEvent::HolderResult { seq, pid, held } => {
                        if seq > holder_applied_seq {
                            holder_applied_seq = seq;
                            svc.set_holder_held(pid, held, &mut fx);
                        }
                    }
                    BgEvent::Config(bytes) => {
                        last_config_err = None;
                        if let Some(new_cfg) = watcher.apply_bytes(bytes) {
                            cfg = new_cfg.clone();
                            svc.set_config(new_cfg, &mut fx);
                        }
                    }
                    BgEvent::ConfigError(msg) => {
                        if last_config_err.as_deref() != Some(msg.as_str()) {
                            eprintln!("denial-gamepad: config: {msg}");
                            last_config_err = Some(msg);
                        }
                    }
                }
            }
        }
        // --- accept new declaration socket clients ---
        if fds[listener_idx].revents & libc::POLLIN != 0 {
            server.accept_ready();
        }
        // --- read declaration socket clients ---
        let mut server_events: Vec<ServerEvent> = Vec::new();
        for (i, id) in client_ids.iter().enumerate() {
            if fds[client_base + i].revents != 0 {
                server_events.extend(server.read_client(*id));
            }
        }
        for ev in server_events {
            match ev {
                ServerEvent::Message { id, uid, pid, msg } => match msg {
                    ClientMsg::Declare(d) => {
                        if !declare_uid_allowed(uid, euid) {
                            eprintln!("denial-gamepad: declare rejected from uid {uid}");
                            server.push_line(id, &declared_err_line("forbidden"));
                            server.close_after_flush(id);
                        } else {
                            let decl = Declaration {
                                conn_id: id,
                                uid,
                                pid,
                                app: server::sanitize(&d.app),
                                role: d.role,
                                capabilities: d.capabilities,
                            };
                            let is_status = decl.role == Role::Status;
                            let desc = format!(
                                "{} role={} pid={} caps={}",
                                decl.app,
                                decl.role.as_str(),
                                decl.pid,
                                decl.capabilities
                                    .iter()
                                    .map(|c| c.as_str())
                                    .collect::<Vec<_>>()
                                    .join(",")
                            );
                            match svc.declare(decl, &mut fx) {
                                Ok(outcome) => {
                                    eprintln!("denial-gamepad: declared {desc} (conn {id})");
                                    server.push_line(id, &declared_ok_line(id));
                                    if is_status {
                                        let connected = !devices.devices().is_empty();
                                        let latches = if connected {
                                            svc.latched_names()
                                        } else {
                                            Vec::new()
                                        };
                                        let line = state_line(
                                            connected,
                                            svc.state_mode(),
                                            &latches,
                                            epoch_ms(),
                                        );
                                        server.push_line(id, &line);
                                        // Do not update last_status_identity here: the end-of-loop
                                        // broadcast compares against the last state pushed to all
                                        // observers, so a concurrent transition is not masked.
                                    }
                                    for old in outcome.superseded {
                                        eprintln!("denial-gamepad: connection {old} superseded");
                                        server.push_line(old, &declared_err_line("superseded"));
                                        server.close_after_flush(old);
                                    }
                                    request_holder_scan(&svc, &devices, &bg, &mut holder_seq);
                                }
                                Err(e) => {
                                    eprintln!("denial-gamepad: declare rejected: {e}");
                                    server.push_line(id, &declared_err_line(&e));
                                    server.close_after_flush(id);
                                }
                            }
                        }
                    }
                    ClientMsg::Display { on } => {
                        if !display_uid_allowed(uid, euid) {
                            eprintln!("denial-gamepad: display message rejected from uid {uid}");
                        } else if display_limiter.allow(Instant::now()) {
                            let before = svc.status().display_on;
                            svc.set_display(on, &mut fx);
                            if before != on {
                                eprintln!(
                                    "denial-gamepad: display {} (from conn {id} pid {pid})",
                                    if on { "on" } else { "off" }
                                );
                            }
                        } else {
                            // Rate-limited duplicate/storm from glue; ignore quietly (dedup
                            // state is the service display_on flag itself).
                        }
                    }
                },
                ServerEvent::Malformed { id, error } => {
                    if let Some(line) =
                        malformed_log.allow(Instant::now(), format!("conn {id}: {error}"))
                    {
                        eprintln!("denial-gamepad: {line}");
                    }
                }
                ServerEvent::Closed { id } => {
                    eprintln!("denial-gamepad: connection {id} closed");
                    svc.disconnect(id, &mut fx);
                    request_holder_scan(&svc, &devices, &bg, &mut holder_seq);
                }
            }
        }
        // --- read gamepad events (grabbed aware phases or ungrabbed normal/passthrough) ---
        for (i, (id, _)) in dev_fds.iter().enumerate() {
            let revents = fds[dev_base + i].revents;
            if revents == 0 {
                continue;
            }
            let mut failed = false;
            let layout = devices.device(*id).map(|d| *d.layout());
            let ranges = devices.device(*id).map(|d| *d.layout_ranges().1);
            if let (Some(layout), Some(ranges)) = (layout, ranges) {
                if revents & libc::POLLIN != 0 {
                    match devices.read_events(*id) {
                        Ok(evs) => {
                            for (typ, code, value) in evs {
                                if typ == EV_SYN {
                                    if code == SYN_DROPPED {
                                        svc.reset_device(*id, &mut fx);
                                        eprintln!(
                                            "denial-gamepad: device {id}: SYN_DROPPED, reset state"
                                        );
                                    }
                                    continue;
                                }
                                if typ == EV_KEY {
                                    if value == 2 {
                                        continue;
                                    }
                                    if let Some(ctrl) = decode_key(code, cfg.swap_ab) {
                                        svc.on_control(*id, ctrl, value == 1, &mut fx);
                                    }
                                } else if typ == EV_ABS {
                                    if let Some((axis, v)) =
                                        decode_abs(&layout, &ranges, code, value)
                                    {
                                        svc.on_axis(*id, axis, v, &mut fx);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            eprintln!("denial-gamepad: device {id}: read failed: {e}");
                            failed = true;
                        }
                    }
                }
            }
            if revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                failed = true;
            }
            if failed {
                let name = devices
                    .device(*id)
                    .map(|d| d.name.clone())
                    .unwrap_or_default();
                svc.reset_device(*id, &mut fx);
                devices.remove_device(*id);
                eprintln!("denial-gamepad: gamepad /dev/input/{name} removed");
                bg.trigger_scan();
                request_holder_scan(&svc, &devices, &bg, &mut holder_seq);
            }
        }
        // --- periodic ticks (pointer/scroll/repeat/long-press) ---
        let tick_now = Instant::now();
        let dt = tick_now
            .saturating_duration_since(last_tick)
            .min(Duration::from_millis(50));
        if !dt.is_zero() {
            last_tick = tick_now;
            svc.tick(dt, &mut fx);
        }
        output.tick();
        // --- periodic foreground holder request + grab sync ---
        // All sysfs/proc/config I/O runs in background workers; this loop only enqueues a
        // non-blocking holder scan request and keeps the 8 ms tick/poll cadence independent of
        // filesystem latency.
        let then = Instant::now();
        if then.saturating_duration_since(last_holder_scan) >= HOLDER_SCAN_INTERVAL {
            last_holder_scan = then;
            request_holder_scan(&svc, &devices, &bg, &mut holder_seq);
        }
        grab.sync(&mut devices, svc.status().grab, then);
        // --- status observers: initial state on declare, push on every change ---
        let connected = !devices.devices().is_empty();
        let state_mode = svc.state_mode();
        let latches = if connected {
            svc.latched_names()
        } else {
            Vec::new()
        };
        let state_id = status_identity(connected, state_mode, &latches);
        if last_status_identity.as_deref() != Some(state_id.as_str()) {
            last_status_identity = Some(state_id);
            let observers = svc.status_conns();
            if !observers.is_empty() {
                let line = state_line(connected, state_mode, &latches, epoch_ms());
                for id in observers {
                    server.push_line(id, &line);
                }
            }
        }
        apply_effects(
            &mut fx,
            &mut svc,
            &mut server,
            &mut output,
            &mut devices,
            &mut last_rumble,
            &mut status_log,
        );
    }
    let _ = fs::remove_file(&stale_state_file);
    drop(bg);
    eprintln!("denial-gamepad: exiting");
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Control;
    use std::sync::atomic::AtomicUsize;
    fn wait_rx<T>(rx: &Receiver<T>, ms: u64) -> Option<T> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            let now = Instant::now();
            if now >= end {
                return None;
            }
            if let Ok(v) = rx.recv_timeout((end - now).min(Duration::from_millis(20))) {
                return Some(v);
            }
        }
    }
    fn tmp(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "denial-gamepad-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn wait_names(
        rx: &Receiver<BgEvent>,
        pred: impl Fn(&[String]) -> bool,
        ms: u64,
    ) -> Vec<String> {
        let end = Instant::now() + Duration::from_millis(ms);
        let mut last = Vec::new();
        while Instant::now() < end {
            if let Some(BgEvent::EventNames(Ok(n))) = wait_rx(rx, 30) {
                last = n;
                if pred(&last) {
                    return last;
                }
            }
        }
        panic!("expected EventNames, last {last:?}");
    }
    #[test]
    fn auth_limits_paths_and_config_watcher() {
        assert!(declare_uid_allowed(1000, 1000));
        assert!(!declare_uid_allowed(0, 1000));
        assert!(!declare_uid_allowed(1001, 1000));
        assert!(display_uid_allowed(1000, 1000) && display_uid_allowed(0, 1000));
        assert!(!display_uid_allowed(1001, 1000));
        // display limiter caps bursts
        let mut dl = DisplayLimiter::default();
        let t = Instant::now();
        assert!(dl.allow(t));
        assert!(!dl.allow(t + Duration::from_millis(10)));
        assert!(dl.allow(t + Duration::from_millis(60)));
        // log limiter dedups per second and reports suppressed count
        let mut l = LogLimiter::default();
        assert_eq!(l.allow(t, "m".into()).as_deref(), Some("m"));
        assert!(l
            .allow(t + Duration::from_millis(100), "m".into())
            .is_none());
        assert!(l
            .allow(t + Duration::from_millis(200), "m".into())
            .is_none());
        assert!(l
            .allow(t + Duration::from_millis(1100), "m".into())
            .unwrap()
            .contains("(2 similar suppressed)"));
        assert_eq!(
            l.allow(t + Duration::from_millis(1200), "n".into())
                .as_deref(),
            Some("n")
        );
        assert!(rumble_allowed(None, t));
        assert!(!rumble_allowed(Some(t), t + Duration::from_millis(200)));
        assert!(rumble_allowed(Some(t), t + Duration::from_millis(300)));
        // path parsing cli/env/defaults
        let p = parse_paths(&[
            "--config".into(),
            "/tmp/a.json".into(),
            "--socket".into(),
            "/tmp/g.sock".into(),
            "--control-socket".into(),
            "/tmp/c.sock".into(),
            "--state".into(),
            "/tmp/s.json".into(),
        ]);
        assert_eq!(
            (
                p.config.as_path(),
                p.gamepad_socket.as_path(),
                p.control_socket.as_path()
            ),
            (
                Path::new("/tmp/a.json"),
                Path::new("/tmp/g.sock"),
                Path::new("/tmp/c.sock")
            )
        );
        let d = parse_paths(&[]);
        assert!(
            d.gamepad_socket.ends_with("denial/gamepad.sock")
                && d.control_socket.ends_with("denial/control.sock")
                && d.config.ends_with("denial/gamepad.json")
        );
        // ConfigWatcher load/hot reload/invalid keeps previous
        let dir = tmp("cfg");
        let path = dir.join("gamepad.json");
        let mut w = ConfigWatcher::new(path.clone());
        assert_eq!(w.initial(), MappingConfig::default());
        fs::write(
            &path,
            r#"{"version":5,"layers":{"base":{"a":{"type":"app_drawer"}},"overlay":{},"osk":{}}}"#,
        )
        .unwrap();
        let cfg = w.poll().unwrap();
        assert_eq!(
            cfg.layers.base.get(Control::A),
            &crate::config::Action::AppDrawer
        );
        fs::write(&path, b"not json").unwrap();
        assert!(w.poll().is_none());
        let mut w2 = ConfigWatcher::new(path);
        assert_eq!(w2.initial(), MappingConfig::default());
        let _ = fs::remove_dir_all(&dir);
        // config read cap
        let cap = tmp("cap");
        let big = cap.join("big.json");
        fs::write(&big, vec![b'x'; MAX_CONFIG_BYTES + 1]).unwrap();
        assert!(read_config_bytes(&big).unwrap_err().contains("exceeds"));
        fs::write(&big, b"{}").unwrap();
        assert_eq!(read_config_bytes(&big).unwrap(), Some(b"{}".to_vec()));
        let _ = fs::remove_dir_all(&cap);
    }
    #[test]
    fn hotplug_worker_slow_then_inotify_and_trigger() {
        let dir = tmp("hot");
        fs::create_dir_all(dir.join("class/input/event0")).unwrap();
        fs::write(dir.join("class/input/not-event"), "x").unwrap();
        let (tx, rx) = mpsc::channel::<BgEvent>();
        let (wr, ww) = create_wake_pipe().unwrap();
        let (tr, tw) = create_wake_pipe().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let h = thread::spawn({
            let stop = Arc::clone(&stop);
            let sysfs = dir.clone();
            let watch = dir.join("class/input");
            let wfd = ww.as_raw_fd();
            move || {
                run_hotplug_worker(
                    sysfs,
                    vec![watch],
                    tx,
                    wfd,
                    stop,
                    tr.as_raw_fd(),
                    Duration::from_millis(120),
                )
            }
        });
        // main-style 8ms poll ticks continue while worker is deliberately slow; first event delayed
        let start = Instant::now();
        let mut ticks = 0;
        let mut first = None;
        let mut pfd = libc::pollfd {
            fd: wr.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        while start.elapsed() < Duration::from_millis(220) {
            let r = unsafe { libc::poll(&mut pfd, 1, 8) };
            if r == 0 {
                ticks += 1;
            } else if r > 0 && pfd.revents & libc::POLLIN != 0 {
                drain_wake_fd(wr.as_raw_fd());
                while let Ok(ev) = rx.try_recv() {
                    if let BgEvent::EventNames(Ok(n)) = ev {
                        assert_eq!(n, vec!["event0"]);
                        if first.is_none() {
                            first = Some(Instant::now());
                        }
                    }
                }
            }
        }
        stop.store(true, Ordering::SeqCst);
        notify_wake(tw.as_raw_fd());
        h.join().unwrap();
        assert!(first.unwrap().duration_since(start) >= Duration::from_millis(90));
        assert!(ticks >= 5, "ticks={ticks}");
        // fast inotify create/delete + explicit trigger
        let (tx, rx) = mpsc::channel::<BgEvent>();
        let (wr, ww) = create_wake_pipe().unwrap();
        let (tr, tw) = create_wake_pipe().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let h = thread::spawn({
            let stop = Arc::clone(&stop);
            let sysfs = dir.clone();
            let watch = dir.join("class/input");
            let wfd = ww.as_raw_fd();
            move || {
                run_hotplug_worker(
                    sysfs,
                    vec![watch],
                    tx,
                    wfd,
                    stop,
                    tr.as_raw_fd(),
                    Duration::ZERO,
                )
            }
        });
        assert_eq!(
            wait_names(&rx, |n| n == ["event0"], 500),
            vec!["event0".to_string()]
        );
        fs::create_dir_all(dir.join("class/input/event1")).unwrap();
        assert_eq!(
            wait_names(&rx, |n| n.len() == 2, 800),
            vec!["event0".to_string(), "event1".to_string()]
        );
        fs::remove_dir(dir.join("class/input/event1")).unwrap();
        assert_eq!(
            wait_names(&rx, |n| n == ["event0"], 800),
            vec!["event0".to_string()]
        );
        fs::create_dir_all(dir.join("class/input/event2")).unwrap();
        notify_wake(tw.as_raw_fd());
        assert!(
            wait_names(&rx, |n| n.contains(&"event2".into()), 800).contains(&"event2".to_string())
        );
        stop.store(true, Ordering::SeqCst);
        notify_wake(tw.as_raw_fd());
        h.join().unwrap();
        drop(wr);
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn holder_and_config_workers_off_loop_and_recovery() {
        // holder worker fake proc + stop
        let dir = tmp("holder");
        let proc_root = dir.join("proc");
        let sysfs = dir.join("sys");
        fs::create_dir_all(proc_root.join("4242/fd")).unwrap();
        std::os::unix::fs::symlink("/dev/input/event7", proc_root.join("4242/fd/5")).unwrap();
        fs::create_dir_all(sysfs.join("class/input")).unwrap();
        let (tx, rx) = mpsc::channel::<BgEvent>();
        let (wr, ww) = create_wake_pipe().unwrap();
        let (req_tx, req_rx) = mpsc::channel::<HolderRequest>();
        let stop = Arc::new(AtomicBool::new(false));
        let h = thread::spawn({
            let stop = Arc::clone(&stop);
            let wfd = ww.as_raw_fd();
            move || {
                run_holder_worker(
                    proc_root,
                    sysfs,
                    PathBuf::from("/dev/input"),
                    req_rx,
                    tx,
                    wfd,
                    stop,
                )
            }
        });
        req_tx
            .send(HolderRequest {
                seq: 7,
                pid: 4242,
                event_names: vec!["event7".into()],
            })
            .unwrap();
        assert!(matches!(
            wait_rx(&rx, 500),
            Some(BgEvent::HolderResult {
                seq: 7,
                pid: 4242,
                held: true
            })
        ));
        stop.store(true, Ordering::SeqCst);
        drop(req_tx);
        h.join().unwrap();
        drop(wr);
        // config worker: verify startup read after watch; in-place, atomic, bare relative filename
        let dir = tmp("cfgw");
        let path = dir.join("gamepad.json");
        fs::write(&path, b"new").unwrap();
        let (tx, rx) = mpsc::channel::<BgEvent>();
        let (wr, ww) = create_wake_pipe().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let h = thread::spawn({
            let stop = Arc::clone(&stop);
            let wfd = ww.as_raw_fd();
            let p = path.clone();
            move || run_config_worker(p, Some(b"old".to_vec()), tx, wfd, stop)
        });
        assert!(matches!(wait_rx(&rx, 800), Some(BgEvent::Config(Some(b))) if b == b"new"));
        fs::write(&path, b"b").unwrap();
        assert!(matches!(wait_rx(&rx, 800), Some(BgEvent::Config(Some(b))) if b == b"b"));
        let tmpf = dir.join("tmp.json");
        fs::write(&tmpf, b"c").unwrap();
        fs::rename(&tmpf, &path).unwrap();
        assert!(matches!(wait_rx(&rx, 800), Some(BgEvent::Config(Some(b))) if b == b"c"));
        stop.store(true, Ordering::SeqCst);
        h.join().unwrap();
        drop(wr);
        let _ = fs::remove_dir_all(&dir);
        // bare relative filename watches "."
        let name = format!("denial-gamepad-relcfg-{}-{}.json", std::process::id(), {
            static N: AtomicUsize = AtomicUsize::new(0);
            N.fetch_add(1, Ordering::SeqCst)
        });
        let cwd = std::env::current_dir().unwrap();
        let path = cwd.join(&name);
        let _ = fs::remove_file(&path);
        fs::write(&path, b"a").unwrap();
        let (tx, rx) = mpsc::channel::<BgEvent>();
        let (wr, ww) = create_wake_pipe().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let h = thread::spawn({
            let stop = Arc::clone(&stop);
            let wfd = ww.as_raw_fd();
            let rel = PathBuf::from(&name);
            move || run_config_worker(rel, Some(b"a".to_vec()), tx, wfd, stop)
        });
        assert!(wait_rx(&rx, 80).is_none());
        fs::write(&path, b"b").unwrap();
        assert!(matches!(wait_rx(&rx, 800), Some(BgEvent::Config(Some(b))) if b == b"b"));
        let tmpf = cwd.join(format!("{name}.tmp"));
        fs::write(&tmpf, b"c").unwrap();
        fs::rename(&tmpf, &path).unwrap();
        assert!(matches!(wait_rx(&rx, 800), Some(BgEvent::Config(Some(b))) if b == b"c"));
        stop.store(true, Ordering::SeqCst);
        h.join().unwrap();
        drop(wr);
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&tmpf);
        // BgWorkers keeps trigger read fd open and stops cleanly
        let dir = tmp("bg");
        let bg = BgWorkers::start(dir.join("gamepad.json"), None).unwrap();
        assert!(unsafe { libc::fcntl(bg._scan_trigger_read.as_raw_fd(), libc::F_GETFD) } >= 0);
        bg.trigger_scan();
        drop(bg);
        let _ = fs::remove_dir_all(&dir);
    }
}
