#!/usr/bin/env bash
# The doc tool's source gates that read the generator, and `azul-doc check`, as CI runs them.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/validate_doc_gate.sh' --codegen --artifacts $'size-out-v/*.txt'
set -uo pipefail
OUT=size-out-v; mkdir -p "$OUT"
sudo apt-get update -qq || true
sudo apt-get install -y -qq libv4l-dev fonts-dejavu-core clang libgl1-mesa-dev libx11-dev >/dev/null 2>&1 || true
echo "=== the doc tests that read the generated Rust (bug_classes) and the generator"
cargo test -r -p azul-doc --bins --no-fail-fast bug_classes 2>&1 | tee "$OUT/doc_gate_tests.txt" | grep -E "^test result|FAILED|failed" | head -n 10
cargo test -r -p azul-doc --bins --no-fail-fast codegen 2>&1 | tee "$OUT/doc_codegen_tests.txt" | grep -E "^test result|FAILED|failed" | head -n 10
echo "=== azul-doc check (double-drop invariant, guide links)"
cargo build -r -p azul-doc 2>&1 | tail -n 1
./target/release/azul-doc check 2>&1 | tee "$OUT/doc_check.txt" | tail -n 15
echo "check exit ${PIPESTATUS[0]}"
echo "=== END ==="
