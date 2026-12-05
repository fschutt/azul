#!/usr/bin/env bash
# A cross target (default aarch64-unknown-linux-gnu): the library and the archive built as CI builds them with `cross`, and built apart.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_split_cross.sh aarch64-unknown-linux-gnu' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
TARGET="${1:-aarch64-unknown-linux-gnu}"
OUT="${OUT:-size-out}"; FEATURES="${FEATURES:-dist}"; T="target/$TARGET/prod-release"
mkdir -p "$OUT"
rustup target add "$TARGET"
cargo install cross --git https://github.com/cross-rs/cross --rev 8c1a8aa4b661711f4b7b6ac07c2e8929ce2f7d27 --locked >/dev/null 2>&1
measure() {
  ls -l "$T"/libazul.so "$T"/libazul.a 2>/dev/null | tee -a "$OUT/sizes_$1.txt"
  if [ -f "$T/libazul.a" ]; then cp "$T/libazul.a" "$OUT/a_$1.a"; bash scripts/strip_staticlib.sh "$OUT/a_$1.a" 2>&1 | tail -n 1; ls -l "$OUT/a_$1.a" | tee -a "$OUT/sizes_$1.txt"; rm -f "$OUT/a_$1.a"; fi
}
start=$(date +%s)
cross build --profile prod-release --target "$TARGET" -p azul-dll --features "$FEATURES" 2>&1 | tail -n 1
echo "[as_ci] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
measure as_ci
rm -f "$T/libazul.a" "$T/libazul.so"
start=$(date +%s)
cross rustc --profile prod-release --target "$TARGET" -p azul-dll --features "$FEATURES" --lib --crate-type cdylib --crate-type rlib 2>&1 | tail -n 1
echo "[cdylib+rlib] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
measure cdylib_rlib
start=$(date +%s)
cross rustc --profile prod-release --target "$TARGET" -p azul-dll --features "$FEATURES" --lib --crate-type staticlib 2>&1 | tail -n 1
echo "[staticlib] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
measure staticlib
echo "=== END ==="
