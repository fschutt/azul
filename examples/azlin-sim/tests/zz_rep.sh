#!/usr/bin/env bash
# Temporary debug driver (not for landing).
for s in 21 33 123; do
  echo "=== SEED $s"
  ZZ_SEED_FILE="$PWD/examples/azlin-sim/tests/zz_seed$s.txt" cargo test -p azlin-sim --test zz_debug zz_replay_file -- --nocapture 2>&1 | grep -vE "^ *(Compiling|Finished|Running|Blocking)|^running|^test result|^$" | cut -c1-420 | head -${LINES_MAX:-330}
done
echo "=== STEP done: exit 0"
