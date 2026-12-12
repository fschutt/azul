#!/usr/bin/env bash
# `AzCI regress` on a CI runner: the cases of libs/azci/regress against the official Wasmer release. CI runners only.
#   bash libs/azci/analysis/regress_run.sh <AzCI>
# Lines starting with RG. The output log of each case is copied to target/out/regress-logs (the folders of the cases hold Wasmer
# packages and stay on the runner).
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
W="${RUNNER_TEMP:-$HOME}/azci-regress-run"
OUT=target/out
mkdir -p "$W/nomaster" "$OUT"
[ -e "$W/home" ] && { echo "RG refuses: $W/home exists"; exit 1; }
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"

# the Wasmer the cases run on: AzCI fetches the official release into its own store
"$AZCI" setup 2>&1 | tail -n 3 | sed 's/^/RG setup: /'
WASMER=$(find "$AZCI_HOME" -type f -name wasmer -perm -u+x 2> /dev/null | head -n 1)
[ -n "$WASMER" ] || { echo "RG no wasmer under $AZCI_HOME"; exit 1; }
echo "RG wasmer: $("$WASMER" --version 2>&1 | head -n 1)"

"$AZCI" regress list 2>&1 | cut -c1-200 | sed 's/^/RG list: /'
echo "RG list exit=${PIPESTATUS[0]}"

start=$(date +%s.%N)
"$AZCI" regress run --engine "$WASMER" --keep --work "$W/work" > "$OUT/regress-run.txt" 2>&1
echo "RG run exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
cut -c1-260 "$OUT/regress-run.txt" | head -n 160 | sed 's/^/RG run: /'
"$AZCI" regress run --engine "$WASMER" --work "$W/work" --json --case azci-check-ready > "$OUT/regress-run.json" 2>&1
echo "RG json exit=$?"
mkdir -p "$OUT/regress-logs"
for d in "$W"/work/cases/*/; do
  [ -f "$d/output.log" ] && cp "$d/output.log" "$OUT/regress-logs/$(basename "$d").log"
done
ls "$OUT/regress-logs" | sed 's/^/RG log: /' 

"$AZCI" regress tools --engine "$WASMER" --work "$W/work" 2>&1 | cut -c1-200 | sed 's/^/RG tools: /'
"$AZCI" regress baseline --update 2>&1 | cut -c1-200 | sed 's/^/RG baseline no yes: /'
