#!/usr/bin/env bash
# The shared library and the static library built apart: libazul.so from the crate types cdylib + rlib, libazul.a from staticlib alone.
# CI builds both in one run with all three crate types, which makes rustc export every public Rust function from the archive.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_split.sh' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}"; FEATURES="${FEATURES:-dist}"; T=target/prod-release
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang lld libgl1-mesa-dev libx11-dev libv4l-dev binutils >/dev/null 2>&1 || true
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features "$FEATURES" --lib --crate-type cdylib --crate-type rlib 2>&1 | tail -n 2
echo "[cdylib+rlib] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
strip -o "$OUT/libazul.stripped.so" "$T/libazul.so"; ls -l "$T/libazul.so" "$OUT/libazul.stripped.so" | tee "$OUT/sizes.txt"
nm -D --defined-only "$T/libazul.so" | awk '{print $3}' | sort > "$OUT/exports_so.txt"; wc -l "$OUT/exports_so.txt"
cp "$OUT/libazul.stripped.so" "$OUT/libazul.so.keep"
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features "$FEATURES" --lib --crate-type staticlib 2>&1 | tail -n 2
echo "[staticlib] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l "$T/libazul.a" | tee -a "$OUT/sizes.txt"
cp "$T/libazul.a" "$OUT/libazul.a"
bash scripts/strip_staticlib.sh "$OUT/libazul.a" 2>&1 | tail -n 1
strip --strip-debug --strip-unneeded "$OUT/libazul.a" || true
ls -l "$OUT/libazul.a" | tee -a "$OUT/sizes.txt"
python3 scripts/size_analysis/archive_sections.py "$OUT/libazul.a" --top 12 | tee "$OUT/archive.txt"
nm --defined-only -g "$OUT/libazul.a" 2>/dev/null | awk '$2 ~ /^[TtWwVvRrDdBb]$/ {print $3}' | sort -u | comm -12 - "$OUT/exports_so.txt" > "$OUT/exports_in_a.txt"
echo "the exports of the .so that the .a defines: $(wc -l < "$OUT/exports_in_a.txt") of $(wc -l < "$OUT/exports_so.txt")"
cat > "$OUT/t.c" <<'CEOF'
#include <stdio.h>
#include "azul.h"
int main(void) {
  AzString s = AzString_copyFromBytes((const uint8_t*)"hello static", 0, 12);
  printf("len %zu\n", (size_t)s.vec.len);
  AzString_delete(&s);
  return 0;
}
CEOF
for ld in bfd lld; do
  echo "--- link with $ld"
  clang -std=c99 -I target/codegen "$OUT/t.c" "$OUT/libazul.a" -lpthread -ldl -lm -lstdc++ -lgcc_s -fuse-ld=$ld -Wl,--gc-sections -o "$OUT/t_$ld" 2>&1 | tail -n 5
  "$OUT/t_$ld" 2>&1 | tail -n 1
  ls -l "$OUT/t_$ld" | tee -a "$OUT/sizes.txt"
done
rm -f "$OUT/libazul.a" "$OUT/libazul.so.keep" "$OUT/libazul.stripped.so" "$OUT"/t_bfd "$OUT"/t_lld
echo "=== END ==="
