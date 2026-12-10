#!/usr/bin/env bash
# Temporary debug driver (not for landing).
cargo test -p azlin-sim --test zz_debug -- --nocapture --test-threads=1 zz_crash_cases zz_plants zz_x06 zz_cov_fast zz_survey_fast > cov.out 2>&1 || true
echo "=== STEP cov: exit $?"
grep -E "^(MIN|CASE|TRY|COV|PLANT|X06|SURVEY|SEEDFILE)|panicked|^error" cov.out | cut -c1-400
echo "=== STEP done: exit 0"
bash examples/azlin-sim/tests/zz_rep.sh
