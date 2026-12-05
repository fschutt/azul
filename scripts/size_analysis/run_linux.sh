#!/usr/bin/env bash
# Builds the libazul that ships (linux, prod-release) WITH its symbol table, and measures it.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_linux.sh' --codegen --artifacts $'size-out/**'
# Environment: OUT (default size-out), EXTRA_ENV (words `NAME=value` put in front of cargo), FEATURES (default dist),
#              PROFILE (default prod-release), SKIP_TREE=1 (no cargo tree).
set -uo pipefail
OUT="${OUT:-size-out}"
FEATURES="${FEATURES:-dist}"
PROFILE="${PROFILE:-prod-release}"
mkdir -p "$OUT"
# CODE_REF: measure the code of another commit with these scripts. The sources and the manifests of that
# commit are put over this tree, then the bindings are made from them (do not pass --codegen to remote.sh).
if [ -n "${CODE_REF:-}" ]; then
  git fetch -q --depth=1 origin "$CODE_REF" || exit 1
  git checkout -q FETCH_HEAD -- css core layout dll webrender doc Cargo.toml Cargo.lock api.json || exit 1
  git log --oneline -1 FETCH_HEAD
  cargo run -r -p azul-doc codegen all > "$OUT/codegen.log" 2>&1 || { tail -n 20 "$OUT/codegen.log"; exit 1; }
fi
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev binutils bloaty >/dev/null 2>&1 || true

# Stripping removes only the symbol table: the code is the one that ships.
export CARGO_PROFILE_PROD_RELEASE_STRIP=none
rustc -vV | tee "$OUT/rustc.txt"
start=$(date +%s)
# shellcheck disable=SC2086
env ${EXTRA_ENV:-} cargo build --profile "$PROFILE" -p azul-dll --features "$FEATURES" 2>&1 | tail -n 25
status=${PIPESTATUS[0]}
echo "build exit $status after $(( $(date +%s) - start )) s"
[ "$status" -eq 0 ] || exit "$status"

LIB="target/$PROFILE/libazul.so"
ls -l "$LIB" | tee "$OUT/size_unstripped.txt"
strip -o "$OUT/libazul.stripped.so" "$LIB"
ls -l "$OUT/libazul.stripped.so" | tee "$OUT/size_stripped.txt"
nm -D --defined-only "$LIB" | awk '{print $3}' | sort > "$OUT/exports.txt"
wc -l "$OUT/exports.txt"
readelf -SW "$LIB" > "$OUT/sections.txt"
readelf -lW "$LIB" > "$OUT/segments.txt"
readelf -dW "$LIB" > "$OUT/dynamic.txt"
readelf -p .comment "$LIB" > "$OUT/comment.txt" 2>&1
cp "$LIB" "$OUT/libazul.unstripped.so"

python3 scripts/size_analysis/analyze_elf.py "$LIB" --out "$OUT" > "$OUT/analysis.txt" 2>&1
echo "analysis exit $?"
git fetch -q --depth=1 origin ci-wip/pages-size 2>/dev/null \
  && git show FETCH_HEAD:scripts/libazul_size_by_crate.py > "$OUT/by_crate.py" \
  && python3 "$OUT/by_crate.py" "$LIB" --top 70 > "$OUT/by_crate.txt" 2>&1
bloaty -d sections -n 30 "$LIB" > "$OUT/bloaty_sections.txt" 2>&1 || true
xz -T0 -6 -k "$OUT/symbols.tsv" 2>/dev/null && rm -f "$OUT/symbols.tsv"
xz -T0 -6 -k "$OUT/relocs.tsv" 2>/dev/null && rm -f "$OUT/relocs.tsv"

if [ -z "${SKIP_TREE:-}" ]; then
  cargo tree -p azul-dll --features "$FEATURES" --target x86_64-unknown-linux-gnu -d > "$OUT/tree_duplicates.txt" 2>&1 || true
  cargo tree -p azul-dll --features "$FEATURES" --target x86_64-unknown-linux-gnu --prefix none -e normal 2>/dev/null | sort -u > "$OUT/tree_crates.txt" || true
  wc -l "$OUT/tree_crates.txt"
  cargo tree -p azul-dll --features "$FEATURES" --target x86_64-unknown-linux-gnu -e features --prefix none 2>/dev/null | sort -u > "$OUT/tree_features.txt" || true
fi

echo "=== ANALYSIS ==="
cat "$OUT/analysis.txt"
echo "=== BY CRATE (scripts/libazul_size_by_crate.py of ci-wip/pages-size) ==="
cat "$OUT/by_crate.txt" 2>/dev/null
echo "=== BLOATY SECTIONS ==="
cat "$OUT/bloaty_sections.txt"
echo "=== DUPLICATE CRATES ==="
cat "$OUT/tree_duplicates.txt" 2>/dev/null | head -400
echo "=== END ==="
