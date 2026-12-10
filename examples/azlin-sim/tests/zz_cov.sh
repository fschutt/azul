#!/usr/bin/env bash
# Temporary debug driver (not for landing).
cargo test -p azlin-sim --test zz_debug zz_plants zz_x06 zz_cov_fast -- --nocapture --test-threads=1 > cov.out 2>&1 || true
echo "=== STEP cov: exit $?"
grep -E "^(COV|PLANT|X06)|panicked|^error" cov.out | cut -c1-400
echo "=== STEP done: exit 0"
