#!/usr/bin/env bash
# `split --speculate` with a real Wasmer, compared with the same steps run one after the
# other: bash libs/azci/speculate-smoke.sh <path to AzCI>
set -euo pipefail
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
base="$PWD/target/azci-speculate-$$"
export AZCI_HOME="$base/home"
mkdir -p "$base/checkout/list"
cd "$base/checkout"
git init -q .
echo v1 > version.txt
echo first > list/first
cat > steps.txt <<'STEPS'
sleep 6; echo made > data.txt
cat data.txt > consumed.txt
sleep 6; echo a > a.txt
sleep 6; echo b > b.txt
sleep 2; echo v2 > version.txt; echo second > list/second
cat version.txt > report.txt
ls list > listing.txt
sleep 6; mkdir -p out && echo c > out/c.txt
STEPS
git add version.txt list steps.txt
"$azci" setup

echo "== speculative"
"$azci" split --speculate steps.txt | tee "$base/speculative.txt"

echo "== serial: the same lines in one job"
serial=$("$azci" run -- "$(cat steps.txt)")
"$azci" wait "$serial"

echo "== both workspaces must be equal"
result=$(awk '/^result: job/ { print $3 }' "$base/speculative.txt")
diff -r "$AZCI_HOME/jobs/$serial/work" "$AZCI_HOME/jobs/$result/work"
echo "equal"
grep -q 'step 1: once' "$base/speculative.txt"
grep -q 'step 2: re-run because data.txt' "$base/speculative.txt"
grep -q 'step 3: once' "$base/speculative.txt"
grep -q 'step 4: once' "$base/speculative.txt"
grep -q 'step 6: re-run because version.txt' "$base/speculative.txt"
grep -q 'step 7: re-run because list/second' "$base/speculative.txt"
grep -q 'step 8: once' "$base/speculative.txt"
test "$(cat "$AZCI_HOME/jobs/$result/work/report.txt")" = v2
echo "SPECULATE OK"
