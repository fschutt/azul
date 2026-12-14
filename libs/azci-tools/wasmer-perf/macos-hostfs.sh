#!/usr/bin/env bash
# macos-hostfs.sh: the tests of host_fs.rs of a branch of the fork on a macOS runner (the FIFO test has never run there).
#   scripts/remote.sh run <branch> macos-15 'PR_SHA=<full sha> bash libs/azci-tools/wasmer-perf/macos-hostfs.sh' --lineage wperf-mac --artifacts $'azci-out/wasmer-perf/*'
# It checks out the exact sha of https://github.com/fschutt/wasmer.git, runs `cargo test -p virtual-fs --lib --locked host_fs` and then the FIFO test alone with
# its output, three times (the test measures that an executor keeps running while a read waits, so a repeat shows whether it is stable).
# No Linux tools here (no lscpu, free, perf). Nothing is kept or uploaded.
set -uo pipefail
: "${PR_SHA:?PR_SHA, the full sha of the head}"; [ "${#PR_SHA}" -eq 40 ] || { echo "RESULT | mac | PR_SHA must be 40 characters"; exit 1; }
OUTD="$PWD/azci-out/wasmer-perf"; mkdir -p "$OUTD"
T="${RUNNER_TEMP:-$HOME}/wperf-mac"; mkdir -p "$T/log"
START=$SECONDS
unset GH_TOKEN GITHUB_TOKEN
echo "RESULT | machine | $(uname -m) | $(sysctl -n hw.ncpu) cpus | $(( $(sysctl -n hw.memsize) / 1073741824 )) GB | $(sysctl -n machdep.cpu.brand_string 2>/dev/null) | $(sw_vers -productName) $(sw_vers -productVersion) | kernel $(uname -r)"
echo "RESULT | rust | $(rustc --version 2>&1 | head -n 1) | $(cargo --version 2>&1 | head -n 1)"
git clone -q --depth 2 --no-checkout https://github.com/fschutt/wasmer.git "$T/src" 2>&1 | tail -n 2
git -C "$T/src" fetch -q --depth 2 origin "$PR_SHA" 2>&1 | tail -n 2
git -C "$T/src" checkout -q "$PR_SHA" 2>&1 | tail -n 2
git -C "$T/src" submodule -q update --init --depth 1 lib/napi wasmer-test-files tests/wast/spec 2>&1 | tail -n 2
cd "$T/src" || exit 1
echo "RESULT | ref | head $(git rev-parse HEAD) | $([ "$(git rev-parse HEAD)" = "$PR_SHA" ] && echo same || echo DIFFERENT)"
git log --format='%h %s' -3 | cut -c1-160
echo "RESULT | toolchain | $(rustup show active-toolchain 2>&1 | head -n 1)"
echo "=================== cargo test -p virtual-fs --lib --locked host_fs"
cargo test -p virtual-fs --lib --locked host_fs > "$T/log/test-all.log" 2>&1; code=$?
grep -a -E '^test |^test result|panicked|error(\[|:)' "$T/log/test-all.log" | cut -c1-200 | head -n 60
echo "RESULT | mac | host_fs tests | exit $code | $(grep -a -E '^test result' "$T/log/test-all.log" | head -n 1)"
echo "=================== the FIFO test alone, three times"
for i in 1 2 3; do
  cargo test -p virtual-fs --lib --locked slow_read_of_a_fifo_does_not_block_the_executor -- --nocapture > "$T/log/fifo-$i.log" 2>&1; code=$?
  echo "RESULT | mac | FIFO test run $i | exit $code | $(grep -a -E '^test result' "$T/log/fifo-$i.log" | head -n 1) | $(grep -a -E 'panicked|did not run another task|skipped' "$T/log/fifo-$i.log" | head -n 2 | cut -c1-200 | tr '\n' ' ')"
done
cp "$T/log/test-all.log" "$OUTD/mac-host_fs-test.log" 2>/dev/null
echo "RESULT | mac | done | $((SECONDS - START)) s"
