# denial_status_plugins

Denial shell plugin (0.7.7+, verified through 0.7.14) for the Lenovo Y700
(TB323FU):

1. **Gamepad mode mark** — `sports_esports` passthrough, `mouse`
   mouse/keyboard (`mk`), `gamepad` foreground gamepad-aware UI (`aware`);
   visible latch badges `Ctrl`, `Alt`, `Shift`, `Esc`, `Super` only in `mk`.
2. **Live performance marks** — power `6.2W` (bolt when incoming), skin
   temperature `48°C`, throughput `↓6.3K ↑9.1K`.
3. **Performance dashboard card** — full power/temperature/network details in
   the desktop dashboard.

## Requirements

- Denial 0.7.7+ (`denial`, `denial-plugin-manager`); verified through 0.7.14
  (Flutter 3.50.3, Dart 3.14.3, generation `3.50.3.denial1`).
- **Status-bar text patch** — canonical
  `upstream-patch/0001-status-bar-text-marks.patch`: `StatusMarkState` gains
  optional `text` and makes `icon` optional; `PluginStatusMarks` draws short
  text via `StatusCapCentred`; docs hunk for source checkouts. Without it the
  plugin does not compile. For the tablet runtime copy,
  `upstream-patch/apply-runtime-patch.sh` applies only the two runtime-file
  hunks with `git apply --include=…` (no duplicated runtime patch).
- Generic Denial gamepad service exposing its read-only status socket.

## Gamepad status source (UDS only)

    $XDG_RUNTIME_DIR/denial/gamepad.sock    (same-user 0600)

`XDG_RUNTIME_DIR` is required (as in Settings); unset/empty => no socket is
tried and no mark is shown. The plugin connects via Dart
`Socket.connect(InternetAddress(path, type: InternetAddressType.unix), 0)`,
declares itself, and reads newline-delimited JSON:

```json
{"v":1,"type":"declare","app":"denial-status-plugins","role":"status","capabilities":[]}
{"v":1,"type":"state","state":{"schema":1,"connected":true,"mode":"mk","latches":["ctrl","alt","shift","esc","super"],"updated_ms":1797956000000}}
```

- `connected:false`/missing, `schema != 1`, missing/wrong `v` (`!= 1`),
  unknown `mode`, or missing/non-map `state` hide **all** gamepad/latch marks;
  non-state or malformed lines are ignored without reconnecting.
- Lines longer than 16 KiB are discarded without parsing; connection stays.
- Modes: `passthrough` (`sports_esports`, “Gamepad passthrough mode”),
  `mk` (`mouse`, “Mouse and keyboard mode”; aliases `mouse_keyboard`,
  `mouse-keyboard`, `mousekeyboard`), `aware` (`gamepad`, “Gamepad-aware UI
  mode”). Aliases `gamepad`/`pad` map to passthrough.
- `latches`: sorted subset of `ctrl`, `alt`, `shift`, `esc`, `super` (aliases
  `control`, `escape`, `meta`, `win`, `cmd`, `command`, `logo` accepted);
  badges render only in `mk`. `updated_ms` is carried by the protocol but not
  used for liveness.
- Socket absent, connect failure, EOF, stream error or `declared ok:false` =>
  no marks; reconnect with backoff 500 ms doubling to 5 s, reset after a valid
  declared/state line. No polling timer; autoDispose closes the socket and
  timers. There is no state-file fallback or legacy path.

## Performance sources

- **Power** — `/sys/class/power_supply/qcom-battmgr-bat/{current_now,voltage_now}`
  and `qcom-battmgr-usb/{online,current_now,voltage_now}` (µA × µV / 1e12 = W;
  measured USB input wins, else battery discharge draw / charge-pump power).
- **Temperatures** — `/sys/class/thermal/thermal_zone*/{type,temp}`:
  `skin-thermal` (fallback `quiet-thermal`), hottest `cpu-*`/`cpullc-*`/`gpuss-*`
  for SoC, battery zones; card shows all, mark shows skin (or SoC).
- **Network** — default route from `/proc/net/route` (lowest metric) and
  `/sys/class/net/<iface>/statistics/{rx,tx}_bytes`; first sample/interfaces
  change/counter reset re-baselines to null.
- Mark text: `3.2W`, `38°C`, `123B / 1.2K / 12K / 1.2M / 12M`. The sampler
  stream emits immediately, then every 1 s. Performance marks are `private`
  and hide below 480 (power), 640 (temperature), 760 (network) dp at text
  scale 1; the Y700 (~1737 dp) shows all.

## Build, install, test

As `yatli` inside the Denial session:

```sh
denial-plugins add /home/yatli/Projects/denial_status_plugins
bash /home/yatli/Projects/denial_status_plugins/upstream-patch/apply-runtime-patch.sh
denial-plugins apply
denial-plugins status
```

Pure-Dart checks (host or tablet, with `pubspec_overrides.yaml` pointing at
the 0.7.14 SDK/runtime paths):

    dart analyze lib tool
    dart run tool/contract_test.dart     # 81 checks (parsers + fake UDS server)
    dart run tool/performance_test.dart  # 58 checks (performance_core)
    dart run tool/check.dart [socket]    # wait ≤3 s for state + 3 samples

## Files

- `lib/denial_status_plugins.dart` — 9 `ShellStatusMark`s + 1 `ShellDashboardCard`.
- `lib/src/gamepad_state_core.dart` — state/mode parsers, socket paths.
- `lib/src/gamepad_socket.dart` — UDS `role:"status"` client (bounded lines,
  retry/backoff, declare/state parsing).
- `lib/src/gamepad_state.dart` — autoDispose Riverpod provider.
- `lib/src/performance_core.dart` — sysfs/procfs sampler + formatters.
- `lib/src/performance.dart` — autoDispose performance stream provider.
- `lib/src/performance_card.dart` — dashboard card body.
- `tool/` — `check.dart`, `contract_test.dart`, `performance_test.dart`.
- `upstream-patch/` — canonical patch, `proposal.md`, `apply-runtime-patch.sh`.
- `UPGRADE-0.7.14.md` — current upgrade/verification checklist;
  `archive/` holds superseded 0.7.9/0.7.12 checklists.

## Patch lifetime

The local patch lives in the user-owned prepared runtime copy
(`~/.local/state/denial/plugins/build-kits/<kit>/runtime`); the script refuses
paths outside `<kit>/runtime` (canonicalized), backs up the full runtime and
the two files under `~/denial-status-plugins-backup/`, and refuses a
non-pristine runtime. A Denial update / new build kit drops the patch and the
plugin's `pubspec_overrides.yaml` (pinned kit hash): re-run the script, update
the override to the new runtime's `packages/{denial_sdk,denial_flutter_sdk}`,
then `denial-plugins apply`. Restoring the two files from a backup uninstalls
the patch. Never touch `/usr/lib/denial/plugin-build-kit` or the patched
`/usr/lib/denial-apps/settings`.

## Known limitations

- `ShellQuickTile` plugin tiles render 1×1 icon-only; numeric quick tiles are
  impossible without host changes.
- The dashboard card exists only in the desktop profile; the mobile shell
  exposes no dashboard, so the status-bar text patch is the primary surface.
- One text mark is capped at `iconHeight × 12` and ellipsized; the host status
  row is not flexible, so many plugins can still crowd narrow screens.
- Mark text follows the device text scale (performance marks hide earlier at
  large scales).
- Only the gamepad mode mark appears on the lock screen; performance and latch
  marks are `private`.
- The status socket is the sole gamepad source: no controller
  (`connected:false`), socket absent/EOF and unknown state hide the marks.
