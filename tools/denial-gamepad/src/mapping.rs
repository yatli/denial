// Mapping engine: controls/axes -> configured gamepad.json actions, uinput output actions
// and semantic action events. Pure state machine (no kernel/socket access).
use crate::config::{Action, ChordAction, Control, KeyBehavior, Layer, MappingConfig, MouseButton};
use crate::protocol::{FocusAction, NavVerb, OskVerb, SemanticAction};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
const TRIGGER_ON: f32 = 0.4;
const TRIGGER_OFF: f32 = 0.2;
const STICK_ON: f32 = 0.5;
const STICK_OFF: f32 = 0.3;
/// How long a Mode press is deferred before its normal action (Home/Recents etc.) starts,
/// so a Mode+second-control chord can suppress it.
const MODE_CHORD_WINDOW: Duration = Duration::from_millis(300);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputMode {
    Inactive,
    Normal,
    Osk,
    Navigation,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    LeftX,
    LeftY,
    RightX,
    RightY,
    LeftTrigger,
    RightTrigger,
    HatX,
    HatY,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceButton {
    South,
    East,
    North,
    West,
}
/// Map a physical face button to the semantic control, applying swap_ab (A/B only).
pub fn face_control(button: FaceButton, swap_ab: bool) -> Control {
    match button {
        FaceButton::South => {
            if swap_ab {
                Control::B
            } else {
                Control::A
            }
        }
        FaceButton::East => {
            if swap_ab {
                Control::A
            } else {
                Control::B
            }
        }
        FaceButton::North => Control::X,
        FaceButton::West => Control::Y,
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutputAction {
    Key(u16, bool),
    MouseButton(MouseButton, bool),
    Move(i32, i32),
    /// (REL_HWHEEL right, REL_WHEEL up) notches.
    Scroll(i32, i32),
    /// Immediate key tap (down + up).
    Tap(u16),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EngineEvent {
    Output(OutputAction),
    Semantic(SemanticAction),
    /// Configured mode chord completed: service toggles the focused app's m/k<->passthrough override.
    ModeToggle,
    /// Configured control-center chord completed: service delivers `control_center` to the shell.
    ControlCenter,
}
#[derive(Clone, Debug)]
enum ActiveAction {
    KeyHold(u16),
    Chord(Vec<u16>),
    MouseButton(MouseButton),
    Scroll { horizontal: bool, direction: i8 },
    SlowPointer,
}
#[derive(Clone, Debug, Default)]
struct DeviceState {
    lx: f32,
    ly: f32,
    lx_dir: i8,
    ly_dir: i8,
    rx: f32,
    ry: f32,
    rx_dir: i8,
    ry_dir: i8,
    lt_on: bool,
    rt_on: bool,
    hat_x: i8,
    hat_y: i8,
}
#[derive(Clone, Debug)]
struct RepeatState {
    remaining: Duration,
    interval: Duration,
    action: SemanticAction,
}
#[derive(Clone, Debug)]
struct ChordPending {
    control: Control,
    remaining: Duration,
}
#[derive(Clone, Debug)]
struct HomeRecentsState {
    remaining: Duration,
    fired: bool,
}
pub struct MappingEngine {
    config: MappingConfig,
    mode: InputMode,
    overlay: bool,
    overlay_sources: BTreeSet<Control>,
    pressed: BTreeMap<Control, u32>,
    device_controls: BTreeMap<u64, BTreeSet<Control>>,
    active: BTreeMap<Control, ActiveAction>,
    latched: BTreeSet<u16>,
    sent_keys: BTreeSet<u16>,
    sent_mouse: BTreeSet<MouseButton>,
    repeats: BTreeMap<Control, RepeatState>,
    home_timers: BTreeMap<Control, HomeRecentsState>,
    chord_pending: Option<ChordPending>,
    chord_action: Option<Control>,
    devices: BTreeMap<u64, DeviceState>,
    acc_x: f32,
    acc_y: f32,
    vacc: f32,
    hacc: f32,
}
impl MappingEngine {
    pub fn new(config: MappingConfig) -> MappingEngine {
        MappingEngine {
            config,
            mode: InputMode::Inactive,
            overlay: false,
            overlay_sources: BTreeSet::new(),
            pressed: BTreeMap::new(),
            device_controls: BTreeMap::new(),
            active: BTreeMap::new(),
            latched: BTreeSet::new(),
            sent_keys: BTreeSet::new(),
            sent_mouse: BTreeSet::new(),
            repeats: BTreeMap::new(),
            home_timers: BTreeMap::new(),
            chord_pending: None,
            chord_action: None,
            devices: BTreeMap::new(),
            acc_x: 0.0,
            acc_y: 0.0,
            vacc: 0.0,
            hacc: 0.0,
        }
    }
    pub fn mode(&self) -> InputMode {
        self.mode
    }
    #[cfg(test)]
    pub fn is_overlay(&self) -> bool {
        self.overlay
    }
    /// Status-bar state-file latch names (same vocabulary as the old daemon): ctrl, shift,
    /// esc, alt, super for the latched keys; other latched keys are not named.
    pub fn latched_names(&self) -> Vec<&'static str> {
        let mut names: Vec<&'static str> = self
            .latched
            .iter()
            .filter_map(|code| match *code {
                29u16 => Some("ctrl"),
                42 => Some("shift"),
                1 => Some("esc"),
                56 => Some("alt"),
                125 => Some("super"),
                _ => None,
            })
            .collect();
        names.sort_unstable();
        names
    }
    /// Replace configuration (hot reload) while preserving the active mode; releases held
    /// outputs and latches and forgets held controls (fresh presses required).
    pub fn set_config(&mut self, config: MappingConfig, out: &mut Vec<EngineEvent>) {
        self.config = config;
        self.reset_all();
        self.sync_outputs(out);
    }
    /// Release held outputs/latches and forget held controls without changing the active mode.
    pub fn reset_input_state(&mut self, out: &mut Vec<EngineEvent>) {
        self.reset_all();
        self.sync_outputs(out);
    }
    /// Switch active layer/mode. Same mode is a no-op. Changing mode releases all outputs and
    /// latches and forgets currently held controls (no spurious edges in the new layer).
    pub fn set_mode(&mut self, mode: InputMode, out: &mut Vec<EngineEvent>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.reset_all();
        self.sync_outputs(out);
    }
    fn reset_all(&mut self) {
        self.active.clear();
        self.repeats.clear();
        self.home_timers.clear();
        self.chord_pending = None;
        self.chord_action = None;
        self.vacc = 0.0;
        self.hacc = 0.0;
        self.acc_x = 0.0;
        self.acc_y = 0.0;
        self.latched.clear();
        self.overlay = false;
        self.overlay_sources.clear();
        self.pressed.clear();
        self.device_controls.clear();
        self.devices.clear();
    }
    fn reset_actions(&mut self) {
        self.active.clear();
        self.repeats.clear();
        self.home_timers.clear();
        self.vacc = 0.0;
        self.hacc = 0.0;
    }
    fn current_action(&self, control: Control) -> Action {
        let layer: &Layer = match self.mode {
            InputMode::Normal => {
                if self.overlay {
                    &self.config.layers.overlay
                } else {
                    &self.config.layers.base
                }
            }
            InputMode::Osk => &self.config.layers.osk,
            InputMode::Navigation => &self.config.layers.navigation,
            InputMode::Inactive => return Action::None,
        };
        layer.get(control).clone()
    }
    pub fn on_control(
        &mut self,
        device: u64,
        control: Control,
        pressed: bool,
        out: &mut Vec<EngineEvent>,
    ) {
        if self.mode == InputMode::Inactive {
            return;
        }
        let is_chord_control = self.config.is_chord_control(control);
        // Generic chord completion in either order: the other configured control of the same
        // chord pressed while the first-pressed control is still deferred (within the window).
        if pressed && is_chord_control {
            if let Some(p) = &self.chord_pending {
                if p.control != control {
                    let first_held = self.pressed.get(&p.control).copied().unwrap_or(0) > 0;
                    if first_held {
                        if let Some(kind) = self.config.chord_action_for_pair(p.control, control) {
                            self.chord_pending = None;
                            self.chord_action = None;
                            out.push(match kind {
                                ChordAction::ModeToggle => EngineEvent::ModeToggle,
                                ChordAction::ControlCenter => EngineEvent::ControlCenter,
                            });
                            self.sync_outputs(out);
                            return;
                        }
                    }
                }
            }
        }
        // First press of either configured chord control while nothing is deferred/committed:
        // defer its normal action for the chord window.
        if pressed
            && is_chord_control
            && self.chord_pending.is_none()
            && self.chord_action.is_none()
        {
            let dc = self.device_controls.entry(device).or_default();
            if !dc.insert(control) {
                return;
            }
            let count = self.pressed.entry(control).or_insert(0);
            *count += 1;
            if *count == 1 {
                self.chord_pending = Some(ChordPending {
                    control,
                    remaining: MODE_CHORD_WINDOW,
                });
            }
            self.sync_outputs(out);
            return;
        }
        // Release of the deferred/committed chord control.
        if !pressed && is_chord_control {
            let is_pending = self
                .chord_pending
                .as_ref()
                .is_some_and(|p| p.control == control);
            let is_action = self.chord_action == Some(control);
            if is_pending || is_action {
                let removed = self
                    .device_controls
                    .get_mut(&device)
                    .is_some_and(|dc| dc.remove(&control));
                if !removed {
                    return;
                }
                let mut ended = false;
                if let Some(count) = self.pressed.get_mut(&control) {
                    if *count > 0 {
                        *count -= 1;
                        if *count == 0 {
                            ended = true;
                        }
                    }
                }
                if ended {
                    self.pressed.remove(&control);
                    if is_pending {
                        // Released before the chord window elapsed and without chord completion:
                        // execute this control's normal action as a quick tap (emit the press
                        // state before releasing it so Hold/Chord/MouseButton outputs are not lost).
                        self.chord_pending = None;
                        self.begin_control(control, out);
                        self.sync_outputs(out);
                        self.end_control(control, out);
                    } else {
                        self.chord_action = None;
                        self.end_control(control, out);
                    }
                }
                self.sync_outputs(out);
                return;
            }
        }
        // Everything else (including the consumed second control's release, non-chord controls,
        // and a chord control pressed while the other already committed normally): normal path.
        self.set_device_control(device, control, pressed, out);
        self.sync_outputs(out);
    }
    fn set_device_control(
        &mut self,
        device: u64,
        control: Control,
        pressed: bool,
        out: &mut Vec<EngineEvent>,
    ) {
        if pressed {
            let dc = self.device_controls.entry(device).or_default();
            if !dc.insert(control) {
                return;
            }
            let count = self.pressed.entry(control).or_insert(0);
            *count += 1;
            if *count == 1 {
                self.begin_control(control, out);
            }
        } else {
            let removed = self
                .device_controls
                .get_mut(&device)
                .is_some_and(|dc| dc.remove(&control));
            if !removed {
                return;
            }
            let mut ended = false;
            if let Some(count) = self.pressed.get_mut(&control) {
                if *count > 0 {
                    *count -= 1;
                    if *count == 0 {
                        ended = true;
                    }
                }
            }
            if ended {
                self.pressed.remove(&control);
                self.end_control(control, out);
            }
        }
    }
    fn begin_control(&mut self, control: Control, out: &mut Vec<EngineEvent>) {
        let action = self.current_action(control);
        match action {
            Action::None => {}
            Action::Key { code, behavior } => match behavior {
                KeyBehavior::Hold => {
                    self.active.insert(control, ActiveAction::KeyHold(code));
                }
                KeyBehavior::Tap => out.push(EngineEvent::Output(OutputAction::Tap(code))),
                KeyBehavior::Latch => {
                    if !self.latched.remove(&code) {
                        self.latched.insert(code);
                    }
                }
            },
            Action::Chord { keys } => {
                self.active.insert(control, ActiveAction::Chord(keys));
            }
            Action::MouseButton(b) => {
                self.active.insert(control, ActiveAction::MouseButton(b));
            }
            Action::Scroll {
                horizontal,
                direction,
            } => {
                self.active.insert(
                    control,
                    ActiveAction::Scroll {
                        horizontal,
                        direction,
                    },
                );
            }
            Action::SlowPointer => {
                self.active.insert(control, ActiveAction::SlowPointer);
            }
            // Pointer is analog and continuous; it is evaluated from the right-stick axes in
            // `tick()` only for directions whose current layer action is Pointer.
            Action::Pointer => {}
            Action::HoldLayerOverlay => {
                if self.mode == InputMode::Normal {
                    self.overlay_sources.insert(control);
                    if !self.overlay {
                        self.overlay = true;
                        self.reset_actions();
                    }
                }
            }
            Action::OskToggle => out.push(EngineEvent::Semantic(SemanticAction::OskToggle)),
            Action::OskInput { input, fallback } => {
                let semantic = SemanticAction::OskInput { input, fallback };
                out.push(EngineEvent::Semantic(semantic.clone()));
                if osk_repeatable(input) {
                    self.arm_repeat(control, semantic);
                }
            }
            Action::NavInput(v) => {
                let semantic = SemanticAction::NavInput(v);
                out.push(EngineEvent::Semantic(semantic.clone()));
                if nav_repeatable(v) {
                    self.arm_repeat(control, semantic);
                }
            }
            Action::Focus(f) => {
                let semantic = SemanticAction::Focus(f);
                out.push(EngineEvent::Semantic(semantic.clone()));
                if focus_repeatable(f) {
                    self.arm_repeat(control, semantic);
                }
            }
            Action::Home => out.push(EngineEvent::Semantic(SemanticAction::Home)),
            Action::Recents => out.push(EngineEvent::Semantic(SemanticAction::Recents)),
            Action::AppDrawer => out.push(EngineEvent::Semantic(SemanticAction::AppDrawer)),
            Action::ControlCenter => out.push(EngineEvent::Semantic(SemanticAction::ControlCenter)),
            Action::HomeRecents { long_ms } => {
                self.home_timers.insert(
                    control,
                    HomeRecentsState {
                        remaining: Duration::from_millis(long_ms),
                        fired: false,
                    },
                );
            }
        }
    }
    fn arm_repeat(&mut self, control: Control, action: SemanticAction) {
        self.repeats.insert(
            control,
            RepeatState {
                remaining: self.config.repeat_delay(),
                interval: self.config.repeat_interval(),
                action,
            },
        );
    }
    fn end_control(&mut self, control: Control, out: &mut Vec<EngineEvent>) {
        if self.overlay_sources.remove(&control) && self.overlay && self.overlay_sources.is_empty()
        {
            self.overlay = false;
            self.reset_actions();
        }
        if let Some(timer) = self.home_timers.remove(&control) {
            if !timer.fired {
                out.push(EngineEvent::Semantic(SemanticAction::Home));
            }
        }
        self.repeats.remove(&control);
        self.active.remove(&control);
    }
    /// Release all controls currently held by one device (unplug / SYN_DROPPED).
    pub fn reset_device(&mut self, device: u64, out: &mut Vec<EngineEvent>) {
        if self.mode == InputMode::Inactive {
            return;
        }
        if let Some(controls) = self.device_controls.remove(&device) {
            for control in controls {
                let mut ended = false;
                if let Some(count) = self.pressed.get_mut(&control) {
                    if *count > 0 {
                        *count -= 1;
                        if *count == 0 {
                            ended = true;
                        }
                    }
                }
                if ended {
                    self.pressed.remove(&control);
                    self.end_control(control, out);
                }
            }
        }
        if self
            .chord_pending
            .as_ref()
            .is_some_and(|p| !self.pressed.contains_key(&p.control))
        {
            self.chord_pending = None;
        }
        if self
            .chord_action
            .is_some_and(|c| !self.pressed.contains_key(&c))
        {
            self.chord_action = None;
        }
        self.devices.remove(&device);
        self.sync_outputs(out);
    }
    pub fn on_axis(&mut self, device: u64, axis: Axis, value: f32, out: &mut Vec<EngineEvent>) {
        if self.mode == InputMode::Inactive {
            return;
        }
        let v = if value.is_finite() {
            value.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let mut changes: Vec<(Control, bool)> = Vec::new();
        {
            let dev = self.devices.entry(device).or_default();
            match axis {
                Axis::LeftX => {
                    let old_dir = dev.lx_dir;
                    dev.lx = v;
                    dev.lx_dir = step_dir(old_dir, v);
                    if dev.lx_dir != old_dir {
                        changes.push((Control::LeftStickLeft, dev.lx_dir == -1));
                        changes.push((Control::LeftStickRight, dev.lx_dir == 1));
                    }
                }
                Axis::LeftY => {
                    let old_dir = dev.ly_dir;
                    dev.ly = v;
                    dev.ly_dir = step_dir(old_dir, v);
                    if dev.ly_dir != old_dir {
                        changes.push((Control::LeftStickUp, dev.ly_dir == -1));
                        changes.push((Control::LeftStickDown, dev.ly_dir == 1));
                    }
                }
                Axis::RightX => {
                    let old_dir = dev.rx_dir;
                    dev.rx = v;
                    dev.rx_dir = step_dir(old_dir, v);
                    if dev.rx_dir != old_dir {
                        changes.push((Control::RightStickLeft, dev.rx_dir == -1));
                        changes.push((Control::RightStickRight, dev.rx_dir == 1));
                    }
                }
                Axis::RightY => {
                    let old_dir = dev.ry_dir;
                    dev.ry = v;
                    dev.ry_dir = step_dir(old_dir, v);
                    if dev.ry_dir != old_dir {
                        changes.push((Control::RightStickUp, dev.ry_dir == -1));
                        changes.push((Control::RightStickDown, dev.ry_dir == 1));
                    }
                }
                Axis::LeftTrigger => {
                    let raw = value.clamp(0.0, 1.0);
                    let on = step_hyst(dev.lt_on, raw, TRIGGER_ON, TRIGGER_OFF);
                    if on != dev.lt_on {
                        dev.lt_on = on;
                        changes.push((Control::Lt, on));
                    }
                }
                Axis::RightTrigger => {
                    let raw = value.clamp(0.0, 1.0);
                    let on = step_hyst(dev.rt_on, raw, TRIGGER_ON, TRIGGER_OFF);
                    if on != dev.rt_on {
                        dev.rt_on = on;
                        changes.push((Control::Rt, on));
                    }
                }
                Axis::HatX => {
                    let new = v.round() as i8;
                    let new = new.clamp(-1, 1);
                    if new != dev.hat_x {
                        dev.hat_x = new;
                        changes.push((Control::DpadLeft, new == -1));
                        changes.push((Control::DpadRight, new == 1));
                    }
                }
                Axis::HatY => {
                    let new = v.round() as i8;
                    let new = new.clamp(-1, 1);
                    if new != dev.hat_y {
                        dev.hat_y = new;
                        changes.push((Control::DpadUp, new == -1));
                        changes.push((Control::DpadDown, new == 1));
                    }
                }
            }
        }
        for (control, on) in changes {
            self.set_device_control(device, control, on, out);
        }
        self.sync_outputs(out);
    }
    pub fn tick(&mut self, dt: Duration, out: &mut Vec<EngineEvent>) {
        if self.mode == InputMode::Inactive {
            return;
        }
        let mut dt = dt;
        if let Some(p) = self.chord_pending.as_mut() {
            if p.remaining <= dt {
                dt = dt.saturating_sub(p.remaining);
                let control = p.control;
                self.chord_pending = None;
                self.chord_action = Some(control);
                self.begin_control(control, out);
                self.sync_outputs(out);
            } else {
                p.remaining -= dt;
                dt = Duration::ZERO;
            }
        }
        let secs = dt.as_secs_f32();
        let slow = self
            .active
            .values()
            .any(|a| matches!(a, ActiveAction::SlowPointer));
        let speed = self.config.mouse_speed * if slow { self.config.slow_factor } else { 1.0 };
        let pointer_dirs = self.pointer_directions();
        let mut vx = 0.0f32;
        let mut vy = 0.0f32;
        for dev in self.devices.values() {
            if let Some((x, y)) = self.pointer_vector_for(dev, pointer_dirs, speed) {
                vx += x;
                vy += y;
            }
        }
        self.acc_x += vx * secs;
        self.acc_y += vy * secs;
        let dx = self.acc_x.trunc();
        let dy = self.acc_y.trunc();
        self.acc_x -= dx;
        self.acc_y -= dy;
        if dx != 0.0 || dy != 0.0 {
            out.push(EngineEvent::Output(OutputAction::Move(
                dx as i32, dy as i32,
            )));
        }
        let scroll_active = self
            .active
            .values()
            .any(|a| matches!(a, ActiveAction::Scroll { .. }));
        if scroll_active {
            for a in self.active.values() {
                if let ActiveAction::Scroll {
                    horizontal,
                    direction,
                } = a
                {
                    if *horizontal {
                        self.hacc += *direction as f32 * self.config.hscroll_rate * secs;
                    } else {
                        self.vacc += *direction as f32 * self.config.vscroll_rate * secs;
                    }
                }
            }
            let dh = self.hacc.trunc();
            let dv = self.vacc.trunc();
            self.hacc -= dh;
            self.vacc -= dv;
            if dh != 0.0 || dv != 0.0 {
                out.push(EngineEvent::Output(OutputAction::Scroll(
                    dh as i32, dv as i32,
                )));
            }
        } else {
            self.vacc = 0.0;
            self.hacc = 0.0;
        }
        // Semantic action repeat timers (independent per control).
        let controls: Vec<Control> = self.repeats.keys().copied().collect();
        for control in controls {
            let mut fire = false;
            if let Some(state) = self.repeats.get_mut(&control) {
                if state.remaining <= dt {
                    state.remaining = state.interval;
                    fire = true;
                } else {
                    state.remaining -= dt;
                }
            }
            if fire {
                if let Some(state) = self.repeats.get(&control) {
                    out.push(EngineEvent::Semantic(state.action.clone()));
                }
            }
        }
        // home_recents long-press timers.
        let controls: Vec<Control> = self.home_timers.keys().copied().collect();
        for control in controls {
            let mut fire = false;
            if let Some(state) = self.home_timers.get_mut(&control) {
                if !state.fired {
                    if state.remaining <= dt {
                        state.fired = true;
                        fire = true;
                    } else {
                        state.remaining -= dt;
                    }
                }
            }
            if fire {
                out.push(EngineEvent::Semantic(SemanticAction::Recents));
            }
        }
    }
    pub fn needs_tick(&self) -> bool {
        if self.mode == InputMode::Inactive {
            return false;
        }
        if self.chord_pending.is_some()
            || !self.repeats.is_empty()
            || self.home_timers.values().any(|t| !t.fired)
        {
            return true;
        }
        if self
            .active
            .values()
            .any(|a| matches!(a, ActiveAction::Scroll { .. }))
        {
            return true;
        }
        let slow = self
            .active
            .values()
            .any(|a| matches!(a, ActiveAction::SlowPointer));
        let speed = self.config.mouse_speed * if slow { self.config.slow_factor } else { 1.0 };
        let pointer_dirs = self.pointer_directions();
        self.devices
            .values()
            .any(|dev| self.pointer_vector_for(dev, pointer_dirs, speed).is_some())
    }
    /// Which right-stick directions are currently mapped to the analog `pointer` action in
    /// the active layer: (left, right, up, down). Directions mapped to other actions are
    /// handled digitally as ordinary direction controls and contribute no pointer component.
    fn pointer_directions(&self) -> (bool, bool, bool, bool) {
        (
            matches!(
                self.current_action(Control::RightStickLeft),
                Action::Pointer
            ),
            matches!(
                self.current_action(Control::RightStickRight),
                Action::Pointer
            ),
            matches!(self.current_action(Control::RightStickUp), Action::Pointer),
            matches!(
                self.current_action(Control::RightStickDown),
                Action::Pointer
            ),
        )
    }
    fn pointer_vector_for(
        &self,
        dev: &DeviceState,
        dirs: (bool, bool, bool, bool),
        speed: f32,
    ) -> Option<(f32, f32)> {
        let (left, right, up, down) = dirs;
        let ax = if (dev.rx < 0.0 && left) || (dev.rx > 0.0 && right) {
            dev.rx
        } else {
            0.0
        };
        let ay = if (dev.ry < 0.0 && up) || (dev.ry > 0.0 && down) {
            dev.ry
        } else {
            0.0
        };
        if ax == 0.0 && ay == 0.0 {
            None
        } else {
            pointer_vector(ax, ay, self.config.deadzone, speed)
        }
    }
    fn sync_outputs(&mut self, out: &mut Vec<EngineEvent>) {
        let mut desired_keys = self.latched.clone();
        let mut desired_mouse: BTreeSet<MouseButton> = BTreeSet::new();
        for a in self.active.values() {
            match a {
                ActiveAction::KeyHold(code) => {
                    desired_keys.insert(*code);
                }
                ActiveAction::Chord(keys) => {
                    desired_keys.extend(keys.iter().copied());
                }
                ActiveAction::MouseButton(b) => {
                    desired_mouse.insert(*b);
                }
                ActiveAction::Scroll { .. } | ActiveAction::SlowPointer => {}
            }
        }
        for key in self.sent_keys.difference(&desired_keys) {
            out.push(EngineEvent::Output(OutputAction::Key(*key, false)));
        }
        for key in desired_keys.difference(&self.sent_keys) {
            out.push(EngineEvent::Output(OutputAction::Key(*key, true)));
        }
        self.sent_keys = desired_keys;
        for b in self.sent_mouse.difference(&desired_mouse) {
            out.push(EngineEvent::Output(OutputAction::MouseButton(*b, false)));
        }
        for b in desired_mouse.difference(&self.sent_mouse) {
            out.push(EngineEvent::Output(OutputAction::MouseButton(*b, true)));
        }
        self.sent_mouse = desired_mouse;
    }
}
fn step_dir(prev: i8, v: f32) -> i8 {
    if v >= STICK_ON {
        1
    } else if v <= -STICK_ON {
        -1
    } else if prev == 1 && v > STICK_OFF {
        1
    } else if prev == -1 && v < -STICK_OFF {
        -1
    } else {
        0
    }
}
fn step_hyst(prev: bool, v: f32, on: f32, off: f32) -> bool {
    if v >= on {
        true
    } else if v <= off {
        false
    } else {
        prev
    }
}
fn pointer_vector(rx: f32, ry: f32, deadzone: f32, speed: f32) -> Option<(f32, f32)> {
    let mag = (rx * rx + ry * ry).sqrt();
    if mag <= deadzone || mag <= 0.0 {
        return None;
    }
    let scaled = ((mag - deadzone) / (1.0 - deadzone)).min(1.0);
    let k = scaled * speed / mag;
    Some((rx * k, ry * k))
}
fn focus_repeatable(f: FocusAction) -> bool {
    matches!(
        f,
        FocusAction::Up | FocusAction::Down | FocusAction::Left | FocusAction::Right
    )
}
fn osk_repeatable(v: OskVerb) -> bool {
    matches!(
        v,
        OskVerb::Up
            | OskVerb::Down
            | OskVerb::Left
            | OskVerb::Right
            | OskVerb::Backspace
            | OskVerb::Space
    )
}
fn nav_repeatable(v: NavVerb) -> bool {
    matches!(
        v,
        NavVerb::Up | NavVerb::Down | NavVerb::Left | NavVerb::Right
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::MappingConfig;
    use std::time::Duration;
    fn engine(mode: InputMode) -> MappingEngine {
        let mut e = MappingEngine::new(MappingConfig::default());
        let mut out = Vec::new();
        e.set_mode(mode, &mut out);
        assert!(out.is_empty());
        e
    }
    fn outs(evs: &[EngineEvent]) -> Vec<OutputAction> {
        evs.iter()
            .filter_map(|e| match e {
                EngineEvent::Output(o) => Some(o.clone()),
                _ => None,
            })
            .collect()
    }
    fn sem(evs: &[EngineEvent]) -> Vec<SemanticAction> {
        evs.iter()
            .filter_map(|e| match e {
                EngineEvent::Semantic(s) => Some(s.clone()),
                _ => None,
            })
            .collect()
    }
    fn chords(evs: &[EngineEvent]) -> Vec<&'static str> {
        evs.iter()
            .filter_map(|e| match e {
                EngineEvent::ModeToggle => Some("mode"),
                EngineEvent::ControlCenter => Some("control_center"),
                _ => None,
            })
            .collect()
    }
    fn press(e: &mut MappingEngine, c: Control, out: &mut Vec<EngineEvent>) {
        e.on_control(0, c, true, out);
    }
    fn release(e: &mut MappingEngine, c: Control, out: &mut Vec<EngineEvent>) {
        e.on_control(0, c, false, out);
    }
    #[test]
    fn base_keys_overlay_and_config_swap() {
        let mut e = engine(InputMode::Normal);
        let mut out = Vec::new();
        // default base mappings: A->K, B->J, X->I, Y->L; Mode chord deferred to Home
        for (ctrl, code) in [
            (Control::A, 37),
            (Control::B, 38),
            (Control::X, 36),
            (Control::Y, 23),
        ] {
            press(&mut e, ctrl, &mut out);
            assert_eq!(outs(&out), vec![OutputAction::Key(code, true)]);
            out.clear();
            release(&mut e, ctrl, &mut out);
            assert_eq!(outs(&out), vec![OutputAction::Key(code, false)]);
            out.clear();
        }
        // RT overlay + A -> chord Ctrl/Alt? default overlay A is key; check overlay latch on Mode? use RT + Dpad scroll
        press(&mut e, Control::Rt, &mut out);
        assert!(e.is_overlay());
        press(&mut e, Control::DpadDown, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(109, true)]);
        out.clear();
        release(&mut e, Control::DpadDown, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(109, false)]);
        out.clear();
        release(&mut e, Control::Rt, &mut out);
        assert!(!e.is_overlay());
        // Mode latch (base Mode -> HomeRecents; overlay Mode -> Super latch default)
        let cfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{"a":{"type":"key","key":"KEY_A","behavior":"tap"},"b":{"type":"key","key":"KEY_B","behavior":"latch"},"x":{"type":"chord","keys":["KEY_LEFTCTRL","KEY_A"]}},"overlay":{},"osk":{}}}"#).unwrap();
        let mut e = MappingEngine::new(cfg);
        e.set_mode(InputMode::Normal, &mut out);
        out.clear();
        press(&mut e, Control::A, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Tap(30)]);
        out.clear();
        press(&mut e, Control::B, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(48, true)]);
        release(&mut e, Control::B, &mut out);
        out.clear();
        press(&mut e, Control::X, &mut out);
        assert_eq!(
            outs(&out),
            vec![OutputAction::Key(29, true), OutputAction::Key(30, true)]
        );
        out.clear();
        release(&mut e, Control::X, &mut out);
        assert_eq!(
            outs(&out),
            vec![OutputAction::Key(29, false), OutputAction::Key(30, false)]
        );
        // swap_ab applies to physical face buttons before semantic lookup
        assert_eq!(face_control(FaceButton::South, true), Control::B);
        assert_eq!(face_control(FaceButton::East, true), Control::A);
        assert_eq!(face_control(FaceButton::South, false), Control::A);
    }
    #[test]
    fn dpad_scroll_pointer_and_axis_hysteresis() {
        let mut e = engine(InputMode::Normal);
        let mut out = Vec::new();
        // Dpad scroll: default DpadUp/Down scroll vertical
        press(&mut e, Control::DpadUp, &mut out);
        assert!(out.is_empty());
        e.tick(Duration::from_millis(100), &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Scroll(0, 1)]);
        out.clear();
        release(&mut e, Control::DpadUp, &mut out);
        assert!(out.is_empty());
        // Right stick pointer deadzone/speed/slow pointer (LT default SlowPointer)
        e.on_axis(0, Axis::RightX, 0.1, &mut out);
        e.tick(Duration::from_millis(100), &mut out);
        assert!(outs(&out).is_empty());
        e.on_axis(0, Axis::RightX, 1.0, &mut out);
        out.clear();
        e.tick(Duration::from_millis(100), &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Move(90, 0)]);
        out.clear();
        press(&mut e, Control::Lt, &mut out);
        out.clear();
        e.tick(Duration::from_millis(100), &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Move(22, 0)]);
        out.clear();
        release(&mut e, Control::Lt, &mut out);
        // left stick hysteresis 0.5 on / 0.3 off, trigger 0.4/0.2
        let mut e = engine(InputMode::Navigation);
        out.clear();
        e.on_axis(0, Axis::LeftY, -0.6, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::Focus(FocusAction::Up)]);
        out.clear();
        e.on_axis(0, Axis::LeftY, -0.4, &mut out);
        assert!(sem(&out).is_empty());
        e.on_axis(0, Axis::LeftY, -0.2, &mut out);
        assert!(sem(&out).is_empty());
        e.on_axis(0, Axis::LeftY, 0.0, &mut out);
        // trigger hysteresis via Rt in normal: Rt default None in base -> overlay? default base Rt None; use custom
        let cfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{"rt":{"type":"key","key":"KEY_F1","behavior":"hold"}},"overlay":{},"osk":{}}}"#).unwrap();
        let mut e = MappingEngine::new(cfg);
        e.set_mode(InputMode::Normal, &mut out);
        out.clear();
        e.on_axis(0, Axis::RightTrigger, 0.3, &mut out);
        assert!(outs(&out).is_empty());
        e.on_axis(0, Axis::RightTrigger, 0.5, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(59, true)]);
        out.clear();
        e.on_axis(0, Axis::RightTrigger, 0.3, &mut out);
        assert!(outs(&out).is_empty());
        e.on_axis(0, Axis::RightTrigger, 0.1, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(59, false)]);
    }
    #[test]
    fn navigation_focus_repeat_and_buttons() {
        let mut e = engine(InputMode::Navigation);
        let mut out = Vec::new();
        // Dpad Left focus repeat 400/80 independent
        press(&mut e, Control::DpadLeft, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::Focus(FocusAction::Left)]);
        out.clear();
        e.tick(Duration::from_millis(399), &mut out);
        assert!(sem(&out).is_empty());
        e.tick(Duration::from_millis(1), &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::Focus(FocusAction::Left)]);
        out.clear();
        e.tick(Duration::from_millis(79), &mut out);
        assert!(sem(&out).is_empty());
        e.tick(Duration::from_millis(1), &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::Focus(FocusAction::Left)]);
        out.clear();
        release(&mut e, Control::DpadLeft, &mut out);
        assert!(sem(&out).is_empty());
        // buttons (Select/Start are chord members: deferred 300ms)
        for (ctrl, focus) in [
            (Control::B, FocusAction::Accept),
            (Control::A, FocusAction::Back),
            (Control::X, FocusAction::Delete),
            (Control::Y, FocusAction::Menu),
            (Control::Start, FocusAction::Accept),
            (Control::Select, FocusAction::Back),
        ] {
            out.clear();
            press(&mut e, ctrl, &mut out);
            if matches!(ctrl, Control::Start | Control::Select) {
                assert!(out.is_empty());
                assert!(e.needs_tick());
                e.tick(Duration::from_millis(300), &mut out);
            }
            assert_eq!(sem(&out), vec![SemanticAction::Focus(focus)], "{ctrl:?}");
            assert!(!e.needs_tick());
            out.clear();
            release(&mut e, ctrl, &mut out);
            assert!(out.is_empty());
        }
        e.on_axis(0, Axis::RightX, 0.8, &mut out);
        assert!(out.is_empty());
        assert!(e.needs_tick()); // right-stick pointer active
    }
    #[test]
    fn osk_verbs_repeat_candidates_and_mode_switch_cleanup() {
        let mut e = engine(InputMode::Osk);
        let mut out = Vec::new();
        // Dpad up + repeat
        press(&mut e, Control::DpadUp, &mut out);
        assert_eq!(
            sem(&out),
            vec![SemanticAction::OskInput {
                input: OskVerb::Up,
                fallback: None
            }]
        );
        out.clear();
        e.tick(Duration::from_millis(400), &mut out);
        assert_eq!(
            sem(&out),
            vec![SemanticAction::OskInput {
                input: OskVerb::Up,
                fallback: None
            }]
        );
        out.clear();
        release(&mut e, Control::DpadUp, &mut out);
        // X backspace repeat, Y space repeat, B select, A dismiss, Start enter, L3 osk_toggle
        for (ctrl, action) in [
            (
                Control::X,
                SemanticAction::OskInput {
                    input: OskVerb::Backspace,
                    fallback: None,
                },
            ),
            (
                Control::Y,
                SemanticAction::OskInput {
                    input: OskVerb::Space,
                    fallback: None,
                },
            ),
            (
                Control::B,
                SemanticAction::OskInput {
                    input: OskVerb::Select,
                    fallback: None,
                },
            ),
            (
                Control::A,
                SemanticAction::OskInput {
                    input: OskVerb::Dismiss,
                    fallback: None,
                },
            ),
            (Control::L3, SemanticAction::OskToggle),
        ] {
            out.clear();
            press(&mut e, ctrl, &mut out);
            assert_eq!(sem(&out), vec![action.clone()], "{ctrl:?}");
            out.clear();
            release(&mut e, ctrl, &mut out);
        }
        // Start enter deferred 300ms (chord member)
        out.clear();
        press(&mut e, Control::Start, &mut out);
        assert!(out.is_empty());
        e.tick(Duration::from_millis(300), &mut out);
        assert_eq!(
            sem(&out),
            vec![SemanticAction::OskInput {
                input: OskVerb::Enter,
                fallback: None
            }]
        );
        out.clear();
        release(&mut e, Control::Start, &mut out);
        // LT/RT candidate prev/next with fallback; pointer still works; LT doesn't slow in OSK
        press(&mut e, Control::Lt, &mut out);
        assert_eq!(
            sem(&out),
            vec![SemanticAction::OskInput {
                input: OskVerb::CandidatePrev,
                fallback: Some(OskVerb::Shift)
            }]
        );
        out.clear();
        release(&mut e, Control::Lt, &mut out);
        press(&mut e, Control::Rt, &mut out);
        assert_eq!(
            sem(&out),
            vec![SemanticAction::OskInput {
                input: OskVerb::CandidateNext,
                fallback: Some(OskVerb::Space)
            }]
        );
        out.clear();
        release(&mut e, Control::Rt, &mut out);
        out.clear();
        e.on_axis(0, Axis::LeftY, 0.0, &mut out);
        e.on_axis(0, Axis::RightX, 1.0, &mut out);
        e.on_axis(0, Axis::LeftTrigger, 0.9, &mut out);
        out.clear();
        e.tick(Duration::from_millis(100), &mut out);
        assert_eq!(
            outs(&out).iter().find_map(|a| match a {
                OutputAction::Move(dx, 0) => Some(*dx),
                _ => None,
            }),
            Some(90)
        );
        // mode switch clears outputs/latches/held
        let mut e = engine(InputMode::Normal);
        out.clear();
        press(&mut e, Control::A, &mut out);
        out.clear();
        e.set_mode(InputMode::Navigation, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(37, false)]);
        // set_config releases outputs and reloads
        let mut e = engine(InputMode::Normal);
        out.clear();
        press(&mut e, Control::A, &mut out);
        out.clear();
        let cfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{"a":{"type":"key","key":"KEY_Z"}},"overlay":{},"osk":{}}}"#).unwrap();
        e.set_config(cfg, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(37, false)]);
        out.clear();
        press(&mut e, Control::A, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(44, true)]);
    }
    #[test]
    fn home_recents_chords_and_new_actions() {
        let mut e = engine(InputMode::Normal);
        let mut out = Vec::new();
        // short Mode tap -> Home (before 300ms window)
        press(&mut e, Control::Mode, &mut out);
        e.tick(Duration::from_millis(100), &mut out);
        release(&mut e, Control::Mode, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::Home]);
        // long hold: 300ms deferral + 500ms -> Recents, then needs_tick false while held
        let mut e = engine(InputMode::Normal);
        out.clear();
        press(&mut e, Control::Mode, &mut out);
        assert!(e.needs_tick());
        e.tick(Duration::from_millis(299), &mut out);
        e.tick(Duration::from_millis(1), &mut out);
        assert!(e.needs_tick());
        e.tick(Duration::from_millis(499), &mut out);
        assert!(sem(&out).is_empty());
        e.tick(Duration::from_millis(1), &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::Recents]);
        assert!(!e.needs_tick());
        release(&mut e, Control::Mode, &mut out);
        // default Mode+Select toggle suppresses Home/Recents; no phantom after release
        let mut e = engine(InputMode::Normal);
        out.clear();
        press(&mut e, Control::Mode, &mut out);
        press(&mut e, Control::Select, &mut out);
        assert_eq!(chords(&out), vec!["mode"]);
        assert!(sem(&out).is_empty());
        out.clear();
        release(&mut e, Control::Select, &mut out);
        release(&mut e, Control::Mode, &mut out);
        e.tick(Duration::from_millis(1000), &mut out);
        assert!(sem(&out).is_empty());
        // custom [mode,start] + app_drawer/control_center actions; Start alone deferred Home
        let cfg = MappingConfig::parse(r#"{"version":5,"mode_chord":["mode","select"],"control_center_chord":["mode","start"],"layers":{"base":{"mode":{"type":"home_recents","long_ms":500},"start":{"type":"home"},"select":{"type":"recents"},"a":{"type":"app_drawer"},"b":{"type":"control_center"}},"overlay":{"a":{"type":"app_drawer"}},"osk":{"a":{"type":"control_center"}},"navigation":{"a":{"type":"control_center"},"b":{"type":"app_drawer"},"mode":{"type":"home_recents","long_ms":500},"start":{"type":"home_recents","long_ms":500}}}}"#).unwrap();
        let mut e = MappingEngine::new(cfg);
        e.set_mode(InputMode::Normal, &mut out);
        out.clear();
        // Start quick tap emits Home (deferred tap)
        press(&mut e, Control::Start, &mut out);
        assert!(sem(&out).is_empty());
        release(&mut e, Control::Start, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::Home]);
        // Mode+Start (both orders) -> ControlCenter, suppresses Home/Recents
        for (a, b) in [
            (Control::Mode, Control::Start),
            (Control::Start, Control::Mode),
        ] {
            out.clear();
            press(&mut e, a, &mut out);
            press(&mut e, b, &mut out);
            assert_eq!(chords(&out), vec!["control_center"]);
            assert!(sem(&out).is_empty());
            out.clear();
            release(&mut e, b, &mut out);
            release(&mut e, a, &mut out);
            e.tick(Duration::from_millis(1000), &mut out);
            assert!(sem(&out).is_empty());
        }
        // Mode+Select still mode toggle, not control_center
        out.clear();
        press(&mut e, Control::Mode, &mut out);
        press(&mut e, Control::Select, &mut out);
        assert_eq!(chords(&out), vec!["mode"]);
        out.clear();
        release(&mut e, Control::Select, &mut out);
        release(&mut e, Control::Mode, &mut out);
        e.tick(Duration::from_millis(1000), &mut out);
        // actions base/nav/osk
        out.clear();
        press(&mut e, Control::A, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::AppDrawer]);
        release(&mut e, Control::A, &mut out);
        out.clear();
        press(&mut e, Control::B, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::ControlCenter]);
        release(&mut e, Control::B, &mut out);
        e.set_mode(InputMode::Navigation, &mut out);
        out.clear();
        press(&mut e, Control::A, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::ControlCenter]);
        release(&mut e, Control::A, &mut out);
        out.clear();
        press(&mut e, Control::B, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::AppDrawer]);
        release(&mut e, Control::B, &mut out);
        // navigation chord works
        out.clear();
        press(&mut e, Control::Mode, &mut out);
        press(&mut e, Control::Start, &mut out);
        assert_eq!(chords(&out), vec!["control_center"]);
        release(&mut e, Control::Start, &mut out);
        release(&mut e, Control::Mode, &mut out);
        e.set_mode(InputMode::Osk, &mut out);
        out.clear();
        press(&mut e, Control::A, &mut out);
        assert_eq!(sem(&out), vec![SemanticAction::ControlCenter]);
        release(&mut e, Control::A, &mut out);
    }
    #[test]
    fn quick_release_and_reset_device_cover_deferred_chord_controls() {
        let cfg = MappingConfig::parse(r#"{"version":5,"mode_chord":["mode","select"],"control_center_chord":["mode","start"],"layers":{"base":{"mode":{"type":"home_recents","long_ms":500},"select":{"type":"key","key":"KEY_SPACE","behavior":"hold"},"start":{"type":"chord","keys":["KEY_LEFTCTRL","KEY_A"]}},"overlay":{},"osk":{}}}"#).unwrap();
        let mut e = MappingEngine::new(cfg);
        let mut out = Vec::new();
        e.set_mode(InputMode::Normal, &mut out);
        press(&mut e, Control::Select, &mut out);
        assert!(out.is_empty());
        release(&mut e, Control::Select, &mut out);
        assert_eq!(
            outs(&out),
            vec![OutputAction::Key(57, true), OutputAction::Key(57, false)]
        );
        out.clear();
        press(&mut e, Control::Start, &mut out);
        release(&mut e, Control::Start, &mut out);
        assert_eq!(
            outs(&out),
            vec![
                OutputAction::Key(29, true),
                OutputAction::Key(30, true),
                OutputAction::Key(29, false),
                OutputAction::Key(30, false)
            ]
        );
        // reset during pending and after commit
        let mut e = engine(InputMode::Normal);
        out.clear();
        press(&mut e, Control::Mode, &mut out);
        e.reset_device(0, &mut out);
        assert!(!e.needs_tick());
        e.tick(Duration::from_millis(1000), &mut out);
        assert!(sem(&out).is_empty());
        out.clear();
        press(&mut e, Control::Select, &mut out);
        e.tick(Duration::from_millis(300), &mut out);
        out.clear();
        e.reset_device(0, &mut out);
        out.clear();
        e.tick(Duration::from_millis(1000), &mut out);
        assert!(out.is_empty());
        // multiple devices refcount/unplug
        let cfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{"a":{"type":"key","key":"KEY_A","behavior":"hold"}},"overlay":{},"osk":{}}}"#).unwrap();
        let mut e = MappingEngine::new(cfg);
        e.set_mode(InputMode::Normal, &mut out);
        out.clear();
        e.on_control(1, Control::A, true, &mut out);
        e.on_control(2, Control::A, true, &mut out);
        out.clear();
        e.reset_device(1, &mut out);
        assert!(outs(&out).is_empty());
        e.reset_device(2, &mut out);
        assert_eq!(outs(&out), vec![OutputAction::Key(30, false)]);
        // latched names vocabulary
        let cfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{"a":{"type":"key","key":"KEY_LEFTCTRL","behavior":"latch"},"b":{"type":"key","key":"KEY_LEFTSHIFT","behavior":"latch"},"x":{"type":"key","key":"KEY_LEFTALT","behavior":"latch"}},"overlay":{},"osk":{}}}"#).unwrap();
        let mut e = MappingEngine::new(cfg);
        e.set_mode(InputMode::Normal, &mut out);
        out.clear();
        press(&mut e, Control::A, &mut out);
        press(&mut e, Control::B, &mut out);
        press(&mut e, Control::X, &mut out);
        assert_eq!(e.latched_names(), vec!["alt", "ctrl", "shift"]);
        e.set_mode(InputMode::Navigation, &mut out);
        assert!(e.latched_names().is_empty());
    }
}
