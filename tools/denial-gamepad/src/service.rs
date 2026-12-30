// Core service: declaration registry, focus snapshot, layer/target selection, foreground
// passthrough policy, and effect emission. Pure (no I/O) so it is fully unit-testable.
use crate::config::{AppMode, ChordAction, Control, MappingConfig};
use crate::mapping::{Axis, EngineEvent, InputMode, MappingEngine, OutputAction};
use crate::protocol::{Capability, FocusSnapshot, Role, SemanticAction, ShellSurface};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declaration {
    pub conn_id: u64,
    pub uid: u32,
    pub pid: u32,
    pub app: String,
    pub role: Role,
    pub capabilities: BTreeSet<Capability>,
}
impl Declaration {
    pub fn has(&self, cap: Capability) -> bool {
        self.capabilities.contains(&cap)
    }
}
const RUMBLE_MS: u16 = 80;
const MODE_CHORD_WINDOW: std::time::Duration = std::time::Duration::from_millis(300);
#[derive(Clone, Copy, Debug)]
struct RawChordPending {
    device: u64,
    control: Control,
    remaining: std::time::Duration,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Output(OutputAction),
    /// Short haptic cue on mode switches (manual chord toggle / auto passthrough transitions).
    Rumble {
        duration_ms: u16,
    },
    SendEvent {
        conn_id: u64,
        action: SemanticAction,
        surface: Option<ShellSurface>,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    DisplayOff,
    Locked,
    Passthrough,
    Normal,
    Osk,
    Navigation,
}
impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::DisplayOff => "display-off",
            Phase::Locked => "locked",
            Phase::Passthrough => "passthrough",
            Phase::Normal => "normal",
            Phase::Osk => "osk",
            Phase::Navigation => "navigation",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetInfo {
    Shell { conn_id: u64, surface: ShellSurface },
    Client { conn_id: u64, pid: u32 },
}
impl TargetInfo {
    pub fn describe(&self) -> String {
        match self {
            TargetInfo::Shell { conn_id, surface } => {
                format!("shell {} (conn {conn_id})", surface.as_str())
            }
            TargetInfo::Client { conn_id, pid } => format!("client pid {pid} (conn {conn_id})"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServiceStatus {
    pub phase: Phase,
    pub mode: InputMode,
    pub target: Option<TargetInfo>,
    pub grab: bool,
    pub passthrough: bool,
    pub locked: bool,
    pub display_on: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeclareOutcome {
    /// Old connections superseded by this declaration; runtime should notify and close them.
    pub superseded: Vec<u64>,
}
pub struct GamepadService {
    config: MappingConfig,
    engine: MappingEngine,
    focus: FocusSnapshot,
    display_on: bool,
    declarations: BTreeMap<u64, Declaration>,
    holder_pid: Option<u32>,
    holder_held: bool,
    runtime_overrides: BTreeMap<String, AppMode>,
    raw_chord_pending: Option<RawChordPending>,
    status: ServiceStatus,
}
impl GamepadService {
    pub fn new(config: MappingConfig) -> GamepadService {
        let engine = MappingEngine::new(config.clone());
        let mut svc = GamepadService {
            config,
            engine,
            focus: FocusSnapshot::default(),
            display_on: true,
            declarations: BTreeMap::new(),
            holder_pid: None,
            holder_held: false,
            runtime_overrides: BTreeMap::new(),
            raw_chord_pending: None,
            status: ServiceStatus {
                phase: Phase::Normal,
                mode: InputMode::Inactive,
                target: None,
                grab: true,
                passthrough: false,
                locked: false,
                display_on: true,
            },
        };
        let mut effects = Vec::new();
        svc.recompute(&mut effects);
        svc
    }
    pub fn status(&self) -> &ServiceStatus {
        &self.status
    }
    fn shell_conn(&self) -> Option<u64> {
        self.declarations
            .values()
            .filter(|d| d.role == Role::Shell)
            .map(|d| d.conn_id)
            .max()
    }
    fn client_decl_for_pid(&self, pid: u32) -> Option<&Declaration> {
        self.declarations
            .values()
            .find(|d| d.role == Role::Ui && d.pid == pid)
    }
    /// The focused client pid only when it is non-aware (eligible for foreground holder scan).
    pub fn holder_scan_pid(&self) -> Option<u32> {
        if self.focus.locked || !self.display_on || self.focus.shell_surface != ShellSurface::None {
            return None;
        }
        let client = self.focus.client.as_ref()?;
        if self.client_decl_for_pid(client.pid).is_some() {
            None
        } else {
            Some(client.pid)
        }
    }
    fn focused_app_id(&self) -> Option<&str> {
        if self.focus.shell_surface != ShellSurface::None {
            return None;
        }
        let client = self.focus.client.as_ref()?;
        client.app_id.as_deref().filter(|s| !s.is_empty())
    }
    /// Effective per-app override: session chord override first, then persisted config value.
    fn effective_override(&self, app_id: &str) -> Option<AppMode> {
        self.runtime_overrides
            .get(app_id)
            .copied()
            .or_else(|| self.config.app_overrides.get(app_id).copied())
    }
    fn toggle_focused_app_override(&mut self, effects: &mut Vec<Effect>) {
        let Some(app) = self.focused_app_id().map(str::to_string) else {
            return;
        };
        let next = if self.status.passthrough {
            AppMode::Mk
        } else {
            AppMode::Passthrough
        };
        self.runtime_overrides.insert(app, next);
        self.raw_chord_pending = None;
        self.recompute(effects);
    }
    fn emit_control_center(&mut self, effects: &mut Vec<Effect>) {
        let action = SemanticAction::ControlCenter;
        if let Some((conn_id, surface)) = self.route_semantic(&action) {
            effects.push(Effect::SendEvent {
                conn_id,
                action,
                surface,
            });
            effects.push(Effect::Rumble {
                duration_ms: RUMBLE_MS,
            });
        }
    }
    fn build_status(&self) -> ServiceStatus {
        let locked = self.focus.locked;
        let display_on = self.display_on;
        let phase;
        let mode;
        let target;
        let grab;
        let passthrough;
        if !self.display_on {
            phase = Phase::DisplayOff;
            mode = InputMode::Inactive;
            target = None;
            grab = false;
            passthrough = false;
        } else if self.focus.locked {
            phase = Phase::Locked;
            mode = InputMode::Inactive;
            target = None;
            grab = true;
            passthrough = false;
        } else if self.focus.shell_surface != ShellSurface::None {
            let surface = self.focus.shell_surface;
            phase = if surface == ShellSurface::Osk {
                Phase::Osk
            } else {
                Phase::Navigation
            };
            mode = if surface == ShellSurface::Osk {
                InputMode::Osk
            } else {
                InputMode::Navigation
            };
            target = self
                .shell_conn()
                .map(|conn_id| TargetInfo::Shell { conn_id, surface });
            grab = true;
            passthrough = false;
        } else if let Some(client) = &self.focus.client {
            let app_override = client
                .app_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .and_then(|app| self.effective_override(app));
            if app_override == Some(AppMode::Mk) {
                // Per-app override forces standard m/k and supersedes aware declarations and
                // auto foreground-holder passthrough for this app.
                phase = Phase::Normal;
                mode = InputMode::Normal;
                target = None;
                grab = false;
                passthrough = false;
            } else if app_override == Some(AppMode::Passthrough) {
                phase = Phase::Passthrough;
                mode = InputMode::Inactive;
                target = None;
                grab = false;
                passthrough = true;
            } else if let Some(decl) = self.client_decl_for_pid(client.pid) {
                phase = Phase::Navigation;
                mode = InputMode::Navigation;
                target = Some(TargetInfo::Client {
                    conn_id: decl.conn_id,
                    pid: client.pid,
                });
                grab = true;
                passthrough = false;
            } else if self.holder_pid == Some(client.pid) && self.holder_held {
                phase = Phase::Passthrough;
                mode = InputMode::Inactive;
                target = None;
                grab = false;
                passthrough = true;
            } else {
                phase = Phase::Normal;
                mode = InputMode::Normal;
                target = None;
                // Normal m/k leaves evdev ungrab so a focused non-aware app can open the
                // gamepad (holder detection needs its fd); the service still reads evdev
                // ungrabbed and routes m/k until a foreground holder triggers passthrough.
                grab = false;
                passthrough = false;
            }
        } else {
            phase = Phase::Normal;
            mode = InputMode::Normal;
            target = None;
            grab = false;
            passthrough = false;
        }
        ServiceStatus {
            phase,
            mode,
            target,
            grab,
            passthrough,
            locked,
            display_on,
        }
    }
    fn target_changed(prev: &ServiceStatus, next: &ServiceStatus) -> bool {
        prev.target != next.target
    }
    /// Handle engine events, including a completed mode chord (ModeToggle) which toggles the
    /// manual m/k <-> passthrough override and recomputes (emitting a rumble cue on the change).
    fn handle_engine_events(&mut self, events: Vec<EngineEvent>, effects: &mut Vec<Effect>) {
        for ev in events {
            match ev {
                EngineEvent::Output(o) => effects.push(Effect::Output(o)),
                EngineEvent::Semantic(action) => {
                    if let Some((conn_id, surface)) = self.route_semantic(&action) {
                        effects.push(Effect::SendEvent {
                            conn_id,
                            action,
                            surface,
                        });
                    }
                }
                EngineEvent::ModeToggle => {
                    self.toggle_focused_app_override(effects);
                }
                EngineEvent::ControlCenter => {
                    self.emit_control_center(effects);
                }
            }
        }
    }
    fn route_semantic(&self, action: &SemanticAction) -> Option<(u64, Option<ShellSurface>)> {
        let cap = action.capability();
        if action.is_system_action() {
            let conn_id = self.shell_conn()?;
            let decl = self.declarations.get(&conn_id)?;
            if !decl.has(cap) {
                return None;
            }
            let surface = if self.focus.shell_surface != ShellSurface::None {
                Some(self.focus.shell_surface)
            } else {
                None
            };
            return Some((conn_id, surface));
        }
        match &self.status.target {
            Some(TargetInfo::Shell { conn_id, surface }) => {
                let decl = self.declarations.get(conn_id)?;
                if !decl.has(cap) {
                    return None;
                }
                Some((*conn_id, Some(*surface)))
            }
            Some(TargetInfo::Client { conn_id, .. }) => {
                let decl = self.declarations.get(conn_id)?;
                if !decl.has(cap) {
                    return None;
                }
                Some((*conn_id, None))
            }
            None => None,
        }
    }
    fn recompute(&mut self, effects: &mut Vec<Effect>) {
        let prev = self.status.clone();
        let next = self.build_status();
        let mut engine_events = Vec::new();
        if next.mode != self.engine.mode() {
            self.engine.set_mode(next.mode, &mut engine_events);
        } else if next.mode != InputMode::Inactive && Self::target_changed(&prev, &next) {
            self.engine.reset_input_state(&mut engine_events);
        }
        let prev_passthrough = prev.passthrough;
        let next_passthrough = next.passthrough;
        if next.phase != Phase::Passthrough {
            self.raw_chord_pending = None;
        }
        self.status = next;
        self.handle_engine_events(engine_events, effects);
        if prev.display_on
            && !prev.locked
            && prev_passthrough != next_passthrough
            && self.status.display_on
            && !self.status.locked
        {
            effects.push(Effect::Rumble {
                duration_ms: RUMBLE_MS,
            });
        }
    }
    pub fn set_focus(&mut self, snapshot: FocusSnapshot, effects: &mut Vec<Effect>) {
        if self.focus == snapshot {
            return;
        }
        // Holder observation belongs to a specific non-aware foreground pid; drop it when the
        // non-aware foreground pid changes (runtime rescans immediately).
        let old_scan = self.holder_scan_pid();
        self.focus = snapshot;
        self.raw_chord_pending = None;
        let new_scan = self.holder_scan_pid();
        if old_scan != new_scan {
            self.holder_pid = None;
            self.holder_held = false;
        }
        self.recompute(effects);
    }
    pub fn set_holder_held(&mut self, pid: u32, held: bool, effects: &mut Vec<Effect>) {
        if self.holder_scan_pid() != Some(pid) {
            return;
        }
        if self.holder_pid == Some(pid) && self.holder_held == held {
            return;
        }
        self.holder_pid = Some(pid);
        self.holder_held = held;
        self.recompute(effects);
    }
    pub fn set_display(&mut self, on: bool, effects: &mut Vec<Effect>) {
        if self.display_on == on {
            return;
        }
        self.display_on = on;
        self.recompute(effects);
    }
    pub fn declare(
        &mut self,
        decl: Declaration,
        effects: &mut Vec<Effect>,
    ) -> Result<DeclareOutcome, String> {
        if self.declarations.contains_key(&decl.conn_id) {
            return Err("connection already declared".to_string());
        }
        if decl.role != Role::Status && decl.capabilities.is_empty() {
            return Err("capabilities must not be empty".to_string());
        }
        if decl.role == Role::Status && !decl.capabilities.is_empty() {
            return Err("status role takes no capabilities".to_string());
        }
        // Status observers are read-only and never supersede anything (multiple status clients
        // and a status client sharing the shell's pid are allowed). UI declarations supersede
        // the same process's previous UI declaration; a new shell declaration supersedes old
        // shell connections.
        let mut superseded = Vec::new();
        let ids: Vec<u64> = if decl.role == Role::Status {
            Vec::new()
        } else {
            self.declarations
                .values()
                .filter(|d| {
                    d.role == decl.role
                        && ((d.uid == decl.uid && d.pid == decl.pid) || d.role == Role::Shell)
                })
                .map(|d| d.conn_id)
                .collect()
        };
        for id in ids {
            self.declarations.remove(&id);
            superseded.push(id);
        }
        self.declarations.insert(decl.conn_id, decl);
        self.recompute(effects);
        Ok(DeclareOutcome { superseded })
    }
    pub fn disconnect(&mut self, conn_id: u64, effects: &mut Vec<Effect>) {
        if self.declarations.remove(&conn_id).is_some() {
            self.recompute(effects);
        }
    }
    pub fn set_config(&mut self, config: MappingConfig, effects: &mut Vec<Effect>) {
        if self.config == config {
            return;
        }
        self.config = config.clone();
        // Any gamepad.json reload (for example a Settings save that edits/clears app_overrides)
        // drops session chord overrides so persisted config becomes authoritative again.
        self.runtime_overrides.clear();
        self.raw_chord_pending = None;
        let mut events = Vec::new();
        self.engine.set_config(config, &mut events);
        self.handle_engine_events(events, effects);
        self.recompute(effects);
    }
    fn observe_raw_mode_chord(
        &mut self,
        device: u64,
        control: Control,
        pressed: bool,
        effects: &mut Vec<Effect>,
    ) {
        if !self.config.is_chord_control(control) {
            return;
        }
        if pressed {
            if let Some(p) = self.raw_chord_pending {
                if p.control != control {
                    if let Some(kind) = self.config.chord_action_for_pair(p.control, control) {
                        self.raw_chord_pending = None;
                        match kind {
                            ChordAction::ModeToggle => self.toggle_focused_app_override(effects),
                            ChordAction::ControlCenter => self.emit_control_center(effects),
                        }
                    }
                }
                return;
            }
            self.raw_chord_pending = Some(RawChordPending {
                device,
                control,
                remaining: MODE_CHORD_WINDOW,
            });
        } else if self
            .raw_chord_pending
            .as_ref()
            .is_some_and(|p| p.control == control)
        {
            self.raw_chord_pending = None;
        }
    }
    pub fn on_control(
        &mut self,
        device: u64,
        control: Control,
        pressed: bool,
        effects: &mut Vec<Effect>,
    ) {
        if self.status.phase == Phase::Locked || self.status.phase == Phase::DisplayOff {
            return;
        }
        if self.status.phase == Phase::Passthrough {
            // Engine is inactive in passthrough; observe raw controls solely for the configured
            // mode chord so the user can toggle back to m/k while the app still gets the device.
            self.observe_raw_mode_chord(device, control, pressed, effects);
            return;
        }
        let mut events = Vec::new();
        self.engine
            .on_control(device, control, pressed, &mut events);
        self.handle_engine_events(events, effects);
    }
    pub fn on_axis(&mut self, device: u64, axis: Axis, value: f32, effects: &mut Vec<Effect>) {
        let mut events = Vec::new();
        self.engine.on_axis(device, axis, value, &mut events);
        self.handle_engine_events(events, effects);
    }
    pub fn reset_device(&mut self, device: u64, effects: &mut Vec<Effect>) {
        if self
            .raw_chord_pending
            .as_ref()
            .is_some_and(|p| p.device == device)
        {
            self.raw_chord_pending = None;
        }
        let mut events = Vec::new();
        self.engine.reset_device(device, &mut events);
        self.handle_engine_events(events, effects);
    }
    pub fn tick(&mut self, dt: std::time::Duration, effects: &mut Vec<Effect>) {
        if let Some(p) = self.raw_chord_pending.as_mut() {
            if p.remaining <= dt {
                self.raw_chord_pending = None;
            } else {
                p.remaining -= dt;
            }
        }
        let mut events = Vec::new();
        self.engine.tick(dt, &mut events);
        self.handle_engine_events(events, effects);
    }
    pub fn needs_tick(&self) -> bool {
        self.engine.needs_tick() || self.raw_chord_pending.is_some()
    }
    /// Read-only status observer connections (`role:"status"`).
    pub fn status_conns(&self) -> Vec<u64> {
        self.declarations
            .values()
            .filter(|d| d.role == Role::Status)
            .map(|d| d.conn_id)
            .collect()
    }
    /// Status-bar state-file mode: `passthrough`, `aware` (foreground gamepad-aware UI), or
    /// `mk` (standard mouse/keyboard mapping; also locked/display-off idle states).
    pub fn state_mode(&self) -> &'static str {
        match self.status.phase {
            Phase::Passthrough => "passthrough",
            Phase::Osk | Phase::Navigation => "aware",
            Phase::Normal | Phase::Locked | Phase::DisplayOff => "mk",
        }
    }
    /// Latched key names for the state file; only meaningful while in standard `mk` mode.
    pub fn latched_names(&self) -> Vec<&'static str> {
        if self.status.phase == Phase::Normal {
            self.engine.latched_names()
        } else {
            Vec::new()
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mapping::Axis as MAxis;
    use crate::protocol::{FocusAction, NavVerb};
    use std::time::Duration;
    fn shell(conn: u64, caps: &[Capability]) -> Declaration {
        Declaration {
            conn_id: conn,
            uid: 1000,
            pid: 5000,
            app: "denial-shell".into(),
            role: Role::Shell,
            capabilities: caps.iter().copied().collect(),
        }
    }
    fn shell_all(conn: u64) -> Declaration {
        shell(conn, Capability::ALL)
    }
    fn status_decl(conn: u64) -> Declaration {
        Declaration {
            conn_id: conn,
            uid: 1000,
            pid: 6000,
            app: "status".into(),
            role: Role::Status,
            capabilities: BTreeSet::new(),
        }
    }
    fn ui(conn: u64, pid: u32) -> Declaration {
        Declaration {
            conn_id: conn,
            uid: 1000,
            pid,
            app: format!("app-{pid}"),
            role: Role::Ui,
            capabilities: [Capability::Focus].into_iter().collect(),
        }
    }
    fn client(pid: u32) -> FocusSnapshot {
        FocusSnapshot {
            locked: false,
            shell_surface: ShellSurface::None,
            client: Some(crate::protocol::FocusedClient {
                pid,
                window_id: "2".into(),
                app_id: None,
            }),
        }
    }
    fn client_app(pid: u32, app: &str) -> FocusSnapshot {
        let mut s = client(pid);
        s.client.as_mut().unwrap().app_id = Some(app.to_string());
        s
    }
    fn surf(surface: ShellSurface) -> FocusSnapshot {
        FocusSnapshot {
            locked: false,
            shell_surface: surface,
            client: None,
        }
    }
    fn sends(fx: &[Effect]) -> Vec<(u64, SemanticAction, Option<ShellSurface>)> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::SendEvent {
                    conn_id,
                    action,
                    surface,
                } => Some((*conn_id, action.clone(), *surface)),
                _ => None,
            })
            .collect()
    }
    fn rumbles(fx: &[Effect]) -> usize {
        fx.iter()
            .filter(|e| matches!(e, Effect::Rumble { .. }))
            .count()
    }
    fn inputs(fx: &[Effect]) -> Vec<&OutputAction> {
        fx.iter()
            .filter_map(|e| match e {
                Effect::Output(o) => Some(o),
                _ => None,
            })
            .collect()
    }
    fn ready() -> (GamepadService, Vec<Effect>) {
        let mut svc = GamepadService::new(MappingConfig::default());
        let mut fx = Vec::new();
        svc.declare(shell_all(10), &mut fx).unwrap();
        (svc, fx)
    }
    fn mkcfg(extra: &str) -> MappingConfig {
        MappingConfig::parse(&format!(r#"{{"version":5,"layers":{{"base":{{}},"overlay":{{}},"osk":{{}},"navigation":{{}}}}{extra}}}"#)).unwrap()
    }
    #[test]
    fn normal_mk_and_shell_routing_and_capability_filter() {
        let (mut svc, mut fx) = ready();
        let st = svc.status();
        assert_eq!(
            (
                st.phase,
                st.mode,
                st.grab,
                st.passthrough,
                st.display_on,
                st.locked
            ),
            (Phase::Normal, InputMode::Normal, false, false, true, false)
        );
        svc.set_focus(client(1234), &mut fx);
        assert_eq!(svc.holder_scan_pid(), Some(1234));
        fx.clear();
        svc.on_control(1, Control::A, true, &mut fx);
        assert_eq!(inputs(&fx), vec![&OutputAction::Key(37, true)]);
        fx.clear();
        svc.on_control(1, Control::L3, true, &mut fx);
        assert_eq!(sends(&fx), vec![(10, SemanticAction::OskToggle, None)]);
        for c in [
            Control::DpadLeft,
            Control::DpadRight,
            Control::DpadUp,
            Control::DpadDown,
            Control::A,
            Control::B,
            Control::X,
            Control::Y,
            Control::Lb,
            Control::Rb,
            Control::R3,
        ] {
            svc.on_control(1, c, true, &mut fx);
            svc.on_control(1, c, false, &mut fx);
        }
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        assert_eq!(sends(&fx), vec![(10, SemanticAction::Home, None)]);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.tick(Duration::from_millis(800), &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        assert_eq!(sends(&fx), vec![(10, SemanticAction::Recents, None)]);
        let mut svc2 = GamepadService::new(MappingConfig::default());
        let mut fx2 = Vec::new();
        svc2.declare(shell(11, &[Capability::Focus]), &mut fx2)
            .unwrap();
        fx2.clear();
        svc2.on_control(1, Control::L3, true, &mut fx2);
        assert!(sends(&fx2).is_empty());
    }
    #[test]
    fn shell_surfaces_and_focus_targets() {
        let (mut svc, mut fx) = ready();
        for (surface, phase, mode, tag) in [
            (ShellSurface::Osk, Phase::Osk, InputMode::Osk, "osk"),
            (
                ShellSurface::Home,
                Phase::Navigation,
                InputMode::Navigation,
                "home",
            ),
            (
                ShellSurface::Recents,
                Phase::Navigation,
                InputMode::Navigation,
                "recents",
            ),
        ] {
            svc.set_focus(surf(surface), &mut fx);
            let st = svc.status();
            assert_eq!((st.phase, st.mode, st.grab), (phase, mode, true));
            fx.clear();
            svc.on_control(1, Control::L3, true, &mut fx);
            assert_eq!(
                sends(&fx),
                vec![(10, SemanticAction::OskToggle, Some(surface))],
                "{tag}"
            );
            fx.clear();
            svc.on_control(1, Control::DpadRight, true, &mut fx);
            let act = sends(&fx);
            assert_eq!(act[0].0, 10);
            assert_eq!(act[0].2, Some(surface));
            svc.on_control(1, Control::DpadRight, false, &mut fx);
        }
        // declared focused client -> Navigation target
        let (mut svc, mut fx) = ready();
        svc.declare(ui(11, 1234), &mut fx).unwrap();
        svc.set_focus(client(1234), &mut fx);
        assert_eq!(svc.status().phase, Phase::Navigation);
        fx.clear();
        svc.on_control(1, Control::DpadUp, true, &mut fx);
        assert_eq!(
            sends(&fx),
            vec![(11, SemanticAction::Focus(FocusAction::Up), None)]
        );
        // undeclared capability filter
        let (mut svc, mut fx) = ready();
        let mut d = ui(11, 1234);
        d.capabilities = [Capability::OskToggle].into_iter().collect();
        svc.declare(d, &mut fx).unwrap();
        svc.set_focus(client(1234), &mut fx);
        fx.clear();
        svc.on_control(1, Control::DpadDown, true, &mut fx);
        assert!(sends(&fx).is_empty());
        // background declaration never receives
        let (mut svc, mut fx) = ready();
        svc.declare(ui(12, 9999), &mut fx).unwrap();
        svc.set_focus(client(1234), &mut fx);
        fx.clear();
        svc.on_control(1, Control::DpadDown, true, &mut fx);
        assert!(sends(&fx).is_empty());
        // supersede same pid + disconnect fallback
        let (mut svc, mut fx) = ready();
        svc.declare(ui(11, 1234), &mut fx).unwrap();
        let out = svc.declare(ui(12, 1234), &mut fx).unwrap();
        assert_eq!(out.superseded, vec![11]);
        svc.set_focus(client(1234), &mut fx);
        fx.clear();
        svc.disconnect(12, &mut fx);
        svc.on_control(1, Control::DpadUp, true, &mut fx);
        assert!(sends(&fx).is_empty());
    }
    #[test]
    fn holder_override_locked_and_display_policies() {
        let (mut svc, mut fx) = ready();
        svc.declare(ui(12, 9999), &mut fx).unwrap();
        svc.set_focus(client(1234), &mut fx);
        fx.clear();
        svc.set_holder_held(1234, true, &mut fx);
        let st = svc.status();
        assert_eq!(
            (st.phase, st.grab, st.passthrough),
            (Phase::Passthrough, false, true)
        );
        assert_eq!(rumbles(&fx), 1);
        fx.clear();
        svc.on_control(1, Control::A, true, &mut fx);
        assert!(inputs(&fx).is_empty());
        svc.set_holder_held(1234, false, &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        assert_eq!(rumbles(&fx), 1);
        // aware foreground wins; focus change clears holder
        let (mut svc, mut fx) = ready();
        svc.declare(ui(11, 1234), &mut fx).unwrap();
        svc.set_focus(client(1234), &mut fx);
        assert_eq!(svc.holder_scan_pid(), None);
        svc.set_holder_held(1234, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Navigation);
        assert!(svc.status().grab);
        svc.set_focus(client(777), &mut fx);
        assert_eq!(
            (svc.status().phase, svc.holder_scan_pid()),
            (Phase::Normal, Some(777))
        );
        // locked releases keys, keeps grab, ignores input; display off releases grab
        let (mut svc, mut fx) = ready();
        svc.set_focus(client(555), &mut fx);
        svc.on_control(1, Control::A, true, &mut fx);
        fx.clear();
        let mut locked = client(555);
        locked.locked = true;
        svc.set_focus(locked, &mut fx);
        assert_eq!(inputs(&fx), vec![&OutputAction::Key(37, false)]);
        let st = svc.status();
        assert_eq!((st.phase, st.grab), (Phase::Locked, true));
        fx.clear();
        svc.on_control(1, Control::L3, true, &mut fx);
        assert!(sends(&fx).is_empty());
        svc.set_display(false, &mut fx);
        assert_eq!(
            (svc.status().phase, svc.status().grab),
            (Phase::DisplayOff, false)
        );
        svc.set_focus(client(555), &mut fx);
        assert_eq!(svc.status().phase, Phase::DisplayOff);
        svc.set_display(true, &mut fx);
        assert_eq!(
            (svc.status().phase, svc.status().grab),
            (Phase::Normal, false)
        );
        let mut locked_osk = surf(ShellSurface::Osk);
        locked_osk.locked = true;
        svc.set_focus(locked_osk, &mut fx);
        fx.clear();
        svc.on_control(1, Control::DpadLeft, true, &mut fx);
        assert!(sends(&fx).is_empty());
    }
    #[test]
    fn state_mode_observers_and_config_reload() {
        let (mut svc, mut fx) = ready();
        svc.set_focus(client(1234), &mut fx);
        assert_eq!(svc.state_mode(), "mk");
        assert!(svc.latched_names().is_empty());
        svc.set_holder_held(1234, true, &mut fx);
        assert_eq!(svc.state_mode(), "passthrough");
        assert_eq!(svc.status_conns(), Vec::<u64>::new());
        // status observers: read-only, coexist with shell same pid, never supersede
        let (mut svc, mut fx) = ready();
        svc.declare(status_decl(20), &mut fx).unwrap();
        svc.declare(status_decl(21), &mut fx).unwrap();
        let o = svc.declare(status_decl(22), &mut fx).unwrap();
        assert!(o.superseded.is_empty());
        assert_eq!(svc.status_conns(), vec![20, 21, 22]);
        let mut bad = status_decl(23);
        bad.capabilities.insert(Capability::Focus);
        assert!(svc.declare(bad, &mut fx).is_err());
        svc.disconnect(21, &mut fx);
        assert_eq!(svc.status_conns(), vec![20, 22]);
        // config hot swap releases outputs and changes mapping
        let (mut svc, mut fx) = ready();
        svc.set_focus(client(1234), &mut fx);
        svc.on_control(1, Control::A, true, &mut fx);
        fx.clear();
        let newcfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{"a":{"type":"key","key":"KEY_Z"}},"overlay":{},"osk":{}}}"#).unwrap();
        svc.set_config(newcfg, &mut fx);
        assert_eq!(inputs(&fx), vec![&OutputAction::Key(37, false)]);
        fx.clear();
        svc.on_control(1, Control::A, true, &mut fx);
        assert_eq!(inputs(&fx), vec![&OutputAction::Key(44, true)]);
    }
    #[test]
    fn nav_input_and_axis_repeat_flow() {
        let (mut svc, mut fx) = ready();
        let cfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{"a":{"type":"nav_input","input":"select"}},"overlay":{},"osk":{},"navigation":{"a":{"type":"focus","input":"up"}}}}"#).unwrap();
        svc.set_config(cfg, &mut fx);
        svc.set_focus(surf(ShellSurface::Home), &mut fx);
        fx.clear();
        svc.on_control(1, Control::A, true, &mut fx);
        assert_eq!(sends(&fx)[0].1, SemanticAction::Focus(FocusAction::Up));
        fx.clear();
        svc.tick(Duration::from_millis(400), &mut fx);
        assert_eq!(sends(&fx)[0].1, SemanticAction::Focus(FocusAction::Up));
        // shell Home with nav_input action routed to shell declaration (surface home)
        let (mut svc, mut fx) = ready();
        let cfg = MappingConfig::parse(r#"{"version":2,"layers":{"base":{},"overlay":{},"osk":{},"navigation":{"a":{"type":"nav_input","input":"select"}}}}"#).unwrap();
        svc.set_config(cfg, &mut fx);
        svc.set_focus(surf(ShellSurface::Home), &mut fx);
        fx.clear();
        svc.on_control(1, Control::A, true, &mut fx);
        assert_eq!(
            sends(&fx),
            vec![(
                10,
                SemanticAction::NavInput(NavVerb::Select),
                Some(ShellSurface::Home)
            )]
        );
        // axis repeat flow through service (left stick focus up with repeat)
        let (mut svc, mut fx) = ready();
        svc.set_focus(surf(ShellSurface::Home), &mut fx);
        fx.clear();
        svc.on_axis(1, MAxis::LeftY, -0.8, &mut fx);
        assert_eq!(sends(&fx)[0].1, SemanticAction::Focus(FocusAction::Up));
        fx.clear();
        svc.tick(Duration::from_millis(400), &mut fx);
        assert_eq!(sends(&fx)[0].1, SemanticAction::Focus(FocusAction::Up));
    }
    #[test]
    fn per_app_overrides_shell_presence_and_reload() {
        let (mut svc, mut fx) = ready();
        // shell surface lacks focus client app_id: chord toggles nothing
        svc.set_focus(surf(ShellSurface::Home), &mut fx);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Select, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Navigation);
        assert_eq!(rumbles(&fx), 0);
        svc.on_control(1, Control::Select, false, &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        // app A chord -> passthrough only A
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Select, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        assert_eq!(rumbles(&fx), 1);
        assert!(sends(&fx).is_empty());
        svc.on_control(1, Control::Select, false, &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        fx.clear();
        svc.tick(Duration::from_millis(1000), &mut fx);
        assert!(sends(&fx).is_empty());
        // app B unaffected; switch back to A passthrough; raw chord toggles A to mk
        svc.set_focus(client_app(5678, "com.valvesoftware.Steam"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Select, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        assert_eq!(rumbles(&fx), 1);
        svc.on_control(1, Control::Select, false, &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        // persisted overrides: B mk beats holder; C auto holder works; A beats aware declaration
        let cfg = MappingConfig::parse(r#"{"version":4,"app_overrides":{"org.eden.Eden":"passthrough","com.valvesoftware.Steam":"mk"},"layers":{"base":{},"overlay":{},"osk":{}}}"#).unwrap();
        let mut svc = GamepadService::new(cfg);
        let mut fx = Vec::new();
        svc.declare(shell_all(10), &mut fx).unwrap();
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        svc.set_focus(client_app(5678, "com.valvesoftware.Steam"), &mut fx);
        svc.set_holder_held(5678, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        svc.set_focus(client_app(9012, "org.example.C"), &mut fx);
        svc.set_holder_held(9012, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        svc.set_holder_held(9012, false, &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        svc.declare(ui(11, 1234), &mut fx).unwrap();
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        // config reload clears session overrides
        svc.set_focus(client_app(5678, "com.valvesoftware.Steam"), &mut fx);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Select, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        svc.on_control(1, Control::Select, false, &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        let cfg2 = MappingConfig::parse(
            r#"{"version":4,"app_overrides":{},"layers":{"base":{},"overlay":{},"osk":{}}}"#,
        )
        .unwrap();
        svc.set_config(cfg2, &mut fx);
        svc.set_focus(client_app(5678, "com.valvesoftware.Steam"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Navigation);
        // auto holder passthrough raw chord -> mk override, reload -> auto again
        let mut svc = GamepadService::new(MappingConfig::default());
        let mut fx = Vec::new();
        svc.declare(shell_all(10), &mut fx).unwrap();
        svc.set_focus(client_app(9012, "org.example.Game"), &mut fx);
        svc.set_holder_held(9012, true, &mut fx);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Select, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        assert_eq!(rumbles(&fx), 1);
        svc.on_control(1, Control::Select, false, &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        svc.set_config(mkcfg(",\"app_overrides\":{}"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
    }
    #[test]
    fn control_center_chord_and_app_drawer_routing_all_phases() {
        let cfg = MappingConfig::parse(r#"{"version":5,"mode_chord":["mode","select"],"control_center_chord":["mode","start"],"layers":{"base":{"mode":{"type":"home_recents","long_ms":500},"start":{"type":"home"},"a":{"type":"app_drawer"},"b":{"type":"control_center"}},"overlay":{},"osk":{"a":{"type":"control_center"},"b":{"type":"app_drawer"}},"navigation":{"a":{"type":"control_center"},"b":{"type":"app_drawer"},"mode":{"type":"home_recents","long_ms":500},"start":{"type":"home_recents","long_ms":500}}}}"#).unwrap();
        let mut svc = GamepadService::new(cfg);
        let mut fx = Vec::new();
        svc.declare(shell_all(10), &mut fx).unwrap();
        let cc = SemanticAction::ControlCenter;
        let ad = SemanticAction::AppDrawer;
        let chord_cc =
            |svc: &mut GamepadService, fx: &mut Vec<Effect>, expected: Option<ShellSurface>| {
                fx.clear();
                svc.on_control(1, Control::Mode, true, fx);
                svc.on_control(1, Control::Start, true, fx);
                assert_eq!(sends(fx), vec![(10, cc.clone(), expected)]);
                assert_eq!(rumbles(fx), 1);
                svc.on_control(1, Control::Start, false, fx);
                svc.on_control(1, Control::Mode, false, fx);
                fx.clear();
                svc.tick(Duration::from_millis(1000), fx);
                assert!(sends(fx).is_empty());
            };
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        fx.clear();
        svc.on_control(1, Control::A, true, &mut fx);
        assert_eq!(sends(&fx), vec![(10, ad.clone(), None)]);
        svc.on_control(1, Control::A, false, &mut fx);
        fx.clear();
        svc.on_control(1, Control::B, true, &mut fx);
        assert_eq!(sends(&fx), vec![(10, cc.clone(), None)]);
        svc.on_control(1, Control::B, false, &mut fx);
        chord_cc(&mut svc, &mut fx, None);
        assert_eq!(svc.status().phase, Phase::Normal);
        for surface in [ShellSurface::Home, ShellSurface::Recents] {
            svc.set_focus(surf(surface), &mut fx);
            assert_eq!(svc.status().phase, Phase::Navigation);
            chord_cc(&mut svc, &mut fx, Some(surface));
            for (ctrl, act) in [(Control::A, cc.clone()), (Control::B, ad.clone())] {
                fx.clear();
                svc.on_control(1, ctrl, true, &mut fx);
                assert_eq!(sends(&fx), vec![(10, act, Some(surface))]);
                svc.on_control(1, ctrl, false, &mut fx);
            }
        }
        svc.set_focus(surf(ShellSurface::Osk), &mut fx);
        assert_eq!(svc.status().phase, Phase::Osk);
        chord_cc(&mut svc, &mut fx, Some(ShellSurface::Osk));
        fx.clear();
        svc.on_control(1, Control::A, true, &mut fx);
        assert_eq!(sends(&fx), vec![(10, cc.clone(), Some(ShellSurface::Osk))]);
        svc.on_control(1, Control::A, false, &mut fx);
        // aware Navigation
        svc.declare(ui(11, 1234), &mut fx).unwrap();
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Navigation);
        chord_cc(&mut svc, &mut fx, None);
        // auto passthrough raw chord both orders; phase remains passthrough
        svc.set_focus(client_app(5678, "com.valvesoftware.Steam"), &mut fx);
        svc.set_holder_held(5678, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        for (first, second) in [
            (Control::Mode, Control::Start),
            (Control::Start, Control::Mode),
        ] {
            fx.clear();
            svc.on_control(1, first, true, &mut fx);
            svc.on_control(1, second, true, &mut fx);
            assert_eq!(sends(&fx), vec![(10, cc.clone(), None)]);
            assert_eq!(rumbles(&fx), 1);
            assert_eq!(svc.status().phase, Phase::Passthrough);
            svc.on_control(1, second, false, &mut fx);
            svc.on_control(1, first, false, &mut fx);
            fx.clear();
            svc.tick(Duration::from_millis(1000), &mut fx);
            assert!(sends(&fx).is_empty());
        }
        // locked/display-off suppress
        let mut locked = client_app(5678, "com.valvesoftware.Steam");
        locked.locked = true;
        svc.set_focus(locked, &mut fx);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Start, true, &mut fx);
        assert!(sends(&fx).is_empty());
        assert_eq!(rumbles(&fx), 0);
        svc.on_control(1, Control::Start, false, &mut fx);
        svc.on_control(1, Control::Mode, false, &mut fx);
        svc.set_display(false, &mut fx);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.on_control(1, Control::Start, true, &mut fx);
        assert!(sends(&fx).is_empty());
        // missing capability drops event
        let mut svc2 = GamepadService::new(MappingConfig::default());
        let mut fx2 = Vec::new();
        svc2.declare(shell(20, &[Capability::Focus]), &mut fx2)
            .unwrap();
        svc2.set_focus(client_app(1, "org.example.X"), &mut fx2);
        fx2.clear();
        svc2.on_control(1, Control::Mode, true, &mut fx2);
        svc2.on_control(1, Control::Start, true, &mut fx2);
        assert!(sends(&fx2).is_empty());
        assert_eq!(rumbles(&fx2), 0);
    }
    #[test]
    fn custom_chord_and_raw_reset_device() {
        let cfg = MappingConfig::parse(r#"{"version":3,"mode_chord":["r3","select"],"layers":{"base":{"r3":{"type":"home"},"select":{"type":"recents"}},"overlay":{},"osk":{}}}"#).unwrap();
        let mut svc = GamepadService::new(cfg);
        let mut fx = Vec::new();
        svc.declare(shell_all(10), &mut fx).unwrap();
        svc.declare(ui(11, 1234), &mut fx).unwrap();
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Navigation);
        fx.clear();
        svc.on_control(1, Control::R3, true, &mut fx);
        svc.on_control(1, Control::Select, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Passthrough);
        assert_eq!(rumbles(&fx), 1);
        svc.on_control(1, Control::Select, false, &mut fx);
        svc.on_control(1, Control::R3, false, &mut fx);
        fx.clear();
        svc.tick(Duration::from_millis(1000), &mut fx);
        assert!(sends(&fx).is_empty());
        // raw reverse order toggles back to mk override
        fx.clear();
        svc.on_control(1, Control::Select, true, &mut fx);
        svc.on_control(1, Control::R3, true, &mut fx);
        assert_eq!(svc.status().phase, Phase::Normal);
        assert_eq!(rumbles(&fx), 1);
        svc.on_control(1, Control::R3, false, &mut fx);
        svc.on_control(1, Control::Select, false, &mut fx);
        let cfg2 = MappingConfig::parse(r#"{"version":4,"mode_chord":["r3","select"],"app_overrides":{},"layers":{"base":{"r3":{"type":"home"},"select":{"type":"recents"}},"overlay":{},"osk":{}}}"#).unwrap();
        svc.set_config(cfg2, &mut fx);
        svc.set_focus(client_app(1234, "org.eden.Eden"), &mut fx);
        assert_eq!(svc.status().phase, Phase::Navigation);
        // reset_device clears raw pending in passthrough
        svc.set_focus(client_app(5678, "org.example.Game"), &mut fx);
        svc.set_holder_held(5678, true, &mut fx);
        fx.clear();
        svc.on_control(1, Control::Mode, true, &mut fx);
        svc.reset_device(1, &mut fx);
        svc.on_control(2, Control::Start, true, &mut fx);
        assert!(sends(&fx).is_empty());
        assert_eq!(svc.status().phase, Phase::Passthrough);
        svc.on_control(2, Control::Start, false, &mut fx);
        svc.on_control(2, Control::Mode, true, &mut fx);
        svc.on_control(2, Control::Start, true, &mut fx);
        assert_eq!(sends(&fx), vec![(10, SemanticAction::ControlCenter, None)]);
    }
}
