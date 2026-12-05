#!/usr/bin/env bash
# The checks of the C API changes on a runner: the dll lib tests, the new unit tests, clippy on the files we touched.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/validate_dll.sh' --codegen --artifacts $'size-out-v/*.txt'
set -uo pipefail
OUT=size-out-v; mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq libv4l-dev fonts-dejavu-core fonts-liberation fonts-noto-core clang libgl1-mesa-dev libx11-dev >/dev/null 2>&1 || true
echo "=== the new tests"
cargo test -p azul-dll --lib --features build-dll ffi_glue 2>&1 | tail -n 12 | tee "$OUT/ffi_glue_tests.txt"
echo "=== every dll lib test (CI: cargo test -p azul-dll --lib --features build-dll)"
cargo test -p azul-dll --lib --features build-dll 2>&1 | tee "$OUT/dll_lib.txt" | grep -E "^test result|FAILED|failed|panicked" | head -n 30
grep -E "^test result" "$OUT/dll_lib.txt" | tail -n 3
echo "=== clippy of the files we touched"
cargo clippy -p azul-dll --features dist --lib 2>&1 | grep -E "ffi_glue|gl_loader" -B3 -A12 | head -n 60 | tee "$OUT/clippy_dll.txt"
echo "clippy lines for ffi_glue / gl_loader: $(wc -l < "$OUT/clippy_dll.txt")"
echo "=== END ==="
