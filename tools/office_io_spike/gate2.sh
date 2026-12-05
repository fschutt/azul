#!/usr/bin/env bash
# gate2.sh: the heavy gate of the office-io branch on a runner: the tests of azul-office-core, the document apps over the real libazul
# (unit tests, clippy, the scenarios with their pictures) and the Markdown tests of azul-layout.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash tools/office_io_spike/gate2.sh' --codegen --artifacts $'docapps-out/**\noffice-io-out/**'
set -uo pipefail
ROOT="$PWD"; OUT="$ROOT/office-io-out"
mkdir -p "$OUT"
echo "=== lock"
cargo update -p zip@9.0.5 --precise 9.1.3 2>&1 | tail -3
cp Cargo.lock "$OUT/Cargo.lock"
echo "=== azoffice tests"
cargo test -p azul-office-core --features docx,pptx > "$OUT/azoffice-test.log" 2>&1
echo "exit $?"
grep -E '^(error|test result|failures:|---- |test .* FAILED)' "$OUT/azoffice-test.log" | head -40
echo "=== docapps gate"
DOCAPPS_ONLY=appkit,clippy,srcgate,demo,lib,tests,pictures bash scripts/ci/docapps_gate.sh > "$OUT/docapps.log" 2>&1
echo "exit $?"
grep -E '^(STEP|=== STEP .*: exit)' "$OUT/docapps.log" | head -30
echo "=== layout markdown tests"
cargo test -p azul-layout --lib markdown > "$OUT/layout-markdown.log" 2>&1
echo "exit $?"
grep -E '^(error|test result|failures:|---- |test .* FAILED)' "$OUT/layout-markdown.log" | head -20
echo "=== DONE"
