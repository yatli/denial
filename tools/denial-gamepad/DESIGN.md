# Gamepad integration architecture for Denial (Revision 3, gamepad-aware model)

Status: 2026-12-28. Supersedes Revisions 1–2. No kernel changes are involved.
Local hardware reality: Lenovo Legion Tab / Y700 Gen 5 (TB323FU) + GameSir G9 (3537:1136).

## 1. What was wrong before

- `y700-gamepad-daemon` is **Y700/G9-specific hardware software** (G9 evdev/hidraw, USB role/ports,
  DSI/DPMS, helper interaction, holder exclusions). It is **not a generic daemon and must not be
  proposed for upstream inclusion**. Upstream material is only a Denial-side gamepad-aware
  service / focus contract (if Denial wants it).
- `denial-gamepad-bridge` polled `windows.get`, matched `org.denialwm.Settings`, selected
  contexts and translated OSK/Home/Recents/Settings actions. That is wrong: a middle layer must
  not judge the foreground program or provide per-app translations. The current bridge binary
  (`7de9b413…`) is obsolete under this design and must not receive new features.

## 2. Correct model

### 2.1 Gamepad-aware declaration

A foreground Denial program **declares itself gamepad-aware** through the Denial gamepad
service/input API. Only gamepad-aware programs receive gamepad events; each program uses its own
gamepad event handlers and focus model.

- Denial shell components (OSK, Home/app drawer, Recents) and Settings are gamepad-aware UIs:
  they declare/use the gamepad service and handle their own focus/navigation.
- OSK/Home/Recents/Settings do not rely on any external adapter translating inputs for them.
- Declaration is explicit and owned by the program/framework (not inferred from a PID, window
  title, app_id, or scanning the window list). A declaration ends when the program says so or
  its session/window goes away; only the active declaring program receives events.

### 2.2 Non-aware programs

A program that does **not** declare itself gamepad-aware is left alone:

- If it opens the gamepad device (G9 evdev or vendor hidraw holder), the hardware layer switches
  to **passthrough** and the program gets the raw controller (existing auto-switch/holder logic).
- If it does not open the gamepad, the hardware layer keeps **standard mouse/keyboard mapping**
  (existing `gamepad.json` / runtime mappings for ordinary desktop use).
- No window/app_id detection and no per-app translation are involved.

### 2.3 Where each concern lives

```
 G9 (Y700 hardware)
   |
   v
 y700-gamepad-daemon (root, local Y700-specific only)
   - evdev/hidraw discovery, uinput keyboard/mouse, mapping engine, deadzone, chord,
     auto-switch (holder -> passthrough), DPMS/screen state, state.json
   - if a gamepad-aware declaration is active: send NORMALIZED gamepad input (raw buttons/axes)
     to the Denial gamepad service; do not perform app-specific translation
   - otherwise if a non-aware program holds G9: passthrough
   - otherwise: standard m/k mapping (existing behavior)
   - no windows.get, no Settings/app_id special cases, no shell.keyboard/navigation translation
   |
   | normalized gamepad events + declaration routing
   v
 Denial gamepad service (Denial-side session/compositor service; upstream proposal + local prototype)
   - knows which gamepad-aware program is active/focused (explicit declaration)
   - delivers normalized gamepad events to that program's handlers
   - shell OSK/Home/Recents and Settings consume it through their own UI focus engines
 y700-gamepad-daemon is not upstream; only the Denial gamepad service / gamepad-aware
 declaration + focus/navigation contract is upstream material.
```

### 2.4 Denial gamepad service (to be designed/implemented on the Denial side)

- Owns the gamepad-aware declaration registry and active/focus arbitration.
- Delivers normalized gamepad events (button/axis ids, value, timestamps) to the active declaring
  program; no translation table for particular apps in the hardware daemon.
- Shell UI (Flutter) and Settings (gpui) implement their own focus navigation on top of the
  events: OSK key focus/candidates/repeat, Home/drawer grid, Recents row, Settings sidebar and
  Gamepad page hotspots/pickers. Shared focus semantics (wrap, initial focus, repeat, back)
  belong to the UI focus engines / shared contract, not to a daemon translator.
- Local prototype before upstream acceptance: a user-level Denial gamepad service implementing
  this registry/event transport between the Y700 hardware daemon and gamepad-aware Denial UIs
  (or equivalent in-process shell support). It must not inspect the window list or match app_ids.
- Upstream proposal (Denial community issue/RFC only, after validation; never linux-wireless/
  kernel lists): first-class gamepad-aware declaration + normalized gamepad input/focus routing
  in Denial. The Y700 daemon stays local.

## 3. Hardware daemon inputs/outputs

- Inputs: G9 evdev/hidraw, screen/DPMS, holder scan for auto-switch, runtime config (`gamepad.json`
  for standard mapping/tunables), gamepad-aware declaration state from Denial gamepad service.
- Outputs: normalized gamepad events to the gamepad service while a declaration is active;
  uinput keyboard/mouse for standard m/k fallback; passthrough (ungrabbed device) when a
  non-aware holder opens it; `state.json` for generic mode/latch consumers.
- Start/restore still respects `start_mode=mk`, auto-switch detect/release debounce, holder
  exclusion list; no per-surface knowledge.

## 4. Rules / invariants

- No `windows.get`/focused-window/app_id matching in any daemon or adapter for gamepad routing.
- No `denial-gamepad-bridge` translation of OSK/Home/Recents/Settings actions; delete/replace the
  obsolete bridge.
- Gamepad-aware UIs (shell OSK/Home/Recents, Settings) handle their own event handlers/focus.
- Non-aware app that opens G9 -> passthrough; non-aware app that does not -> standard m/k.
- No upstreaming of `y700-gamepad-daemon`; no kernel changes for gamepad integration.
- OSK toggle/dismiss happens through the Denial gamepad-aware UI itself, not via external
  translation.

## 5. Implementation plan (rewrite)

Phase A — design frozen (this document).
Phase B — Denial gamepad service prototype + declaration API:
- Define declaration/event protocol (active declarer, normalized gamepad events, focus/active
  edges). Decide transport (Denial control/session socket or shell plugin API); must not use
  windows.get/app_id heuristics.
- Make Settings and shell OSK/Home/Recents declare gamepad-aware and handle events with their own
  handlers/focus engines (adapt current navigation/repeat/accept/back semantics into each UI).
- Hardware daemon changes: expose normalized gamepad events for declared consumers; remove any
  remaining per-app concepts; keep holder auto-switch/passthrough and standard m/k fallback.
Phase C — deploy/verify matrix on tablet: OSK, Home/drawer, Recents, Settings, standard m/k,
auto-switch/passthrough, holder cases; remove obsolete bridge; rollback old daemon retained.
Phase D — upstream Denial community design/RFC for gamepad-aware service + focus/navigation
contract (only Denial community; no kernel mailing list).

## 6. Acceptance

- Foreground gamepad-aware program (OSK/Home/Recents/Settings) declares and handles its own
  events; no app_id/window scanning in hardware daemon or service.
- Non-aware program with G9 open -> passthrough; without G9 open -> standard m/k.
- No bridge translation process; obsolete `denial-gamepad-bridge` removed/disabled.
- Y700 daemon remains local and clearly hardware-specific; upstream proposal covers only the
  Denial gamepad-aware service/focus contract.

## 7. Revision 4 decisions (2026-12-28 review with user)

- **Q1 (declaration)**: system-level gamepad service in Denial owns focus routing; programs do
  NOT acquire/release. A program declares gamepad-awareness once (capability/registration);
  the system (compositor/shell focus) decides which focused surface receives events, like
  keyboard/mouse focus. (Option B.)
- **Q2 (granularity)**: NOT raw evdev events. Apply the user's settings before delivery —
  `swap_ab`, deadzone/axis calibration, mapping/actions from `gamepad.json` — and deliver
  configured semantic gamepad events/actions to the focused gamepad-aware program, which
  implements its own handlers for those semantic events. `gamepad.json`/Settings editor is the
  single mapping source; semantic actions (including focus/navigation) must be added to its
  schema/editor in the config-wiring phase.
- **Q3 (priority / focus)**: only the **foreground program** gets gamepad events, no matter the
  mode, exactly like keyboard/mouse events. Foreground gamepad-aware → configured semantic
  events; foreground non-aware and opens G9 → passthrough; foreground non-aware and does not
  open G9 → standard m/k. Background programs never receive gamepad events (holder/passthrough
  must be scoped accordingly).
- **Q4 (aware set)**: Denial shell OSK, Home/app drawer, Recents and Settings are gamepad-aware;
  other programs are non-aware by default unless they explicitly declare.
- **Q5 (upstream)**: do NOT send an upstream proposal first. Build the local prototype
  ourselves; once it works, submit the design + proposal together to Denial community (still
  never linux-wireless/kernel lists).

## 8. Revision 5 (2026-12-28) — m/k + mapping/modes belong to Denial, not the Y700 daemon

- The m/k mode, overlay, OSK/navigation modes, deadzone, swap A/B, chord and gamepad event
  mapping are **generic Denial gamepad-service/framework functionality**, NOT Y700/G9 features.
  Otherwise only the G9 would ever get m/k mode; every other controller would be left out.
- Denial generic gamepad service (first-class, upstreamable Denial component) owns:
  * reading all standard Linux evdev gamepads (G9 is just one of them);
  * user mapping/settings (`gamepad.json`: swap A/B, deadzone, layers, semantic actions);
  * m/k emulation, overlay, OSK/navigation modes, chord/repeat;
  * gamepad-aware declaration/focus routing (system-level, like keyboard/mouse).
- The Y700-local daemon/helper shrinks to **hardware glue only**: Y700 USB role/port
  (`y700-usb-port`), G9 LED/screen (`y700-gamepad-screen`/homelight), any G9 vendor hidraw
  flashing/LED commands, Y700-specific screen/DPMS quirk. It has no mapping engine, no
  m/k/navigation/OSK logic, no Denial knowledge, and is never upstreamed.
- Existing y700-gamepad-daemon m/k/mapping code is to be ported into the Denial generic
  gamepad service, then removed from the Y700 daemon. The obsolete `denial-gamepad-bridge`
  remains removed.
- Q1–Q5 decisions from §7 still apply to the Denial generic gamepad service.


## 9. Revision 6 (2026-12-31) — full stack upstream, final prototype

- **Scope**: everything gamepad-related is proposed upstream: the generic Denial gamepad
  service, the Denial core gamepad/OSK/Home/Recents focus integration, the Settings gamepad
  editor page, and the UDS-only status plugin companion. Y700 hardware glue remains a
  device-specific downstream component and is not upstreamed.
- **Generic service**: `denial-gamepad` (session user) owns all standard evdev gamepads,
  inotify hotplug/config reload, mapping engine (schema v5: base/overlay/osk/navigation, 25
  controls/layer, 246 known keys, any two distinct button controls for chords, right-stick
  `pointer`), m/k overlay, OSK/navigation semantic events, per-app manual overrides, FF
  rumble, and the declaration/focus protocol (UDS `$XDG_RUNTIME_DIR/denial/gamepad.sock`,
  newline JSON v1). Normal m/k leaves evdev ungrab to allow foreground holder detection;
  aware/navigation/OSK and locked phases grab. Focus comes from compositor
  `gamepad.focus.get/subscribe` (`client.app_id` is used only for per-app override lookup;
  routing remains declaration/pid based via SO_PEERCRED).
- **Chords/actions**: `mode_chord` (default Mode+Select) toggles the focused app's m/k vs
  passthrough override; `control_center_chord` (default Mode+Start) opens/closes the shell
  control center globally, including Home/Recents/OSK navigation surfaces. `app_drawer` and
  `control_center` semantic actions are shell system actions; `app_drawer` toggles the mobile
  Home app drawer.
- **Core integration**: gamepad shell bridge (8 capabilities: focus, osk_toggle, osk_input,
  nav_input, home, recents, app_drawer, control_center), focus API, OSK focus navigation,
  Home/Recents/app-drawer navigation, DPMS/activity fixes (semantic events and held
  key/button/touch holds suppress idle/DPMS/suspend until release; suppressed non-activity
  input does not reset timers).
- **Settings**: Gamepad page with Xbox 360 reference SVG, calibrated hotspots, parallel
  dog-leg binding labels and label-based navigation, layer/action/key/chord editors, per-app
  override list, schema v5 migration and import/export.
- **Status plugin**: optional companion consuming `role:"status"` over UDS (no polling, no
  state file), showing gamepad mode/latches and performance marks.
- **Prototype status**: built natively and exercised on Lenovo Legion Y700 Gen 5 (TB323FU,
  Arch Linux ARM, Denial 0.7.14, kernel 7.4); cold-review/fix loop completed; code minimized
  before submission.
