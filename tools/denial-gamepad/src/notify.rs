// Minimal inotify wrapper and event parser (no extra dependencies).
use std::ffi::CString;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
pub const IN_MODIFY: u32 = libc::IN_MODIFY;
pub const IN_ATTRIB: u32 = libc::IN_ATTRIB;
pub const IN_CLOSE_WRITE: u32 = libc::IN_CLOSE_WRITE;
pub const IN_MOVED_FROM: u32 = libc::IN_MOVED_FROM;
pub const IN_MOVED_TO: u32 = libc::IN_MOVED_TO;
pub const IN_CREATE: u32 = libc::IN_CREATE;
pub const IN_DELETE: u32 = libc::IN_DELETE;
pub const IN_DELETE_SELF: u32 = libc::IN_DELETE_SELF;
pub const IN_MOVE_SELF: u32 = libc::IN_MOVE_SELF;
pub const IN_Q_OVERFLOW: u32 = libc::IN_Q_OVERFLOW;
pub const IN_IGNORED: u32 = libc::IN_IGNORED;
pub const IN_ONLYDIR: u32 = libc::IN_ONLYDIR;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotifyEvent {
    pub wd: i32,
    pub mask: u32,
    pub name: String,
}
pub struct Inotify {
    fd: OwnedFd,
}
impl Inotify {
    pub fn new() -> io::Result<Inotify> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Inotify {
            fd: unsafe { OwnedFd::from_raw_fd(fd) },
        })
    }
    pub fn fd(&self) -> RawFd {
        self.fd.as_raw_fd()
    }
    pub fn add_watch(&self, path: &Path, mask: u32) -> io::Result<i32> {
        let c = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains NUL"))?;
        let wd = unsafe { libc::inotify_add_watch(self.fd(), c.as_ptr(), mask) };
        if wd < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(wd)
        }
    }
    pub fn rm_watch(&self, wd: i32) {
        unsafe {
            let _ = libc::inotify_rm_watch(self.fd(), wd);
        }
    }
    /// Drain all currently queued inotify events.
    pub fn read_events(&self) -> io::Result<Vec<NotifyEvent>> {
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let n =
                unsafe { libc::read(self.fd(), buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::WouldBlock {
                    break;
                }
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(e);
            }
            if n == 0 {
                break;
            }
            out.extend(parse_inotify_events(&buf[..n as usize]));
        }
        Ok(out)
    }
}
fn parse_inotify_events(buf: &[u8]) -> Vec<NotifyEvent> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Header {
        wd: i32,
        mask: u32,
        cookie: u32,
        len: u32,
    }
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + std::mem::size_of::<Header>() <= buf.len() {
        let hdr = unsafe { std::ptr::read_unaligned(buf[off..].as_ptr() as *const Header) };
        let name_start = off + std::mem::size_of::<Header>();
        let len = hdr.len as usize;
        if name_start + len > buf.len() {
            break;
        }
        let raw_name = &buf[name_start..name_start + len];
        let end = raw_name
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(raw_name.len());
        let name = String::from_utf8_lossy(&raw_name[..end]).into_owned();
        out.push(NotifyEvent {
            wd: hdr.wd,
            mask: hdr.mask,
            name,
        });
        off = name_start + len;
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};
    fn tmp_dir() -> std::path::PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "denial-gamepad-notify-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn wait(ino: &Inotify, pred: impl Fn(&NotifyEvent) -> bool, ms: u64) -> Vec<NotifyEvent> {
        let end = Instant::now() + Duration::from_millis(ms);
        let mut all = Vec::new();
        while Instant::now() < end {
            if let Ok(evs) = ino.read_events() {
                for ev in evs {
                    let hit = pred(&ev);
                    all.push(ev);
                    if hit {
                        return all;
                    }
                }
            }
            thread::sleep(Duration::from_millis(5));
        }
        all
    }
    #[test]
    fn inotify_reports_directory_events_and_parse_names() {
        let dir = tmp_dir();
        let ino = Inotify::new().unwrap();
        let wd = ino
            .add_watch(
                &dir,
                IN_CREATE | IN_DELETE | IN_MODIFY | IN_CLOSE_WRITE | IN_ONLYDIR,
            )
            .unwrap();
        fs::write(dir.join("a.txt"), b"hello").unwrap();
        let evs = wait(
            &ino,
            |e| e.name == "a.txt" && e.mask & IN_CLOSE_WRITE != 0,
            500,
        );
        assert!(evs
            .iter()
            .any(|e| e.wd == wd && e.name == "a.txt" && e.mask & IN_CREATE != 0));
        fs::remove_file(dir.join("a.txt")).unwrap();
        let evs = wait(&ino, |e| e.name == "a.txt" && e.mask & IN_DELETE != 0, 500);
        assert!(evs
            .iter()
            .any(|e| e.name == "a.txt" && e.mask & IN_DELETE != 0));
        let tmp = dir.join("new.tmp");
        fs::write(&tmp, b"x").unwrap();
        let _w2 = ino
            .add_watch(&dir, IN_MOVED_TO | IN_MOVED_FROM | IN_ONLYDIR)
            .unwrap();
        fs::rename(&tmp, dir.join("gamepad.json")).unwrap();
        let evs = wait(
            &ino,
            |e| e.name == "gamepad.json" && e.mask & IN_MOVED_TO != 0,
            500,
        );
        assert!(evs
            .iter()
            .any(|e| e.name == "gamepad.json" && e.mask & IN_MOVED_TO != 0));
        let _ = fs::remove_dir_all(&dir);
        // parser: header + padded name
        let mut buf = Vec::new();
        buf.extend_from_slice(&7i32.to_ne_bytes());
        buf.extend_from_slice(&IN_CREATE.to_ne_bytes());
        buf.extend_from_slice(&0u32.to_ne_bytes());
        buf.extend_from_slice(&16u32.to_ne_bytes());
        buf.extend_from_slice(b"event0\0\0\0\0\0\0\0\0\0\0");
        assert_eq!(
            parse_inotify_events(&buf),
            vec![NotifyEvent {
                wd: 7,
                mask: IN_CREATE,
                name: "event0".into()
            }]
        );
    }
}
