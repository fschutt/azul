#!/usr/bin/env bash
# `azci regress` on a CI runner: the cases of libs/azci/regress against the Wasmer that this azci pins. CI runners only.
#   bash libs/azci/analysis/regress_run.sh <azci>
# Lines starting with RG. The output log of each case is copied to target/out/regress-logs (the folders of the cases hold Wasmer
# packages and stay on the runner).
# It ends with 0 when the cases ran and held, and with 1 when one failed, when none was started and when there is no Wasmer to run them on.
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
# the scripts of the cases run as this user, so azci starts only those of a folder that is named
AZCI_REGRESS_DIR=$(cd "$(dirname "$0")/../regress" && pwd) || exit 1
W="${RUNNER_TEMP:-$HOME}/azci-regress-run"
OUT=target/out
mkdir -p "$W/first" "$OUT"
[ -e "$W/home" ] && { echo "RG refuses: $W/home exists"; exit 1; }
export AZCI_REGRESS_DIR AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs"
bad=0
ended() { # ended <what> <its exit code> [<more>]
  echo "RG $1 exit=$2${3:+ $3}"
  [ "$2" = 0 ] || bad=1
}

# the Wasmer the cases run on: the first job of an azci brings the one it pins from the tool store
( cd "$W/first" && git init -q && echo first > input.txt && git add input.txt && AZCI_ENGINE=binary "$AZCI" run --attach -- true ) > "$OUT/regress-first.txt" 2>&1
ended "first job" $?
tail -n 3 "$OUT/regress-first.txt" | cut -c1-260 | sed 's/^/RG first job: /'
WASMER=$(find "$AZCI_HOME" -type f -name wasmer -perm -u+x 2> /dev/null | head -n 1)
[ -n "$WASMER" ] || { echo "RG no wasmer under $AZCI_HOME: no case was started"; exit 1; }
echo "RG wasmer: $("$WASMER" --version 2>&1 | head -n 1)"

"$AZCI" regress list 2>&1 | cut -c1-200 | sed 's/^/RG list: /'
ended list "${PIPESTATUS[0]}"

start=$(date +%s.%N)
"$AZCI" regress run --engine "$WASMER" --keep --work "$W/work" > "$OUT/regress-run.txt" 2>&1
ended run $? "wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
cut -c1-260 "$OUT/regress-run.txt" | head -n 160 | sed 's/^/RG run: /'
"$AZCI" regress run --engine "$WASMER" --work "$W/work" --json --case azci-check-ready > "$OUT/regress-run.json" 2>&1
ended json $?
mkdir -p "$OUT/regress-logs"
for d in "$W"/work/cases/*/; do
  [ -f "$d/output.log" ] && cp "$d/output.log" "$OUT/regress-logs/$(basename "$d").log"
done
ls "$OUT/regress-logs" | sed 's/^/RG log: /'

"$AZCI" regress tools --engine "$WASMER" --work "$W/work" 2>&1 | cut -c1-200 | sed 's/^/RG tools: /'
ended tools "${PIPESTATUS[0]}"
# without --yes the reference has to stay as it is
"$AZCI" regress baseline --update 2>&1 | cut -c1-200 | sed 's/^/RG baseline no yes: /'
[ "${PIPESTATUS[0]}" != 0 ] || { echo "RG baseline --update went on without --yes"; bad=1; }
exit "$bad"
