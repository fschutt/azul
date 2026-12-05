#!/usr/bin/env bash
# Where the bytes of the shipped static library go (linux): sections, members, and what stripping does.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_staticlib.sh' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}"
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev binutils >/dev/null 2>&1 || true
start=$(date +%s)
cargo build --profile prod-release -p azul-dll --features dist 2>&1 | tail -n 5
status=${PIPESTATUS[0]}
echo "build exit $status after $(( $(date +%s) - start )) s"
[ "$status" -eq 0 ] || exit "$status"
A=target/prod-release/libazul.a
ls -l "$A" target/prod-release/libazul.so | tee "$OUT/sizes.txt"
echo "=== raw archive"
python3 scripts/size_analysis/archive_sections.py "$A" | tee "$OUT/archive_raw.txt"
bash scripts/strip_staticlib.sh "$A" 2>&1 | tail -n 3
strip --strip-debug --strip-unneeded "$A" || true
ls -l "$A" | tee -a "$OUT/sizes.txt"
echo "=== shipped archive (after CI's strip steps)"
python3 scripts/size_analysis/archive_sections.py "$A" | tee "$OUT/archive_shipped.txt"

# Pruning experiment: one relocatable object with the sections the C API reaches (rust-lld, -r with --gc-sections).
SYSROOT="$(rustc --print sysroot)"
HOST="$(rustc -vV | sed -n 's/^host: //p')"
LLD="$SYSROOT/lib/rustlib/$HOST/bin/rust-lld"
ls -l "$LLD"
cp "$A" "$OUT/libazul.shipped.a"
start=$(date +%s)
nm --defined-only -g "$A" 2>/dev/null | awk '$2 ~ /^[TtWwVvRrDdBb]$/ && $3 ~ /^(Az|az_)/ {print "--undefined=" $3}' | sort -u > "$OUT/roots.rsp"
wc -l "$OUT/roots.rsp"
"$LLD" -flavor gnu -r --gc-sections --whole-archive "$A" --no-whole-archive @"$OUT/roots.rsp" -o "$OUT/azul_pruned.o" 2>&1 | tail -n 5
echo "prune exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l "$OUT/azul_pruned.o"
rm -f "$OUT/libazul.pruned.a"
rustup component add llvm-tools >/dev/null 2>&1 || true
LLVM_AR="$SYSROOT/lib/rustlib/$HOST/bin/llvm-ar"
ls -l "$LLVM_AR"
"$LLVM_AR" rcs "$OUT/libazul.pruned.a" "$OUT/azul_pruned.o" 2>&1 | tail -n 2
ls -l "$OUT/libazul.pruned.a" | tee -a "$OUT/sizes.txt"
nm --defined-only -g "$A" 2>/dev/null | awk '$2 ~ /^[TtWwVvRrDdBb]$/ && $3 ~ /^(Az|az_)/ {print $3}' | sort -u > "$OUT/az_syms_shipped.txt"
nm --defined-only -g "$OUT/libazul.pruned.a" 2>/dev/null | awk '$2 ~ /^[TtWwVvRrDdBb]$/ && $3 ~ /^(Az|az_)/ {print $3}' | sort -u > "$OUT/az_syms_pruned.txt"
wc -l "$OUT/az_syms_shipped.txt" "$OUT/az_syms_pruned.txt"
diff "$OUT/az_syms_shipped.txt" "$OUT/az_syms_pruned.txt" | head -n 20
echo "=== pruned archive sections"
python3 scripts/size_analysis/archive_sections.py "$OUT/libazul.pruned.a" | tee "$OUT/archive_pruned.txt"
# A C program that links the archive: both must give the same output.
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
for lib in libazul.shipped.a libazul.pruned.a; do
  echo "--- link $lib"
  clang -std=c99 -I target/codegen "$OUT/t.c" "$OUT/$lib" -lpthread -ldl -lm -lstdc++ -lgcc_s -Wl,--gc-sections -o "$OUT/t_$lib" 2>&1 | tail -n 8
  "$OUT/t_$lib" 2>&1 | tail -n 3
  ls -l "$OUT/t_$lib" 2>/dev/null
  clang -std=c99 -I target/codegen "$OUT/t.c" "$OUT/$lib" -lpthread -ldl -lm -lstdc++ -lgcc_s -fuse-ld=lld -Wl,--gc-sections -o "$OUT/t2_$lib" 2>&1 | tail -n 4 && "$OUT/t2_$lib" 2>&1 | tail -n 1
done
rm -f "$OUT/libazul.shipped.a" "$OUT/azul_pruned.o" "$OUT/libazul.pruned.a"
echo "=== END ==="
