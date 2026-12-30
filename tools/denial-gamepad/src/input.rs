// Linux evdev gamepad discovery/read/grab and uinput keyboard/mouse output.
// Generic: any standard Linux evdev gamepad (no VID/PID or device-specific checks).
// Tests never open /dev/uinput or real evdev nodes.
use crate::config::{Control, MouseButton};
use crate::mapping::{face_control, Axis, FaceButton, OutputAction};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;
// ---- evdev constants ----
pub const EV_SYN: u16 = 0x00;
pub const SYN_DROPPED: u16 = 3;
pub const EV_KEY: u16 = 0x01;
pub const EV_REL: u16 = 0x02;
pub const EV_ABS: u16 = 0x03;
pub const REL_X: u16 = 0x00;
pub const REL_Y: u16 = 0x01;
pub const REL_HWHEEL: u16 = 0x06;
pub const REL_WHEEL: u16 = 0x08;
pub const REL_WHEEL_HI_RES: u16 = 0x0b;
pub const REL_HWHEEL_HI_RES: u16 = 0x0c;
pub const ABS_X: u16 = 0x00;
pub const ABS_Y: u16 = 0x01;
pub const ABS_Z: u16 = 0x02;
pub const ABS_RX: u16 = 0x03;
pub const ABS_RY: u16 = 0x04;
pub const ABS_RZ: u16 = 0x05;
pub const ABS_GAS: u16 = 0x09;
pub const ABS_BRAKE: u16 = 0x0a;
pub const ABS_HAT0X: u16 = 0x10;
pub const ABS_HAT0Y: u16 = 0x11;
pub const BTN_LEFT: u16 = 0x110;
pub const BTN_RIGHT: u16 = 0x111;
pub const BTN_MIDDLE: u16 = 0x112;
pub const BTN_JOYSTICK: u16 = 0x120;
pub const BTN_SOUTH: u16 = 0x130;
pub const BTN_EAST: u16 = 0x131;
pub const BTN_NORTH: u16 = 0x133;
pub const BTN_WEST: u16 = 0x134;
pub const BTN_TL: u16 = 0x136;
pub const BTN_TR: u16 = 0x137;
pub const BTN_SELECT: u16 = 0x13a;
pub const BTN_START: u16 = 0x13b;
pub const BTN_MODE: u16 = 0x13c;
pub const BTN_THUMBL: u16 = 0x13d;
pub const BTN_THUMBR: u16 = 0x13e;
pub const BTN_DPAD_UP: u16 = 0x220;
pub const BTN_DPAD_DOWN: u16 = 0x221;
pub const BTN_DPAD_LEFT: u16 = 0x222;
pub const BTN_DPAD_RIGHT: u16 = 0x223;
const R: u64 = 2;
const W: u64 = 1;
const fn ioc(dir: u64, ty: u8, nr: u64, size: u64) -> u64 {
    (dir << 30) | (size << 16) | ((ty as u64) << 8) | nr
}
const fn eviocgbit(ev: u64, len: u64) -> u64 {
    ioc(R, b'E', 0x20 + ev, len)
}
const fn eviocgabs(abs: u64) -> u64 {
    ioc(R, b'E', 0x40 + abs, 24)
}
const EVIOCGRAB: u64 = ioc(W, b'E', 0x90, 4);
const UI_SET_EVBIT: u64 = ioc(W, b'U', 100, 4);
const UI_SET_KEYBIT: u64 = ioc(W, b'U', 101, 4);
const UI_SET_RELBIT: u64 = ioc(W, b'U', 102, 4);
const UI_DEV_SETUP: u64 = ioc(W, b'U', 3, 92);
const UI_DEV_CREATE: u64 = ioc(0, b'U', 1, 0);
const UI_DEV_DESTROY: u64 = ioc(0, b'U', 2, 0);
const TAP_HOLD: Duration = Duration::from_millis(35);
// Force-feedback (EV_FF / FF_RUMBLE) evdev ABI.
const EV_FF: u16 = 0x15;
const FF_RUMBLE: u16 = 0x50;
const FF_MAX_BIT: usize = 0x7f;
const EVIOCSFF: u64 = ioc(W, b'E', 0x80, std::mem::size_of::<libc::ff_effect>() as u64);
// ---- axis layout/ranges ----
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisKind {
    Classic,
    Modern,
}
impl AxisKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AxisKind::Classic => "classic",
            AxisKind::Modern => "modern",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisLayout {
    pub kind: AxisKind,
    pub lx: u16,
    pub ly: u16,
    pub rx: u16,
    pub ry: u16,
    pub lt: u16,
    pub rt: u16,
    pub hat_x: u16,
    pub hat_y: u16,
}
impl AxisLayout {
    pub fn detect(has: impl Fn(u16) -> bool) -> AxisLayout {
        let (kind, rx, ry, lt, rt) = if has(ABS_RX) && has(ABS_RY) {
            let (lt, rt) = if has(ABS_Z) && has(ABS_RZ) {
                (ABS_Z, ABS_RZ)
            } else if has(ABS_BRAKE) && has(ABS_GAS) {
                (ABS_BRAKE, ABS_GAS)
            } else {
                (ABS_Z, ABS_RZ)
            };
            (AxisKind::Classic, ABS_RX, ABS_RY, lt, rt)
        } else {
            (AxisKind::Modern, ABS_Z, ABS_RZ, ABS_BRAKE, ABS_GAS)
        };
        AxisLayout {
            kind,
            lx: ABS_X,
            ly: ABS_Y,
            rx,
            ry,
            lt,
            rt,
            hat_x: ABS_HAT0X,
            hat_y: ABS_HAT0Y,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub min: i32,
    pub max: i32,
}
impl Range {
    pub const STICK: Range = Range {
        min: -32768,
        max: 32767,
    };
    pub const TRIGGER: Range = Range { min: 0, max: 255 };
    pub fn bipolar(self, v: i32) -> f32 {
        let center = (self.min as f32 + self.max as f32) / 2.0;
        let half = (self.max as f32 - self.min as f32) / 2.0;
        if half <= 0.0 {
            return 0.0;
        }
        ((v as f32 - center) / half).clamp(-1.0, 1.0)
    }
    pub fn unipolar(self, v: i32) -> f32 {
        let span = self.max as f32 - self.min as f32;
        if span <= 0.0 {
            return 0.0;
        }
        ((v as f32 - self.min as f32) / span).clamp(0.0, 1.0)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AxisRanges {
    pub lx: Range,
    pub ly: Range,
    pub rx: Range,
    pub ry: Range,
    pub lt: Range,
    pub rt: Range,
}
impl Default for AxisRanges {
    fn default() -> Self {
        AxisRanges {
            lx: Range::STICK,
            ly: Range::STICK,
            rx: Range::STICK,
            ry: Range::STICK,
            lt: Range::TRIGGER,
            rt: Range::TRIGGER,
        }
    }
}
/// Gamepad capability heuristic: has a joystick/gamepad button and ABS_X/ABS_Y.
pub fn is_gamepad_caps(key_has: impl Fn(u16) -> bool, abs_has: impl Fn(u16) -> bool) -> bool {
    (key_has(BTN_JOYSTICK) || key_has(BTN_SOUTH)) && abs_has(ABS_X) && abs_has(ABS_Y)
}
/// Decode one evdev key code into a semantic control (swap_ab applied to the face buttons).
pub fn decode_key(code: u16, swap_ab: bool) -> Option<Control> {
    Some(match code {
        BTN_SOUTH => face_control(FaceButton::South, swap_ab),
        BTN_EAST => face_control(FaceButton::East, swap_ab),
        BTN_NORTH => face_control(FaceButton::North, swap_ab),
        BTN_WEST => face_control(FaceButton::West, swap_ab),
        BTN_TL => Control::Lb,
        BTN_TR => Control::Rb,
        BTN_SELECT => Control::Select,
        BTN_START => Control::Start,
        BTN_MODE => Control::Mode,
        BTN_THUMBL => Control::L3,
        BTN_THUMBR => Control::R3,
        BTN_DPAD_UP => Control::DpadUp,
        BTN_DPAD_DOWN => Control::DpadDown,
        BTN_DPAD_LEFT => Control::DpadLeft,
        BTN_DPAD_RIGHT => Control::DpadRight,
        _ => return None,
    })
}
/// Decode one EV_ABS value into a normalized axis value for the mapping engine.
pub fn decode_abs(
    layout: &AxisLayout,
    ranges: &AxisRanges,
    code: u16,
    value: i32,
) -> Option<(Axis, f32)> {
    if code == layout.lx {
        Some((Axis::LeftX, ranges.lx.bipolar(value)))
    } else if code == layout.ly {
        Some((Axis::LeftY, ranges.ly.bipolar(value)))
    } else if code == layout.rx {
        Some((Axis::RightX, ranges.rx.bipolar(value)))
    } else if code == layout.ry {
        Some((Axis::RightY, ranges.ry.bipolar(value)))
    } else if code == layout.lt {
        Some((Axis::LeftTrigger, ranges.lt.unipolar(value)))
    } else if code == layout.rt {
        Some((Axis::RightTrigger, ranges.rt.unipolar(value)))
    } else if code == layout.hat_x {
        Some((Axis::HatX, value.clamp(-1, 1) as f32))
    } else if code == layout.hat_y {
        Some((Axis::HatY, value.clamp(-1, 1) as f32))
    } else {
        None
    }
}
pub const EVENT_SIZE: usize = 24;
pub fn parse_events(buf: &[u8]) -> impl Iterator<Item = (u16, u16, i32)> + '_ {
    buf.as_chunks::<EVENT_SIZE>().0.iter().map(|e| {
        (
            u16::from_ne_bytes([e[16], e[17]]),
            u16::from_ne_bytes([e[18], e[19]]),
            i32::from_ne_bytes([e[20], e[21], e[22], e[23]]),
        )
    })
}
pub fn encode_event(typ: u16, code: u16, value: i32) -> [u8; EVENT_SIZE] {
    let mut ev = [0u8; EVENT_SIZE];
    ev[16..18].copy_from_slice(&typ.to_ne_bytes());
    ev[18..20].copy_from_slice(&code.to_ne_bytes());
    ev[20..24].copy_from_slice(&value.to_ne_bytes());
    ev
}
// ---- ioctl probes ----
fn ev_bits(fd: RawFd, ev_type: u16, max: usize) -> io::Result<Vec<u16>> {
    let mut buf = vec![0u8; max / 8 + 1];
    if unsafe {
        libc::ioctl(
            fd,
            eviocgbit(ev_type as u64, buf.len() as u64) as _,
            buf.as_mut_ptr(),
        )
    } < 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok((0..=max)
        .filter(|&i| buf[i / 8] & (1u8 << (i % 8)) != 0)
        .map(|i| i as u16)
        .collect())
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct AbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}
fn abs_info(fd: RawFd, code: u16) -> io::Result<AbsInfo> {
    let mut info = AbsInfo::default();
    if unsafe { libc::ioctl(fd, eviocgabs(code as u64) as _, &mut info as *mut AbsInfo) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(info)
}
// ---- device manager ----
pub struct EvdevDevice {
    pub id: u64,
    pub name: String,
    file: File,
    layout: AxisLayout,
    ranges: AxisRanges,
    grabbed: bool,
    writable: bool,
    rumble_supported: bool,
    rumble_effect: Option<i16>,
    node_rdev: u64,
    node_ino: u64,
}
impl EvdevDevice {
    pub fn layout(&self) -> &AxisLayout {
        &self.layout
    }
    pub fn is_grabbed(&self) -> bool {
        self.grabbed
    }
}
fn node_identity(path: &Path) -> io::Result<(u64, u64)> {
    fs::metadata(path).map(|m| (m.rdev(), m.ino()))
}
pub struct DeviceManager {
    devices: Vec<EvdevDevice>,
    next_id: u64,
    last_err: Option<String>,
}
pub struct ScanOutcome {
    pub added: Vec<(u64, String, AxisKind)>,
    pub removed: Vec<u64>,
}
/// List `/sys/class/input/event*` names (sorted). Pure sysfs read; safe to call from a worker
/// thread so the main input loop never blocks on sysfs.
pub fn list_event_names(sysfs: &Path) -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    for e in fs::read_dir(sysfs.join("class/input"))? {
        let n = e?.file_name().to_string_lossy().into_owned();
        if n.starts_with("event") {
            names.push(n);
        }
    }
    names.sort();
    Ok(names)
}
impl DeviceManager {
    pub fn new() -> DeviceManager {
        DeviceManager {
            devices: Vec::new(),
            next_id: 1,
            last_err: None,
        }
    }
    pub fn devices(&self) -> &[EvdevDevice] {
        &self.devices
    }
    pub fn device(&self, id: u64) -> Option<&EvdevDevice> {
        self.devices.iter().find(|d| d.id == id)
    }
    /// Apply a background worker's `/sys/class/input/event*` snapshot: keep known devices,
    /// open/probe only newly seen nodes (hotplug edge), and drop disappeared ones.
    pub fn apply_event_names(&mut self, dev_input: &Path, names: &[String]) -> ScanOutcome {
        let mut added = Vec::new();
        let mut removed = Vec::new();
        let mut keep = Vec::new();
        let mut had_err = false;
        let old = std::mem::take(&mut self.devices);
        let mut old_by_name: std::collections::BTreeMap<String, EvdevDevice> =
            old.into_iter().map(|d| (d.name.clone(), d)).collect();
        for name in names {
            let mut existing = None;
            if let Some(d) = old_by_name.remove(name) {
                // Verify the eventN node still refers to the same device (devtmpfs can reuse
                // eventN for a different device after a fast unplug/replug).
                let path = dev_input.join(name);
                let same = node_identity(&path)
                    .map(|(r, i)| r == d.node_rdev && i == d.node_ino)
                    .unwrap_or(false);
                if same {
                    existing = Some(d);
                } else {
                    removed.push(d.id);
                }
            }
            if let Some(d) = existing {
                keep.push(d);
                continue;
            }
            match EvdevDevice::open(dev_input, name) {
                Ok(Some(d)) => {
                    let id = self.next_id;
                    self.next_id += 1;
                    let d = EvdevDevice { id, ..d };
                    added.push((id, name.clone(), d.layout.kind));
                    keep.push(d);
                }
                Ok(None) => {}
                Err(e) => {
                    had_err = true;
                    let msg = format!("/dev/input/{name}: open/probe failed: {e}");
                    if self.last_err.as_deref() != Some(msg.as_str()) {
                        eprintln!("denial-gamepad: {msg}");
                        self.last_err = Some(msg);
                    }
                }
            }
        }
        if !had_err {
            self.last_err = None;
        }
        for (_, d) in old_by_name {
            removed.push(d.id);
        }
        // Preserve stable order by path/name.
        keep.sort_by(|a, b| a.name.cmp(&b.name));
        self.devices = keep;
        ScanOutcome { added, removed }
    }
    pub fn remove_device(&mut self, id: u64) {
        self.devices.retain(|d| d.id != id);
    }
    /// All device fds (polled even while ungrabbed so the service can still read evdev for
    /// m/k routing and mode-chord detection while a foreground app may also open the device).
    pub fn all_fds(&self) -> Vec<(u64, RawFd)> {
        self.devices
            .iter()
            .map(|d| (d.id, d.file.as_raw_fd()))
            .collect()
    }
    /// Best-effort generic FF rumble on every controller that reports FF_RUMBLE; returns true
    /// when at least one device accepted the play request, false (never panics) otherwise.
    pub fn rumble(&mut self, duration_ms: u16, strong: u16, weak: u16) -> bool {
        let mut any = false;
        for d in &mut self.devices {
            if d.play_rumble(duration_ms, strong, weak) {
                any = true;
            }
        }
        any
    }
    pub fn all_grabbed(&self) -> bool {
        !self.devices.is_empty() && self.devices.iter().all(|d| d.grabbed)
    }
    /// Grab every gamepad device or none; ungrab releases all.
    pub fn set_grab(&mut self, grab: bool) -> Result<(), String> {
        if !grab {
            for d in &mut self.devices {
                if d.grabbed {
                    unsafe {
                        let _ = libc::ioctl(d.file.as_raw_fd(), EVIOCGRAB as _, 0 as libc::c_int);
                    }
                    d.grabbed = false;
                }
            }
            return Ok(());
        }
        if self.devices.iter().all(|d| d.grabbed) {
            return Ok(());
        }
        for i in 0..self.devices.len() {
            if self.devices[i].grabbed {
                continue;
            }
            let r = unsafe {
                libc::ioctl(
                    self.devices[i].file.as_raw_fd(),
                    EVIOCGRAB as _,
                    1 as libc::c_int,
                )
            };
            if r < 0 {
                let e = io::Error::last_os_error();
                let name = self.devices[i].name.clone();
                for d in &mut self.devices {
                    if d.grabbed {
                        unsafe {
                            let _ =
                                libc::ioctl(d.file.as_raw_fd(), EVIOCGRAB as _, 0 as libc::c_int);
                        }
                        d.grabbed = false;
                    }
                }
                return Err(format!("cannot grab /dev/input/{name}: {e}"));
            }
            self.devices[i].grabbed = true;
        }
        Ok(())
    }
    /// Discard buffered input from grabbed devices (stale events from before grab).
    pub fn drain_grabbed(&mut self) {
        let mut buf = [0u8; 1024];
        for d in &mut self.devices {
            if d.grabbed {
                loop {
                    match d.file.read(&mut buf) {
                        Ok(0) => break,
                        Ok(_) => continue,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                        Err(_) => break,
                    }
                }
            }
        }
    }
    /// Read available events from one grabbed device; Err means the device failed/gone.
    pub fn read_events(&mut self, id: u64) -> Result<Vec<(u16, u16, i32)>, io::Error> {
        let Some(d) = self.devices.iter_mut().find(|d| d.id == id) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut buf = [0u8; EVENT_SIZE * 64];
        loop {
            match d.file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => out.extend(parse_events(&buf[..n])),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }
}
impl EvdevDevice {
    /// Open/probe one `/dev/input/eventN`; Ok(None) means it is not a gamepad.
    fn open(dev_input: &Path, name: &str) -> io::Result<Option<EvdevDevice>> {
        let path = dev_input.join(name);
        let flags = libc::O_NONBLOCK | libc::O_CLOEXEC;
        let (file, writable) = match OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(flags)
            .open(&path)
        {
            Ok(f) => (f, true),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => (
                OpenOptions::new()
                    .read(true)
                    .custom_flags(flags)
                    .open(&path)?,
                false,
            ),
            Err(e) => return Err(e),
        };
        let meta = file.metadata()?;
        let node_rdev = meta.rdev();
        let node_ino = meta.ino();
        let fd = file.as_raw_fd();
        let ff_bits = ev_bits(fd, EV_FF, FF_MAX_BIT).unwrap_or_default();
        let rumble_supported = writable && ff_bits.contains(&FF_RUMBLE);
        let key_bits = ev_bits(fd, EV_KEY, 0x2ff)?;
        let abs_bits = ev_bits(fd, EV_ABS, 0x3f)?;
        let key_has = |c: u16| key_bits.contains(&c);
        let abs_has = |c: u16| abs_bits.contains(&c);
        if !is_gamepad_caps(key_has, abs_has) {
            return Ok(None);
        }
        let layout = AxisLayout::detect(abs_has);
        let range = |code: u16, default: Range| match abs_info(fd, code) {
            Ok(info) if info.maximum > info.minimum => Range {
                min: info.minimum,
                max: info.maximum,
            },
            _ => default,
        };
        let ranges = AxisRanges {
            lx: range(layout.lx, Range::STICK),
            ly: range(layout.ly, Range::STICK),
            rx: range(layout.rx, Range::STICK),
            ry: range(layout.ry, Range::STICK),
            lt: range(layout.lt, Range::TRIGGER),
            rt: range(layout.rt, Range::TRIGGER),
        };
        Ok(Some(EvdevDevice {
            id: 0,
            name: name.to_string(),
            file,
            layout,
            ranges,
            grabbed: false,
            writable,
            rumble_supported,
            rumble_effect: None,
            node_rdev,
            node_ino,
        }))
    }
    pub fn layout_ranges(&self) -> (&AxisLayout, &AxisRanges) {
        (&self.layout, &self.ranges)
    }
    fn play_rumble(&mut self, duration_ms: u16, strong: u16, weak: u16) -> bool {
        if !self.writable || !self.rumble_supported {
            return false;
        }
        let id = match self.rumble_effect {
            Some(id) => id,
            None => {
                let mut eff = ff_rumble_effect(duration_ms, strong, weak);
                let r = unsafe {
                    libc::ioctl(self.file.as_raw_fd(), EVIOCSFF as _, &mut eff as *mut _)
                };
                if r < 0 || eff.id < 0 {
                    self.rumble_supported = false;
                    return false;
                }
                self.rumble_effect = Some(eff.id);
                eff.id
            }
        };
        let ev = encode_event(EV_FF, id as u16, 1);
        let n = unsafe {
            libc::write(
                self.file.as_raw_fd(),
                ev.as_ptr() as *const libc::c_void,
                ev.len(),
            )
        };
        n == ev.len() as isize
    }
}
/// Build a zeroed FF_RUMBLE effect (id -1 = let the kernel allocate an id).
pub fn ff_rumble_effect(duration_ms: u16, strong: u16, weak: u16) -> libc::ff_effect {
    let mut eff: libc::ff_effect = unsafe { std::mem::zeroed() };
    eff.type_ = FF_RUMBLE;
    eff.id = -1;
    eff.direction = 0;
    eff.replay.length = duration_ms;
    eff.replay.delay = 0;
    // ff_rumble_effect { strong_magnitude: u16, weak_magnitude: u16 } packed at union start.
    eff.u[0] = (strong as u64) | ((weak as u64) << 16);
    eff
}
// ---- generic holder scan + companion hidraw nodes ----
/// True when process `pid` holds any of `watched` paths open (foreground pid only caller).
pub fn pid_holds_any(proc_root: &Path, pid: u32, watched: &[String]) -> bool {
    if watched.is_empty() {
        return false;
    }
    let Ok(fds) = fs::read_dir(proc_root.join(pid.to_string()).join("fd")) else {
        return false;
    };
    for fd in fds.flatten() {
        let Ok(target) = fs::read_link(fd.path()) else {
            continue;
        };
        let Some(target_str) = target.to_str() else {
            continue;
        };
        if watched.iter().any(|w| w == target_str) {
            return true;
        }
        if let Ok(canon) = fs::canonicalize(&target) {
            if let Some(c) = canon.to_str() {
                if watched.iter().any(|w| w == c) {
                    return true;
                }
            }
        }
    }
    false
}
fn parse_pids(s: &str) -> Vec<u32> {
    s.split_whitespace()
        .filter_map(|t| t.parse::<u32>().ok())
        .filter(|&p| p > 0)
        .collect()
}
fn children_from_stat_map(proc_root: &Path) -> std::collections::BTreeMap<u32, Vec<u32>> {
    let mut map: std::collections::BTreeMap<u32, Vec<u32>> = std::collections::BTreeMap::new();
    let Ok(entries) = fs::read_dir(proc_root) else {
        return map;
    };
    for e in entries.flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Ok(pid) = name.parse::<u32>() else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        let Some(end) = stat.rfind(')') else {
            continue;
        };
        let rest: Vec<&str> = stat[end + 1..].split_whitespace().collect();
        if rest.len() < 2 {
            continue;
        }
        if let Ok(ppid) = rest[1].parse::<u32>() {
            if ppid > 0 {
                map.entry(ppid).or_default().push(pid);
            }
        }
    }
    map
}
/// Collect the foreground pid and its process descendants via `/proc/<pid>/task/*/children`
/// (falls back to scanning `/proc/*/stat` ppids when no children file is available).
pub fn descendant_pids(proc_root: &Path, root: u32) -> std::collections::BTreeSet<u32> {
    let mut seen = std::collections::BTreeSet::new();
    seen.insert(root);
    let mut queue = std::collections::VecDeque::new();
    queue.push_back(root);
    let mut used_children_file = false;
    while let Some(pid) = queue.pop_front() {
        if seen.len() > 4096 {
            break;
        }
        let task_dir = proc_root.join(pid.to_string()).join("task");
        if let Ok(tasks) = fs::read_dir(&task_dir) {
            for t in tasks.flatten() {
                if let Ok(s) = fs::read_to_string(t.path().join("children")) {
                    used_children_file = true;
                    for child in parse_pids(&s) {
                        if seen.insert(child) {
                            queue.push_back(child);
                        }
                    }
                }
            }
        }
    }
    if !used_children_file {
        let map = children_from_stat_map(proc_root);
        let mut q = std::collections::VecDeque::new();
        q.push_back(root);
        while let Some(pid) = q.pop_front() {
            if let Some(children) = map.get(&pid) {
                for &c in children {
                    if seen.insert(c) {
                        q.push_back(c);
                    }
                }
            }
        }
    }
    seen
}
/// Pids in the same systemd scope cgroup as `pid` (read from `/proc/<pid>/cgroup` and the
/// scope's `cgroup.procs`). Non-scope cgroups are ignored to avoid covering a whole session.
pub fn same_scope_pids(
    proc_root: &Path,
    cgroup_root: &Path,
    pid: u32,
) -> std::collections::BTreeSet<u32> {
    let mut out = std::collections::BTreeSet::new();
    let Ok(cg) = fs::read_to_string(proc_root.join(pid.to_string()).join("cgroup")) else {
        return out;
    };
    for line in cg.lines() {
        let parts: Vec<&str> = line.splitn(3, ':').collect();
        if parts.len() != 3 {
            continue;
        }
        let path = parts[2].trim();
        let base = path.rsplit('/').next().unwrap_or("");
        if !path.contains(".scope")
            || !path.starts_with('/')
            || path.contains("..")
            || base == "init.scope"
            || base.starts_with("session-")
        {
            continue;
        }
        let procs = cgroup_root
            .join(path.trim_start_matches('/'))
            .join("cgroup.procs");
        if let Ok(s) = fs::read_to_string(procs) {
            for p in parse_pids(&s) {
                out.insert(p);
            }
        }
    }
    out
}
/// Candidate pids for foreground holder detection: focused pid + descendants + same-scope
/// systemd cgroup members. Generic process-tree lookup; never widens beyond those.
pub fn holder_pids(proc_root: &Path, cgroup_root: &Path, pid: u32) -> Vec<u32> {
    let mut set = descendant_pids(proc_root, pid);
    for p in same_scope_pids(proc_root, cgroup_root, pid) {
        set.insert(p);
    }
    set.into_iter().collect()
}
pub fn process_tree_holds(
    proc_root: &Path,
    cgroup_root: &Path,
    pid: u32,
    watched: &[String],
) -> bool {
    if watched.is_empty() {
        return false;
    }
    holder_pids(proc_root, cgroup_root, pid)
        .into_iter()
        .any(|p| pid_holds_any(proc_root, p, watched))
}
/// Find the USB device ancestor (directory with idVendor + idProduct) of a sysfs path.
fn usb_ancestor(mut path: &Path) -> Option<PathBuf> {
    loop {
        if path.join("idVendor").is_file() && path.join("idProduct").is_file() {
            return Some(path.to_path_buf());
        }
        path = path.parent()?;
    }
}
/// Watched controller nodes for the given evdev event names: the evdev device paths plus
/// companion hidraw nodes under the same physical USB device (e.g. a vendor config interface).
pub fn watched_nodes(sysfs: &Path, dev_input: &Path, event_names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = event_names
        .iter()
        .map(|n| dev_input.join(n).to_string_lossy().into_owned())
        .collect();
    let mut usb_dirs: Vec<PathBuf> = Vec::new();
    for name in event_names {
        let entry = sysfs.join("class/input").join(name);
        let real = fs::canonicalize(&entry).or_else(|_| fs::canonicalize(entry.join("device")));
        if let Ok(real) = real {
            if let Some(usb) = usb_ancestor(&real) {
                if !usb_dirs.contains(&usb) {
                    usb_dirs.push(usb);
                }
            }
        }
    }
    if !usb_dirs.is_empty() {
        if let Ok(entries) = fs::read_dir(sysfs.join("class/hidraw")) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.starts_with("hidraw") {
                    continue;
                }
                let Ok(real) = fs::canonicalize(e.path()) else {
                    continue;
                };
                if usb_dirs.iter().any(|usb| real.starts_with(usb)) {
                    out.push(format!("/dev/{name}"));
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}
// ---- uinput output ----
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}
#[repr(C)]
struct UinputSetup {
    id: InputId,
    name: [u8; 80],
    ff_effects_max: u32,
}
struct UiDev {
    file: File,
    name: &'static str,
    dirty: bool,
    broken: bool,
}
impl UiDev {
    fn create(name: &'static str, keys: &[u16], rels: &[u16]) -> io::Result<UiDev> {
        let dev = std::ffi::CString::new("/dev/uinput").unwrap();
        let fd = unsafe { libc::open(dev.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let set = |req: u64, v: u16| -> io::Result<()> {
            if unsafe { libc::ioctl(file.as_raw_fd(), req as _, v as libc::c_int) } < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        };
        set(UI_SET_EVBIT, EV_KEY)?;
        for &k in keys {
            set(UI_SET_KEYBIT, k)?;
        }
        if !rels.is_empty() {
            set(UI_SET_EVBIT, EV_REL)?;
            for &r in rels {
                set(UI_SET_RELBIT, r)?;
            }
        }
        let mut name_bytes = [0u8; 80];
        let nb = name.as_bytes();
        let n = nb.len().min(name_bytes.len() - 1);
        name_bytes[..n].copy_from_slice(&nb[..n]);
        let setup = UinputSetup {
            id: InputId {
                bustype: 0x03,
                vendor: 0x1234,
                product: 0x0001,
                version: 1,
            },
            name: name_bytes,
            ff_effects_max: 0,
        };
        if unsafe {
            libc::ioctl(
                file.as_raw_fd(),
                UI_DEV_SETUP as _,
                &setup as *const UinputSetup,
            )
        } < 0
        {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::ioctl(file.as_raw_fd(), UI_DEV_CREATE as _) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(UiDev {
            file,
            name,
            dirty: false,
            broken: false,
        })
    }
    fn write(&mut self, typ: u16, code: u16, value: i32) -> bool {
        if self.broken {
            return false;
        }
        let bytes = encode_event(typ, code, value);
        let mut off = 0;
        while off < bytes.len() {
            let n = unsafe {
                libc::write(
                    self.file.as_raw_fd(),
                    bytes[off..].as_ptr() as *const libc::c_void,
                    bytes.len() - off,
                )
            };
            if n <= 0 {
                let e = io::Error::last_os_error();
                if n < 0 && e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                eprintln!("denial-gamepad: uinput {} write failed: {e}", self.name);
                self.broken = true;
                return false;
            }
            off += n as usize;
        }
        self.dirty = true;
        true
    }
    fn flush(&mut self) -> bool {
        let ok = if self.dirty {
            self.write(EV_SYN, 0, 0)
        } else {
            true
        };
        self.dirty = false;
        ok
    }
}
impl Drop for UiDev {
    fn drop(&mut self) {
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY as _);
        }
    }
}
pub struct LinuxOutput {
    kbd: UiDev,
    mouse: UiDev,
    pending_taps: Vec<(u16, std::time::Instant)>,
    tap_err: Option<String>,
}
impl LinuxOutput {
    pub fn create() -> io::Result<LinuxOutput> {
        // Keyboard declares all key codes 1..=0x2ff so any configured KEY_* action works.
        let keys: Vec<u16> = (1..=0x2ff).collect();
        let kbd = UiDev::create("denial-gamepad keyboard", &keys, &[])?;
        let mouse = UiDev::create(
            "denial-gamepad mouse",
            &[BTN_LEFT, BTN_RIGHT, BTN_MIDDLE],
            &[
                REL_X,
                REL_Y,
                REL_WHEEL,
                REL_HWHEEL,
                REL_WHEEL_HI_RES,
                REL_HWHEEL_HI_RES,
            ],
        )?;
        Ok(LinuxOutput {
            kbd,
            mouse,
            pending_taps: Vec::new(),
            tap_err: None,
        })
    }
    pub fn apply(&mut self, action: &OutputAction) -> bool {
        match action {
            OutputAction::Key(code, down) => {
                self.kbd.write(EV_KEY, *code, if *down { 1 } else { 0 });
                self.kbd.flush()
            }
            OutputAction::MouseButton(b, down) => {
                let code = match b {
                    MouseButton::Left => BTN_LEFT,
                    MouseButton::Right => BTN_RIGHT,
                    MouseButton::Middle => BTN_MIDDLE,
                };
                self.mouse.write(EV_KEY, code, if *down { 1 } else { 0 });
                self.mouse.flush()
            }
            OutputAction::Move(dx, dy) => {
                let mut ok = true;
                if *dx != 0 {
                    ok &= self.mouse.write(EV_REL, REL_X, *dx);
                }
                if *dy != 0 {
                    ok &= self.mouse.write(EV_REL, REL_Y, *dy);
                }
                ok &= self.mouse.flush();
                ok
            }
            OutputAction::Scroll(dh, dv) => {
                let mut ok = true;
                if *dh != 0 {
                    ok &= self.mouse.write(EV_REL, REL_HWHEEL, *dh);
                    ok &= self.mouse.write(EV_REL, REL_HWHEEL_HI_RES, *dh * 120);
                }
                if *dv != 0 {
                    ok &= self.mouse.write(EV_REL, REL_WHEEL, *dv);
                    ok &= self.mouse.write(EV_REL, REL_WHEEL_HI_RES, *dv * 120);
                }
                ok &= self.mouse.flush();
                ok
            }
            OutputAction::Tap(code) => {
                // Nonblocking tap: press now, schedule the release in tick() (no sleep in the
                // input/poll loop).
                let mut ok = self.kbd.write(EV_KEY, *code, 1);
                ok &= self.kbd.flush();
                if ok {
                    self.tap_err = None;
                    self.pending_taps
                        .push((*code, std::time::Instant::now() + TAP_HOLD));
                } else {
                    self.note_tap_err(format!("tap {code} down failed"));
                }
                ok
            }
        }
    }
    fn note_tap_err(&mut self, msg: String) {
        if self.tap_err.as_deref() != Some(msg.as_str()) {
            eprintln!("denial-gamepad: {msg}");
            self.tap_err = Some(msg);
        }
    }
    /// Release due tap keys; called from the main loop whenever has_pending_taps() is true.
    pub fn tick(&mut self) {
        let now = std::time::Instant::now();
        let mut i = 0;
        while i < self.pending_taps.len() {
            if self.pending_taps[i].1 <= now {
                let (code, _) = self.pending_taps.remove(i);
                let mut ok = self.kbd.write(EV_KEY, code, 0);
                ok &= self.kbd.flush();
                if ok {
                    self.tap_err = None;
                } else {
                    self.note_tap_err(format!("tap {code} up failed"));
                }
            } else {
                i += 1;
            }
        }
    }
    pub fn has_pending_taps(&self) -> bool {
        !self.pending_taps.is_empty()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn tmp(tag: &str) -> PathBuf {
        static N: AtomicUsize = AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "denial-gamepad-in-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn modern() -> AxisLayout {
        AxisLayout::detect(|c| [0u16, 1, 2, 5, 9, 10, 16, 17].contains(&c))
    }
    fn classic() -> AxisLayout {
        AxisLayout::detect(|c| [0u16, 1, 2, 3, 4, 5, 9, 10, 16, 17].contains(&c))
    }
    #[test]
    fn axes_ranges_caps_and_decoding() {
        let m = modern();
        let c = classic();
        assert_eq!(
            (m.lx, m.ly, m.rx, m.ry, m.lt, m.rt),
            (ABS_X, ABS_Y, ABS_Z, ABS_RZ, ABS_BRAKE, ABS_GAS)
        );
        assert_eq!((c.rx, c.ry, c.lt, c.rt), (ABS_RX, ABS_RY, ABS_Z, ABS_RZ));
        assert_eq!(m.kind, AxisKind::Modern);
        assert_eq!(c.kind, AxisKind::Classic);
        assert!(Range::STICK.bipolar(0).abs() < 1e-4);
        assert_eq!(Range::STICK.bipolar(-32768), -1.0);
        assert_eq!(Range::STICK.bipolar(32767), 1.0);
        assert_eq!(Range::TRIGGER.unipolar(255), 1.0);
        assert_eq!(Range::TRIGGER.unipolar(0), 0.0);
        let has = |c: u16| [BTN_JOYSTICK, BTN_SOUTH, ABS_X, ABS_Y].contains(&c);
        assert!(is_gamepad_caps(has, has));
        assert!(!is_gamepad_caps(|c| c == BTN_SOUTH, |c| c == ABS_X));
        // decode keys/axes generic + swap
        assert_eq!(decode_key(BTN_SOUTH, false), Some(Control::A));
        assert_eq!(decode_key(BTN_EAST, true), Some(Control::A));
        assert_eq!(decode_key(BTN_WEST, false), Some(Control::Y));
        assert_eq!(decode_key(BTN_MODE, false), Some(Control::Mode));
        assert_eq!(decode_key(0x999, false), None);
        let mut ranges = AxisRanges::default();
        let mut lay = modern();
        assert_eq!(
            decode_abs(&lay, &ranges, ABS_X, -32768),
            Some((Axis::LeftX, -1.0))
        );
        assert_eq!(
            decode_abs(&lay, &ranges, ABS_Z, 32767),
            Some((Axis::RightX, 1.0))
        );
        assert_eq!(
            decode_abs(&lay, &ranges, ABS_GAS, 255),
            Some((Axis::RightTrigger, 1.0))
        );
        assert_eq!(
            decode_abs(&lay, &ranges, ABS_HAT0Y, -1),
            Some((Axis::HatY, -1.0))
        );
        assert_eq!(decode_abs(&lay, &ranges, 0x99, 1), None);
        lay = classic();
        ranges = AxisRanges::default();
        assert_eq!(
            decode_abs(&lay, &ranges, ABS_RX, 32767),
            Some((Axis::RightX, 1.0))
        );
    }
    #[test]
    fn events_ioctl_and_ff_best_effort() {
        let ev = encode_event(EV_KEY, BTN_SOUTH, 1);
        assert_eq!(
            parse_events(&ev).collect::<Vec<_>>(),
            vec![(EV_KEY, BTN_SOUTH, 1)]
        );
        assert_eq!(EVENT_SIZE, std::mem::size_of::<libc::input_event>());
        assert_eq!(std::mem::size_of::<UinputSetup>(), 92);
        assert_eq!(std::mem::size_of::<AbsInfo>(), 24);
        assert_eq!(EVIOCGRAB, 0x4004_4590);
        assert_eq!(UI_SET_EVBIT, 0x4004_5564);
        assert_eq!(UI_SET_KEYBIT, 0x4004_5565);
        assert_eq!(UI_SET_RELBIT, 0x4004_5566);
        assert_eq!(UI_DEV_SETUP, 0x405c_5503);
        assert_eq!(UI_DEV_CREATE, 0x0000_5501);
        assert_eq!(UI_DEV_DESTROY, 0x0000_5502);
        assert_eq!(eviocgbit(EV_KEY as u64, 96), 0x8060_4521);
        assert_eq!(eviocgbit(EV_ABS as u64, 8), 0x8008_4523);
        assert_eq!(eviocgabs(0), 0x8018_4540);
        let eff = ff_rumble_effect(80, 0x8000, 0x4000);
        assert_eq!((eff.type_, eff.id, eff.replay.length), (FF_RUMBLE, -1, 80));
        assert_eq!(
            (eff.u[0] & 0xffff, (eff.u[0] >> 16) & 0xffff),
            (0x8000, 0x4000)
        );
        assert_eq!(std::mem::size_of::<libc::ff_effect>(), 48);
        assert_eq!(EVIOCSFF, 0x4030_4580);
        assert!(!DeviceManager::new().rumble(80, 0x8000, 0x4000));
    }
    #[test]
    fn holder_scans_watched_nodes_process_tree_and_identity() {
        let root = tmp("holder");
        let proc_root = root.join("proc");
        let sysfs = root.join("sys");
        let cg = root.join("cgroup");
        // pid_holds scans only given pid fd
        fs::create_dir_all(proc_root.join("4242/fd")).unwrap();
        symlink("/dev/input/event7", proc_root.join("4242/fd/5")).unwrap();
        assert!(pid_holds_any(
            &proc_root,
            4242,
            &["/dev/input/event7".into()]
        ));
        assert!(!pid_holds_any(
            &proc_root,
            4243,
            &["/dev/input/event7".into()]
        ));
        // watched nodes include companion hidraw under same USB device
        assert!(watched_nodes(&sysfs, Path::new("/dev/input"), &[]).is_empty());
        fs::create_dir_all(sysfs.join("class/input")).unwrap();
        let usb = sysfs.join("devices/pci0/usb1");
        let evdev = sysfs.join("devices/pci0/usb1/1-1:1.0/input/input2/event7");
        fs::create_dir_all(&evdev).unwrap();
        fs::write(usb.join("idVendor"), "3537").unwrap();
        fs::write(usb.join("idProduct"), "1136").unwrap();
        let hidraw = usb.join("1-1:1.1/hidraw/hidraw0");
        fs::create_dir_all(&hidraw).unwrap();
        fs::create_dir_all(sysfs.join("class/hidraw")).unwrap();
        symlink(&hidraw, sysfs.join("class/hidraw/hidraw0")).unwrap();
        symlink(&evdev, sysfs.join("class/input/event7")).unwrap();
        let watched = watched_nodes(&sysfs, Path::new("/dev/input"), &["event7".into()]);
        assert!(watched.iter().any(|w| w.ends_with("/dev/input/event7")));
        assert!(watched.iter().any(|w| w.ends_with("/dev/hidraw0")));
        // descendants + same .scope cgroup holder detection
        fs::create_dir_all(proc_root.join("100/task/100")).unwrap();
        fs::write(proc_root.join("100/task/100/children"), "200\n").unwrap();
        fs::create_dir_all(proc_root.join("200/fd")).unwrap();
        symlink("/dev/input/event7", proc_root.join("200/fd/3")).unwrap();
        fs::create_dir_all(proc_root.join("300/fd")).unwrap();
        symlink("/dev/input/event7", proc_root.join("300/fd/4")).unwrap();
        fs::create_dir_all(proc_root.join("900/fd")).unwrap();
        symlink("/dev/input/event7", proc_root.join("900/fd/5")).unwrap();
        let scope = "user.slice/user-1000.slice/app.slice/app-steam-123.scope";
        fs::write(proc_root.join("100/cgroup"), format!("0::/{scope}\n")).unwrap();
        fs::create_dir_all(cg.join(scope)).unwrap();
        fs::write(cg.join(scope).join("cgroup.procs"), "100\n300\n").unwrap();
        let w = vec!["/dev/input/event7".to_string()];
        let pids = holder_pids(&proc_root, &cg, 100);
        assert!(
            pids.contains(&100)
                && pids.contains(&200)
                && pids.contains(&300)
                && !pids.contains(&900)
        );
        assert!(process_tree_holds(&proc_root, &cg, 100, &w));
        fs::remove_file(proc_root.join("200/fd/3")).unwrap();
        assert!(process_tree_holds(&proc_root, &cg, 100, &w));
        fs::remove_file(proc_root.join("300/fd/4")).unwrap();
        assert!(!process_tree_holds(&proc_root, &cg, 100, &w));
        fs::write(
            proc_root.join("100/cgroup"),
            "0::/user.slice/user-1000.slice/session-1.scope\n",
        )
        .unwrap();
        fs::create_dir_all(cg.join("user.slice/user-1000.slice/session-1.scope")).unwrap();
        fs::write(
            cg.join("user.slice/user-1000.slice/session-1.scope/cgroup.procs"),
            "900\n",
        )
        .unwrap();
        assert!(!process_tree_holds(&proc_root, &cg, 100, &w));
        // node identity changes when replaced
        let p = root.join("event0");
        fs::write(&p, b"a").unwrap();
        let a = node_identity(&p).unwrap();
        let t = root.join("event0.new");
        fs::write(&t, b"b").unwrap();
        fs::rename(&t, &p).unwrap();
        assert_ne!(a, node_identity(&p).unwrap());
        let _ = fs::remove_dir_all(&root);
    }
}
