#!/usr/bin/env bash
# gate1.sh: the first gate of the office-io branch on a runner: lock, the tests of azul-office-core, the samples, the stub check of the apps.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash tools/office_io_spike/gate1.sh' --artifacts $'office-io-out/**'
set -uo pipefail
ROOT="$PWD"; OUT="$ROOT/office-io-out"
mkdir -p "$OUT"
echo "=== lock"
cargo update -p zip@9.0.5 --precise 9.1.3 2>&1 | tail -5
cp Cargo.lock "$OUT/Cargo.lock"
git diff --stat -- Cargo.lock | tail -1
echo "=== azoffice tests"
cargo test -p azul-office-core --features docx,pptx > "$OUT/azoffice-test.log" 2>&1
echo "exit $?"
grep -E '^(error|test result|failures:|---- |test .* FAILED)' "$OUT/azoffice-test.log" | head -60
echo "=== samples"
SAMPLES_ONLY=1 bash tools/office_io_spike/diag.sh 2>&1 | tail -6
echo "=== stub check"
bash scripts/ci/api_stub_check.sh azul-appkit AzWriter AzSheets AzShow --no-clippy azul-appkit 2>&1 | grep '^STUB\|^error' | head -80
echo "=== DONE"
