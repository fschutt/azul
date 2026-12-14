#!/usr/bin/env bash
# fork-round.sh: ONE runner job for the branches that stay in the fork (owner rule 14/15 Dec 2026: beta, Linux x86-64 only, no lint there).
# Every head is built in turn on one source tree and one target folder; cargo fmt --check and the tests of the crates that the branch touches.
# Then mmap-staleness.sh (the measurement behind the exec-cache guard).
#   scripts/remote.sh run ci-wip/wasmer-perf ubuntu-24.04 'bash libs/azci-tools/wasmer-perf/fork-round.sh' --lineage wperf-fork --artifacts $'azci-out/wasmer-perf/*'
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
J=()
# #7237 host hard link: red = the test without the fix, green = the fix
J+=('PR_SHA=70cd6335848a541cd5ffe0c1ee5616ecfc5ce6ac RED_SHA=b12d50c328a70b14784fc32e7edff110ff0eee52 PACKAGES="wasmer-wasix" TEST_KIND="--test path_link"')
J+=('PR_SHA=70cd6335848a541cd5ffe0c1ee5616ecfc5ce6ac PACKAGES="virtual-fs" TESTS="hard_link host_fs"')
# #7238 far calls on AArch64: red = stock with the test, first = the first far-call commit with the test, green = head with the test
J+=('PR_SHA=233d7e7acd43b698de8bc5a8af4ba0769d64dd1b RED_SHA=9d0047330611ed93c4535a91c2124497d79cb671 EXTRA_REFS="first-commit=75928d954176944f5cf1a2bde2eee4f7e1922684" PACKAGES="wasmer-compiler-cranelift" TEST_KIND="--lib --test aarch64_calls"')
J+=('PR_SHA=233d7e7acd43b698de8bc5a8af4ba0769d64dd1b PACKAGES="wasmer-compiler"')
# #7240 exit wakes: two more paths of a vfork child, each with a control
J+=('PR_SHA=89645c2ed8ada7a9783e6381e6853660cbd2c14d PACKAGES="wasmer-wasix" TEST_KIND="--test exit_atomics"')
# #7243 exec cache: fsync before a file is remembered
J+=('PR_SHA=4ca3746a916cdc8b14837c0f12145a5f3b53f6f8 PACKAGES="virtual-fs wasmer-wasix" TESTS="host_identity settle known_ bin_factory" TEST_ARGS="--nocapture"')
# ONLY="1 6" runs the jobs with these numbers only (a repeat after a fix); NO_MMAP=1 leaves out the measurement
SEL=()
for i in "${!J[@]}"; do
  if [ -z "${ONLY:-}" ] || [[ " $ONLY " == *" $((i + 1)) "* ]]; then SEL+=("${J[$i]}"); fi
done
JOBS="$(printf '%s\n' "${SEL[@]}")"
export JOBS
QUICK=1 FULL_LINT=0 bash "$HERE/wasmer-pr-multi.sh"
if [ "${NO_MMAP:-0}" != 1 ]; then
  echo "=================== mmap-staleness.sh"
  WINDOW="${WINDOW:-70}" bash "$HERE/mmap-staleness.sh"
fi
