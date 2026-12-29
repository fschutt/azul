#!/usr/bin/env bash
# Builds the macOS libazul.dylib that ships (prod-release) WITH its symbol table and measures it.
#   scripts/remote.sh run <ref> macos-15 'bash scripts/size_analysis/run_macos.sh' --codegen --artifacts $'size-out/*.txt\nsize-out/*.xz'
# Environment: OUT (default size-out), FEATURES (default dist), PROFILE (default prod-release).
set -uo pipefail
OUT="${OUT:-size-out}"
FEATURES="${FEATURES:-dist}"
PROFILE="${PROFILE:-prod-release}"
mkdir -p "$OUT"
export CARGO_PROFILE_PROD_RELEASE_STRIP=none
command -v rustfilt >/dev/null || cargo install rustfilt --version 0.2.2 --locked --quiet || exit 1
start=$(date +%s)
cargo build --profile "$PROFILE" -p azul-dll --features "$FEATURES" 2>&1 | tail -n 15
status=${PIPESTATUS[0]}
echo "build exit $status after $(( $(date +%s) - start )) s"
[ "$status" -eq 0 ] || exit "$status"
LIB="target/$PROFILE/libazul.dylib"
ls -l "$LIB" "target/$PROFILE/libazul.a" | tee "$OUT/size_unstripped.txt"
cp "$LIB" "$OUT/libazul.stripped.dylib"
strip -x "$OUT/libazul.stripped.dylib" && ls -l "$OUT/libazul.stripped.dylib" | tee "$OUT/size_stripped.txt"
size -m -l "$LIB" > "$OUT/size_m.txt"
otool -l "$LIB" | grep -A4 -E 'LC_(SYMTAB|DYLD_|FUNCTION_STARTS|DATA_IN_CODE|DYSYMTAB|BUILD_VERSION|LOAD_DYLIB)' > "$OUT/load_commands.txt"
nm -gU "$LIB" | awk '{print $NF}' | sort > "$OUT/exports.txt"
wc -l "$OUT/exports.txt"
otool -L "$LIB" > "$OUT/linked_libs.txt"
otool -l "$LIB" | grep -A3 LC_BUILD_VERSION
python3 scripts/size_analysis/macho_to_tsv.py "$LIB" "$OUT/symbols.tsv" 2>&1 | tail -n 30
python3 scripts/size_analysis/text_from_tsv.py "$OUT/symbols.tsv" --section "__TEXT,__text" > "$OUT/analysis.txt" 2>&1
git fetch -q --depth=1 origin ci-wip/pages-size 2>/dev/null \
  && git show FETCH_HEAD:scripts/libazul_size_by_crate.py > "$OUT/by_crate.py"
cat "$OUT/size_m.txt" | head -n 60
echo "=== ANALYSIS ==="
cat "$OUT/analysis.txt"
xz -T0 -6 "$OUT/symbols.tsv"
echo "=== END ==="
