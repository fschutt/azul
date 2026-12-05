#!/usr/bin/env bash
# The shipped libazul.so and libazul.a, built the way CI builds them and built without the `rlib` crate type.
# azul-dll lists crate-type cdylib, staticlib and rlib. An rlib makes rustc export every public Rust symbol of every crate,
# and the linker of a static archive cannot drop them again. Without it, LTO drops what no C function reaches.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_crate_types.sh' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}"
FEATURES="${FEATURES:-dist}"
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev binutils >/dev/null 2>&1 || true
T=target/prod-release

build_and_measure() { # name command...
  local name="$1"; shift
  local start; start=$(date +%s)
  "$@" 2>&1 | tail -n 3
  local status=${PIPESTATUS[0]}
  echo "[$name] build exit $status after $(( $(date +%s) - start )) s"
  [ "$status" -eq 0 ] || return "$status"
  mkdir -p "$OUT/$name"
  cp "$T/libazul.so" "$OUT/$name/libazul.so"
  cp "$T/libazul.a" "$OUT/$name/libazul.a"
  bash scripts/strip_staticlib.sh "$OUT/$name/libazul.a" 2>&1 | tail -n 1
  strip --strip-debug --strip-unneeded "$OUT/$name/libazul.a" || true
  nm -D --defined-only "$OUT/$name/libazul.so" | awk '{print $3}' | sort > "$OUT/$name/exports_so.txt"
  nm --defined-only -g "$OUT/$name/libazul.a" 2>/dev/null | awk '$2 ~ /^[TtWwVvRrDdBb]$/ && $3 ~ /^(Az|az_)/ {print $3}' | sort -u > "$OUT/$name/az_syms_a.txt"
  ls -l "$OUT/$name/libazul.so" "$OUT/$name/libazul.a" | tee "$OUT/$name/sizes.txt"
  wc -l "$OUT/$name/exports_so.txt" "$OUT/$name/az_syms_a.txt"
  python3 scripts/size_analysis/archive_sections.py "$OUT/$name/libazul.a" --top 12 | tee "$OUT/$name/archive.txt"
  readelf -SW "$OUT/$name/libazul.so" | grep -E " \.(text|rodata|eh_frame|rela.dyn|data.rel.ro|dynsym|dynstr) " | tee "$OUT/$name/so_sections.txt"
}

build_and_measure as_ci cargo build --profile prod-release -p azul-dll --features "$FEATURES"
build_and_measure no_rlib cargo rustc --profile prod-release -p azul-dll --features "$FEATURES" --lib --crate-type cdylib --crate-type staticlib

echo "=== exported symbols of the .so: as_ci against no_rlib"
diff "$OUT/as_ci/exports_so.txt" "$OUT/no_rlib/exports_so.txt" | head -n 20
echo "diff exit ${PIPESTATUS[0]}"
echo "=== Az symbols of the .a: as_ci against no_rlib"
diff "$OUT/as_ci/az_syms_a.txt" "$OUT/no_rlib/az_syms_a.txt" | head -n 20

# A C program linked against each archive and each shared library must print the same.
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
for v in as_ci no_rlib; do
  echo "--- static $v"
  clang -std=c99 -I target/codegen "$OUT/t.c" "$OUT/$v/libazul.a" -lpthread -ldl -lm -lstdc++ -lgcc_s -o "$OUT/t_static_$v" 2>&1 | tail -n 8
  "$OUT/t_static_$v" 2>&1 | tail -n 3
  echo "--- shared $v"
  clang -std=c99 -I target/codegen "$OUT/t.c" -L"$OUT/$v" -lazul -Wl,-rpath,"$PWD/$OUT/$v" -o "$OUT/t_shared_$v" 2>&1 | tail -n 8
  "$OUT/t_shared_$v" 2>&1 | tail -n 3
done
rm -f "$OUT"/as_ci/libazul.so "$OUT"/as_ci/libazul.a "$OUT"/no_rlib/libazul.so "$OUT"/no_rlib/libazul.a "$OUT"/t_static_* "$OUT"/t_shared_*
echo "=== END ==="
