#!/usr/bin/env bash
# Windows: azul.dll and azul.lib as CI builds them, and azul.lib built alone (crate type staticlib), with the build times.
#   scripts/remote.sh run <ref> windows-2022 'bash scripts/size_analysis/run_windows_crate_types.sh' --codegen --artifacts $'size-out/*.txt'
set -uo pipefail
OUT="${OUT:-size-out}"; FEATURES="${FEATURES:-dist}"; T=target/prod-release
mkdir -p "$OUT"
start=$(date +%s)
cargo build --profile prod-release -p azul-dll --features "$FEATURES" 2>&1 | tail -n 2
echo "[as_ci] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l "$T"/azul.dll "$T"/azul.lib "$T"/azul.dll.lib | tee "$OUT/sizes_as_ci.txt"
bash scripts/strip_staticlib.sh "$T/azul.lib" 2>&1 | tail -n 2
ls -l "$T/azul.lib" | tee -a "$OUT/sizes_as_ci.txt"
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features "$FEATURES" --lib --crate-type staticlib 2>&1 | tail -n 2
echo "[static_only] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l "$T/azul.lib" | tee "$OUT/sizes_static_only.txt"
bash scripts/strip_staticlib.sh "$T/azul.lib" 2>&1 | tail -n 2
ls -l "$T/azul.lib" | tee -a "$OUT/sizes_static_only.txt"
echo "=== END ==="
