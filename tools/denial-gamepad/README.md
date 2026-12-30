# denial-gamepad-service (generic Denial gamepad service)

Generic, upstreamable Denial component implementing design Revision 5 of
`../gamepad-integration-design.md` and protocol v1
(`../denial-gamepad-service-protocol-v1.md`). No Y700/G9-specific code or names; Y700 hardware
glue lives in `../gamepad-daemon/` (DSI DPMS display marker only).

## What it does

- Reads **all standard Linux evdev gamepads** (udev/sysfs `event*` nodes with joystick/gamepad
  capabilities and ABS_X/ABS_Y; classic/modern axis layouts and ranges auto-detected; hotplug via
  inotify on `/sys/class/input` + `/dev/input` (one initial scan, then event-driven); multiple
  pads merged with per-device held tracking and unplug cleanup).
- Uses `EVIOCGRAB` only in aware/locked phases (shell surfaces, declaring clients, locked);
  **Normal m/k leaves evdev ungrab** so a focused non-aware app can open the controller for
  holder detection — the service still reads evdev ungrabbed and routes m/k until a foreground
  holder triggers passthrough. Owns `/dev/uinput` virtual keyboard + mouse. No root: runs as the
  session user with udev input/uinput access (see `70-denial-gamepad.rules` and `install.sh`).
- Mapping engine ported from `y700-gamepad-daemon` (`gamepad.json`):
  - `base` + RT-held `overlay` layers (key hold/tap/latch, chords, mouse buttons, D-pad scroll,
    slow pointer via LT, pointer emulation with deadzone/speed/slow factor);
  - `osk` layer (existing OSK verbs, candidate prev/next with `shift`/`space` fallback, L3
    toggle, left-stick arrows via uinput, pointer/mouse buttons);
  - new `navigation` layer (v2; default D-pad/left stick → `focus.up/down/left/right`,
    B → `focus.accept`, A → `focus.back`, X → `focus.delete`, Y → `focus.menu`,
    Start → `focus.accept`, Select → `focus.back`, L3 → `osk_toggle`, Mode → `home_recents`,
    right stick pointer / LB/RB/R3 / LT slow remain);
  - `swap_ab`, `deadzone`, trigger hysteresis (0.4/0.2), stick hysteresis (0.5/0.3), repeat
    400/80 ms independent per control, `home_recents` long-press timing.
- `gamepad.json` v1/v2/v3/v4/v5 at `$XDG_CONFIG_HOME/denial/gamepad.json` (default
  `$HOME/.config/denial/gamepad.json`), hot-reloaded via inotify; v1 gets the default
  navigation layer; partial navigation layers keep defaults; v2 adds the `focus` action and
  `layers.navigation`; **v3 adds customizable right-stick directions**: controls
  `right_stick_up/down/left/right` in every layer (25 controls per layer) and the action
  `{"type":"pointer"}` (analog pointer movement for that direction). Built-in and migrated
  v1/v2 configs map all four right-stick directions to `pointer`, preserving the previous
  right-stick pointer; v1/v2 files containing `right_stick_*` or `pointer` are rejected until
  saved as version 3. Any right-stick direction can be remapped to any existing action
  (`key`, `chord`, `mouse_button`, `scroll`, `osk_input`, `focus`, `none`, …) and then runs
  digitally with the same 0.5/0.3 stick threshold/hysteresis as `left_stick_*`; `pointer`
  applies only to directions mapped to `pointer` (allowed analog axis components feed the
  pointer, disallowed components are excluded; radial deadzone/`slow_pointer` unchanged).
  **`mode_chord` is honored**: default `["mode","select"]`; any two **distinct** control
  names in any order (e.g. `["r3","select"]`, `["select","mode"]`). The first-pressed
  configured control's normal action is deferred 300 ms; pressing the other configured control
  within the window in either order consumes both normal actions and toggles manual m/k ↔
  passthrough (persists across Home/Recents/aware/navigation; switching back restores the
  current automatic phase; auto foreground-holder passthrough still applies when manual
  override is off). Unchorded presses execute normal tap/hold actions; Mode's Home/Recents
  short tap / long hold is preserved whether Mode is first or second in the chord.
  **v4 adds per-app mode overrides** (`app_overrides`: object mapping non-empty app_id <=256
  chars to `"mk"` or `"passthrough"`; omitted app_id or `{}`/missing object = Auto; values
  strict; versions <4 with `app_overrides` rejected). Persisted `app_overrides` are edited by
  Settings (list/add/update/remove = Auto; writes `version: 4`). Mode-chord toggles set a
  **session-only, per-app** override in memory for the focused client's `client.app_id` only
  (toggle rule: currently effective passthrough -> override `mk`, otherwise override
  `passthrough`); override takes precedence for that app over persisted config, aware
  declaration and auto holder policy; switching apps uses each app's own override or Auto.
  Any gamepad.json reload (Settings save) clears session chord overrides and applies the
  persisted map; restart starts from persisted config. Chord with no focused client app_id
  (e.g. shell surface) toggles nothing (no global override).
  **v5 adds App Drawer / Control Center actions and global control-center chord**: action types
  `{"type":"app_drawer"}` and `{"type":"control_center"}` (picker values `app_drawer`,
  `control_center`; any layer incl. `navigation`; require v5) and top-level
  `control_center_chord` (array of two distinct controls any order, default
  `["mode","start"]`, must differ from `mode_chord` (legacy v1–v4 collision disables it); button controls only — axis-derived
  `left_stick_*`/`right_stick_*`/`dpad_*`/`lt`/`rt` rejected; requires v5; legacy v1–v4 config
  whose `mode_chord` equals the default v5 pair still loads with control-center chord disabled).
  Same 300 ms generic
  deferral/consumption semantics as `mode_chord`; fires shell `control_center` in Normal,
  Navigation/Home/Recents, OSK and raw passthrough via the global chord, suppresses both chord
  controls' normal actions during the window, is suppressed while locked/display-off, and emits
  the short FF rumble confirmation cue when delivered. Both new actions are shell system actions
  (capabilities `app_drawer` / `control_center` required on the shell declaration), routed to
  the shell endpoint regardless of focused app/mode and never swallowed by navigation layer
  routing.
  Built-in defaults are the editor's `gamepad-default.json` (`gamepad-default.json` in this
  crate) plus default navigation layer and pointer right-stick defaults.
- Gamepad-aware declaration socket `$XDG_RUNTIME_DIR/denial/gamepad.sock` (mode 0600, dir
  0700, line JSON v1, peer uid via SO_PEERCRED, one active declaration per `(uid,pid)`, shell
  supersedes old shell connections). No acquire/release: declaration = connection lifetime.
- Focus client: `gamepad.focus.get` / streaming `gamepad.focus.subscribe` on the Denial control
  socket (`DENIAL_CONTROL_SOCKET`, `DENIAL_SOCKET`, else `$XDG_RUNTIME_DIR/denial/control.sock`),
  same-uid verified (socket owner + SO_PEERCRED), reconnect/backoff, polling fallback when
  subscribe is unavailable; snapshot `client {pid, window_id, app_id?}` (`app_id` optional,
  used solely to look up per-app mode overrides — never for declaration/focus routing);
  default snapshot `{locked:false, shell_surface:"none", client:null}` when unavailable. Never calls `windows.get`; `client.app_id` is used only to look up per-app mode overrides, never for routing.
- Routing (strict foreground aware only):
  - `focus` / `osk_input` / `nav_input` → foreground target only when its declared
    capabilities include that kind: active shell surface (`osk`/`home`/`recents`; events carry
    top-level `surface`) or the focused client whose declaring pid matches (`ui` role).
  - `osk_toggle`, `home`, `recents`, `app_drawer`, `control_center` → shell-role endpoint
    always (system shortcuts like keyboard Super/Home; capability required; never sent to
    non-shell apps; surface field included when a shell surface is active).
  - Background programs never receive events; no target → dropped.
- Layers selected from focus: `osk` when `shell_surface == osk`; `navigation` for
  `home`/`recents` or a declaring focused client; `normal` otherwise. Layer/target changes
  release held/latched outputs, stop repeats, clear overlay and forget held controls.
- Foreground policy: locked → no semantic/injected input, grab kept, ignored until unlock;
  display off (`{"v":1,"type":"display","on":false}`, accepted from same uid or root, rate
  limited 20/s, logged) → release grab/inputs, resumes on `on:true`; **manual passthrough
  override** (Mode chord while an app is focused, or persisted `app_overrides[app_id]`) →
  per-app only: `passthrough` forces Passthrough (grab released, no semantic/injected input),
  `mk` forces Normal m/k (grab released; supersedes aware declaration and auto holder
  passthrough for that app), omitted = Auto; other apps unaffected. Non-aware foreground
  holding a gamepad evdev node or companion hidraw node of the same USB device → passthrough
  (release grabs, no injected/semantic input); non-aware foreground without open / no focused
  client → standard m/k via uinput **with evdev ungrab** (foreground app can open; service
  reads ungrabbed; background holders ignored); aware foreground wins unless a per-app
  override is set, keeps grab and never gets raw evdev.
- **Generic foreground holder detection**: focused pid + process descendants
  (`/proc/<pid>/task/*/children`, fallback `/proc/*/stat` ppids) + same systemd `.scope` cgroup
  members (`/proc/<pid>/cgroup` → `cgroup.procs`; `init.scope`/`session-*.scope` excluded);
  checks each candidate's `/proc/<pid>/fd` for the gamepad evdev or companion hidraw node
  (companion hidraw via sysfs USB topology). While in passthrough the service also observes
  raw ungrab controls solely for the configured Mode chord so the chord can toggle back.
- **Mode-switch haptic cue**: short best-effort generic evdev force-feedback rumble
  (`EV_FF` / `FF_RUMBLE` upload + play on the controller when it reports the capability; no
  crash if unsupported; 300 ms debounce) on manual chord toggles and automatic
  passthrough ↔ m/k transitions; not emitted for lock/display-off transitions.
- Logs phase transitions with target/grab/passthrough/lock/display, declarations, config
  reload, device add/remove/layout, grab errors (deduplicated), focus snapshot changes.
- **Event-driven, off-loop work (no periodic filesystem/sysfs/proc polling except holder)**:
  * **Device hotplug** — the hotplug worker watches `/sys/class/input` and `/dev/input` with
    inotify, sends one initial `/sys/class/input/event*` snapshot at startup, then rescans only
    on inotify create/delete/move/attrib events (or an explicit trigger after a device read
    error). No 500 ms scan.
  * **Config hot reload** — the config worker watches the config directory (or its nearest
    existing ancestor until the directory appears) with inotify, handling create, in-place
    write, delete and atomic rename/replace; it reads bytes only on a relevant event and sends
    them to the main loop only when the content changed. No periodic file read.
  * **Foreground holder (`/proc/<pid>/fd`) — documented polling exception** — fd opens have no
    kernel notification, so the off-loop holder worker keeps a targeted, coalesced scan of the
    active focused non-aware pid tree (pid + descendants + same systemd `.scope` cgroup members;
    on a 250 ms request cadence plus immediate requests on focus/declaration/device changes).
    It is never broadened beyond the foreground pid tree/scope.
  * **Event-driven status observer** (the ONLY status channel, on `gamepad.sock`): declare
    `{"v":1,"type":"declare","app":"denial-status-plugins","role":"status","capabilities":[]}`.
    After `declared ok:true` the service immediately sends one state line and then sends a new
    state line on every `connected`/`mode`/`latches` change (no periodic heartbeat; no `event`
    lines; connection drop = no state):
    `{"v":1,"type":"state","state":{"schema":1,"connected":bool,"mode":"mk"|"passthrough"|"aware","latches":[...],"updated_ms":<ms>}}`.
    Fields are always present even when `connected:false` (`mode` keeps current/last or `mk`,
    `latches:[]`). `connected` is true only while >=1 real evdev gamepad device is currently
    present/known (independent of grab/passthrough/display). Role `status` is read-only, never
    supersedes and is never superseded: multiple status clients are allowed and a status client
    may share deniald's pid with the role `shell` declaration. **There is no state file and no
    legacy state-file fallback**; any stale `$XDG_RUNTIME_DIR/denial/gamepad-state.json` is
    best-effort unlinked at service startup and exit.
  * The main loop only does `poll()` (8 ms when pointer/repeat needs ticks, else 100 ms),
    nonblocking uinput/socket I/O, and worker channel/wake-pipe handling; it never blocks on
    sysfs, `/proc`, config or state-file I/O. A timing regression test runs the notify worker
    with a simulated 120 ms slow work delay and asserts the 8 ms poll/tick cadence keeps firing
    while it is busy; further tests cover inotify hotplug create/delete, inotify config in-place
    and atomic-rename reload, and the holder worker.

## Files

- `src/main.rs` — runtime poll loop (uinput, evdev fds, focus/bg wake pipes, declaration
  socket, grab controller, effect application) + inotify hotplug/config/holder workers.
- `src/notify.rs` — minimal inotify wrapper/event parser used by the hotplug/config workers.
- `src/service.rs` — pure declaration registry / focus / layer / target / passthrough core.
- `src/mapping.rs` — pure mapping engine (controls, axes, layers, overlay, output sync, repeat,
  home_recents).
- `src/config.rs` — gamepad.json v1/v2 parser/validator + defaults.
- `src/protocol.rs` — declaration/event/focus JSON types and line parsers/serializers.
- `src/server.rs` — nonblocking `gamepad.sock` server (0600/0700, umask, inode-safe drop,
  32 clients cap, 8 KiB read budget, 4 KiB line cap, 64 KiB outbuf cap, peer cred).
- `src/focus.rs` — compositor focus client thread (`subscribe` preferred, `get` polling
  fallback, same-uid checks, backoff/wake pipe).
- `src/input.rs` — Linux evdev device manager/grab, uinput output, holder scan/companion
  hidraw, axis layout/ranges, event decode.
- `src/keycodes.rs` — `KEY_*` name table for gamepad.json key actions.
- `denial-gamepad.service` — user unit (`WantedBy=denial-session.target`).
- `70-denial-gamepad.rules` — udev input/uinput access for the session user.
- `install.sh` — root install of binary/unit/rules + enable in yatli's user manager.
- `bin/denial-gamepad` — aarch64 release binary (sha256 below).

## Config / environment

- `DENIAL_GAMEPAD_CONFIG` or `--config PATH`: gamepad.json path (default
  `$XDG_CONFIG_HOME/denial/gamepad.json` or `$HOME/.config/denial/gamepad.json`); missing file
  uses built-in defaults.
- `DENIAL_GAMEPAD_SOCKET` or `--socket PATH`: declaration socket (default
  `$XDG_RUNTIME_DIR/denial/gamepad.sock`).
- `DENIAL_CONTROL_SOCKET` / `DENIAL_SOCKET` or `--control-socket PATH`: Denial control socket
  for the focus API (default `$XDG_RUNTIME_DIR/denial/control.sock`).
- Runtime tunables (not in gamepad.json): mouse speed 900 px/s, slow factor 0.25, scroll
  12/s, repeat delay 400 ms / interval 80 ms.

## Protocol v1 (for charlie / echo)

See `../denial-gamepad-service-protocol-v1.md` (sha256
5f6755124760ab037ae3ce33beb7f78e88c475b571f3904b6566a66622b98439). Summary:

- **Compositor (`charlie`)**: add control methods `gamepad.focus.get` and
  `gamepad.focus.subscribe` returning `{locked, shell_surface: none|osk|home|recents,
  client:{pid,window_id}|null}` (shell_surface priority OSK > Home/Recents; client = focused
  Wayland client when shell_surface none; locked = secure_session_locked). Shell native bridge:
  connect `$XDG_RUNTIME_DIR/denial/gamepad.sock`, send
  `{"v":1,"type":"declare","app":"denial-shell","role":"shell","capabilities":["focus","osk_toggle","osk_input","nav_input","home","recents","app_drawer","control_center"]}`,
  read `{"v":1,"type":"event","event":{...},"surface"?:"osk"|"home"|"recents"}` lines and
  dispatch to OSK/Home/Recents UI controllers. Settings: declare `{"role":"ui",
  "capabilities":["focus"]}` and feed `focus.*` events into its own focus handlers.
- **Editor (`echo`)**: gamepad.json v3 adds controls `right_stick_up/down/left/right` in all
  layers and action `{"type":"pointer"}` (valid only on right_stick_* controls), plus the v2
  `focus` action and `layers.navigation`; write `version: 3`; omit/keep `pointer` default for
  right-stick directions unless the user remaps them; keep/configurable `mode_chord` UI
  (any two distinct controls any order, default `["mode","select"]`), add `app_drawer` /
  `control_center` actions to the picker for all layers incl. navigation, configure
  `control_center_chord` (default `["mode","start"]`, must differ from `mode_chord`), write
  `version: 5`. Service accepts v1-v5 files and fills default navigation layer + pointer
  right-stick defaults.
- **Optional hardware glue**: `{"v":1,"type":"display","on":bool}` from Y700 hardware glue
  only (uid 0/same uid, rate-limited, logged); not needed by compositor/shell/editor.

## Tests / build

```sh
cargo test --offline      # 34 consolidated tests: protocol (incl. client.app_id), config v1-v5 +
                          # mode_chord/control_center_chord/app_overrides, mapping engine
                          # (right stick pointer/remaps, chord deferral), service policy
                          # (manual override/navigation, rumble cues), socket server, focus
                          # client, input decode/holder tree+cgroup/sysfs/FF, inotify hotplug+
                          # config v4/app_overrides, per-app override policy; notify wrapper,
                          # holder worker, slow-notify timing, debounce
cargo clippy --offline --all-targets -- -D warnings
cargo fmt --check
CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    cargo build --release --offline --target aarch64-unknown-linux-gnu
```

No test opens `/dev/uinput` or real evdev nodes; no live tablet tests were run.

Current binary sha256 (2026-12-30): 206ea5b35a6e9926b45abb73b73e6ecacb489d5ed71649920a723f1709b3eb86.
