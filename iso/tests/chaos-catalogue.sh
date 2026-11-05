#!/usr/bin/env bash
# Runs one share of a chaos catalogue, each scenario in its own fresh process-mode environment, so
# no scenario starts on what another one left behind. `store` is the v1 store's catalogue (each
# scenario brings up stage 0, or stage 1' for the ones that need three servers), `block` the block
# store's (with the fault proxy for the scenarios that need it). Scenario i of a catalogue belongs
# to share i % shares, so the shares together run every scenario once.
#
#   tests/chaos-catalogue.sh store 0 1      # from iso/, the whole store catalogue in one go
#   tests/chaos-catalogue.sh block 3 8      # the fourth of eight shares of the block catalogue
#   ONLY="power-cut disk-returns" tests/chaos-catalogue.sh store 0 1
#   tests/chaos-catalogue.sh review27 0 1   # REVIEW27's regression scenarios (rNN-*) alone
#
# `review27` is the store table's `rNN-*` rows: one regression scenario per REVIEW27 finding
# (docs/REVIEW27-TESTS.md). The store catalogue runs them too. A scenario of a finding that is still
# open is pending ("pending: needs the RNN fix (RNN open: ...)") without an environment brought up;
# AZLIN_CHAOS_RUN_OPEN=all (or names / R-ids, separated by spaces or commas) runs them anyway, as a
# fix lane does to see its scenario fail before the fix and pass after it.
#
# Each scenario's output goes to $OUT/<scenario>.log (its environment's logs next to it when it
# failed), one line per scenario to $OUT/summary.txt. The exit code is the number of scenarios that
# did not pass; one that passed with an allowed check not run (a phase not built yet) is counted
# apart as pending, as the full run lists it. Only the environments this script brought up are taken down, by `azctl dev down`.
set -u
kind=${1:?store, block or review27} share=${2:?the share, from 0} shares=${3:?the number of shares}
AZCTL=${AZCTL:-./target/release/azctl}
OUT=${OUT:-chaos-logs/$kind-$share}
STATE=${STATE:-$PWD/dev/chaos-state}
# a scenario that hangs fails on its own instead of running into the job's timeout
LIMIT=${LIMIT:-2400}
mkdir -p "$OUT"
: >"$OUT/summary.txt"

list=$("$AZCTL" test chaos --list) || exit 1
case $kind in
  store) names=$(awk '/^store scenario/ {on = 1; next} on && NF {print $1}' <<<"$list") ;;
  review27) names=$(awk '/^store scenario/ {on = 1; next} on && NF {print $1}' <<<"$list" | grep -E '^r[0-9][0-9]-') ;;
  # the block table's columns: the name, "yes" when it needs the fault proxy, what it does
  block) names=$(awk '/^scenario / {on = 1; next} on && !NF {exit} on {print $1 ($2 == "yes" ? ":proxy" : "")}' <<<"$list") ;;
  *) echo "the catalogue is store, block or review27, not $kind" >&2; exit 2 ;;
esac
[ -n "$names" ] || { echo "azctl test chaos --list named no $kind scenarios" >&2; exit 1; }
# $ONLY (names separated by spaces) narrows the catalogue to those scenarios
if [ -n "${ONLY:-}" ]; then
  # a name in neither catalogue is a typo, not a scenario another job runs: every job of the
  # round would pass with nothing run (TESTREVIEW27 chaos_only_unknown_name_fails)
  every=$( {
    awk '/^store scenario/ {on = 1; next} on && NF {print $1}' <<<"$list"
    awk '/^scenario / {on = 1; next} on && !NF {exit} on {print $1}' <<<"$list"
  } )
  for o in $ONLY; do
    grep -qxF "$o" <<<"$every" || { echo "$o is a scenario of neither catalogue (azctl test chaos --list)" >&2; exit 1; }
  done
  names=$(for e in $names; do for o in $ONLY; do [ "${e%:proxy}" = "$o" ] && echo "$e"; done; done)
  [ -n "$names" ] || { echo "none of $ONLY is a $kind scenario"; exit 0; }
fi

failed=0
pending=0
i=0
for entry in $names; do
  mine=$((i % shares == share))
  i=$((i + 1))
  [ "$mine" = 1 ] || continue
  sc=${entry%:proxy}
  args=(test chaos --processes --scenario "$sc")
  [ "$kind" != block ] && args+=(--store)
  [ "$entry" != "$sc" ] && args+=(--fault-proxy)
  rm -rf "$STATE"
  mkdir -p "$STATE"
  start=$(date +%s)
  AZLIN_DEV_STATE=$STATE AZLIN_KEEP_LOGS=$OUT/$sc-logs timeout "$LIMIT" "$AZCTL" "${args[@]}" >"$OUT/$sc.log" 2>&1
  code=$?
  # what the run left up after a failure or the timeout
  AZLIN_DEV_STATE=$STATE "$AZCTL" dev down >/dev/null 2>&1
  result=$(grep -E '^result:' "$OUT/$sc.log" | tail -1)
  # the run itself fails a check that did not run unless its reason is an allowed one (mode (a)
  # is not built, VM mode, ...: the closed list proof::Unrun) and says each allowed one; a failed run is a
  # failure whatever its checks name (a FAIL naming the features it needs counted as pending,
  # and the round stayed green: ARCH27 K13)
  if [ "$code" = 0 ] && [[ $result == "result: ok"* ]]; then
    allowed=$(grep -o 'not run (allowed: .*' "$OUT/$sc.log" | head -1)
    if [ -n "$allowed" ]; then
      pending=$((pending + 1))
      result="$allowed"
    fi
    rm -rf "$OUT/$sc-logs"
  else
    failed=$((failed + 1))
    [ "$code" = 124 ] && result="timed out after ${LIMIT} s"
  fi
  rm -rf "$STATE"
  echo "$sc  $(($(date +%s) - start)) s  exit $code  ${result:-no result line}" | tee -a "$OUT/summary.txt"
done
echo "$kind share $share of $shares: $failed failed, $pending pending" | tee -a "$OUT/summary.txt"
exit "$failed"
