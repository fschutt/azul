#!/usr/bin/env bash
# The doc tool's tests and the headless e2e corpus, as CI runs them.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/validate_doc.sh' --artifacts $'size-out-v/*.txt'
set -uo pipefail
OUT=size-out-v; mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq libv4l-dev fonts-dejavu-core fonts-liberation fonts-noto-core clang libgl1-mesa-dev libx11-dev >/dev/null 2>&1 || true
echo "=== azul-doc tests"
cargo test -r -p azul-doc --bins --no-fail-fast 2>&1 | tee "$OUT/doc_tests.txt" | grep -E "^test result|FAILED|failed" | head -n 20
echo "=== e2e headless"
cargo build -r -p azul-doc 2>&1 | tail -n 2
AZ_BACKEND=headless AZ_PATCH_VERIFY=1 ./target/release/azul-doc e2e e2e --list > "$OUT/e2e_selected.txt" 2>&1
wc -l "$OUT/e2e_selected.txt"
AZ_BACKEND=headless AZ_PATCH_VERIFY=1 timeout 1500 ./target/release/azul-doc e2e e2e 2>&1 | tee "$OUT/e2e_report.txt" | sed 's/\x1b\[[0-9;]*m//g' | grep -a "test result" | tail -n 3
echo "=== END ==="
