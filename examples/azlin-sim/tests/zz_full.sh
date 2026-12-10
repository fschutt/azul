#!/usr/bin/env bash
# Temporary debug driver (not for landing).
cargo test -p azlin-sim --test zz_debug zz_survey -- --nocapture --test-threads=1 > survey.out 2>&1
echo "=== STEP survey: exit $?"
grep -E "^SURVEY|panicked|^error" survey.out | grep -v "^SURVEY   step"
cargo test -p azlin-sim --no-fail-fast -- --skip zz_ 2>&1 | grep -v "^DBG" > full.out
echo "=== STEP sim: exit ${PIPESTATUS[0]}"
grep -E "^test .* (FAILED|failed)$|test result:|panicked at|^error|^ *Running " full.out | cut -c1-300 | head -200
grep -n -A25 "^---- .* stdout ----" full.out | cut -c1-400 | head -400
mkdir -p canaries
cargo run -q -p azlin-sim --bin simrun -- --write-canaries canaries 2>&1 | tail -12
for f in canaries/*.seed; do echo "=== CANARY $(basename "$f")"; cat "$f"; echo "=== END"; done
echo "=== STEP done: exit 0"
