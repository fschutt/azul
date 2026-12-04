#!/bin/bash
# Runs each flaky scenario N times, 6 at a time, and counts the first failing step line of every run.
N=${N:-24}
export AZ_BACKEND=headless AZ_PATCH_VERIFY=1 RUST_BACKTRACE=0
mkdir -p /tmp/e101out
for f in probe_e101/*.json; do
  name=$(python3 -c "import json,sys;print(json.load(open('$f'))['name'])")
  for i in $(seq 1 $N); do
    ( target/release/azul-doc e2e probe_e101 --filter "$name" > /tmp/e101out/$name.$i.txt 2>&1 ) &
    if (( i % 6 == 0 )); then wait; fi
  done
  wait
done
for f in probe_e101/*.json; do
  name=$(python3 -c "import json,sys;print(json.load(open('$f'))['name'])")
  echo "=== $name"
  for i in $(seq 1 $N); do
    r=$(grep -a -E "→ FAILED|panicked|^test .* (FAIL|PASS|XPASS)" /tmp/e101out/$name.$i.txt | sed -E 's/\([0-9]+ ms\)//; s/[0-9.]+ MiB|[0-9]+ bytes//g' | head -2 | tr '\n' '|' | cut -c1-260)
    echo "$r"
  done | sort | uniq -c | sort -rn
done
