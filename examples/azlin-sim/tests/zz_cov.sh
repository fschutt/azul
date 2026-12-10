#!/usr/bin/env bash
# Temporary debug driver (not for landing).
cargo test -p azlin-sim --test zz_debug -- --nocapture --test-threads=1 zz_search_late zz_crash_cases zz_cov_fast zz_survey_fast > cov.out 2>&1 || true
echo "=== STEP cov: exit $?"
grep -E "^(MIN2|MIN|CASE|TRY|COV|PLANT|X06|SURVEY|SEEDFILE)|panicked|^error" cov.out | cut -c1-400
echo "=== STEP done: exit 0"
LINES_MAX=40 bash examples/azlin-sim/tests/zz_rep.sh
