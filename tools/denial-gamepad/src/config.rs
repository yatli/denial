// gamepad.json schema v1/v2 parsing, validation and built-in defaults.
//
// v1: version, swap_ab, deadzone, mode_chord, layers.{base,overlay,osk} (21 controls -> actions)
// v2: adds layers.navigation and the `focus` action type. A v1 file gets the built-in
//     navigation layer; partial navigation layers keep defaults for missing controls.
// mode_chord is honored: default [mode, select]; any two distinct controls in any order are
// accepted (the chord defers the first-pressed configured control and suppresses both actions).
use crate::keycodes::parse_key_name;
use crate::protocol::{FocusAction, NavVerb, OskVerb};
use serde_json::Value;
use std::collections::BTreeMap;
pub const DEFAULT_JSON: &str = include_str!("../gamepad-default.json");
pub const MOUSE_SPEED: f32 = 900.0;
pub const SLOW_FACTOR: f32 = 0.25;
pub const VSCROLL_RATE: f32 = 12.0;
pub const HSCROLL_RATE: f32 = 12.0;
pub const REPEAT_DELAY_MS: u64 = 400;
pub const REPEAT_INTERVAL_MS: u64 = 80;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Control {
    A,
    B,
    X,
    Y,
    DpadUp,
    DpadDown,
    DpadLeft,
    DpadRight,
    LeftStickUp,
    LeftStickDown,
    LeftStickLeft,
    LeftStickRight,
    RightStickUp,
    RightStickDown,
    RightStickLeft,
    RightStickRight,
    L3,
    R3,
    Lt,
    Rt,
    Lb,
    Rb,
    Select,
    Start,
    Mode,
}
impl Control {
    pub const ALL: [Control; 25] = [
        Control::A,
        Control::B,
        Control::X,
        Control::Y,
        Control::DpadUp,
        Control::DpadDown,
        Control::DpadLeft,
        Control::DpadRight,
        Control::LeftStickUp,
        Control::LeftStickDown,
        Control::LeftStickLeft,
        Control::LeftStickRight,
        Control::RightStickUp,
        Control::RightStickDown,
        Control::RightStickLeft,
        Control::RightStickRight,
        Control::L3,
        Control::R3,
        Control::Lt,
        Control::Rt,
        Control::Lb,
        Control::Rb,
        Control::Select,
        Control::Start,
        Control::Mode,
    ];
    pub fn index(self) -> usize {
        Control::ALL.iter().position(|&c| c == self).unwrap_or(0)
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Control::A => "a",
            Control::B => "b",
            Control::X => "x",
            Control::Y => "y",
            Control::DpadUp => "dpad_up",
            Control::DpadDown => "dpad_down",
            Control::DpadLeft => "dpad_left",
            Control::DpadRight => "dpad_right",
            Control::LeftStickUp => "left_stick_up",
            Control::LeftStickDown => "left_stick_down",
            Control::LeftStickLeft => "left_stick_left",
            Control::LeftStickRight => "left_stick_right",
            Control::RightStickUp => "right_stick_up",
            Control::RightStickDown => "right_stick_down",
            Control::RightStickLeft => "right_stick_left",
            Control::RightStickRight => "right_stick_right",
            Control::L3 => "l3",
            Control::R3 => "r3",
            Control::Lt => "lt",
            Control::Rt => "rt",
            Control::Lb => "lb",
            Control::Rb => "rb",
            Control::Select => "select",
            Control::Start => "start",
            Control::Mode => "mode",
        }
    }
    pub fn parse(s: &str) -> Option<Control> {
        Control::ALL.iter().copied().find(|c| c.as_str() == s)
    }
    pub fn is_right_stick(self) -> bool {
        matches!(
            self,
            Control::RightStickUp
                | Control::RightStickDown
                | Control::RightStickLeft
                | Control::RightStickRight
        )
    }
    /// Controls produced from analog axes (sticks, triggers, hat) instead of button key events.
    pub fn is_axis_derived(self) -> bool {
        matches!(
            self,
            Control::LeftStickUp
                | Control::LeftStickDown
                | Control::LeftStickLeft
                | Control::LeftStickRight
                | Control::RightStickUp
                | Control::RightStickDown
                | Control::RightStickLeft
                | Control::RightStickRight
                | Control::DpadUp
                | Control::DpadDown
                | Control::DpadLeft
                | Control::DpadRight
                | Control::Lt
                | Control::Rt
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyBehavior {
    Hold,
    Tap,
    Latch,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}
impl MouseButton {
    pub fn parse(s: &str) -> Option<MouseButton> {
        Some(match s {
            "left" => MouseButton::Left,
            "right" => MouseButton::Right,
            "middle" => MouseButton::Middle,
            _ => return None,
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Key {
        code: u16,
        behavior: KeyBehavior,
    },
    Chord {
        keys: Vec<u16>,
    },
    MouseButton(MouseButton),
    Scroll {
        horizontal: bool,
        direction: i8,
    },
    SlowPointer,
    /// Analog pointer contribution for this right-stick direction (right_stick_* only).
    Pointer,
    HoldLayerOverlay,
    OskToggle,
    OskInput {
        input: OskVerb,
        fallback: Option<OskVerb>,
    },
    NavInput(NavVerb),
    Focus(FocusAction),
    Home,
    Recents,
    AppDrawer,
    ControlCenter,
    HomeRecents {
        long_ms: u64,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayerKind {
    Base,
    Overlay,
    Osk,
    Navigation,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    actions: [Action; 25],
}
impl Layer {
    pub fn none() -> Layer {
        Layer {
            actions: std::array::from_fn(|_| Action::None),
        }
    }
    /// Existing v1/v2 configs (and v3 layers omitting right-stick controls) get the legacy
    /// right-stick pointer behavior: all four directions mapped to `pointer`.
    pub fn pointer_defaults() -> Layer {
        let mut l = Layer::none();
        l.set(Control::RightStickUp, Action::Pointer);
        l.set(Control::RightStickDown, Action::Pointer);
        l.set(Control::RightStickLeft, Action::Pointer);
        l.set(Control::RightStickRight, Action::Pointer);
        l
    }
    pub fn get(&self, control: Control) -> &Action {
        &self.actions[control.index()]
    }
    pub fn set(&mut self, control: Control, action: Action) {
        self.actions[control.index()] = action;
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layers {
    pub base: Layer,
    pub overlay: Layer,
    pub osk: Layer,
    pub navigation: Layer,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeChord {
    pub first: Control,
    pub second: Control,
}
impl Default for ModeChord {
    fn default() -> ModeChord {
        ModeChord {
            first: Control::Mode,
            second: Control::Select,
        }
    }
}
pub fn default_control_center_chord() -> ModeChord {
    ModeChord {
        first: Control::Mode,
        second: Control::Start,
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordAction {
    ModeToggle,
    ControlCenter,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    Mk,
    Passthrough,
}
impl AppMode {
    pub fn parse(s: &str) -> Option<AppMode> {
        match s {
            "mk" => Some(AppMode::Mk),
            "passthrough" => Some(AppMode::Passthrough),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct MappingConfig {
    pub version: u32,
    pub swap_ab: bool,
    pub deadzone: f32,
    pub mode_chord: ModeChord,
    pub control_center_chord: Option<ModeChord>,
    pub app_overrides: BTreeMap<String, AppMode>,
    pub layers: Layers,
    pub mouse_speed: f32,
    pub slow_factor: f32,
    pub vscroll_rate: f32,
    pub hscroll_rate: f32,
    pub repeat_delay_ms: u64,
    pub repeat_interval_ms: u64,
}
impl LayerKind {
    fn context(self) -> &'static str {
        match self {
            LayerKind::Base => "layers.base",
            LayerKind::Overlay => "layers.overlay",
            LayerKind::Osk => "layers.osk",
            LayerKind::Navigation => "layers.navigation",
        }
    }
}
pub fn default_navigation_layer() -> Layer {
    let mut l = Layer::none();
    l.set(Control::A, Action::Focus(FocusAction::Back));
    l.set(Control::B, Action::Focus(FocusAction::Accept));
    l.set(Control::X, Action::Focus(FocusAction::Delete));
    l.set(Control::Y, Action::Focus(FocusAction::Menu));
    l.set(Control::DpadUp, Action::Focus(FocusAction::Up));
    l.set(Control::DpadDown, Action::Focus(FocusAction::Down));
    l.set(Control::DpadLeft, Action::Focus(FocusAction::Left));
    l.set(Control::DpadRight, Action::Focus(FocusAction::Right));
    l.set(Control::LeftStickUp, Action::Focus(FocusAction::Up));
    l.set(Control::LeftStickDown, Action::Focus(FocusAction::Down));
    l.set(Control::LeftStickLeft, Action::Focus(FocusAction::Left));
    l.set(Control::LeftStickRight, Action::Focus(FocusAction::Right));
    l.set(Control::RightStickUp, Action::Pointer);
    l.set(Control::RightStickDown, Action::Pointer);
    l.set(Control::RightStickLeft, Action::Pointer);
    l.set(Control::RightStickRight, Action::Pointer);
    l.set(Control::L3, Action::OskToggle);
    l.set(Control::R3, Action::MouseButton(MouseButton::Middle));
    l.set(Control::Lt, Action::SlowPointer);
    l.set(Control::Rt, Action::None);
    l.set(Control::Lb, Action::MouseButton(MouseButton::Left));
    l.set(Control::Rb, Action::MouseButton(MouseButton::Right));
    l.set(Control::Select, Action::Focus(FocusAction::Back));
    l.set(Control::Start, Action::Focus(FocusAction::Accept));
    l.set(Control::Mode, Action::HomeRecents { long_ms: 500 });
    l
}
impl Default for MappingConfig {
    fn default() -> Self {
        let mut cfg = MappingConfig::parse(DEFAULT_JSON).expect("built-in gamepad-default.json");
        cfg.layers.navigation = default_navigation_layer();
        cfg
    }
}
fn object<'a>(v: &'a Value, what: &str) -> Result<&'a serde_json::Map<String, Value>, String> {
    v.as_object()
        .ok_or_else(|| format!("{what} must be an object"))
}
fn check_fields(
    obj: &serde_json::Map<String, Value>,
    allowed: &[&str],
    ctx: &str,
) -> Result<(), String> {
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!("{ctx}: unknown field '{key}'"));
        }
    }
    Ok(())
}
fn parse_chord_field(value: &Value, field: &str) -> Result<ModeChord, String> {
    let arr = value
        .as_array()
        .ok_or_else(|| format!("{field} must be an array of two control names"))?;
    if arr.len() != 2 {
        return Err(format!("{field} must be an array of two control names"));
    }
    let name = |i: usize| {
        arr[i]
            .as_str()
            .ok_or_else(|| format!("{field} must be an array of two control names"))
    };
    let parse = |i: usize| -> Result<Control, String> {
        let n = name(i)?;
        let c = Control::parse(n).ok_or_else(|| format!("{field}: unknown control '{n}'"))?;
        if c.is_axis_derived() {
            return Err(format!(
                "{field}: control '{n}' is stick/hat/trigger-derived and cannot be used in a chord"
            ));
        }
        Ok(c)
    };
    let first = parse(0)?;
    let second = parse(1)?;
    if first == second {
        return Err(format!("{field}: controls must be distinct"));
    }
    Ok(ModeChord { first, second })
}
fn parse_action(
    v: &Value,
    layer: LayerKind,
    version: u32,
    control: Control,
) -> Result<Action, String> {
    let ctx = format!("{} control '{}'", layer.context(), control.as_str());
    let obj = object(v, &format!("{ctx} action"))?;
    let typ = obj
        .get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{ctx}: missing string field 'type'"))?;
    match typ {
        "none" => {
            check_fields(obj, &["type"], &ctx)?;
            Ok(Action::None)
        }
        "key" => {
            check_fields(obj, &["type", "key", "behavior"], &ctx)?;
            let key = obj
                .get("key")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{ctx}: key action missing 'key'"))?;
            let code = parse_key_name(key).map_err(|e| format!("{ctx}: {e}"))?;
            let behavior = match obj.get("behavior") {
                None => KeyBehavior::Hold,
                Some(Value::String(s)) => match s.as_str() {
                    "hold" => KeyBehavior::Hold,
                    "tap" => KeyBehavior::Tap,
                    "latch" => KeyBehavior::Latch,
                    other => return Err(format!("{ctx}: unknown key behavior '{other}'")),
                },
                Some(_) => return Err(format!("{ctx}: behavior must be a string")),
            };
            Ok(Action::Key { code, behavior })
        }
        "chord" => {
            check_fields(obj, &["type", "keys"], &ctx)?;
            let arr = obj
                .get("keys")
                .and_then(Value::as_array)
                .ok_or_else(|| format!("{ctx}: chord missing array 'keys'"))?;
            if !(2..=4).contains(&arr.len()) {
                return Err(format!("{ctx}: chord needs 2 to 4 keys"));
            }
            let mut keys = Vec::new();
            for item in arr {
                let name = item
                    .as_str()
                    .ok_or_else(|| format!("{ctx}: chord key must be a string"))?;
                let code = parse_key_name(name).map_err(|e| format!("{ctx}: {e}"))?;
                if keys.contains(&code) {
                    return Err(format!("{ctx}: chord keys must be distinct"));
                }
                keys.push(code);
            }
            Ok(Action::Chord { keys })
        }
        "mouse_button" => {
            check_fields(obj, &["type", "button"], &ctx)?;
            let name = obj
                .get("button")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{ctx}: mouse_button missing 'button'"))?;
            let b = MouseButton::parse(name)
                .ok_or_else(|| format!("{ctx}: unknown mouse button '{name}'"))?;
            Ok(Action::MouseButton(b))
        }
        "scroll" => {
            check_fields(obj, &["type", "axis", "direction"], &ctx)?;
            let axis = obj
                .get("axis")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{ctx}: scroll missing 'axis'"))?;
            let horizontal = match axis {
                "vertical" => false,
                "horizontal" => true,
                other => return Err(format!("{ctx}: unknown scroll axis '{other}'")),
            };
            let direction = obj
                .get("direction")
                .and_then(Value::as_i64)
                .ok_or_else(|| format!("{ctx}: scroll missing integer 'direction'"))?;
            if direction != 1 && direction != -1 {
                return Err(format!("{ctx}: scroll direction must be 1 or -1"));
            }
            Ok(Action::Scroll {
                horizontal,
                direction: direction as i8,
            })
        }
        "slow_pointer" => {
            check_fields(obj, &["type"], &ctx)?;
            Ok(Action::SlowPointer)
        }
        "pointer" => {
            check_fields(obj, &["type"], &ctx)?;
            if version < 3 {
                return Err(format!("{ctx}: pointer action requires version 3"));
            }
            if !control.is_right_stick() {
                return Err(format!(
                    "{ctx}: pointer action is only valid on right_stick_up/down/left/right"
                ));
            }
            Ok(Action::Pointer)
        }
        "hold_layer" => {
            check_fields(obj, &["type", "layer"], &ctx)?;
            let target = obj
                .get("layer")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{ctx}: hold_layer missing 'layer'"))?;
            if target != "overlay" {
                return Err(format!("{ctx}: hold_layer target must be 'overlay'"));
            }
            if layer != LayerKind::Base {
                return Err(format!("{ctx}: hold_layer is only allowed in layers.base"));
            }
            Ok(Action::HoldLayerOverlay)
        }
        "osk_toggle" => {
            check_fields(obj, &["type"], &ctx)?;
            Ok(Action::OskToggle)
        }
        "osk_input" => {
            check_fields(obj, &["type", "input", "fallback"], &ctx)?;
            let input_name = obj
                .get("input")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{ctx}: osk_input missing 'input'"))?;
            let input = OskVerb::parse(input_name)
                .ok_or_else(|| format!("{ctx}: unknown osk_input verb '{input_name}'"))?;
            let fallback = match obj.get("fallback") {
                None => None,
                Some(Value::String(s)) => {
                    let fb = OskVerb::parse(s)
                        .ok_or_else(|| format!("{ctx}: unknown osk_input fallback '{s}'"))?;
                    if !matches!(fb, OskVerb::Shift | OskVerb::Space) {
                        return Err(format!("{ctx}: osk_input fallback must be shift or space"));
                    }
                    Some(fb)
                }
                Some(_) => return Err(format!("{ctx}: osk_input fallback must be a string")),
            };
            if fallback.is_some()
                && !matches!(input, OskVerb::CandidatePrev | OskVerb::CandidateNext)
            {
                return Err(format!(
                    "{ctx}: osk_input fallback is only valid on candidate_prev/candidate_next"
                ));
            }
            Ok(Action::OskInput { input, fallback })
        }
        "nav_input" => {
            check_fields(obj, &["type", "input"], &ctx)?;
            let name = obj
                .get("input")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{ctx}: nav_input missing 'input'"))?;
            let verb = NavVerb::parse(name)
                .ok_or_else(|| format!("{ctx}: unknown nav_input verb '{name}'"))?;
            Ok(Action::NavInput(verb))
        }
        "app_drawer" => {
            check_fields(obj, &["type"], &ctx)?;
            if version < 5 {
                return Err(format!("{ctx}: app_drawer action requires version 5"));
            }
            Ok(Action::AppDrawer)
        }
        "control_center" => {
            check_fields(obj, &["type"], &ctx)?;
            if version < 5 {
                return Err(format!("{ctx}: control_center action requires version 5"));
            }
            Ok(Action::ControlCenter)
        }
        "home" => {
            check_fields(obj, &["type"], &ctx)?;
            Ok(Action::Home)
        }
        "recents" => {
            check_fields(obj, &["type"], &ctx)?;
            Ok(Action::Recents)
        }
        "home_recents" => {
            check_fields(obj, &["type", "long_ms"], &ctx)?;
            let long_ms = match obj.get("long_ms") {
                None => 500,
                Some(v) => v
                    .as_u64()
                    .ok_or_else(|| format!("{ctx}: home_recents long_ms must be an integer"))?,
            };
            if !(100..=5000).contains(&long_ms) {
                return Err(format!(
                    "{ctx}: home_recents long_ms out of range (100..=5000)"
                ));
            }
            Ok(Action::HomeRecents { long_ms })
        }
        "focus" => {
            check_fields(obj, &["type", "input"], &ctx)?;
            if version < 2 {
                return Err(format!("{ctx}: focus action requires version 2"));
            }
            let name = obj
                .get("input")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{ctx}: focus missing 'input'"))?;
            let f = FocusAction::parse(name)
                .ok_or_else(|| format!("{ctx}: unknown focus input '{name}'"))?;
            Ok(Action::Focus(f))
        }
        other => Err(format!("{ctx}: unknown action type '{other}'")),
    }
}
fn parse_layer(v: &Value, layer: LayerKind, version: u32, base: Layer) -> Result<Layer, String> {
    let obj = object(v, layer.context())?;
    let mut out = base;
    for (name, val) in obj {
        let control = Control::parse(name)
            .ok_or_else(|| format!("{}: unknown control '{name}'", layer.context()))?;
        if control.is_right_stick() && version < 3 {
            return Err(format!(
                "{}: control '{name}' requires version 3",
                layer.context()
            ));
        }
        let action = parse_action(val, layer, version, control)?;
        out.set(control, action);
    }
    Ok(out)
}
impl MappingConfig {
    pub fn parse(text: &str) -> Result<MappingConfig, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid JSON: {e}"))?;
        let obj = object(&v, "gamepad.json")?;
        check_fields(
            obj,
            &[
                "version",
                "swap_ab",
                "deadzone",
                "mode_chord",
                "app_overrides",
                "control_center_chord",
                "layers",
            ],
            "gamepad.json",
        )?;
        let version = obj
            .get("version")
            .and_then(Value::as_u64)
            .ok_or("missing integer field 'version'")?;
        let version = u32::try_from(version).map_err(|_| "version out of range")?;
        if !(1..=5).contains(&version) {
            return Err(format!("unsupported version {version}"));
        }
        let swap_ab = match obj.get("swap_ab") {
            None => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("swap_ab must be a boolean".to_string()),
        };
        let deadzone = match obj.get("deadzone") {
            None => 0.15,
            Some(Value::Number(n)) => {
                let f = n.as_f64().ok_or("deadzone must be a number")? as f32;
                if !f.is_finite() || !(0.0..1.0).contains(&f) {
                    return Err("deadzone must be in [0.0, 1.0)".to_string());
                }
                f
            }
            Some(_) => return Err("deadzone must be a number".to_string()),
        };
        let mode_chord = match obj.get("mode_chord") {
            None => ModeChord::default(),
            Some(mc) => parse_chord_field(mc, "mode_chord")?,
        };
        if version < 5 && obj.contains_key("control_center_chord") {
            return Err("control_center_chord requires version 5".to_string());
        }
        let cc_explicit = obj.get("control_center_chord");
        let cc_default = default_control_center_chord();
        let control_center_chord = match cc_explicit {
            Some(mc) => {
                let cc = parse_chord_field(mc, "control_center_chord")?;
                let same_pair = (cc.first == mode_chord.first && cc.second == mode_chord.second)
                    || (cc.first == mode_chord.second && cc.second == mode_chord.first);
                if same_pair {
                    return Err("control_center_chord must differ from mode_chord".to_string());
                }
                Some(cc)
            }
            None => {
                let same_pair = (cc_default.first == mode_chord.first
                    && cc_default.second == mode_chord.second)
                    || (cc_default.first == mode_chord.second
                        && cc_default.second == mode_chord.first);
                if same_pair {
                    if version >= 5 {
                        return Err("control_center_chord must differ from mode_chord".to_string());
                    }
                    // Legacy v1-v4 config whose mode_chord happens to equal the v5 default
                    // control_center_chord: disable the global chord to keep the old config valid.
                    None
                } else {
                    Some(cc_default)
                }
            }
        };
        if version < 4 && obj.contains_key("app_overrides") {
            return Err("app_overrides requires version 4".to_string());
        }
        let app_overrides = match obj.get("app_overrides") {
            None => BTreeMap::new(),
            Some(v) => {
                let map = object(v, "app_overrides")?;
                let mut out = BTreeMap::new();
                for (app, val) in map {
                    if app.is_empty() {
                        return Err("app_overrides: app_id must not be empty".to_string());
                    }
                    if app.len() > 256 {
                        return Err("app_overrides: app_id too long".to_string());
                    }
                    let text = val.as_str().ok_or_else(|| {
                        format!("app_overrides[{app:?}] must be \"mk\" or \"passthrough\"")
                    })?;
                    let mode = AppMode::parse(text).ok_or_else(|| {
                        format!(
                            "app_overrides[{app:?}]: expected \"mk\" or \"passthrough\", got \"{text}\""
                        )
                    })?;
                    out.insert(app.clone(), mode);
                }
                out
            }
        };
        let layers_val = obj.get("layers").ok_or("missing object field 'layers'")?;
        let lobjs = object(layers_val, "layers")?;
        for key in lobjs.keys() {
            if !matches!(key.as_str(), "base" | "overlay" | "osk" | "navigation") {
                return Err(format!("layers: unknown layer '{key}'"));
            }
        }
        if version < 2 && lobjs.contains_key("navigation") {
            return Err("layers.navigation requires version 2".to_string());
        }
        let base = parse_layer(
            lobjs.get("base").ok_or("layers: missing 'base'")?,
            LayerKind::Base,
            version,
            Layer::pointer_defaults(),
        )?;
        let overlay = parse_layer(
            lobjs.get("overlay").ok_or("layers: missing 'overlay'")?,
            LayerKind::Overlay,
            version,
            Layer::pointer_defaults(),
        )?;
        let osk = parse_layer(
            lobjs.get("osk").ok_or("layers: missing 'osk'")?,
            LayerKind::Osk,
            version,
            Layer::pointer_defaults(),
        )?;
        let navigation = match lobjs.get("navigation") {
            Some(v) => parse_layer(
                v,
                LayerKind::Navigation,
                version,
                default_navigation_layer(),
            )?,
            None => default_navigation_layer(),
        };
        Ok(MappingConfig {
            version,
            swap_ab,
            deadzone,
            mode_chord,
            control_center_chord,
            app_overrides,
            layers: Layers {
                base,
                overlay,
                osk,
                navigation,
            },
            mouse_speed: MOUSE_SPEED,
            slow_factor: SLOW_FACTOR,
            vscroll_rate: VSCROLL_RATE,
            hscroll_rate: HSCROLL_RATE,
            repeat_delay_ms: REPEAT_DELAY_MS,
            repeat_interval_ms: REPEAT_INTERVAL_MS,
        })
    }
    pub fn is_chord_control(&self, control: Control) -> bool {
        let m = self.mode_chord;
        if control == m.first || control == m.second {
            return true;
        }
        self.control_center_chord
            .is_some_and(|c| control == c.first || control == c.second)
    }
    pub fn chord_action_for_pair(&self, a: Control, b: Control) -> Option<ChordAction> {
        let m = self.mode_chord;
        if (m.first == a && m.second == b) || (m.second == a && m.first == b) {
            return Some(ChordAction::ModeToggle);
        }
        if let Some(c) = self.control_center_chord {
            if (c.first == a && c.second == b) || (c.second == a && c.first == b) {
                return Some(ChordAction::ControlCenter);
            }
        }
        None
    }
    pub fn repeat_delay(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.repeat_delay_ms)
    }
    pub fn repeat_interval(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.repeat_interval_ms)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn parse(s: &str) -> MappingConfig {
        MappingConfig::parse(s).unwrap()
    }
    fn base(ver: u32, extra: &str) -> String {
        format!(r#"{{"version":{ver}{extra},"layers":{{"base":{{}},"overlay":{{}},"osk":{{}}}}}}"#)
    }
    #[test]
    fn defaults_actions_and_layer_defaults() {
        let cfg = MappingConfig::default();
        assert_eq!((cfg.version, cfg.swap_ab, cfg.deadzone), (1, false, 0.15));
        assert_eq!(
            cfg.mode_chord,
            ModeChord {
                first: Control::Mode,
                second: Control::Select
            }
        );
        assert_eq!(
            cfg.control_center_chord,
            Some(ModeChord {
                first: Control::Mode,
                second: Control::Start
            })
        );
        assert!(cfg.app_overrides.is_empty());
        let a = cfg.layers.base.get(Control::A);
        assert!(matches!(a, Action::Key { code: 37, .. }));
        assert!(matches!(
            cfg.layers.overlay.get(Control::Start),
            Action::Chord { .. }
        ));
        assert_eq!(
            cfg.layers.navigation.get(Control::DpadUp),
            &Action::Focus(FocusAction::Up)
        );
        assert_eq!(
            cfg.layers.navigation.get(Control::A),
            &Action::Focus(FocusAction::Back)
        );
        assert_eq!(
            cfg.layers.navigation.get(Control::Mode),
            &Action::HomeRecents { long_ms: 500 }
        );
        for l in [
            &cfg.layers.base,
            &cfg.layers.overlay,
            &cfg.layers.osk,
            &cfg.layers.navigation,
        ] {
            for c in [
                Control::RightStickUp,
                Control::RightStickDown,
                Control::RightStickLeft,
                Control::RightStickRight,
            ] {
                assert_eq!(l.get(c), &Action::Pointer);
            }
        }
        // all action types & behavior defaults parse
        let all = parse(
            r#"{"version":2,"layers":{"base":{
            "a":{"type":"key","key":"KEY_LEFTCTRL"},"b":{"type":"key","key":"KEY_A","behavior":"tap"},"x":{"type":"key","key":"KEY_B","behavior":"latch"},
            "y":{"type":"chord","keys":["KEY_LEFTCTRL","KEY_A"]},"lb":{"type":"mouse_button","button":"left"},"rb":{"type":"mouse_button","button":"right"},
            "l3":{"type":"mouse_button","button":"middle"},"lt":{"type":"slow_pointer"},"rt":{"type":"scroll","axis":"vertical","direction":1},
            "dpad_up":{"type":"scroll","axis":"horizontal","direction":-1},"dpad_down":{"type":"osk_toggle"},"dpad_left":{"type":"osk_input","input":"space"},
            "dpad_right":{"type":"osk_input","input":"candidate_prev","fallback":"shift"},"start":{"type":"nav_input","input":"select"},
            "select":{"type":"focus","input":"menu"},"mode":{"type":"home_recents"},"r3":{"type":"home"}
        },"overlay":{"a":{"type":"recents"}},"osk":{}}}"#,
        );
        assert!(matches!(
            all.layers.base.get(Control::A),
            Action::Key {
                code: 29,
                behavior: KeyBehavior::Hold
            }
        ));
        assert!(matches!(
            all.layers.base.get(Control::B),
            Action::Key {
                behavior: KeyBehavior::Tap,
                ..
            }
        ));
        assert!(matches!(
            all.layers.overlay.get(Control::A),
            Action::Recents
        ));
        // v1 gets default navigation, v2 explicit focus/navigation
        let v1 = parse(
            r#"{"version":1,"deadzone":0.2,"mode_chord":["mode","select"],"layers":{"base":{},"overlay":{},"osk":{}}}"#,
        );
        assert_eq!(v1.deadzone, 0.2);
        assert_eq!(
            v1.layers.navigation.get(Control::B),
            &Action::Focus(FocusAction::Accept)
        );
        let v2 = parse(
            r#"{"version":2,"layers":{"base":{},"overlay":{},"osk":{},"navigation":{"a":{"type":"focus","input":"accept"}}}}"#,
        );
        assert_eq!(
            v2.layers.navigation.get(Control::A),
            &Action::Focus(FocusAction::Accept)
        );
        assert_eq!(
            v2.layers.navigation.get(Control::B),
            &Action::Focus(FocusAction::Accept)
        );
        // v3 right stick + pointer override/migration
        let v3 = parse(
            r#"{"version":3,"layers":{"base":{"right_stick_right":{"type":"key","key":"KEY_SPACE"},"right_stick_up":{"type":"scroll","axis":"vertical","direction":1},"right_stick_left":{"type":"focus","input":"up"},"right_stick_down":{"type":"none"}},"overlay":{"right_stick_right":{"type":"mouse_button","button":"left"}},"osk":{},"navigation":{"right_stick_right":{"type":"key","key":"KEY_TAB"}}}}"#,
        );
        assert!(matches!(
            v3.layers.base.get(Control::RightStickRight),
            Action::Key { code: 57, .. }
        ));
        assert_eq!(v3.layers.base.get(Control::RightStickDown), &Action::None);
        assert_eq!(
            v3.layers.overlay.get(Control::RightStickLeft),
            &Action::Pointer
        );
        assert!(matches!(
            v3.layers.navigation.get(Control::RightStickRight),
            Action::Key { code: 15, .. }
        ));
        let legacy = parse(r#"{"version":2,"layers":{"base":{},"overlay":{},"osk":{}}}"#);
        assert_eq!(
            legacy.layers.base.get(Control::RightStickLeft),
            &Action::Pointer
        );
    }
    #[test]
    fn versions_app_overrides_chords_and_v5_validation() {
        let v4 = parse(
            r#"{"version":4,"app_overrides":{"org.eden.Eden":"mk","com.valvesoftware.Steam":"passthrough"},"layers":{"base":{},"overlay":{},"osk":{}}}"#,
        );
        assert_eq!(v4.app_overrides.get("org.eden.Eden"), Some(&AppMode::Mk));
        assert_eq!(
            v4.app_overrides.get("com.valvesoftware.Steam"),
            Some(&AppMode::Passthrough)
        );
        assert!(parse(&base(4, "")).app_overrides.is_empty());
        let v5 = parse(
            r#"{"version":5,"control_center_chord":["start","mode"],"layers":{"base":{"a":{"type":"app_drawer"}},"overlay":{"b":{"type":"control_center"}},"osk":{"a":{"type":"app_drawer"}},"navigation":{"a":{"type":"control_center"},"b":{"type":"app_drawer"}}}}"#,
        );
        assert_eq!(
            v5.control_center_chord,
            Some(ModeChord {
                first: Control::Start,
                second: Control::Mode
            })
        );
        assert_eq!(v5.layers.base.get(Control::A), &Action::AppDrawer);
        assert_eq!(v5.layers.overlay.get(Control::B), &Action::ControlCenter);
        assert_eq!(v5.layers.navigation.get(Control::A), &Action::ControlCenter);
        assert_eq!(v5.layers.navigation.get(Control::B), &Action::AppDrawer);
        // arbitrary two distinct button controls any order; v2 [mode,start] collides with cc default -> cc None
        assert_eq!(parse(r#"{"version":2,"mode_chord":["mode","start"],"layers":{"base":{},"overlay":{},"osk":{}}}"#).control_center_chord, None);
        for (mc, expect) in [
            (r#"["r3","select"]"#, (Control::R3, Control::Select)),
            (r#"["select","mode"]"#, (Control::Select, Control::Mode)),
            (r#"["mode","start"]"#, (Control::Mode, Control::Start)),
        ] {
            let json = format!(
                r#"{{"version":3,"mode_chord":{mc},"layers":{{"base":{{}},"overlay":{{}},"osk":{{}}}}}}"#
            );
            let c = parse(&json).mode_chord;
            assert_eq!((c.first, c.second), expect, "{mc}");
        }
        // invalid versions/fields
        let bad = [
            base(6, ""),
            r#"{"version":2,"extra":1,"layers":{"base":{},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"swap_ab":"yes","layers":{"base":{},"overlay":{},"osk":{}}}"#.to_string(),
            base(2, r#","deadzone":1.0"#), base(2, r#","deadzone":-0.1"#),
            r#"{"version":2,"mode_chord":["mode"],"layers":{"base":{},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"mode_chord":["mode","nope"],"layers":{"base":{},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"mode_chord":["mode","mode"],"layers":{"base":{},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":1,"layers":{"base":{"a":{"type":"focus","input":"up"}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":1,"layers":{"base":{},"overlay":{},"osk":{},"navigation":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"a":{"type":"bogus"}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"a":{"type":"home_recents","long_ms":99}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"a":{"type":"home_recents","long_ms":5001}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"a":{"type":"hold_layer","layer":"osk"}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"a":{"type":"hold_layer","layer":"overlay"}},"overlay":{"a":{"type":"hold_layer","layer":"overlay"}},"osk":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"a":{"type":"chord","keys":["KEY_A"]}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"a":{"type":"key","key":"KEY_LEFTCTRL","behavior":"hold","x":1}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":2,"layers":{"base":{"right_stick_right":{"type":"key","key":"KEY_SPACE"}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":3,"layers":{"base":{"a":{"type":"pointer"}},"overlay":{},"osk":{}}}"#.to_string(),
            base(3, r#","app_overrides":{"a":"mk"}"#),
            base(4, r#","app_overrides":{"a":"auto"}"#),
            base(4, r#","app_overrides":{"":"mk"}"#),
            base(4, r#","app_overrides":[]"#),
            base(4, r#","control_center_chord":["mode","start"]"#),
            base(5, r#","control_center_chord":["mode","select"]"#),
            base(5, r#","control_center_chord":["mode","mode"]"#),
            base(5, r#","control_center_chord":["mode"]"#),
            base(5, r#","mode_chord":["mode","start"]"#),
            base(5, r#","mode_chord":["left_stick_up","select"]"#),
            base(5, r#","mode_chord":["mode","rt"]"#),
            base(5, r#","control_center_chord":["dpad_up","mode"]"#),
            r#"{"version":4,"layers":{"base":{"a":{"type":"app_drawer"}},"overlay":{},"osk":{}}}"#.to_string(),
            r#"{"version":4,"layers":{"base":{"a":{"type":"control_center"}},"overlay":{},"osk":{}}}"#.to_string(),
        ];
        for text in bad {
            assert!(
                MappingConfig::parse(&text).is_err(),
                "should reject: {text}"
            );
        }
        // boundary values accepted
        for dz in [0.0, 0.99] {
            let t = format!(
                r#"{{"version":2,"deadzone":{dz},"layers":{{"base":{{"a":{{"type":"home_recents","long_ms":100}},"b":{{"type":"home_recents","long_ms":5000}}}},"overlay":{{}},"osk":{{}}}}}}"#
            );
            assert!(MappingConfig::parse(&t).is_ok());
        }
    }
}
