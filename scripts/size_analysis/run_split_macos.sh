#!/usr/bin/env bash
# macOS: libazul.dylib and libazul.a built as CI builds them (all three crate types), and built apart.
#   scripts/remote.sh run <ref> macos-15 'bash scripts/size_analysis/run_split_macos.sh' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}"; FEATURES="${FEATURES:-dist}"; T=target/prod-release
mkdir -p "$OUT"
measure() { # name
  ls -l "$T/libazul.dylib" "$T/libazul.a" 2>/dev/null | tee -a "$OUT/sizes_$1.txt"
  if [ -f "$T/libazul.a" ]; then
    cp "$T/libazul.a" "$OUT/a_$1.a"
    bash scripts/strip_staticlib.sh "$OUT/a_$1.a" 2>&1 | tail -n 1
    strip -S -x "$OUT/a_$1.a" || true
    ls -l "$OUT/a_$1.a" | tee -a "$OUT/sizes_$1.txt"
    rm -f "$OUT/a_$1.a"
  fi
  if [ -f "$T/libazul.dylib" ]; then cp "$T/libazul.dylib" "$OUT/d_$1.dylib"; strip -x "$OUT/d_$1.dylib"; ls -l "$OUT/d_$1.dylib" | tee -a "$OUT/sizes_$1.txt"; rm -f "$OUT/d_$1.dylib"; fi
}
start=$(date +%s)
cargo build --profile prod-release -p azul-dll --features "$FEATURES" 2>&1 | tail -n 1
echo "[as_ci] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
measure as_ci
rm -f "$T/libazul.a" "$T/libazul.dylib"
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features "$FEATURES" --lib --crate-type cdylib --crate-type rlib 2>&1 | tail -n 1
echo "[cdylib+rlib] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
measure cdylib_rlib
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features "$FEATURES" --lib --crate-type staticlib 2>&1 | tail -n 1
echo "[staticlib] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
measure staticlib
echo "=== END ==="
