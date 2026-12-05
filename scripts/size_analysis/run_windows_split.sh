#!/usr/bin/env bash
# The shipping recipe of the Windows library as CI runs it: the shared library with the rlib, then the static library alone.
#   scripts/remote.sh run <ref> windows-2022 'bash scripts/size_analysis/run_windows_split.sh' --codegen
set -uo pipefail
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features="dist" --lib --crate-type cdylib --crate-type rlib 2>&1 | tail -n 2
echo "[shared] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l target/prod-release/azul.dll target/prod-release/azul.dll.lib target/prod-release/azul.lib 2>&1
start=$(date +%s)
cargo rustc --profile prod-release -p azul-dll --features="dist" --lib --crate-type staticlib 2>&1 | tail -n 2
echo "[static] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l target/prod-release/azul.dll target/prod-release/azul.dll.lib target/prod-release/azul.lib 2>&1
cp target/prod-release/azul.lib /tmp/azul.lib.shipped 2>/dev/null && bash scripts/strip_staticlib.sh /tmp/azul.lib.shipped 2>&1 | tail -n 1
ls -l /tmp/azul.lib.shipped 2>&1
echo "=== END ==="
