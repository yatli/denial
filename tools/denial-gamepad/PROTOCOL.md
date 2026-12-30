# Denial gamepad service — protocol v1 (approved 2026-12-28)

Status: v1 final for implementation. Supersedes
`denial-gamepad-service-protocol-draft.md` (draft A). Revision 5 of
`gamepad-integration-design.md` is the architecture; this document is the wire/API contract for
`denial-gamepad-service`, Denial compositor/shell (`charlie`), Settings, and the Settings
gamepad editor (`echo`).

Decisions locked with the coordinator:
- `mode_chord` in gamepad.json: honored — default `["mode","select"]`; any array of two
  distinct control names in any order (e.g. `["r3","select"]`, `["select","mode"]`).
  The first-pressed configured control's normal action is deferred 300 ms; pressing the other
  configured control within the window in either order consumes both normal actions and
  toggles manual m/k ↔ passthrough (persists across Home/Recents/aware/navigation; Mode's
  Home/Recents tap/hold is preserved when not chorded). Editor keeps/configures it.
- Shell system actions (`osk_toggle`, `home`, `recents`, `app_drawer`, `control_center`) route
  to the shell endpoint even while a non-aware app is foreground (global system shortcuts like
  keyboard Super/Home). All
  app-facing semantic events are strictly foreground gamepad-aware only; shell role capability
  required.
- Focus API: Denial control socket `gamepad.focus.get` + streaming `gamepad.focus.subscribe`;
  snapshot `{locked, shell_surface, client{pid,window_id,app_id?}|null}`; declaration matched
  by `SO_PEERCRED` pid. `client.app_id` is used ONLY for user-configured per-app mode overrides
  (never for declaration/focus routing). Compositor side implemented by charlie. Service reconnects/backs off when
  the control socket is absent and only trusts same-uid focus sources.
- Locked session: no semantic or injected input; keep device grabbed and ignore input until
  unlock.
- gamepad.json v2: add `layers.navigation` + `focus` action; v1 accepted and gets default
  navigation layer; service hot-reloads. Editor v2 update by echo later.
- Service crate path: `setup/tablet/denial-gamepad-service/`; user service + udev rules granting
  input/uinput access; no root, no G9/Y700 names in code or config. Privileges documented in
  README.
- Existing `y700-gamepad-screen` / homelight / usb-port helpers stay AS-IS. Shrunk Y700 daemon is
  hardware glue only (DSI DPMS/screen glue, no evdev/uinput/mapping). Obsolete
  `denial-gamepad-bridge` removed (rollback copy kept).

## 1. Ownership

- **`denial-gamepad` service** (user session, crate `denial-gamepad-service`, binary
  `denial-gamepad`, unit `denial-gamepad.service`): sole owner of all standard Linux evdev
  gamepads (discovery, read, `EVIOCGRAB`, hotplug, multi-device), uinput keyboard + mouse,
  `gamepad.json` mapping engine (swap_ab, deadzone, layers/actions, chord, repeat, overlay,
  OSK/navigation modes), gamepad-aware declaration registry, focus-based routing, foreground
  passthrough policy, semantic action delivery. No `windows.get`, no app_id matching, no
  Y700/G9-specific logic.
- **Compositor (`deniald`)**: focus authority; exposes the focus API (§2). Already knows shell
  OSK/nav state and focused client pid/window id.
- **Shell (Flutter, in-process in deniald)**: opens `gamepad.sock`, declares `role:"shell"`
  once, handles semantic events in its own OSK/Home/Recents focus engines.
- **Settings (gpui Wayland client)**: opens `gamepad.sock`, declares `role:"ui"`,
  `capabilities:["focus"]` once, feeds `focus.*` events into its existing focus handlers.
- **Y700 hardware glue (`y700-gamepad-daemon`, shrunk)**: Y700 DSI DPMS/screen glue only; may
  send the optional display marker (§5.4) to the gamepad service so it releases/re-grabs
  gamepads while the screen is dark (preserves `y700-gamepad-screen` wake). No evdev/uinput
  mapping, no Denial logic. `y700-gamepad-screen`, homelight, `y700-usb-port` stay as-is.

## 2. Focus API (compositor control socket)

Denial control socket `$XDG_RUNTIME_DIR/denial/control.sock` (existing v1 JSON protocol),
two new read-only methods:

### 2.1 `gamepad.focus.get` (one-shot)

Request `{"version":1,"id":1,"method":"gamepad.focus.get"}`.
Response:

```json
{
  "version": 1, "id": 1, "ok": true,
  "result": {
    "locked": false,
    "shell_surface": "none",
    "client": {"pid": 1234, "window_id": "2", "app_id": "org.example.App"}
  }
}
```

### 2.2 `gamepad.focus.subscribe` (streaming, preferred)

Request `{"version":1,"id":1,"method":"gamepad.focus.subscribe"}`.
First line is the normal `ok` response carrying the current snapshot in `result`; each later
line is

```json
{"version":1,"type":"gamepad.focus","focus":{"locked":false,"shell_surface":"none","client":{"pid":1234,"window_id":"2","app_id":"org.example.App"}}}
```

(Runtime state changes whenever locked, active shell surface, or focused client changes. The
existing `settings.document.subscribe` streaming style applies: server holds the connection
open until client disconnects or compositor stops.)

Snapshot fields:
- `locked` (bool): `secure_session_locked()`. While true the gamepad service releases injected
  keys/latches, stops repeats, delivers no semantic events, keeps its device grab and ignores
  input until unlock.
- `shell_surface` (`"none"|"osk"|"home"|"recents"`): active gamepad-relevant shell surface with
  priority OSK > Home/Recents, derived from compositor-known shell state
  (`shell_keyboard_state.visible` → `"osk"`; else `navigation_surface` `"home"`/`"recents"`;
  else `"none"`). Home includes the app drawer.
- `client` (`{pid, window_id, app_id?}|null`): focused Wayland client when
  `shell_surface == "none"`; `pid` is the compositor's focused client pid, `window_id` its
  compositor window id, optional `app_id` the client's application id (string; absent/null or
  empty = no app_id). Null if no client window is focused. `app_id` is used solely to look up
  per-app mode overrides; it never influences declaration/focus routing.

Service fallback: if the control socket is missing/broken, retry with backoff (deduplicated
log) and treat focus as `{locked:false, shell_surface:"none", client:null}` until restored.
Only focus sources owned by the same uid are trusted (service verifies control socket owner /
peer credentials; `$XDG_RUNTIME_DIR` is per-user).

## 3. Declaration + event socket (`$XDG_RUNTIME_DIR/denial/gamepad.sock`)

Unix stream socket, mode `0600`, directory `0700` (same as `control.sock`). Newline-delimited
JSON, `"v":1`. Max request line 4096 B, max event line 16 KiB. Peer identity via
`SO_PEERCRED`: uid must equal the session user (or uid 0 for the optional display marker §5.4);
pid recorded. `app` is log-only; routing never uses it.

### 3.1 Declare (first line, exactly once per connection)

```json
{"v":1,"type":"declare","app":"org.denialwm.Settings","role":"ui","capabilities":["focus"]}
```

- `role`: `"ui"` (default; regular gamepad-aware program), `"shell"` (Denial shell system-UI
  endpoint), or `"status"` (read-only state observer, e.g. delta's status plugin; exact declare
  `{"v":1,"type":"declare","app":"denial-status-plugins","role":"status","capabilities":[]}`).
- `capabilities`: subset of `"focus"`, `"osk_toggle"`, `"osk_input"`, `"nav_input"`, `"home"`,
  `"recents"`, `"app_drawer"`, `"control_center"`; empty and required empty for `role:"status"`.
- Capability registration only: no acquire/release, no focus claims, no per-window calls.
  Connection lifetime = declaration lifetime; disconnect ends it; reconnect re-declares.
- `ui` declarations: one active declaration per `(uid,pid)`; a newer UI connection from the same
  pid supersedes the old one (old connection receives
  `{"v":1,"type":"declared","ok":false,"error":"superseded"}` and is closed). Shell
  declarations supersede old shell connections only. **`status` declarations never supersede
  anything and are never superseded**: multiple read-only status clients are allowed, and a
  status client may share the shell/compositor pid (the Flutter plugin runs in the deniald
  process alongside the role `shell` declaration).

Response:

```json
{"v":1,"type":"declared","ok":true,"id":7}
```

Shell declaration (from deniald native shell bridge):

```json
{"v":1,"type":"declare","app":"denial-shell","role":"shell","capabilities":["focus","osk_toggle","osk_input","nav_input","home","recents","app_drawer","control_center"]}
```

Status observer declaration (read-only; same pid as the shell is allowed):

```json
{"v":1,"type":"declare","app":"denial-status-plugins","role":"status","capabilities":[]}
```

After `declared ok:true` a status connection receives an immediate `state` line, then a new
`state` line on every change of `connected`/`mode`/`latches`; there is no periodic heartbeat
over UDS and it receives no `event` lines. Connection drop means no state is available.

### 3.2 Events (service → client)

```json
{"v":1,"type":"event","event":{"type":"focus","input":"down"}}
{"v":1,"type":"event","event":{"type":"osk_input","input":"candidate_next","fallback":"space"}}
{"v":1,"type":"event","event":{"type":"home"}}
{"v":1,"type":"event","event":{"type":"app_drawer"}}
{"v":1,"type":"event","event":{"type":"control_center"}}
```

Events sent to a `role:"shell"` connection for an active shell surface carry an extra top-level
`"surface":"osk"|"home"|"recents"` field so the native bridge can dispatch to the matching
Flutter surface. `role:"ui"` events never carry `surface`. System actions (`osk_toggle`,
`home`, `recents`, `app_drawer`, `control_center`) sent to the shell without an active shell
surface omit `surface`.

Status observer lines (`role:"status"`, service → client only):

```json
{"v":1,"type":"state","state":{"schema":1,"connected":true,"mode":"mk","latches":["alt","ctrl"],"updated_ms":1234567890}}
```

All fields are always present, including when `connected:false` (`mode` keeps the current/last
mode or `mk`, `latches` is `[]`). `connected` is true only while at least one real evdev
gamepad device is currently present/known (independent of grab/passthrough/display state); it
is false when none is connected. `mode` mapping is `Normal/Locked/DisplayOff -> "mk"`,
`Osk/Navigation -> "aware"`, passthrough -> `"passthrough"`; latches are populated only in
Normal `mk` mode.

There is no state file (and no legacy state-file fallback): the `role:"status"` UDS
connection is the only status channel; stale `$XDG_RUNTIME_DIR/denial/gamepad-state.json` is
best-effort unlinked at service startup and exit.

## 4. Semantic action vocabulary and routing

Only configured semantic actions from `gamepad.json` are delivered as events (never raw evdev):

| Event `type` | Payload | Notes |
|---|---|---|
| `focus` | `{"input":"up"\|"down"\|"left"\|"right"\|"accept"\|"back"\|"delete"\|"menu"}` | One step per event; repeatable directions get service-generated repeated events; UI owns wrap, initial focus, visual ring, scroll-into-view, dialog/back semantics. |
| `osk_toggle` | none | Toggle shell software keyboard. |
| `osk_input` | `{"input":"up"\|"down"\|"left"\|"right"\|"select"\|"backspace"\|"space"\|"shift"\|"enter"\|"dismiss"\|"candidate_prev"\|"candidate_next","fallback"?:"shift"\|"space"}` | `fallback` passed through unresolved; OSK UI resolves candidate vs shift/space from its own candidate state. |
| `nav_input` | `{"input":"up"\|"down"\|"left"\|"right"\|"select"\|"back"\|"kill"}` | Custom mapping verb for Home/Recents. |
| `home`, `recents` | none | `home_recents` mapping action resolved by service (short release → `home`, hold ≥ `long_ms` → `recents` once). |
| `app_drawer` | none | Shell system action: summon the app drawer (used on Home); assignable to any control in any layer (incl. navigation). |
| `control_center` | none | Shell system action: summon Control Center globally; assignable to any control in any layer (incl. navigation) and fired by the global `control_center_chord` in every active phase (m/k/nav/osk and raw passthrough; suppressed while locked/display-off). |

Non-semantic mapping actions (`key`, `chord`, `mouse_button`, `scroll`, `slow_pointer`,
`hold_layer`) are executed internally by the service via uinput/layers and are not delivered as
events.

### 4.1 Target selection (strict foreground only)

1. `locked == true` → no events, no injected input.
2. `shell_surface == "osk"|"home"|"recents"` → target is the shell-role declaration (that
   surface).
3. `shell_surface == "none"` and `client.pid` has an active `ui` declaration → target is that
   connection.
4. Otherwise → no aware target.

Routing rules:
- `focus`, `osk_input`, `nav_input` → current foreground target only if its declared
  capabilities include that kind; otherwise dropped.
- `osk_toggle`, `home`, `recents`, `app_drawer`, `control_center` → shell-role endpoint always
  (system UI actions, like keyboard Super/Home; never sent to non-shell apps), only if shell
  declared that capability.
- Background programs never receive events (only focused pid or shell endpoint can match).

### 4.2 Active layer selection

| Layer | When | Default semantic mapping |
|---|---|---|
| `osk` | `shell_surface == "osk"` | `layers.osk` (default: D-pad → `osk_input` up/down/left/right + repeat; X/Y → backspace/space + repeat; B select; A/Select dismiss; Start enter; LT/RT candidate_prev/candidate_next with shift/space fallback; L3 osk_toggle; left stick arrows and pointer/mouse buttons via uinput). |
| `navigation` | `shell_surface == "home"\|"recents"` OR focused client has a declaration | `layers.navigation` (default: D-pad/left stick → `focus.up/down/left/right`; B → `focus.accept`; A → `focus.back`; X → `focus.delete`; Y → `focus.menu`; Start → `focus.accept`; Select → `focus.back`; L3 → `osk_toggle`; Mode → `home_recents`; right stick pointer, LB/RB/R3 mouse buttons, LT slow remain). |
| `normal` | otherwise | `layers.base` + `layers.overlay` (existing m/k mapping). `osk_toggle`/`home`/`recents`/`app_drawer`/`control_center` → shell endpoint; other semantic actions dropped; input actions via uinput. |

Layer change cleanup: release all latched/held uinput keys/buttons, stop repeats, clear overlay,
snapshot held directions (no spurious edge). Latches persist only across base↔overlay while in
`normal`.

### 4.3 Repeats, chords, long press

- Repeat: service-owned, defaults 400 ms delay / 80 ms interval, independent per control.
  Repeatable semantic actions (`focus` directions; `osk_input` directions/backspace/space;
  `nav_input` directions) emit one event on press edge then repeated events while held.
  UI focus engines handle each event; non-repeat actions are single-press.
- `chord` action: key chord via uinput.
- `home_recents`: service resolves press duration into `home` or `recents`.

## 5. Foreground policy, devices, mapping

### 5.1 Foreground policy

| Foreground | Policy |
|---|---|
| locked | Release injected keys/latches, stop repeats, no events, keep grab, ignore input. |
| Per-app override (persisted `app_overrides` or session Mode-chord toggle) | Focused client's `app_id` lookup: `"mk"` → force Normal m/k (grab released, supersedes aware declaration and auto holder passthrough for that app); `"passthrough"` → force Passthrough (grab released, no semantic/injected input); omitted → Auto. Overrides are keyed by app_id only and never affect other apps. Mode chord while app A is focused toggles ONLY app A (`m/k` ↔ `passthrough`) into the session override map; switching apps uses each app's override or Auto (aware/holder) policy; raw ungrab chord observation toggles back. |
| Gamepad-aware foreground (shell surface active or focused client has a declaration) | Keep grab; active layer; semantic actions → single foreground target; non-semantic actions via uinput; no raw evdev to aware UI. |
| Non-aware foreground client holds a gamepad evdev node (or companion hidraw node of that physical gamepad) open | Passthrough: release all grabs, stop repeats, release injected/latched keys, no semantic delivery; foreground app gets raw controller. Background holders ignored. |
| Non-aware foreground without a gamepad node open, or no focused client | Standard m/k via uinput (base/overlay); **evdev is left ungrab in Normal m/k** so the foreground app can open the device; service reads evdev ungrab; shell system actions to shell endpoint. |

Holder detection covers the focused pid plus its process descendants (`/proc/<pid>/task/*/children`,
fallback `/proc/*/stat` ppids) and members of the same systemd `.scope` cgroup
(`/proc/<pid>/cgroup` → `cgroup.procs`; `init.scope`/`session-*.scope` excluded), checking each
candidate's `/proc/<pid>/fd` for the gamepad evdev or companion hidraw node (companion hidraw
found via sysfs topology). It is the one polling exception (fd opens have no kernel
notification): targeted, coalesced, off the input loop, ~250 ms while a non-aware pid is
focused plus immediate requests on focus/declaration/device changes. Background holders never
trigger passthrough and never receive semantic events; Normal m/k is ungrab so the foreground
app can open the controller, while aware/locked phases keep the evdev grab.

Mode switches emit a short best-effort generic evdev FF rumble cue (EV_FF `FF_RUMBLE`
upload/play on the controller if it reports the capability; no crash when unsupported;
300 ms debounce) on manual chord toggles and auto passthrough ↔ m/k transitions.
The global `control_center_chord` (default `["mode","start"]`, any two distinct controls in
any order, must differ from `mode_chord`) uses the same generic 300 ms deferral/consumption
semantics (first-pressed configured control deferred; second completes; non-chorded taps/holds
run normally) and fires shell `control_center` in every active phase — Normal, Navigation
(including Home/Recents/OSK mappings), and Passthrough via raw ungrab chord observation — but
not while locked or display-off. It is never swallowed by navigation layer routing, does not
toggle the per-app mode override, and emits the same short FF rumble confirmation cue when
delivered to the shell.

Per-app override persistence contract: persisted `app_overrides` live in gamepad.json v4 (edited
by Settings). Mode-chord toggles are session-only in-memory overrides layered above the
persisted map (session value takes precedence for that app until cleared). Any gamepad.json
reload (e.g. Settings save) clears all session chord overrides and applies the newly persisted
`app_overrides` map; a service restart starts from the persisted map. Removing an app's entry in
Settings returns that app to Auto (and a Settings save clears its session override). Chord with
no focused client `app_id` (e.g. shell surface without a client) toggles nothing (there is no
global manual override).

### 5.2 Devices / input ownership

- Service discovers all standard Linux evdev gamepads (udev `ID_INPUT_JOYSTICK=1` or evdev
  `BTN_GAMEPAD`/`BTN_JOYSTICK` + `ABS_X/Y`), hotplug via inotify on `/sys/class/input` and
  `/dev/input` (initial scan once, then event-driven), multi-device merged,
  per-device held tracking (unplug releases that device's held actions only).
- Axis layout/ranges auto-detected per device (`EVIOCGBIT`/`EVIOCGABS`; classic/modern
  right-stick/trigger code sets); G9 is just one device — no VID/PID or Y700 names in code.
- Service owns `EVIOCGRAB` (only in aware/locked phases; Normal m/k is ungrabbed) and `/dev/uinput`
  keyboard+mouse. UIs and Y700 glue never touch
  evdev/uinput mapping. Privileges: user session service; udev rules grant input-group read and
  `/dev/uinput` write (documented in README; no root).
- `gamepad.json` path: `$XDG_CONFIG_HOME/denial/gamepad.json`, hot-reloaded; invalid config
  keeps last valid/built-in defaults with dedup log.

### 5.3 Optional display/screen glue message

Hardware glue (e.g. shrunk Y700 daemon) may send on `gamepad.sock` (accepted from uid 0 or same
uid):

```json
{"v":1,"type":"display","on":false}
{"v":1,"type":"display","on":true}
```

While `on:false`, the service behaves like screen-off: releases injected keys/latches, stops
repeats, releases gamepad grabs (so `y700-gamepad-screen` can grab for first-button wake), no
semantic events; on `on:true` it re-grabs and resumes. This message is optional/system (used
only by the Y700 hardware glue daemon; not required for upstream, not used by
compositor/shell/echo). Sender uid must be root (0) or the service's own uid; messages are
rate-limited (at most one accepted per 50 ms; bursts are ignored) and logged on state changes.

### 5.4 gamepad.json v2/v3/v4/v5 schema (for echo's editor)

v1 schema retained (`version`, `swap_ab`, `deadzone`, `mode_chord`, `layers.{base,overlay,osk}`).
v2 adds:

- Action `{"type":"focus","input":"up"|"down"|"left"|"right"|"accept"|"back"|"delete"|"menu"}`
  in any layer.
- Layer `layers.navigation`. A v1 file without it gets default navigation layer values.
- `mode_chord`: honored — array of two **distinct** control names in any order; default
  `["mode","select"]` (Settings may write e.g. `["r3","select"]`). Either control pressed
  first starts a 300 ms chord window deferring its normal action; if the other configured
  control is pressed within the window (either order), both normal actions are suppressed and
  manual m/k ↔ passthrough toggles; otherwise normal tap/hold actions execute (Mode's
  Home/Recents deferral/short/long behavior preserved when Mode is either chord member).
  Chord also works while in passthrough via raw ungrab evdev observation.

**v3 adds customizable right-stick directions (current schema for the editor):**

- Four new controls in every layer (`base`, `overlay`, `osk`, `navigation`):
  `right_stick_up`, `right_stick_down`, `right_stick_left`, `right_stick_right`
  (25 controls per layer total).
- New action `{"type":"pointer"}`: analog pointer movement for that right-stick direction.
  Valid **only** on the four `right_stick_*` controls and only in `version >= 3`; any other
  control with `pointer` is rejected. No other fields.
- Defaults and migration: every layer's `right_stick_*` defaults to `{"type":"pointer"}` in
  the built-in config and for any omitted right-stick control. Existing v1/v2 files load with
  the legacy behavior (all four directions `pointer`); v1/v2 files containing `right_stick_*`
  controls or the `pointer` action are rejected with a version-3 error. The v3 editor writes
  `version: 3`; omitted right-stick controls in a v3 layer still default to `pointer`.
- Any `right_stick_*` direction may be remapped to any existing action (`key`, `chord`,
  `mouse_button`, `scroll`, `slow_pointer`, `hold_layer` in base only, `osk_toggle`,
  `osk_input`, `nav_input`, `focus`, `home`, `recents`, `home_recents`, `app_drawer`,
  `control_center` (the last two require version 5), `none`) or `pointer`.
  Directions are derived from the right-stick axes with the same digital threshold/hysteresis
  as `left_stick_*` (on 0.5 / off 0.3, per axis left/right and up/down):
  - mapped to a non-pointer action: that action runs digitally like `left_stick_*` (key hold /
    tap / latch, chord, mouse button, continuous scroll, semantic event with the usual repeat
    for repeatable focus/osk_input/nav_input directions, none);
  - mapped to `pointer`: the direction contributes its analog stick component to pointer
    movement (radial deadzone applies to the allowed components). A direction mapped to a
    non-pointer action contributes no pointer component, and pointer movement works analogically
    below the 0.5 digital threshold only for directions mapped to `pointer`. Default all-pointer
    reproduces the previous right-stick pointer exactly; `slow_pointer` still scales pointer
    speed and `swap_ab` only swaps A/B.
- Other fields unchanged: `swap_ab` swaps physical `BTN_SOUTH`/`BTN_EAST` to semantic `a`/`b`;
  `deadzone` applies to pointer movement; trigger hysteresis 0.4/0.2; stick threshold 0.5/0.3;
  service accepts `version` 1, 2, 3, 4 and 5 and validates strictly.


**v4 adds per-app mode overrides:**

- Top-level `app_overrides`: JSON object mapping `app_id` (non-empty string, <= 256 chars) to
  `"mk"` or `"passthrough"`. Omitted app_id = **Auto** (normal aware/holder policy). Omitted
  `app_overrides` object or `{}` = Auto for all apps. Removing an entry returns that app to Auto.
- Values are strict: any value other than `"mk"`/`"passthrough"` (including `"auto"`), non-string
  values, empty keys, or non-object `app_overrides` are rejected. Versions < 4 containing
  `app_overrides` are rejected (`app_overrides requires version 4`). Editor writes `version: 4`.
- Settings UI contract: list current `app_overrides` entries (app_id + mode), add/update an
  entry to `mk` or `passthrough`, and remove an entry to clear to Auto; save writes gamepad.json
  v4. Service hot-reloads via inotify; every reload clears session chord overrides and applies
  the saved `app_overrides`.

**v5 adds app drawer / Control Center actions and the global control-center chord (current schema for the editor):**

- New action types (any layer incl. `navigation`, valid only in `version >= 5`):
  `{"type":"app_drawer"}` and `{"type":"control_center"}` (no extra fields). Pickers/values
  `app_drawer` and `control_center`. Versions <5 containing either action are rejected with a
  version-5 error. Both are shell system actions (capability `app_drawer` / `control_center`)
  routed to the shell endpoint regardless of focused app/mode; `app_drawer` is used on Home,
  `control_center` is global.
- New top-level `control_center_chord`: array of two distinct control names in any order;
  default `["mode","start"]`; must not be the same unordered pair as `mode_chord` (defaults
  `mode_chord=["mode","select"]` vs `control_center_chord=["mode","start"]` share Mode
  with distinct partners and coexist without conflict). Both chords accept only button controls
  (A/B/X/Y/LB/RB/L3/R3/Select/Start/Mode); axis-derived controls (`left_stick_*`,
  `right_stick_*`, `dpad_*`, `lt`, `rt`) are rejected in chords. Requires `version >= 5`
  (`control_center_chord requires version 5` in v1–v4). Collision rule: in v5 an explicit or
  default `control_center_chord` equal (unordered) to `mode_chord` is an error; in legacy
  v1–v4 files where `mode_chord` equals the v5 default `["mode","start"]`, the legacy config
  still loads and the global control-center chord is disabled (None) to preserve compatibility. Same 300 ms deferral/consumption
  window as `mode_chord`; fires shell `control_center` in Normal/Navigation/OSK and raw
  passthrough (suppressed while locked/display-off), suppresses both chord controls' normal
  actions during the window, and emits the short FF rumble confirmation cue when delivered.
- Editor writes `version: 5`; Settings keeps/configures `mode_chord`,
  `control_center_chord`, `app_overrides`, and offers `app_drawer`/`control_center` in the
  action picker for all layers incl. navigation.
## 6. Integration notes

- **charlie (Denial compositor/shell):** add `gamepad.focus.get` + `gamepad.focus.subscribe`
  returning the snapshot in §2; add native shell bridge in deniald opening
  `$XDG_RUNTIME_DIR/denial/gamepad.sock`, sending the `role:"shell"` declare, reading `event`
  lines, and forwarding them (`surface` field selects OSK/Home/Recents controllers; system
  actions to shell runtime). Existing `shell.keyboard.*`/`shell.navigation.*` stay for
  shortcuts/compatibility but gamepad service does not call them. Settings opens same socket
  with `role:"ui"`, `capabilities:["focus"]` and reuses its keyboard navigation handlers.
- **echo (Settings editor):** add `focus` action, `layers.navigation`, right-stick controls +
  `{"type":"pointer"}`, per-app overrides UI (`app_overrides` map; list/add/update/remove =
  Auto), `app_drawer` and `control_center` actions in the picker for all layers incl.
  navigation, `control_center_chord` UI (any two distinct controls any order; default
  `["mode","start"]`, must differ from `mode_chord`), write `version: 5`; keep/configurable
  `mode_chord` UI.
- **No `windows.get` / `app_id` routing**: service uses the focus snapshot `client.app_id` only
  for per-app mode override lookup; adapters match declarations by pid/socket, never app_id.

## 7. Robustness

Malformed JSON/messages logged dedup and ignored; protocol violation closes connection; max
clients bounded; socket dir/socket 0700/0600; output buffered; events filtered by capabilities
and foreground target; focus stream reconnect with backoff; dedup logs for mode/target changes,
passthrough/re-grab, focus errors, declarations, config reload. Tests use fake evdev/uinput/
focus/declaration endpoints; never live `/dev/uinput`.
