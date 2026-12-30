# Proposed upstream change: visible text in `ShellStatusMark`

Local patch `0001-status-bar-text-marks.patch` for the Y700 tablet, applied
only to the user-owned build-kit runtime copy used by `denial-plugins apply`
(see `apply-runtime-patch.sh`); never to `/usr/lib/denial/plugin-build-kit` or
the packaged Denial files.

## Problem

`ShellStatusMark` / `StatusMarkState` can draw only a single-color `IconData`
in the status bar; `label` is screen-reader text only. The host
(`PluginStatusMarks` in the status bar, shade header and lock screen) builds
`Icon(state.icon)` and nothing else, so plugins cannot show glanceable numbers
or key names (power, temperature, throughput, `Ctrl`/`Alt`/`Shift`/`Esc`/
`Super` latches).

Other surfaces do not fill the gap: `ShellQuickTile` plugin tiles are always
1×1 icon-only (`wide: false`, `title`/`subtitle` semantics-only);
`ShellDashboardCard` is desktop-profile dashboard only; `ShellLockWidget` is
lock-screen only.

## Change

1. **SDK — `StatusMarkState`** (`packages/denial_flutter_sdk/lib/status_bar.dart`):
   `icon` becomes optional `IconData?`, new optional `text` (`String?`),
   `assert(icon != null || (text != null && text != ''))`; `label` and
   `private` unchanged. `ShellStatusMark` itself is unchanged, so composition
   wiring and existing icon marks stay source-compatible (only readers of
   `state.icon` see `IconData?`).
2. **Host renderer** (`denial_desktop/.../shade/plugin_status_marks.dart`):
   each mark is a small `Row` — existing icon box when present, trimmed `text`
   in `StatusCapCentred(extent: metrics.iconHeight, fontSize:
   metrics.labelSize)` styled like built-in status labels (`ShellText.base`,
   `FontWeight.w700`, tabular figures, row foreground color), capped at
   `metrics.iconHeight * 12` and ellipsized. Semantics stay `label`;
   `private` still hides on the lock screen. Icon-only widget trees lay out
   identically.
3. **Docs** (`docs/PLUGIN_DEVELOPMENT.md`, source checkout only): status mark
   carries a single-color icon, short visible text, or both; keep text short
   and language-independent.

Text is a `String`, not a `Widget`, so the host keeps control of row height,
color, typography, centre line and lock-screen safety.

## Limitations

- One mark's width is capped, but the host status row is not flexible: many
  text marks can crowd narrow screens; plugins should keep text short and may
  hide marks by width.
- Only the host's status-label style is available (14 px bold, tabular
  figures); no rich text or multi-line marks.

## Suggested upstream tests

Extend `dart_shell/test/desktop/plugin_status_marks_test.dart`: text-only and
icon+text marks draw `Text` plus semantics; whitespace-only text is ignored;
private text mark absent on lock screen; over-long text ellipsizes within the
cap; icon-only behavior unchanged.

## Files changed

- `packages/denial_flutter_sdk/lib/status_bar.dart`
- `plugins/denial_desktop/lib/src/widgets/shade/plugin_status_marks.dart`
- `docs/PLUGIN_DEVELOPMENT.md` (checkout only; not in the runtime copy)
