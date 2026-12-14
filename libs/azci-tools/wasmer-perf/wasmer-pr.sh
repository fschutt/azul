#!/usr/bin/env bash
# wasmer-pr.sh: the proof for one branch of the fork https://github.com/fschutt/wasmer.git on ONE runner.
#   scripts/remote.sh run <branch> ubuntu-24.04 'PR_SHA=<full sha> PACKAGES="wasmer-compiler" TESTS="unwind" bash libs/azci-tools/wasmer-perf/wasmer-pr.sh' --lineage wperf-pr
# It checks out the exact sha, lists its files against v7.6.0 (5684dea), then
#   FULL_LINT=1 additionally runs `make lint-formatting` and `make lint-packages` (the whole workspace, as docs/CONTRIBUTING.md asks); it installs LLVM 23 first
#   fmt        cargo fmt --all -- --check
#   clippy     the command of `make lint-packages` (-D clippy::all and its RUSTFLAGS) for PACKAGES, then the same with --all-targets (the new tests are linted too)
#   RED_SHA=<sha>: first runs the tests (TESTS) at that sha, the head without the fix (they must fail), then goes on with PR_SHA
#   EXTRA_REFS="label=sha ..." runs the same tests at more heads, reported under the label (for example an earlier commit of the branch with the tests)
#   TEST_KIND="--lib --test name" replaces --lib in the test command (an integration test of a package); TEST_ARGS="--nocapture" goes after the --
#   QUICK=1 stops after fmt and the tests (for the branches that stay in the fork: nobody lints there)
#   LINT_BASE=1 repeats a failing lint-packages on v7.6.0 (5684dea) to tell a failure of the branch from one of upstream; SKIP_TESTS=1 skips the tests
#   tests      cargo test -p <package> --lib --locked <filter> for every package in PACKAGES and every filter in TESTS (empty: all of the lib tests)
#   checks     cargo check for x86_64-pc-windows-msvc (also with --tests: the tests compile for Windows, they are not run) and wasm32-unknown-unknown of the first package, with its default features (informational)
# Nothing is kept or uploaded. cargo-deny and the Tests gate of Wasmer's own CI fail on upstream main as well; they are not run here.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$HERE/common.sh"
wp_setup pr
: "${PR_SHA:?PR_SHA, the full sha of the head}"; [ "${#PR_SHA}" -eq 40 ] || { echo "RESULT | pr | PR_SHA must be 40 characters"; exit 1; }
PACKAGES="${PACKAGES:-wasmer-compiler}"
unset GH_TOKEN GITHUB_TOKEN
FORK=https://github.com/fschutt/wasmer.git
show() { grep -a -m 8 -A14 -E '^(error|warning)' "$1" | cut -c1-200 | head -n 70; echo "--- end of $(basename "$1")"; tail -n 12 "$1" | cut -c1-200; }
echo "RESULT | rust | $(rustc --version) | $(cargo --version)"
[ -d "$T/src/.git" ] || git clone -q --depth 2 --no-checkout "$FORK" "$T/src" 2>&1 | tail -n 2   # wasmer-pr-multi.sh runs this script again on the same tree and target folder
git -C "$T/src" fetch -q --depth 2 origin "$PR_SHA" 2>&1 | tail -n 2
git -C "$T/src" fetch -q --depth 1 origin 5684dea91d0d2d70d13ba667b77dcb2ff5ea123c 2>&1 | tail -n 2   # v7.6.0, for the diff against it and for LINT_BASE (a stack of commits does not reach it with depth 2)
git -C "$T/src" checkout -q "$PR_SHA" 2>&1 | tail -n 2
git -C "$T/src" submodule -q update --init --depth 1 lib/napi wasmer-test-files tests/wast/spec 2>&1 | tail -n 2
cd "$T/src" || exit 1
echo "RESULT | ref | head $(git rev-parse HEAD) | parent $(git rev-parse HEAD^) | $([ "$(git rev-parse HEAD)" = "$PR_SHA" ] && echo same || echo DIFFERENT) | $([ "$(git rev-parse --short=7 HEAD^)" = 5684dea ] && echo 'parent is 5684dea (v7.6.0)' || echo 'parent is NOT 5684dea')"
git log --format='%h %an <%ae> %s' -3 | cut -c1-200
git diff --stat 5684dea91d HEAD 2>/dev/null | tail -n 12 | cut -c1-160 || true
echo "files outside lib/: $(git diff --name-only 5684dea91d HEAD 2>/dev/null | grep -v '^lib/' | tr '\n' ' ')"
(rustup toolchain install --profile minimal --no-self-update >/dev/null 2>&1; rustup component add clippy rustfmt >/dev/null 2>&1; rustup show active-toolchain 2>&1 | head -n 1)
echo "=================== fmt"
cargo fmt --all -- --check > "$T/log/fmt.log" 2>&1; code=$?; echo "RESULT | fmt | exit $code"; [ $code -eq 0 ] || show "$T/log/fmt.log"
run_tests() { # <label>: every filter of TESTS for every package of PACKAGES at the checked-out head
  for p in $([ "${SKIP_TESTS:-0}" = 1 ] && echo "" || echo "$PACKAGES"); do
    for f in ${TESTS:-""}; do
      t0=$SECONDS
      cargo test -p "$p" ${TEST_KIND:---lib} --locked $f -- ${TEST_ARGS:-} > "$T/log/test-$1-$p-${f:-all}.log" 2>&1; code=$?
      echo "RESULT | $1 tests $p ${f:-all} | exit $code after $((SECONDS - t0)) s | $(grep -a -E '^test result' "$T/log/test-$1-$p-${f:-all}.log" | head -n 1)"
      grep -a -E '^test .* (ok|FAILED)$' "$T/log/test-$1-$p-${f:-all}.log" | head -n 60 | cut -c1-160
      grep -a -o 'settle_host_file: .*' "$T/log/test-$1-$p-${f:-all}.log" | head -n 6 | cut -c1-200
      [ $code -eq 0 ] || show "$T/log/test-$1-$p-${f:-all}.log"
    done
  done
}
if [ -n "${RED_SHA:-}" ]; then
  # red first: the tests of RED_SHA (the tests without the fix) must fail; then PR_SHA (with the fix) is proven below
  echo "=================== red: the tests at $RED_SHA, before the fix"
  git -C "$T/src" fetch -q --depth 2 origin "$RED_SHA" 2>&1 | tail -n 2
  git -C "$T/src" checkout -q "$RED_SHA" 2>&1 | tail -n 2
  echo "RESULT | red ref | head $(git rev-parse HEAD) | $(git log --format=%s -1 | cut -c1-120)"
  run_tests red
  git -C "$T/src" checkout -q "$PR_SHA" 2>&1 | tail -n 2
fi
# EXTRA_REFS="label=sha label=sha": the same tests at more heads (for example the parent with the tests), reported by label
for pair in ${EXTRA_REFS:-}; do
  label=${pair%%=*}; ref=${pair#*=}
  echo "=================== $label: the tests at $ref"
  git -C "$T/src" fetch -q --depth 2 origin "$ref" 2>&1 | tail -n 2
  git -C "$T/src" checkout -q "$ref" 2>&1 | tail -n 2
  echo "RESULT | $label ref | head $(git -C "$T/src" rev-parse HEAD) | $(git -C "$T/src" log --format=%s -1 | cut -c1-120)"
  run_tests "$label"
done
git -C "$T/src" checkout -q "$PR_SHA" 2>&1 | tail -n 2
echo "=================== tests"
run_tests green
if [ "${QUICK:-0}" = 1 ]; then echo "=================== done (QUICK=1: fmt and tests only, no lint, no clippy, no windows or wasm check)"; exit 0; fi
if [ "${FULL_LINT:-0}" = 1 ]; then
  # What docs/CONTRIBUTING.md asks for: `make lint` (the parts that apply to Rust files: formatting and lint-packages; the yaml, C and toml checks are for files this branch does not touch).
  echo "=================== make lint-formatting and make lint-packages (FULL_LINT=1, LLVM 23 installed as the CI lint job does)"
  if [ ! -f "$T/dl/llvm.done" ]; then
    wp_get "$T/dl/llvm.sh" https://apt.llvm.org/llvm.sh
    sudo bash "$T/dl/llvm.sh" 23 > "$T/log/llvm-sh.log" 2>&1; echo "llvm.sh exit $?"
    sudo apt-get install -y -qq llvm-23-dev libpolly-23-dev libzstd-dev zlib1g-dev libxml2-dev libffi-dev libedit-dev >> "$T/log/llvm-sh.log" 2>&1
    touch "$T/dl/llvm.done"
  fi
  export LLVM_SYS_231_PREFIX=/usr/lib/llvm-23
  t0=$SECONDS
  make lint-formatting > "$T/log/lint-formatting.log" 2>&1; code=$?
  echo "RESULT | make lint-formatting | exit $code after $((SECONDS - t0)) s"; [ $code -eq 0 ] || show "$T/log/lint-formatting.log"
  t0=$SECONDS
  make lint-packages > "$T/log/lint-packages.log" 2>&1; code=$?
  echo "RESULT | make lint-packages | exit $code after $((SECONDS - t0)) s | errors: $(grep -a -c '^error' "$T/log/lint-packages.log") | warnings: $(grep -a -c '^warning' "$T/log/lint-packages.log")"
  [ $code -eq 0 ] || { show "$T/log/lint-packages.log"; echo "--- the build script or error that stopped it"; grep -a -n -E 'failed to run custom build command|^Error:|panicked at|^error' -B2 -A14 "$T/log/lint-packages.log" | cut -c1-220 | head -n 90; }
  if [ $code -ne 0 ] && [ "${LINT_BASE:-0}" = 1 ]; then
    # the same command on the parent (v7.6.0): does it fail there as well?
    git checkout -q 5684dea91d 2>&1 | tail -n 1
    t0=$SECONDS
    make lint-packages > "$T/log/lint-packages-base.log" 2>&1; bcode=$?
    echo "RESULT | make lint-packages on 5684dea (v7.6.0, no change of ours) | exit $bcode after $((SECONDS - t0)) s | errors: $(grep -a -c '^error' "$T/log/lint-packages-base.log")"
    [ $bcode -eq 0 ] || grep -a -n -E 'failed to run custom build command|^Error:|panicked at|^error' -B2 -A14 "$T/log/lint-packages-base.log" | cut -c1-220 | head -n 60
    git checkout -q "$PR_SHA" 2>&1 | tail -n 1
  fi
fi
echo "=================== clippy as make lint-packages runs it"
FLAGS="-D dead-code -D nonstandard-style -D unused-imports -D unused-mut -D unused-variables -D unused-unsafe -D unreachable-patterns -D bad-style -D improper-ctypes -D unused-allocation -D unused-comparisons -D while-true -D unconditional-recursion -D bare-trait-objects -D function_item_references -D clippy::uninlined_format_args"
PKG=(); for p in $PACKAGES; do PKG+=(-p "$p"); done
t0=$SECONDS
RUSTFLAGS="$FLAGS" cargo clippy "${PKG[@]}" --examples --locked -- -D clippy::all > "$T/log/clippy.log" 2>&1; code=$?
echo "RESULT | clippy (lint-packages form, $PACKAGES) | exit $code after $((SECONDS - t0)) s"; [ $code -eq 0 ] || show "$T/log/clippy.log"
t0=$SECONDS
RUSTFLAGS="$FLAGS" cargo clippy "${PKG[@]}" --all-targets --locked --message-format short -- -D clippy::all > "$T/log/clippy-all.log" 2>&1; code=$?
FILES="$(git diff --name-only 5684dea91d HEAD 2>/dev/null | grep '\.rs$' | tr '\n' '|' | sed 's/|$//; s/\./\\./g')"
echo "RESULT | clippy --all-targets | exit $code after $((SECONDS - t0)) s | errors: $(grep -a -c ': error' "$T/log/clippy-all.log") | errors in the files of the branch: $( [ -n "$FILES" ] && grep -a -c -E "^($FILES):.*error" "$T/log/clippy-all.log" || echo 0)"
grep -a -E ': error' "$T/log/clippy-all.log" | cut -c1-220 | head -n 10
echo "=================== checks (informational)"
P1="${PACKAGES%% *}"
rustup target add x86_64-pc-windows-msvc wasm32-unknown-unknown >/dev/null 2>&1
cargo check -p "$P1" --target x86_64-pc-windows-msvc --locked > "$T/log/check-win.log" 2>&1; echo "RESULT | check $P1 for x86_64-pc-windows-msvc | exit $?"; tail -n 2 "$T/log/check-win.log" | cut -c1-200
cargo check -p "$P1" --tests --target x86_64-pc-windows-msvc --locked > "$T/log/check-win-tests.log" 2>&1; echo "RESULT | check $P1 --tests for x86_64-pc-windows-msvc (the tests compile for Windows; they are not run) | exit $?"; grep -a -m3 -E "^error" -A6 "$T/log/check-win-tests.log" | cut -c1-200 | head -n 20; tail -n 2 "$T/log/check-win-tests.log" | cut -c1-200
cargo check -p "$P1" --target wasm32-unknown-unknown --locked > "$T/log/check-wasm.log" 2>&1; echo "RESULT | check $P1 for wasm32-unknown-unknown | exit $?"; tail -n 2 "$T/log/check-wasm.log" | cut -c1-200
echo "=================== done"
