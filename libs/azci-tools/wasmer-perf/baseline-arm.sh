#!/usr/bin/env bash
# baseline-arm.sh: A1, the Arm baselines (armv8-neon, armv8.2-lse-dotprod, armv9-sve2), the speed measured by an engine that can load them.
#   REMOTE_WORKFLOW_REF=ci-wip/azci-tools scripts/remote.sh run ci-wip/wasmer-perf ubuntu-24.04-arm 'WASMER_RUN=49030057482 ARM_SCRATCH=1 MODULES="gzip coreutils" bash libs/azci-tools/wasmer-perf/baseline-arm.sh' --lineage wperf-a1b --artifacts $'azci-out/baseline/*'
# Why this wrapper: run 49309691268 (the script of the tools branch, unchanged) compiled the three baselines and then ran every artifact of lse, dotprod and sve2 with the engine
# of the store. That engine does not know those features (they exist only in the scratch change of baseline-arm-features.py), so it refused all of them and the command failed
# in every round. The speed rows of those two baselines in that run are failures, not measurements. Here the speed step is run by the engine that was built with the scratch change
# (the nine patches of the store engine, LLVM, the eight features), which names the features and can load what it compiled. The reference baseline (armv8-neon) is loaded by the
# same engine, so the three rows compare one engine against itself with three artifacts.
# The wrapper edits a copy of baseline-bench.sh of the tools branch (at TOOLS_SHA) in that branch's checkout; nothing of the tools branch is changed.
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -uo pipefail
. "$HERE/common.sh"
wp_setup a1
wp_tools_branch || exit 1
X="$TB/libs/azci-tools/experiments"
python3 -I - "$X/baseline-bench.sh" "$X/baseline-bench-wp.sh" <<'PYX'
import sys
src = open(sys.argv[1]).read()
old = 'python3 -I "$HERE/baseline-bench.py" "$PROD" '
new = 'python3 -I "$HERE/baseline-bench.py" "$([ "${ARM_SCRATCH:-0}" = 1 ] && echo "$WL" || echo "$PROD")" '
if src.count(old) != 1:
    sys.exit("baseline-arm: the speed call is not found exactly once")
open(sys.argv[2], "w").write(src.replace(old, new))
print("baseline-arm: speed step edited")
PYX
[ -f "$X/baseline-bench-wp.sh" ] || { echo "RESULT | a1 | blocked | no edited script"; exit 1; }
echo "RESULT | a1 | the speed step runs with the scratch-built engine (the one that compiles), reason in the header of baseline-arm.sh"
bash "$X/baseline-bench-wp.sh"
