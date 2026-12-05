#!/usr/bin/env bash
# The static library built alone (crate type staticlib), against the one built next to the cdylib and the rlib.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/run_static_only.sh' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}"; FEATURES="${FEATURES:-dist}"; T=target/prod-release
mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev binutils >/dev/null 2>&1 || true
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features "$FEATURES" --lib --crate-type staticlib 2>&1 | tail -n 3
echo "[static_only] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
cp "$T/libazul.a" "$OUT/static_only.a"
ls -l "$OUT/static_only.a"
bash scripts/strip_staticlib.sh "$OUT/static_only.a" 2>&1 | tail -n 1
strip --strip-debug --strip-unneeded "$OUT/static_only.a" || true
ls -l "$OUT/static_only.a" | tee "$OUT/static_only_sizes.txt"
python3 scripts/size_analysis/archive_sections.py "$OUT/static_only.a" --top 14 | tee "$OUT/static_only_archive.txt"
nm --defined-only -g "$OUT/static_only.a" 2>/dev/null | awk '$2 ~ /^[TtWwVvRrDdBb]$/ && $3 ~ /^(Az|az_)/ {print $3}' | sort -u | wc -l
rm -f "$OUT/static_only.a"
echo "=== END ==="
