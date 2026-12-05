#!/usr/bin/env bash
# The frame-time numbers of two commits on one runner: the frame budgets and the layout benchmark.
#   scripts/remote.sh run <ref-a> ubuntu-22.04 'bash scripts/size_analysis/bench_compare.sh <sha-a> <sha-b>'
# The two refs must be fetchable from origin. Each is built and measured in turn, three runs of the benchmark.
set -uo pipefail
A="${1:?first commit}"; B="${2:?second commit}"
sudo apt-get update -qq || true
sudo apt-get install -y -qq clang libgl1-mesa-dev libx11-dev libv4l-dev fonts-liberation fonts-dejavu-core fonts-noto-core >/dev/null 2>&1 || true
for ref in "$A" "$B"; do
  echo "=================== $ref"
  git fetch -q --depth=1 origin "$ref" && git checkout -q FETCH_HEAD || { echo "cannot check out $ref"; continue; }
  git log --oneline -1
  echo "--- frame budgets (release, one test at a time, AZ_TIMING=1)"
  AZ_TIMING=1 cargo test --release -p azul-layout --test all -- --test-threads=1 fits_its_time_budget 2>&1 \
    | grep -E "fits its time budget|the worst|frame|test result|µs|ms" | head -n 20
  for i in 1 2 3; do
    echo "--- fast_dom_bench run $i (prod-release)"
    cargo bench --profile prod-release -p azul-layout --bench fast_dom_bench 2>&1 | grep -E "TOTAL|Per-frame|avg|median|ms/frame" | head -n 10
  done
done
echo "=== END ==="
