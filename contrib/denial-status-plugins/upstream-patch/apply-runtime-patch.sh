#!/usr/bin/env bash
# Apply the canonical status-bar text-mark patch's two runtime hunks to the
# user-owned build-kit runtime copy (never the system kit or Settings binary).
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
patch="$here/0001-status-bar-text-marks.patch"
[[ -f "$patch" ]] || { echo "Missing patch: $patch" >&2; exit 1; }
command -v git >/dev/null 2>&1 || { echo "git is required" >&2; exit 1; }
runtime="$(denial-plugins prepare | python3 -c 'import json,sys; print(json.load(sys.stdin)["runtime"])')"
home="$(realpath -e -- "$HOME")"
kits="$home/.local/state/denial/plugins/build-kits"
[[ -d "$kits" ]] || { echo "Refusing runtime: missing $kits" >&2; exit 1; }
kits="$(realpath -e -- "$kits")"
rt="$(realpath -e -- "$runtime")"
rel="${rt#"$kits"/}"
kit="${rel%%/*}"
rest="${rel#*/}"
if [[ "$rt" != "$kits"/*/runtime || -z "$kit" || "$kit" == "." || "$kit" == ".." || "$kit" == */* || "$rest" != "runtime" ]]; then
  echo "Refusing runtime outside $kits/<kit>/runtime: $runtime -> $rt" >&2
  exit 1
fi
runtime="$rt"
echo "runtime: $runtime"
files=(
  packages/denial_flutter_sdk/lib/status_bar.dart
  plugins/denial_desktop/lib/src/widgets/shade/plugin_status_marks.dart
)
args=()
for f in "${files[@]}"; do args+=(--include="$f"); done
if (cd "$runtime" && git apply -R --check "${args[@]}" "$patch") >/dev/null 2>&1; then
  echo "Patch already applied to $runtime"
  exit 0
fi
log="$(mktemp)"
trap 'rm -f "$log"' EXIT
if ! (cd "$runtime" && git apply --check "${args[@]}" "$patch") >"$log" 2>&1; then
  cat "$log" >&2
  echo "Runtime is not pristine for this patch (older revision or other edits)." >&2
  echo "Restore the two files from ~/denial-status-plugins-backup/runtime-orig-*/ and rerun. Nothing was written." >&2
  exit 1
fi
stamp="$(date +%Y%m%d-%H%M%S)"
full="$HOME/denial-status-plugins-backup/runtime-orig-$stamp"
files_bak="$HOME/denial-status-plugins-backup/$stamp"
mkdir -p "$full" "$files_bak"
cp -a "$runtime/." "$full/"
for f in "${files[@]}"; do
  mkdir -p "$files_bak/$(dirname "$f")"
  cp -a "$runtime/$f" "$files_bak/$f"
done
echo "full backup: $full"
echo "file backup: $files_bak"
(cd "$runtime" && git apply "${args[@]}" "$patch")
echo "Applied status-bar text-mark patch to $runtime"
