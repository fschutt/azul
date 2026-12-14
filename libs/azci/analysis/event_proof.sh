#!/usr/bin/env bash
# The proof that `azci check` and `azci plan` judge a workflow for the run they are told (--event, --input), on a CI runner (Linux x86-64).
#   bash libs/azci/analysis/event_proof.sh <label> [notests]
# One EVENTPROOF line for each measurement. The files are in target/out/event. Each number is measured on the runner that printed it.
#
# The same azci binary reads .github/workflows/rust.yml of the checkout for several runs. Each run is also read by event_case.py, which
# scans the text of the file and works out the `if:` of each job itself and shares no code with azci; the two sets of skipped jobs are
# compared and every difference is printed.
set -u
LABEL=${1:-run}
OUT="$PWD/target/out/event"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
mkdir -p "$OUT"
note() { echo "EVENTPROOF $*"; }
now() { date +%s; }
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features --features metrics-db"
note "label $LABEL machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, commit $(git rev-parse HEAD 2>/dev/null)"

s=$(now)
cargo build --profile $PROFILE $COMMON > "$OUT/build.txt" 2>&1
code=$?
note "build exit $code seconds $(( $(now) - s )) compiler warnings: $(grep '^warning: ' "$OUT/build.txt" | grep -vc 'generated' || true), errors: $(grep -c '^error' "$OUT/build.txt" || true)"
[ "$code" = 0 ] || { grep -a -m20 -e '^error' -A6 "$OUT/build.txt" | cut -c1-200; exit 1; }
AZCI="$PWD/target/$PROFILE/azci"

if [ "${2:-}" != notests ]; then
  s=$(now)
  cargo test --profile $PROFILE $COMMON --no-fail-fast > "$OUT/test.txt" 2>&1
  code=$?
  passed=$(grep -h '^test result:' "$OUT/test.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
  # what the compiler said is what comes before the first test binary runs; after that the lines are what tests print
  awk '/^ +Running /{exit} {print}' "$OUT/test.txt" > "$OUT/test-compile.txt"
  note "tests exit $code seconds $(( $(now) - s )): $passed; compiler warnings: $(grep '^warning: ' "$OUT/test-compile.txt" | grep -vc 'generated' || true), errors: $(grep -c '^error' "$OUT/test-compile.txt" || true)"
  for module in event expr workflow check plan replicate; do
    note "tests of $module: $(grep -c "^test $module::tests::.* ok$" "$OUT/test.txt") ok, $(grep -c "^test $module::tests::.* FAILED$" "$OUT/test.txt") failed"
  done
  grep -a -e '^test .* FAILED$' "$OUT/test.txt" | head -n 20 | while IFS= read -r line; do note "failed: $line"; done
fi

FILE=.github/workflows/rust.yml
MANIFEST=libs/azci/testdata/tools.json.sample
note "workflow: $FILE, $(wc -l < "$FILE") lines; tools: $MANIFEST"

# One run: azci check and azci plan with the same arguments for the run, then the second reading.
case_run() {
  local name=$1 c p
  shift
  "$AZCI" check "$FILE" --manifest "$MANIFEST" --json "$@" > "$OUT/check-$name.json" 2> "$OUT/check-$name.err"
  c=$?
  "$AZCI" plan "$FILE" --network none --json "$@" > "$OUT/plan-$name.json" 2> "$OUT/plan-$name.err"
  p=$?
  python3 -I "$HERE/event_case.py" "$name" "$OUT" "$FILE" "$c" "$p" -- "$@"
}
case_run none
case_run push --event push
case_run dispatch-default --event workflow_dispatch
case_run website --input run_mode=website
case_run deploy --input run_mode=deploy
case_run demos --input run_mode=demos
case_run ci-mail --input mail_corpus=true

# the called workflow of the demos: its jobs are in the check of a push, and out of it for the other modes
for name in push demos; do
  case $name in push) args=(--event push);; demos) args=(--input run_mode=demos);; esac
  "$AZCI" check "$FILE" --manifest "$MANIFEST" --called --json "${args[@]}" > "$OUT/check-called-$name.json" 2> "$OUT/check-called-$name.err"
  code=$?
  note "called $name: exit $code, $(python3 -I "$HERE/event_case.py" called "$OUT/check-called-$name.json")"
done

# the words a person reads
"$AZCI" plan "$FILE" --network none --steps --event workflow_dispatch --input run_mode=demos > "$OUT/plan-demos.txt" 2>&1
note "plan text for demos: exit $?, $(grep -c . "$OUT/plan-demos.txt") lines; $(grep -m1 '^run: ' "$OUT/plan-demos.txt" | cut -c1-200)"
note "plan text for demos: $(grep -m1 '^steps: ' "$OUT/plan-demos.txt" | cut -c1-240)"
"$AZCI" check "$FILE" --manifest "$MANIFEST" --plan --event workflow_dispatch --input run_mode=demos > "$OUT/check-plan-demos.txt" 2>&1
note "check --plan for demos: exit $?, $(grep -m1 'skipped by the' "$OUT/check-plan-demos.txt" | cut -c1-200)"
note "check --plan for demos: $(grep -m1 '^run: ' "$OUT/check-plan-demos.txt" | cut -c1-200)"

# what is refused
refuse() {
  local what=$1
  shift
  "$AZCI" "$@" > "$OUT/refuse-$what.txt" 2>&1
  note "refused $what: exit $?: $(head -n 2 "$OUT/refuse-$what.txt" | tr '\n' ' ' | cut -c1-260)"
}
refuse bad-choice check "$FILE" --manifest "$MANIFEST" --input run_mode=nope
refuse unknown-input check "$FILE" --manifest "$MANIFEST" --input nothing=1
refuse bad-boolean check "$FILE" --manifest "$MANIFEST" --input cache_bust=maybe
refuse input-with-push plan "$FILE" --network none --event push --input run_mode=ci
refuse bad-event plan "$FILE" --network none --event 'Push!'
refuse no-value check "$FILE" --manifest "$MANIFEST" --input
note "done"
