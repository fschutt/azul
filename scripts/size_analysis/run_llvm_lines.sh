#!/usr/bin/env bash
# Lines of LLVM IR per function and per number of copies, for each of our crates (cargo-llvm-lines).
# The IR is the one before linking: a generic function that exists in many copies shows up here.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_llvm_lines.sh' --codegen --artifacts $'size-out/llvm-lines/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}/llvm-lines"
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev >/dev/null 2>&1 || true
cargo install cargo-llvm-lines --locked >/dev/null 2>&1 || cargo install cargo-llvm-lines >/dev/null 2>&1
# `release` (no LTO): the lib's own IR is kept, the opt level is the shipped one.
export CARGO_PROFILE_RELEASE_DEBUG=0
for crate in azul-css azul-core azul-layout; do
  echo "=== $crate"
  start=$(date +%s)
  cargo llvm-lines --release -p "$crate" --lib > "$OUT/$crate.txt" 2> "$OUT/$crate.err"
  echo "exit $? after $(( $(date +%s) - start )) s"
  head -n 4 "$OUT/$crate.txt"
  cargo llvm-lines --release -p "$crate" --lib --sort copies 2>/dev/null | head -n 70 > "$OUT/$crate.copies.txt" || true
done
echo "=== azul-dll"
start=$(date +%s)
cargo llvm-lines --release -p azul-dll --lib --features dist > "$OUT/azul-dll.txt" 2> "$OUT/azul-dll.err"
echo "exit $? after $(( $(date +%s) - start )) s"
head -n 4 "$OUT/azul-dll.txt"
cargo llvm-lines --release -p azul-dll --lib --features dist --sort copies 2>/dev/null | head -n 100 > "$OUT/azul-dll.copies.txt" || true
for f in "$OUT"/*.txt; do
  echo "=== $f"
  head -n 60 "$f"
done
echo "=== END ==="
