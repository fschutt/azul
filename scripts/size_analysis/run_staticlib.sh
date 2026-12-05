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
echo "=== END ==="
