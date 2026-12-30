//! Native shell bridge to the session's Denial gamepad service.
//!
//! Connects to `$XDG_RUNTIME_DIR/denial/gamepad.sock`, declares the shell role
//! once per connection, reads semantic events and forwards them to the Flutter
//! shell handlers through the shell-action queue. Reconnects with backoff when
//! the service socket is absent.

use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde::Deserialize;
use tracing::{debug, warn};

use crate::wire::{KeyboardFallback, KeyboardInput, NavigationInput, ShellAction};

const SOCKET_DIRECTORY: &str = "denial";
const SOCKET_FILE: &str = "gamepad.sock";
const MAX_LINE_BYTES: usize = 16 * 1024;
const INITIAL_BACKOFF: Duration = Duration::from_millis(500);
const MAX_BACKOFF: Duration = Duration::from_secs(5);
const POLL_SLICE_MS: libc::c_int = 100;

/// The shell declaration line sent as soon as the socket connects.
pub(super) const DECLARE_LINE: &str = r#"{"v":1,"type":"declare","app":"denial-shell","role":"shell","capabilities":["focus","osk_toggle","osk_input","nav_input","home","recents","app_drawer","control_center"]}"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GamepadSurface {
    Osk,
    Home,
    Recents,
}

impl GamepadSurface {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "osk" => Some(Self::Osk),
            "home" => Some(Self::Home),
            "recents" => Some(Self::Recents),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FocusInput {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Back,
    Delete,
    Menu,
}

impl FocusInput {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "accept" => Some(Self::Accept),
            "back" => Some(Self::Back),
            "delete" => Some(Self::Delete),
            "menu" => Some(Self::Menu),
            _ => None,
        }
    }
}

/// One semantic shell event from the gamepad service.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum ShellGamepadEvent {
    OskToggle,
    Home,
    Recents,
    AppDrawer,
    ControlCenter,
    OskInput {
        input: KeyboardInput,
        fallback: Option<KeyboardFallback>,
    },
    NavInput {
        input: NavigationInput,
    },
    Focus {
        surface: GamepadSurface,
        input: FocusInput,
    },
}

#[derive(Debug, Deserialize)]
struct WireMessage {
    v: Option<u32>,
    #[serde(rename = "type")]
    kind: Option<String>,
    event: Option<WireEvent>,
    surface: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum WireEvent {
    OskToggle,
    Home,
    Recents,
    AppDrawer,
    ControlCenter,
    OskInput {
        input: String,
        #[serde(default)]
        fallback: Option<String>,
    },
    NavInput {
        input: String,
    },
    Focus {
        input: String,
    },
}

fn parse_keyboard_input(value: &str) -> Option<KeyboardInput> {
    serde_json::from_value(serde_json::json!(value)).ok()
}

fn parse_navigation_input(value: &str) -> Option<NavigationInput> {
    serde_json::from_value(serde_json::json!(value)).ok()
}

fn parse_fallback(value: Option<&str>) -> Result<Option<KeyboardFallback>, String> {
    match value {
        None => Ok(None),
        Some("shift") => Ok(Some(KeyboardFallback::Shift)),
        Some("space") => Ok(Some(KeyboardFallback::Space)),
        Some(other) => Err(format!("unknown osk_input fallback {other:?}")),
    }
}

/// Parses one newline-delimited gamepad service message. `Ok(None)` covers
/// valid messages the bridge does not dispatch (for example the `declared`
/// acknowledgement); `Err` is a malformed or unsupported event to log and
/// ignore.
pub(super) fn parse_message(line: &str) -> Result<Option<ShellGamepadEvent>, String> {
    let message: WireMessage =
        serde_json::from_str(line).map_err(|error| format!("invalid gamepad JSON: {error}"))?;
    if message.v != Some(1) {
        return Err(format!("unsupported gamepad protocol version {:?}", message.v));
    }
    if message.kind.as_deref() == Some("declared") {
        return Ok(None);
    }
    if message.kind.as_deref() != Some("event") {
        return Err(format!("unsupported gamepad message type {:?}", message.kind));
    }
    let event = message.event.ok_or("gamepad event is missing")?;
    let surface = match message.surface.as_deref() {
        None => None,
        Some(value) => Some(
            GamepadSurface::parse(value)
                .ok_or_else(|| format!("unknown gamepad surface {value:?}"))?,
        ),
    };
    match event {
        WireEvent::OskToggle => Ok(Some(ShellGamepadEvent::OskToggle)),
        WireEvent::Home => Ok(Some(ShellGamepadEvent::Home)),
        WireEvent::Recents => Ok(Some(ShellGamepadEvent::Recents)),
        WireEvent::AppDrawer => Ok(Some(ShellGamepadEvent::AppDrawer)),
        WireEvent::ControlCenter => Ok(Some(ShellGamepadEvent::ControlCenter)),
        WireEvent::OskInput { input: name, fallback } => {
            if surface != Some(GamepadSurface::Osk) {
                return Err(format!("osk_input needs surface osk, got {surface:?}"));
            }
            let input = parse_keyboard_input(&name)
                .ok_or_else(|| format!("unknown osk_input input {name:?}"))?;
            Ok(Some(ShellGamepadEvent::OskInput {
                input,
                fallback: parse_fallback(fallback.as_deref())?,
            }))
        }
        WireEvent::NavInput { input: name } => {
            if !matches!(surface, Some(GamepadSurface::Home | GamepadSurface::Recents)) {
                return Err(format!("nav_input needs home/recents surface, got {surface:?}"));
            }
            let input = parse_navigation_input(&name)
                .ok_or_else(|| format!("unknown nav_input input {name:?}"))?;
            Ok(Some(ShellGamepadEvent::NavInput { input }))
        }
        WireEvent::Focus { input: name } => {
            let surface = surface.ok_or("focus needs a surface")?;
            let input = FocusInput::parse(&name)
                .ok_or_else(|| format!("unknown focus input {name:?}"))?;
            Ok(Some(ShellGamepadEvent::Focus { surface, input }))
        }
    }
}

/// Maps a semantic shell event to the shell action the Flutter handlers
/// already consume. `None` means the event has no shell effect (for example
/// `focus.menu`).
pub(super) fn shell_action_for_event(event: ShellGamepadEvent) -> Option<ShellAction> {
    match event {
        ShellGamepadEvent::OskToggle => Some(ShellAction::ToggleKeyboard),
        ShellGamepadEvent::Home => Some(ShellAction::Applications),
        ShellGamepadEvent::Recents => Some(ShellAction::Overview),
        ShellGamepadEvent::AppDrawer => Some(ShellAction::AppDrawer),
        ShellGamepadEvent::ControlCenter => Some(ShellAction::ControlCenter),
        ShellGamepadEvent::OskInput { input, fallback } => {
            Some(ShellAction::KeyboardInput { input, fallback })
        }
        ShellGamepadEvent::NavInput { input } => Some(ShellAction::NavigationInput(input)),
        ShellGamepadEvent::Focus { surface, input } => match surface {
            GamepadSurface::Osk => {
                let input = match input {
                    FocusInput::Up => KeyboardInput::Up,
                    FocusInput::Down => KeyboardInput::Down,
                    FocusInput::Left => KeyboardInput::Left,
                    FocusInput::Right => KeyboardInput::Right,
                    FocusInput::Accept => KeyboardInput::Select,
                    FocusInput::Back => KeyboardInput::Dismiss,
                    FocusInput::Delete => KeyboardInput::Backspace,
                    FocusInput::Menu => return None,
                };
                Some(ShellAction::KeyboardInput {
                    input,
                    fallback: None,
                })
            }
            GamepadSurface::Home | GamepadSurface::Recents => {
                let input = match input {
                    FocusInput::Up => NavigationInput::Up,
                    FocusInput::Down => NavigationInput::Down,
                    FocusInput::Left => NavigationInput::Left,
                    FocusInput::Right => NavigationInput::Right,
                    FocusInput::Accept => NavigationInput::Select,
                    FocusInput::Back => NavigationInput::Back,
                    FocusInput::Delete => NavigationInput::Kill,
                    FocusInput::Menu => return None,
                };
                Some(ShellAction::NavigationInput(input))
            }
        },
    }
}

/// The gamepad service socket path under `$XDG_RUNTIME_DIR`.
pub(super) fn socket_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(runtime).join(SOCKET_DIRECTORY).join(SOCKET_FILE))
}

/// A running bridge thread. Dropping it stops and joins the thread.
pub(super) struct GamepadShellBridge {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl GamepadShellBridge {
    pub(super) fn start(
        path: PathBuf,
        send: impl Fn(ShellGamepadEvent) + Send + 'static,
    ) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = thread::Builder::new()
            .name("denial-gamepad-shell".into())
            .spawn(move || run_bridge(&path, &thread_stop, &send))?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for GamepadShellBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct DedupLog {
    last: Option<String>,
}

impl DedupLog {
    fn new() -> Self {
        Self { last: None }
    }

    fn warn(&mut self, message: String) {
        if self.last.as_deref() != Some(message.as_str()) {
            warn!(%message, "gamepad shell bridge");
            self.last = Some(message);
        }
    }

    fn reset(&mut self) {
        self.last = None;
    }
}

fn run_bridge(
    path: &Path,
    stop: &AtomicBool,
    send: &(impl Fn(ShellGamepadEvent) + Send + 'static),
) {
    let mut backoff = INITIAL_BACKOFF;
    let mut log = DedupLog::new();
    while !stop.load(Ordering::Acquire) {
        match connect_and_declare(path) {
            Ok(mut stream) => {
                backoff = INITIAL_BACKOFF;
                log.reset();
                debug!(path = %path.display(), "gamepad shell bridge connected");
                if let Err(error) = read_events(&mut stream, stop, send, &mut log) {
                    log.warn(format!("gamepad service connection ended: {error}"));
                }
            }
            Err(error) => log.warn(format!(
                "cannot connect to gamepad service at {}: {error}",
                path.display()
            )),
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        sleep_interruptible(stop, backoff);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn connect_and_declare(path: &Path) -> io::Result<UnixStream> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(DECLARE_LINE.as_bytes())?;
    stream.write_all(b"\n")?;
    stream.flush()?;
    stream.set_nonblocking(true)?;
    Ok(stream)
}

fn sleep_interruptible(stop: &AtomicBool, duration: Duration) {
    let end = std::time::Instant::now() + duration;
    while !stop.load(Ordering::Acquire) {
        let now = std::time::Instant::now();
        if now >= end {
            return;
        }
        thread::sleep((end - now).min(Duration::from_millis(50)));
    }
}

fn read_events(
    stream: &mut UnixStream,
    stop: &AtomicBool,
    send: &(impl Fn(ShellGamepadEvent) + Send + 'static),
    log: &mut DedupLog,
) -> io::Result<()> {
    let mut pending = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let mut poll_fd = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: poll_fd is a valid initialized pollfd for this call.
        let ready = unsafe { libc::poll(&mut poll_fd, 1, POLL_SLICE_MS) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if ready == 0 {
            continue;
        }
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => return Ok(()),
                Ok(read) => {
                    pending.extend_from_slice(&chunk[..read]);
                    drain_lines(&mut pending, send, log)?;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

fn drain_lines(
    pending: &mut Vec<u8>,
    send: &(impl Fn(ShellGamepadEvent) + Send + 'static),
    log: &mut DedupLog,
) -> io::Result<()> {
    while let Some(position) = pending.iter().position(|&byte| byte == b'\n') {
        let mut line: Vec<u8> = pending.drain(..=position).collect();
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        if line.is_empty() {
            continue;
        }
        if line.len() > MAX_LINE_BYTES {
            log.warn(format!("gamepad event line exceeds {MAX_LINE_BYTES} bytes; ignored"));
            continue;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            log.warn("gamepad event line is not UTF-8; ignored".into());
            continue;
        };
        match parse_message(text) {
            Ok(Some(event)) => send(event),
            Ok(None) => {}
            Err(reason) => log.warn(format!("gamepad event ignored: {reason}")),
        }
    }
    if pending.len() > MAX_LINE_BYTES {
        pending.clear();
        log.warn(format!(
            "gamepad line exceeds {MAX_LINE_BYTES} bytes without newline; dropped"
        ));
    }
    Ok(())
}

/// Starts the bridge for the session's event loop and returns the keeper for
/// the event loop session. If `$XDG_RUNTIME_DIR` is absent the bridge does not
/// start.
pub(super) fn start(
    event_loop: &mut smithay::reexports::calloop::EventLoop<'_, crate::runtime_state::RuntimeState>,
) -> Result<Option<GamepadShellBridge>, Box<dyn std::error::Error>> {
    use smithay::reexports::calloop::channel::{Event as ChannelEvent, channel};

    let Some(path) = socket_path() else {
        warn!("XDG_RUNTIME_DIR is unset; gamepad shell bridge not started");
        return Ok(None);
    };
    let (sender, source) = channel::<ShellGamepadEvent>();
    event_loop.handle().insert_source(
        source,
        |event, _, state: &mut crate::runtime_state::RuntimeState| {
            if let ChannelEvent::Msg(event) = event {
                state.handle_shell_gamepad_event(event);
            }
        },
    )?;
    let bridge = GamepadShellBridge::start(path, move |event| {
        let _ = sender.send(event);
    })?;
    Ok(Some(bridge))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::sync::mpsc;

    fn action(line: &str) -> Option<ShellAction> {
        shell_action_for_event(parse_message(line).unwrap().unwrap())
    }

    #[test]
    fn parses_and_maps_focus_events_per_surface() {
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"down"},"surface":"osk"}"#),
            Some(ShellAction::KeyboardInput {
                input: KeyboardInput::Down,
                fallback: None,
            })
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"accept"},"surface":"osk"}"#),
            Some(ShellAction::KeyboardInput {
                input: KeyboardInput::Select,
                fallback: None,
            })
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"back"},"surface":"osk"}"#),
            Some(ShellAction::KeyboardInput {
                input: KeyboardInput::Dismiss,
                fallback: None,
            })
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"delete"},"surface":"osk"}"#),
            Some(ShellAction::KeyboardInput {
                input: KeyboardInput::Backspace,
                fallback: None,
            })
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"menu"},"surface":"osk"}"#),
            None
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"accept"},"surface":"home"}"#),
            Some(ShellAction::NavigationInput(NavigationInput::Select))
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"back"},"surface":"recents"}"#),
            Some(ShellAction::NavigationInput(NavigationInput::Back))
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"delete"},"surface":"recents"}"#),
            Some(ShellAction::NavigationInput(NavigationInput::Kill))
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"left"},"surface":"home"}"#),
            Some(ShellAction::NavigationInput(NavigationInput::Left))
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"focus","input":"menu"},"surface":"home"}"#),
            None
        );
    }

    #[test]
    fn parses_and_maps_osk_input_with_fallback() {
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"osk_input","input":"candidate_prev","fallback":"shift"},"surface":"osk"}"#),
            Some(ShellAction::KeyboardInput {
                input: KeyboardInput::CandidatePrev,
                fallback: Some(KeyboardFallback::Shift),
            })
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"osk_input","input":"candidate_next","fallback":"space"},"surface":"osk"}"#),
            Some(ShellAction::KeyboardInput {
                input: KeyboardInput::CandidateNext,
                fallback: Some(KeyboardFallback::Space),
            })
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"osk_input","input":"select"},"surface":"osk"}"#),
            Some(ShellAction::KeyboardInput {
                input: KeyboardInput::Select,
                fallback: None,
            })
        );
        assert!(
            parse_message(r#"{"v":1,"type":"event","event":{"type":"osk_input","input":"select","fallback":"bogus"},"surface":"osk"}"#)
                .is_err()
        );
    }

    #[test]
    fn parses_nav_input_and_system_actions() {
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"nav_input","input":"kill"},"surface":"home"}"#),
            Some(ShellAction::NavigationInput(NavigationInput::Kill))
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"nav_input","input":"select"},"surface":"recents"}"#),
            Some(ShellAction::NavigationInput(NavigationInput::Select))
        );
        assert!(
            parse_message(r#"{"v":1,"type":"event","event":{"type":"nav_input","input":"up"},"surface":"osk"}"#)
                .is_err()
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"osk_toggle"}}"#),
            Some(ShellAction::ToggleKeyboard)
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"home"}}"#),
            Some(ShellAction::Applications)
        );
        assert_eq!(
            action(r#"{"v":1,"type":"event","event":{"type":"recents"}}"#),
            Some(ShellAction::Overview)
        );
    }

    #[test]
    fn ignores_acknowledgements_and_rejects_malformed_messages() {
        assert_eq!(
            parse_message(r#"{"v":1,"type":"declared","ok":true,"id":7}"#).unwrap(),
            None
        );
        for line in [
            "not json",
            r#"{"v":2,"type":"event","event":{"type":"home"}}"#,
            r#"{"v":1,"type":"event"}"#,
            r#"{"v":1,"type":"event","event":{"type":"focus","input":"up"}}"#,
            r#"{"v":1,"type":"event","event":{"type":"focus","input":"up"},"surface":"bogus"}"#,
            r#"{"v":1,"type":"event","event":{"type":"osk_input","input":"up"}}"#,
            r#"{"v":1,"type":"event","event":{"type":"nav_input","input":"up"}}"#,
            r#"{"v":1,"type":"event","event":{"type":"unknown"}}"#,
        ] {
            assert!(parse_message(line).is_err(), "{line}");
        }
    }

    #[test]
    fn socket_bridge_declares_and_forwards_events() {
        let path = std::env::temp_dir().join(format!(
            "denial-gamepad-shell-test-{}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut declare = String::new();
            reader.read_line(&mut declare).unwrap();
            assert_eq!(declare.trim_end(), DECLARE_LINE);
            stream
                .write_all(b"{\"v\":1,\"type\":\"declared\",\"ok\":true,\"id\":1}\n")
                .unwrap();
            stream
                .write_all(
                    b"{\"v\":1,\"type\":\"event\",\"event\":{\"type\":\"focus\",\"input\":\"accept\"},\"surface\":\"recents\"}\n",
                )
                .unwrap();
            stream.flush().unwrap();
            declare
        });
        let (sender, receiver) = mpsc::channel();
        let bridge = GamepadShellBridge::start(path.clone(), move |event| {
            let _ = sender.send(event);
        })
        .unwrap();
        let event = receiver.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            shell_action_for_event(event),
            Some(ShellAction::NavigationInput(NavigationInput::Select))
        );
        let declare = server.join().unwrap();
        drop(bridge);
        let _ = std::fs::remove_file(&path);
        assert_eq!(declare.trim_end(), DECLARE_LINE);
    }


    #[test]
    fn parses_app_drawer_and_control_center_from_any_surface() {
        for (line, expected) in [
            (
                r#"{"v":1,"type":"event","event":{"type":"app_drawer"}}"#,
                ShellAction::AppDrawer,
            ),
            (
                r#"{"v":1,"type":"event","event":{"type":"app_drawer"},"surface":"home"}"#,
                ShellAction::AppDrawer,
            ),
            (
                r#"{"v":1,"type":"event","event":{"type":"control_center"}}"#,
                ShellAction::ControlCenter,
            ),
            (
                r#"{"v":1,"type":"event","event":{"type":"control_center"},"surface":"home"}"#,
                ShellAction::ControlCenter,
            ),
            (
                r#"{"v":1,"type":"event","event":{"type":"control_center"},"surface":"recents"}"#,
                ShellAction::ControlCenter,
            ),
        ] {
            assert_eq!(action(line), Some(expected), "{line}");
        }
    }


    #[test]
    fn declare_line_advertises_every_shell_capability() {
        let value: serde_json::Value = serde_json::from_str(DECLARE_LINE).unwrap();
        assert_eq!(value["v"], 1);
        assert_eq!(value["type"], "declare");
        assert_eq!(value["app"], "denial-shell");
        assert_eq!(value["role"], "shell");
        let capabilities = value["capabilities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|capability| capability.as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            capabilities,
            std::collections::BTreeSet::from([
                "focus",
                "osk_toggle",
                "osk_input",
                "nav_input",
                "home",
                "recents",
                "app_drawer",
                "control_center",
            ])
        );
    }
}
