#!/usr/bin/env bash
# wasmer-pr-multi.sh: wasmer-pr.sh for several heads on ONE runner, one after the other. The source tree, the target folder and LLVM stay,
# so only the first head pays for the build of the dependencies. Each line of JOBS holds the settings of one run of wasmer-pr.sh.
#   scripts/remote.sh run ci-wip/wasmer-perf ubuntu-24.04 'JOBS=$(printf "%s\n" "PR_SHA=<sha> PACKAGES=\"a b\" TESTS=\"x y\"" "PR_SHA=<sha2> PACKAGES=c") bash libs/azci-tools/wasmer-perf/wasmer-pr-multi.sh' --lineage wperf-pr
# QUICK is 1 unless the environment says otherwise: fmt and the tests only (the fork-only branches). QUICK=0 FULL_LINT=1 gives the full proof of each head.
# A job that fails does not stop the next one.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
: "${JOBS:?JOBS, one line of settings per head}"
QUICK="${QUICK:-1}"; FULL_LINT="${FULL_LINT:-0}"; LINT_BASE="${LINT_BASE:-1}"
export QUICK FULL_LINT LINT_BASE
n=0
while IFS= read -r job; do
  [ -n "$job" ] || continue
  n=$((n + 1))
  echo "################### job $n: $job"
  t0=$SECONDS
  eval "env $job bash \"$HERE/wasmer-pr.sh\""
  echo "RESULT | multi | job $n exit $? after $((SECONDS - t0)) s | $job"
done <<< "$JOBS"
