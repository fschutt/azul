#!/usr/bin/env bash
# The Python extension (azul.so) as CI builds it, without the staticlib and rlib it never uses, and with thin LTO.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_pyext.sh' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}"
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev binutils >/dev/null 2>&1 || true
sudo fallocate -l 12G /mnt/azul-swap && sudo chmod 600 /mnt/azul-swap && sudo mkswap /mnt/azul-swap >/dev/null && sudo swapon /mnt/azul-swap || true
run() { # name env... -- cargo args
  local name="$1"; shift
  local start; start=$(date +%s)
  env "$@" 2>&1 | tail -n 2
  echo "[$name] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
  ls -l target/pyext/pyext/libazul.so | tee -a "$OUT/pyext_sizes.txt"
  cp target/pyext/pyext/libazul.so "$OUT/pyext_$name.so"
  strip -o "$OUT/pyext_$name.stripped.so" "$OUT/pyext_$name.so"; ls -l "$OUT/pyext_$name.stripped.so" | tee -a "$OUT/pyext_sizes.txt"
  rm -f "$OUT/pyext_$name.so" "$OUT/pyext_$name.stripped.so"
}
F='--features=python-extension'
run as_ci cargo build --profile pyext -p azul-dll --lib "$F" --target-dir target/pyext
run cdylib_only cargo rustc --profile pyext -p azul-dll --lib "$F" --target-dir target/pyext --crate-type cdylib
run cdylib_thin_lto CARGO_PROFILE_PYEXT_LTO=thin cargo rustc --profile pyext -p azul-dll --lib "$F" --target-dir target/pyext --crate-type cdylib
# the debug-server library (libazuldbg.so): only its cdylib ships
sdir() { ls -l target/dbg/prod-release/libazul.so | tee -a "$OUT/dbg_sizes.txt"; cp target/dbg/prod-release/libazul.so "$OUT/dbg_$1.so"; strip -o "$OUT/dbg_$1.stripped.so" "$OUT/dbg_$1.so"; ls -l "$OUT/dbg_$1.stripped.so" | tee -a "$OUT/dbg_sizes.txt"; rm -f "$OUT/dbg_$1.so" "$OUT/dbg_$1.stripped.so"; }
D='--features=build-dll,debug-server'
start=$(date +%s); cargo build --profile prod-release -p azul-dll "$D" --target-dir target/dbg 2>&1 | tail -n 1; echo "[dbg as_ci] after $(( $(date +%s) - start )) s"; sdir as_ci
start=$(date +%s); cargo rustc --profile prod-release -p azul-dll --lib "$D" --target-dir target/dbg --crate-type cdylib --crate-type rlib 2>&1 | tail -n 1; echo "[dbg cdylib+rlib] after $(( $(date +%s) - start )) s"; sdir cdylib_rlib
start=$(date +%s); cargo rustc --profile prod-release -p azul-dll --lib "$D" --target-dir target/dbg --crate-type cdylib 2>&1 | tail -n 1; echo "[dbg cdylib only] after $(( $(date +%s) - start )) s"; sdir cdylib_only
echo "=== END ==="
