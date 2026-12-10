#!/usr/bin/env bash
# Temporary debug driver (not for landing).
cargo test -p azlin-sim --test zz_debug zz_survey -- --nocapture --test-threads=1 > survey.out 2>&1
echo "=== STEP survey: exit $?"
grep -E "^SURVEY|panicked|^error" survey.out | grep -v "^SURVEY   step"
awk '/^SURVEY fast failure seed/ {inv=$6; n[inv]++; if (n[inv]<=2) print $5, inv}' survey.out > picks.txt
echo "--- picks"
cat picks.txt
while read -r seed inv; do
  grep "^SEEDFILE seed=$seed " survey.out | sed "s/^SEEDFILE seed=$seed //" > "seed_$seed.txt"
  echo "--- replay seed $seed $inv"
  ZZ_SEED_FILE="$PWD/seed_$seed.txt" cargo test -p azlin-sim --test zz_debug zz_replay_file -- --nocapture 2>&1 | grep -vE "^ *(Compiling|Finished|Running|Blocking)|^running|^test result|^$"
done < picks.txt
echo "--- late after"
cargo test -p azlin-sim --test zz_debug zz_late_after -- --nocapture 2>&1 | grep -E "DBG late-after|DBG D1.reanchor|DBG D1.apply Restore" | cut -c1-400
echo "=== STEP done: exit 0"
