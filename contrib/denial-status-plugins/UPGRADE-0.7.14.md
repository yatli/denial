# Denial 0.7.14 upgrade checklist — status-bar plugin + SDK text-mark patch

Host prep 2026-12-30; supersedes `archive/UPGRADE-0.7.12.md` (kept intact).
0.7.14 packages are installed on the tablet; **tablet steps wait for the new
0.7.14 build-kit/session and the master's user-idle go.**

## Host verification (v0.7.14 = tag `66938f64`)

- `packages/denial_flutter_sdk/lib/status_bar.dart` and
  `plugins/denial_desktop/lib/src/widgets/shade/plugin_status_marks.dart` are
  **byte-identical to v0.7.7/0.7.8/0.7.9/0.7.12/0.7.14**.
- `docs/PLUGIN_DEVELOPMENT.md` changed +25/−1 elsewhere (“Start a program”
  ~line 551, `screenCornersProvider` ~line 992); status-mark section untouched.
  Full patch's docs hunk applies at offset +22; runtime hunks apply cleanly.
- Canonical single patch `0001-status-bar-text-marks.patch` (duplicate
  `.runtime.patch` removed; script applies two runtime files via
  `git apply --include`). Hash unchanged:
  `87a0180ecec50aca9742366b8dfee0129e5181a6b1ae340b72eceda6d162cb6f`.
  Verified against worktree `research/denial-0714-delta`.
- Host Flutter 3.50.3 (upstream rev `493b58a7f9`, fork rev `d427f684…`, Dart
  3.14.3, generation `3.50.3.denial1`): patched `status_bar.dart` → analyze
  clean; patched `plugin_status_marks.dart` → clean; plugin `lib`+`tool` vs
  v0.7.14 SDK → clean; `tool/contract_test.dart` **TOTAL=81 ALL OK**;
  `tool/performance_test.dart` **TOTAL=58 ALL OK**.
- Cold-review fixes (rounds 1+2): 16 KiB line cap (16384 accepted, 16385
  ignored), abort chunk after `declared ok:false`, immediate first performance
  sample, XDG_RUNTIME_DIR required (no hardcoded uid path), missing/wrong `v`
  hides marks, `tool/check.dart` waits ≤3 s for non-null state, canonicalized
  runtime-path guard in `apply-runtime-patch.sh`, UDS-only (no state-file
  polling/fallback).
- **API changes affecting marks/card: none.** Unchanged v0.7.12→v0.7.14:
  `status_bar.dart`, `dashboard.dart`, `lock_screen.dart`, `theme.dart`,
  `tokens.dart`, `plugin_settings.dart`, `shell_theme.dart`,
  `plugin_status_marks.dart`, `status_glyphs.dart`, `panel_composition.dart`,
  `default_shell_app.dart`, `denial_desktop.dart`, SDK/desktop pubspecs.
  v0.7.14 changes are elsewhere (SDK rendering/window-plane/backdrop/l10n/
  home-grid/display-layout/mobile-network/shell-settings/front-camera+
  screen-corners/stay-awake/state/system-services; desktop secure-stage/
  keyboard-swipe/panel-transition/input-layout/desktop_shell).
- **Settings lock**: `settings/SOURCE_LOCK.json` pins denial-apps
  `cdd88e03da1fd0234648dd07ac9625e5ea92ddb5`, gpui
  `1529971023a4ab097614eeb07494b3fe390e7948` — matches
  `setup/tablet/build-denial-settings.sh`. Record
  `/usr/lib/denial-apps/settings` and never overwrite the patched binary.

### Expected runtime hashes (0.7.14 build-kit copy)

| Runtime file | Pristine | Patched |
|---|---|---|
| `packages/denial_flutter_sdk/lib/status_bar.dart` | `41980dacb549ddb22019edca6579151a30ba6027396dcc4b3c8e433a211f9ae1` | `0b4c9adcfb201e510da44f9c28e094fad03e4ac4c4611aec163dd4c1fe82fdd9` |
| `plugins/denial_desktop/lib/src/widgets/shade/plugin_status_marks.dart` | `de8cebe975e053565b642b74b38a9a334265f348941e1784e16edda911b47511` | `19c3696e66bea357954d6a598bf820aa84b00e757b3ecd4f973302ff20ca228e` |

The 0.7.14 build-kit hash differs from older kits; always resolve `runtime`
via `denial-plugins prepare` (the script refuses paths outside the canonical
`$HOME/.local/state/denial/plugins/build-kits/<one-component>/runtime`).

## Tablet checklist (run as `yatli` in the Denial session)

From root SSH prefix with `runuser -u yatli -- env HOME=/home/yatli
XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-1 DISPLAY=:0
DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus`.

### 0. Record pre-state (optional)

```sh
mkdir -p ~/denial-status-plugins-backup/0.7.14-pre
cp -a ~/.local/state/denial/plugins/selection.json ~/.config/denial/plugin-composition.json ~/denial-status-plugins-backup/0.7.14-pre/ 2>/dev/null || true
cp -a ~/Projects/denial_status_plugins ~/denial-status-plugins-backup/0.7.14-pre/plugin-src
sha256sum /usr/lib/denial-apps/settings   # record; never overwrite (lock cdd88e0…/1529971…)
```

Old 0.7.7 backups under `~/denial-status-plugins-backup/` and
`~/denial-osk-backup/` stay untouched.

### 1. Confirm packages/session

```sh
pacman -Q denial denial-plugin-manager denial-flutter-engine
denial-plugins status
ls -l "$XDG_RUNTIME_DIR/denial/gamepad.sock" 2>&1   # gamepad status source
```

After the update `deniald` may try `denial-plugins resume` before the runtime
patch; that build fails harmlessly (keeps packaged shell). Do not retry until
step 4.

### 2. Prepare kit and discover runtime

```sh
TOOLS="$(denial-plugins prepare)"
RUNTIME="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["runtime"])' <<<"$TOOLS")"
FLUTTER="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["flutter"])' <<<"$TOOLS")"
DART="$(python3 -c 'import json,sys; print(json.load(sys.stdin)["dart"])' <<<"$TOOLS")"
echo "$RUNTIME"
sha256sum "$RUNTIME/packages/denial_flutter_sdk/lib/status_bar.dart" \
  "$RUNTIME/plugins/denial_desktop/lib/src/widgets/shade/plugin_status_marks.dart"
```

Expected: the pristine hashes above. If not, stop and inspect.

### 3. Sync plugin source, rewrite kit-pinned overrides

From host (workspace):

```sh
rsync -az --delete --exclude='.dart_tool/' --exclude='pubspec.lock' \
  --exclude='pubspec_overrides.yaml' \
  -e "ssh -i ~/.ssh/y700_key -o StrictHostKeyChecking=no" \
  setup/tablet/denial-status-plugins/ root@192.168.50.43:/home/yatli/Projects/denial_status_plugins/
ssh -i ~/.ssh/y700_key root@192.168.50.43 'chown -R yatli:yatli /home/yatli/Projects/denial_status_plugins'
```

On tablet:

```sh
cat > ~/Projects/denial_status_plugins/pubspec_overrides.yaml <<EOF
dependency_overrides:
  denial_sdk:
    path: $RUNTIME/packages/denial_sdk
  denial_flutter_sdk:
    path: $RUNTIME/packages/denial_flutter_sdk
EOF
```

### 4. Apply runtime patch (backs up first) and verify hashes

```sh
bash ~/Projects/denial_status_plugins/upstream-patch/apply-runtime-patch.sh
sha256sum "$RUNTIME/packages/denial_flutter_sdk/lib/status_bar.dart" \
  "$RUNTIME/plugins/denial_desktop/lib/src/widgets/shade/plugin_status_marks.dart"
```

Expected: patched hashes above. Script refuses non-pristine runtimes (writes
nothing); backups: `~/denial-status-plugins-backup/runtime-orig-<stamp>/` and
`<stamp>/…`.

### 5. Analyze/tests against runtime

```sh
cd ~/Projects/denial_status_plugins
"$FLUTTER" pub get
"$DART" analyze lib tool
"$DART" run tool/contract_test.dart
"$DART" run tool/performance_test.dart
```

### 6. Selection check, 7. Apply (user idle; ~36 s shell switch)

```sh
denial-plugins status
# only if missing: denial-plugins add ~/Projects/denial_status_plugins
denial-plugins apply
```

Failure keeps the running desktop. A build-kit verification error means stop,
restore runtime files from the step-4 backup, and report.

### 8. Verify

```sh
denial-plugins status
CAND="$(python3 -c 'import json; print(json.load(open("/home/yatli/.config/denial/plugin-composition.json"))["selected"])')"
D="$(dirname "$CAND")"
python3 - "$D/app/lib/composition.g.dart" <<'PY'
import re, sys
s = open(sys.argv[1]).read()
decl = {m.group(2): m.group(1) for m in re.finditer(r"final p\d+\.(\w+) (provider\d+) =", s)}
for key, kind in [("statusMarks", "ShellStatusMark"), ("dashboardCards", "ShellDashboardCard")]:
    m = re.search(rf"{key}: <p\d+\.{kind}>\[([^\]]*)\]", s)
    print(key, [decl.get(x.strip(), x.strip()) for x in m.group(1).split(",") if x.strip()])
PY
sha256sum /usr/lib/denial-apps/settings
```

Expected status marks: `GamepadModeMark, Latch1CtrlMark, Latch2AltMark,
Latch3ShiftMark, Latch4EscMark, Latch5SuperMark, Perf1PowerMark,
Perf2TemperatureMark, Perf3NetworkMark`; cards: `PerformanceDashboardCard`.
Status bar: `[gamepad icon] <x.x>W <xx>°C ↓… ↑…` + Wi-Fi/battery; `mk` adds
latch badges; `aware` shows `gamepad`. Settings hash unchanged.

### 9. Rollback

- Bad candidate: `denial-plugins undo` or `denialctl ui restore`.
- Runtime: restore two files from
  `~/denial-status-plugins-backup/runtime-orig-<stamp>/` (or reverse-apply
  `(cd "$RUNTIME" && git apply -R --include=packages/denial_flutter_sdk/lib/status_bar.dart --include=plugins/denial_desktop/lib/src/widgets/shade/plugin_status_marks.dart <patch>)`).
  Remove `denial_status_plugins` from selection before applying on unpatched
  runtime. Never overwrite `/usr/lib/denial-apps/settings`.
