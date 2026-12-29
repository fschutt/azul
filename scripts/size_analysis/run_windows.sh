#!/usr/bin/env bash
# Builds the Windows azul.dll that ships (prod-release) with a link map and measures it.
#   scripts/remote.sh run <ref> windows-2022 'bash scripts/size_analysis/run_windows.sh' --codegen --artifacts $'size-out/*.txt\nsize-out/*.xz'
set -uo pipefail
OUT="${OUT:-size-out}"
FEATURES="${FEATURES:-dist}"
PROFILE="${PROFILE:-prod-release}"
mkdir -p "$OUT"
command -v rustfilt >/dev/null || cargo install rustfilt --version 0.2.2 --locked --quiet || exit 1
start=$(date +%s)
cargo rustc --profile "$PROFILE" -p azul-dll --features "$FEATURES" --lib -- -C link-arg=/MAP:azul.map 2>&1 | tail -n 15
status=${PIPESTATUS[0]}
echo "build exit $status after $(( $(date +%s) - start )) s"
[ "$status" -eq 0 ] || exit "$status"
DLL="target/$PROFILE/azul.dll"
ls -l "$DLL" "target/$PROFILE/azul.lib" | tee "$OUT/size.txt"
MAP="$(ls -t target/$PROFILE/deps/azul*.map azul.map 2>/dev/null | head -n 1)"
echo "map: $MAP"
python3 scripts/size_analysis/pe_info.py "$DLL" ${MAP:+--map "$MAP" --tsv "$OUT/symbols.tsv"} 2>&1 | tee "$OUT/pe_info.txt"
[ -f "$OUT/symbols.tsv" ] && python3 scripts/size_analysis/text_from_tsv.py "$OUT/symbols.tsv" --section ".text" > "$OUT/analysis.txt" 2>&1
echo "=== ANALYSIS ==="
cat "$OUT/analysis.txt" 2>/dev/null
[ -f "$OUT/symbols.tsv" ] && xz -T0 -6 "$OUT/symbols.tsv"
echo "=== END ==="
