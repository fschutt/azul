#!/usr/bin/env bash
# gate3.sh: the last heavy gate of the office-io branch on one runner: the apps' unit tests and scenarios over the real libazul,
# the samples in LibreOffice, and the spike's readers on real and hostile files.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash tools/office_io_spike/gate3.sh' --codegen \
#     --artifacts $'docapps-out/**\noffice-io-out/*.tsv\noffice-io-out/*.md\noffice-io-out/*.txt\noffice-io-out/*.log\noffice-io-out/lo/**\noffice-io-out/Cargo.lock'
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
DOCAPPS_ONLY=appkit,lib,tests,pictures bash scripts/ci/docapps_gate.sh > "$OUT/docapps.log" 2>&1
echo "exit $?"
grep -E '^(STEP|=== STEP .*: exit)' "$OUT/docapps.log" | head -30
grep -nE '^error|panicked at|test .* FAILED' "$OUT/docapps.log" | head -30
echo "=== LibreOffice pictures"
bash tools/office_io_spike/lo_pictures.sh 2>&1 | tail -12
echo "=== spike"
NO_LO=1 FEATURES="ironcalc azoffice" bash tools/office_io_spike/run_all.sh > "$OUT/spike.log" 2>&1
echo "exit $?"
tail -5 "$OUT/spike.log"
echo "=== DONE"
