// Protocol v1 types and JSON parsing/serialization for the Denial gamepad service:
// - declaration/event socket `$XDG_RUNTIME_DIR/denial/gamepad.sock`
// - compositor focus API responses (`gamepad.focus.get` / `gamepad.focus.subscribe`)
// See `setup/tablet/denial-gamepad-service-protocol-v1.md`.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fmt;
macro_rules! str_enum {
    ($(#[$meta:meta])* $vis:vis enum $name:ident { $($v:ident => $s:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        $vis enum $name { $($v),+ }
        impl $name {
            pub const ALL: &'static [$name] = &[$($name::$v),+];
            pub fn as_str(self) -> &'static str {
                match self { $($name::$v => $s),+ }
            }
            pub fn parse(s: &str) -> Option<$name> {
                Self::ALL.iter().copied().find(|v| v.as_str() == s)
            }
        }
    };
}
str_enum! {
    pub enum ShellSurface {
        None => "none",
        Osk => "osk",
        Home => "home",
        Recents => "recents",
    }
}
#[allow(clippy::derivable_impls)]
impl Default for ShellSurface {
    fn default() -> ShellSurface {
        ShellSurface::None
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FocusSnapshot {
    pub locked: bool,
    pub shell_surface: ShellSurface,
    pub client: Option<FocusedClient>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FocusedClient {
    pub pid: u32,
    pub window_id: String,
    /// Focused client's application id when the compositor provides it (used only for
    /// per-app mode overrides; never for declaration/focus routing).
    pub app_id: Option<String>,
}
str_enum! {
    pub enum Role {
        Ui => "ui",
        Shell => "shell",
        Status => "status",
    }
}
/// Status-observer state object (schema 1). Field order is fixed for the plugin/file parsers.
pub fn state_object_json(connected: bool, mode: &str, latches: &[&str], updated_ms: u64) -> String {
    let list = latches
        .iter()
        .map(|n| format!("\"{n}\""))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"schema\":1,\"connected\":{connected},\"mode\":\"{mode}\",\"latches\":[{list}],\"updated_ms\":{updated_ms}}}"
    )
}
/// One observer state line (`role:"status"` and the state-file fallback share the state object).
pub fn state_line(connected: bool, mode: &str, latches: &[&str], updated_ms: u64) -> String {
    format!(
        "{{\"v\":1,\"type\":\"state\",\"state\":{}}}\n",
        state_object_json(connected, mode, latches, updated_ms)
    )
}
str_enum! {
    pub enum Capability {
        Focus => "focus",
        OskToggle => "osk_toggle",
        OskInput => "osk_input",
        NavInput => "nav_input",
        Home => "home",
        Recents => "recents",
        AppDrawer => "app_drawer",
        ControlCenter => "control_center",
    }
}
str_enum! {
    pub enum FocusAction {
        Up => "up",
        Down => "down",
        Left => "left",
        Right => "right",
        Accept => "accept",
        Back => "back",
        Delete => "delete",
        Menu => "menu",
    }
}
str_enum! {
    pub enum OskVerb {
        Up => "up",
        Down => "down",
        Left => "left",
        Right => "right",
        Select => "select",
        Backspace => "backspace",
        Space => "space",
        Shift => "shift",
        Enter => "enter",
        Dismiss => "dismiss",
        CandidatePrev => "candidate_prev",
        CandidateNext => "candidate_next",
    }
}
str_enum! {
    pub enum NavVerb {
        Up => "up",
        Down => "down",
        Left => "left",
        Right => "right",
        Select => "select",
        Back => "back",
        Kill => "kill",
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SemanticAction {
    Focus(FocusAction),
    OskToggle,
    OskInput {
        input: OskVerb,
        fallback: Option<OskVerb>,
    },
    NavInput(NavVerb),
    Home,
    Recents,
    AppDrawer,
    ControlCenter,
}
impl SemanticAction {
    pub fn to_json(&self) -> Value {
        match self {
            SemanticAction::Focus(f) => json!({"type": "focus", "input": f.as_str()}),
            SemanticAction::OskToggle => json!({"type": "osk_toggle"}),
            SemanticAction::OskInput { input, fallback } => match fallback {
                Some(fb) => {
                    json!({"type": "osk_input", "input": input.as_str(), "fallback": fb.as_str()})
                }
                None => json!({"type": "osk_input", "input": input.as_str()}),
            },
            SemanticAction::NavInput(v) => json!({"type": "nav_input", "input": v.as_str()}),
            SemanticAction::Home => json!({"type": "home"}),
            SemanticAction::Recents => json!({"type": "recents"}),
            SemanticAction::AppDrawer => json!({"type": "app_drawer"}),
            SemanticAction::ControlCenter => json!({"type": "control_center"}),
        }
    }
    /// Capability required to receive this action.
    pub fn capability(&self) -> Capability {
        match self {
            SemanticAction::Focus(_) => Capability::Focus,
            SemanticAction::OskToggle => Capability::OskToggle,
            SemanticAction::OskInput { .. } => Capability::OskInput,
            SemanticAction::NavInput(_) => Capability::NavInput,
            SemanticAction::Home => Capability::Home,
            SemanticAction::Recents => Capability::Recents,
            SemanticAction::AppDrawer => Capability::AppDrawer,
            SemanticAction::ControlCenter => Capability::ControlCenter,
        }
    }
    /// Shell system actions are delivered to the shell role endpoint regardless of the focused
    /// client (like keyboard Super/Home); all others go only to the foreground aware target.
    pub fn is_system_action(&self) -> bool {
        matches!(
            self,
            SemanticAction::OskToggle
                | SemanticAction::Home
                | SemanticAction::Recents
                | SemanticAction::AppDrawer
                | SemanticAction::ControlCenter
        )
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclareRequest {
    pub app: String,
    pub role: Role,
    pub capabilities: BTreeSet<Capability>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientMsg {
    Declare(DeclareRequest),
    Display { on: bool },
}
impl fmt::Display for ClientMsg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientMsg::Declare(d) => write!(
                f,
                "declare(app={}, role={}, caps={})",
                d.app,
                d.role.as_str(),
                d.capabilities
                    .iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            ClientMsg::Display { on } => write!(f, "display(on={on})"),
        }
    }
}
fn object<'a>(v: &'a Value, what: &str) -> Result<&'a serde_json::Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("{what} is not a JSON object"))
}
fn version_ok(obj: &serde_json::Map<String, Value>, key: &str) -> Result<(), String> {
    let ver = obj
        .get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("missing integer field '{key}'"))?;
    if ver != 1 {
        return Err(format!("unsupported protocol version {ver}"));
    }
    Ok(())
}
/// Parse one line received on the gamepad socket (without the trailing newline).
pub fn parse_client_line(line: &str) -> Result<ClientMsg, String> {
    let line = line.trim();
    if line.is_empty() {
        return Err("empty message".to_string());
    }
    let v: Value = serde_json::from_str(line).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = object(&v, "message")?;
    version_ok(obj, "v")?;
    let typ = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or("missing string field 'type'")?;
    match typ {
        "declare" => {
            let app = match obj.get("app") {
                None | Some(Value::Null) => String::new(),
                Some(Value::String(s)) => s.clone(),
                Some(_) => return Err("declare app must be a string".to_string()),
            };
            let role = match obj.get("role") {
                None | Some(Value::Null) => Role::Ui,
                Some(Value::String(s)) => {
                    Role::parse(s).ok_or_else(|| format!("unknown role '{s}'"))?
                }
                Some(_) => return Err("declare role must be a string".to_string()),
            };
            let caps = obj
                .get("capabilities")
                .and_then(Value::as_array)
                .ok_or("missing array field 'capabilities'")?;
            if caps.is_empty() && role != Role::Status {
                return Err("capabilities must not be empty".to_string());
            }
            let mut capabilities = BTreeSet::new();
            for c in caps {
                let name = c.as_str().ok_or("capability must be a string")?;
                let cap = Capability::parse(name)
                    .ok_or_else(|| format!("unknown capability '{name}'"))?;
                capabilities.insert(cap);
            }
            if role == Role::Status && !capabilities.is_empty() {
                return Err("status role takes no capabilities".to_string());
            }
            Ok(ClientMsg::Declare(DeclareRequest {
                app,
                role,
                capabilities,
            }))
        }
        "display" => {
            let on = obj
                .get("on")
                .and_then(Value::as_bool)
                .ok_or("display missing boolean field 'on'")?;
            Ok(ClientMsg::Display { on })
        }
        other => Err(format!("unknown message type '{other}'")),
    }
}
pub fn declared_ok_line(id: u64) -> String {
    json!({"v": 1, "type": "declared", "ok": true, "id": id}).to_string() + "\n"
}
pub fn declared_err_line(error: &str) -> String {
    json!({"v": 1, "type": "declared", "ok": false, "error": error}).to_string() + "\n"
}
pub fn event_line(action: &SemanticAction, surface: Option<ShellSurface>) -> String {
    let mut obj = json!({"v": 1, "type": "event", "event": action.to_json()});
    if let Some(s) = surface {
        if let Some(map) = obj.as_object_mut() {
            map.insert("surface".to_string(), Value::String(s.as_str().to_string()));
        }
    }
    obj.to_string() + "\n"
}
pub fn focus_subscribe_request() -> String {
    "{\"version\":1,\"id\":1,\"method\":\"gamepad.focus.subscribe\"}\n".to_string()
}
pub fn focus_get_request() -> String {
    "{\"version\":1,\"id\":1,\"method\":\"gamepad.focus.get\"}\n".to_string()
}
pub fn parse_focus_snapshot(v: &Value) -> Result<FocusSnapshot, String> {
    let obj = object(v, "focus snapshot")?;
    let locked = obj
        .get("locked")
        .and_then(Value::as_bool)
        .ok_or("focus snapshot missing boolean 'locked'")?;
    let shell_name = obj
        .get("shell_surface")
        .and_then(Value::as_str)
        .ok_or("focus snapshot missing string 'shell_surface'")?;
    let shell_surface = ShellSurface::parse(shell_name)
        .ok_or_else(|| format!("unknown shell_surface '{shell_name}'"))?;
    let client = match obj.get("client") {
        None | Some(Value::Null) => None,
        Some(Value::Object(c)) => {
            let pid = c
                .get("pid")
                .and_then(Value::as_u64)
                .ok_or("focus client missing integer 'pid'")?;
            let pid = u32::try_from(pid).map_err(|_| "focus client pid out of range")?;
            let window_id = match c.get("window_id") {
                Some(Value::String(s)) => s.clone(),
                Some(Value::Number(n)) => n.to_string(),
                _ => return Err("focus client missing 'window_id'".to_string()),
            };
            let app_id = match c.get("app_id") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s.is_empty() => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err("focus client app_id must be a string or null".to_string()),
            };
            Some(FocusedClient {
                pid,
                window_id,
                app_id,
            })
        }
        Some(_) => return Err("focus client must be an object or null".to_string()),
    };
    Ok(FocusSnapshot {
        locked,
        shell_surface,
        client,
    })
}
fn response_error(obj: &serde_json::Map<String, Value>, method: &str) -> String {
    let err = obj.get("error");
    let code = err
        .and_then(|e| e.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("error");
    match err.and_then(|e| e.get("message")).and_then(Value::as_str) {
        Some(msg) => format!("method {method} failed: {code}: {msg}"),
        None => format!("method {method} failed: {code}"),
    }
}
/// Parse an `ok` response for `gamepad.focus.get` / the first line of `gamepad.focus.subscribe`.
pub fn parse_focus_response(line: &str) -> Result<FocusSnapshot, String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = object(&v, "response")?;
    if obj.get("ok").and_then(Value::as_bool) != Some(true) {
        return Err(response_error(obj, "gamepad.focus"));
    }
    let result = obj.get("result").ok_or("response missing 'result'")?;
    parse_focus_snapshot(result)
}
/// Parse one follow-up line of `gamepad.focus.subscribe` (returns None for unrelated lines).
pub fn parse_focus_event(line: &str) -> Result<Option<FocusSnapshot>, String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("invalid JSON: {e}"))?;
    let obj = object(&v, "line")?;
    let typ = match obj.get("type").and_then(Value::as_str) {
        Some(t) => t,
        None => return Ok(None),
    };
    if typ != "gamepad.focus" {
        return Ok(None);
    }
    if let Some(ver) = obj.get("version").or_else(|| obj.get("v")) {
        if ver.as_i64() != Some(1) {
            return Err("unsupported protocol version".to_string());
        }
    }
    let focus = obj.get("focus").ok_or("gamepad.focus missing 'focus'")?;
    parse_focus_snapshot(focus).map(Some)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn parses_client_messages_and_rejects_bad_lines() {
        let d = parse_client_line(r#"{"v":1,"type":"declare","app":"org.denialwm.Settings","role":"ui","capabilities":["focus"]}"#).unwrap();
        match d {
            ClientMsg::Declare(x) => assert_eq!(
                (x.app.as_str(), x.role, x.capabilities),
                (
                    "org.denialwm.Settings",
                    Role::Ui,
                    [Capability::Focus].into_iter().collect()
                )
            ),
            _ => panic!(),
        }
        let shell_caps = r#"["focus","osk_toggle","osk_input","nav_input","home","recents","app_drawer","control_center"]"#;
        let sh = parse_client_line(&format!(r#"{{"v":1,"type":"declare","app":"denial-shell","role":"shell","capabilities":{shell_caps}}}"#)).unwrap();
        match sh {
            ClientMsg::Declare(x) => assert_eq!((x.role, x.capabilities.len()), (Role::Shell, 8)),
            _ => panic!(),
        }
        match parse_client_line(r#"{"v":1,"type":"declare","app":"denial-status-plugins","role":"status","capabilities":[]}"#).unwrap() { ClientMsg::Declare(x) => assert_eq!((x.role, x.capabilities.len()), (Role::Status, 0)), _ => panic!() }
        assert!(
            matches!(parse_client_line(r#"{"v":1,"type":"declare","capabilities":["focus"]}"#).unwrap(), ClientMsg::Declare(x) if x.app.is_empty() && x.role == Role::Ui)
        );
        assert_eq!(
            parse_client_line(r#"{"v":1,"type":"display","on":false}"#)
                .unwrap()
                .to_string(),
            "display(on=false)"
        );
        for bad in [
            r#"{"v":2,"type":"display","on":true}"#,
            r#"{"v":1,"type":"bogus"}"#,
            r#"{"v":1,"type":"declare","capabilities":[]}"#,
            r#"{"v":1,"type":"declare","capabilities":["bogus"]}"#,
            r#"{"v":1,"type":"declare","capabilities":"focus"}"#,
            r#"{"v":1,"type":"declare","role":"admin","capabilities":["focus"]}"#,
            r#"{"v":1,"type":"declare","app":7,"capabilities":["focus"]}"#,
            r#"{"v":1,"type":"declare","role":"status","capabilities":["focus"]}"#,
            r#"{"v":1,"type":"display","on":1}"#,
            "",
            "{",
            "not json",
        ] {
            assert!(parse_client_line(bad).is_err(), "should reject: {bad}");
        }
    }
    #[test]
    fn outbound_lines_and_vocabularies() {
        let v: Value = serde_json::from_str(declared_ok_line(7).trim()).unwrap();
        assert_eq!(v, json!({"v":1,"type":"declared","ok":true,"id":7}));
        let v: Value = serde_json::from_str(declared_err_line("superseded").trim()).unwrap();
        assert_eq!(
            v,
            json!({"v":1,"type":"declared","ok":false,"error":"superseded"})
        );
        let acts = [
            SemanticAction::Focus(FocusAction::Up),
            SemanticAction::OskToggle,
            SemanticAction::OskInput {
                input: OskVerb::Enter,
                fallback: None,
            },
            SemanticAction::OskInput {
                input: OskVerb::CandidateNext,
                fallback: Some(OskVerb::Space),
            },
            SemanticAction::NavInput(NavVerb::Kill),
            SemanticAction::Home,
            SemanticAction::Recents,
            SemanticAction::AppDrawer,
            SemanticAction::ControlCenter,
        ];
        for a in &acts {
            let line = event_line(a, None);
            assert!(line.ends_with("}\n"));
            let v: Value = serde_json::from_str(line.trim()).unwrap();
            assert_eq!(
                (v["v"].as_u64(), v["type"].as_str()),
                (Some(1), Some("event"))
            );
            assert_eq!(&v["event"], &a.to_json());
            let with = event_line(a, Some(ShellSurface::Home));
            assert!(with.contains("\"surface\":\"home\""));
        }
        assert_eq!(
            SemanticAction::AppDrawer.to_json(),
            json!({"type":"app_drawer"})
        );
        assert_eq!(
            SemanticAction::ControlCenter.to_json(),
            json!({"type":"control_center"})
        );
        let v: Value =
            serde_json::from_str(event_line(&SemanticAction::Home, None).trim()).unwrap();
        assert_eq!(v, json!({"v":1,"type":"event","event":{"type":"home"}}));
        for (a, cap, sys) in [
            (
                SemanticAction::Focus(FocusAction::Up),
                Capability::Focus,
                false,
            ),
            (SemanticAction::OskToggle, Capability::OskToggle, true),
            (
                SemanticAction::OskInput {
                    input: OskVerb::Up,
                    fallback: None,
                },
                Capability::OskInput,
                false,
            ),
            (
                SemanticAction::NavInput(NavVerb::Select),
                Capability::NavInput,
                false,
            ),
            (SemanticAction::Home, Capability::Home, true),
            (SemanticAction::Recents, Capability::Recents, true),
            (SemanticAction::AppDrawer, Capability::AppDrawer, true),
            (
                SemanticAction::ControlCenter,
                Capability::ControlCenter,
                true,
            ),
        ] {
            assert_eq!((a.capability(), a.is_system_action()), (cap, sys));
        }
        for f in FocusAction::ALL.iter().copied() {
            assert_eq!(FocusAction::parse(f.as_str()), Some(f));
        }
        for v in OskVerb::ALL.iter().copied() {
            assert_eq!(OskVerb::parse(v.as_str()), Some(v));
        }
        for v in NavVerb::ALL.iter().copied() {
            assert_eq!(NavVerb::parse(v.as_str()), Some(v));
        }
        for c in Capability::ALL.iter().copied() {
            assert_eq!(Capability::parse(c.as_str()), Some(c));
        }
        for s in ShellSurface::ALL.iter().copied() {
            assert_eq!(ShellSurface::parse(s.as_str()), Some(s));
        }
        for r in Role::ALL.iter().copied() {
            assert_eq!(Role::parse(r.as_str()), Some(r));
        }
        assert_eq!(Capability::parse("keyboard"), None);
        assert_eq!(NavVerb::parse("killall"), None);
        assert_eq!(FocusAction::parse("select"), None);
        assert_eq!(ShellSurface::default(), ShellSurface::None);
    }
    #[test]
    fn focus_responses_events_and_state_lines() {
        let snap = parse_focus_response(r#"{"version":1,"id":1,"ok":true,"result":{"locked":false,"shell_surface":"none","client":{"pid":1234,"window_id":"2"}}}"#).unwrap();
        assert_eq!(
            snap,
            FocusSnapshot {
                locked: false,
                shell_surface: ShellSurface::None,
                client: Some(FocusedClient {
                    pid: 1234,
                    window_id: "2".into(),
                    app_id: None
                })
            }
        );
        let snap = parse_focus_response(
            r#"{"ok":true,"result":{"locked":true,"shell_surface":"osk","client":null}}"#,
        )
        .unwrap();
        assert!(snap.locked && snap.shell_surface == ShellSurface::Osk && snap.client.is_none());
        let snap = parse_focus_response(r#"{"ok":true,"result":{"locked":false,"shell_surface":"recents","client":{"pid":77,"window_id":"9"}}}"#).unwrap();
        assert_eq!(
            (snap.shell_surface, snap.client.unwrap().pid),
            (ShellSurface::Recents, 77)
        );
        let snap = parse_focus_response(r#"{"ok":true,"result":{"locked":false,"shell_surface":"none","client":{"pid":7,"window_id":12}}}"#).unwrap();
        assert_eq!(snap.client.unwrap().window_id, "12");
        let snap = parse_focus_response(r#"{"ok":true,"result":{"locked":false,"shell_surface":"none","client":{"pid":8,"window_id":"3","app_id":"org.eden.Eden"}}}"#).unwrap();
        assert_eq!(
            snap.client.unwrap().app_id.as_deref(),
            Some("org.eden.Eden")
        );
        let ev = parse_focus_event(r#"{"version":1,"type":"gamepad.focus","focus":{"locked":false,"shell_surface":"home","client":null}}"#).unwrap().unwrap();
        assert_eq!(ev.shell_surface, ShellSurface::Home);
        let ev = parse_focus_event(r#"{"version":1,"type":"gamepad.focus","focus":{"locked":false,"shell_surface":"none","client":{"pid":9,"window_id":"4","app_id":null}}}"#).unwrap().unwrap();
        assert_eq!(ev.client.unwrap().app_id, None);
        assert_eq!(
            parse_focus_event(r#"{"version":1,"type":"something.else"}"#).unwrap(),
            None
        );
        assert!(parse_focus_event("not json").is_err());
        assert!(parse_focus_response(
            r#"{"ok":false,"error":{"code":"unknown_method","message":"no"}}"#
        )
        .unwrap_err()
        .contains("unknown_method"));
        for bad in [
            r#"{"ok":true}"#,
            r#"{"ok":true,"result":{"locked":false,"shell_surface":"bogus","client":null}}"#,
            r#"{"ok":true,"result":{"locked":false,"shell_surface":"none","client":{"pid":9,"window_id":"4","app_id":5}}}"#,
        ] {
            assert!(parse_focus_response(bad).is_err(), "should reject {bad}");
        }
        assert_eq!(
            focus_get_request(),
            "{\"version\":1,\"id\":1,\"method\":\"gamepad.focus.get\"}\n"
        );
        assert_eq!(
            focus_subscribe_request(),
            "{\"version\":1,\"id\":1,\"method\":\"gamepad.focus.subscribe\"}\n"
        );
        let line = state_line(true, "mk", &["ctrl", "shift"], 1234);
        assert_eq!(line, "{\"v\":1,\"type\":\"state\",\"state\":{\"schema\":1,\"connected\":true,\"mode\":\"mk\",\"latches\":[\"ctrl\",\"shift\"],\"updated_ms\":1234}}\n");
        let v: Value = serde_json::from_str(state_line(false, "aware", &[], 99).trim()).unwrap();
        assert_eq!(
            (
                v["state"]["mode"].as_str(),
                v["state"]["connected"].as_bool(),
                v["state"]["latches"].as_array().unwrap().len()
            ),
            (Some("aware"), Some(false), 0)
        );
    }
}
