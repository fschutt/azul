#!/usr/bin/env bash
# What the planner and the reader say about the workflows of this checkout, on a runner.
# Run from the repository root: bash libs/azci/analysis/probe.sh
set -u
B=target/e2e-dll/azci
M=libs/azci/testdata/tools.json.sample
C=libs/azci/testdata/costs.rust.toml
N=libs/azci/analysis/networks
W=.github/workflows/rust.yml
cargo build --profile e2e-dll -p azlin-azci --no-default-features 2>&1 | grep -E "^error" -A8 | head -60
echo STEP build
cargo test --profile e2e-dll -p azlin-azci --no-default-features --features test-hooks 2>&1 \
  | grep -v " ... ok$" | grep -v "^   [0-9]*: \|^             at \|Downloaded\|Compiling\|Downloading" | tail -120
echo STEP test
$B check $W --manifest $M | head -40; echo "exit ${PIPESTATUS[0]}"
echo STEP check
$B check $W --manifest $M --wanted | head -30
echo STEP wanted
$B inventory $W --called | head -14
echo STEP inventory-called
$B inventory $W --called --cargo | python3 -c "import json,sys; d=json.load(sys.stdin); print(len(d), 'distinct uses', sum(len(u['jobs']) for u in d), 'job executions')"
echo STEP cargo-uses
$B plan $W --manifest $M --costs $C --network none; echo "exit $?"
echo STEP plan-none
$B plan $W --manifest $M --costs $C --network fake:$N/2nodes.toml; echo "exit $?"
echo STEP plan-2nodes
$B plan --manifest $M --costs $C --network fake:$N/2nodes.toml --like Clippy -- 'cargo clippy'; echo "exit $?"
echo STEP plan-command
for n in github one-server laptop-and-server; do
  echo "== $n"
  $B plan $W --manifest $M --costs $C --network fake:$N/$n.toml --assume-runnable --summary
  $B plan $W --manifest $M --costs $C --network fake:$N/$n.toml --assume-runnable --skip-unrunnable --summary
done
echo STEP scenarios
