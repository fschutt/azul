#!/usr/bin/env bash
# exit-atomics.sh: the tests for "a process that exits fails the atomic waits on its memory", in three states of the Wasmer source.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/exit-atomics.sh'
# Source: the branch wip/exit-atomics-test of a fork of wasmer.
#   5684dea  upstream main, no patch
#   4403991  first version of the patch
#   2634a0e  second version, with lib/wasix/tests/exit_atomics.rs and the C fixture atomic-wait-after-child-exit
#   e92e352  the same with the engine in the test file (the diff exit-atomics-test.diff, applied for state A only)
# Phases (each is independent; one that fails does not stop the next):
#   C-rust   e92e352: cargo test -p wasmer-wasix --test exit_atomics                   (expect: 3 pass)
#   A-rust   5684dea + the test file with its first test only                          (expect: fails, the wait returns 2)
#   builds   release builds of 4403991 (first) and e92e352 (fixed), and the stock 7.6.0 release
#   rss      exit-with-waiting-thread.c with 24 children on each of the three         (expect: fixed about 40 MB and 12 threads)
#   fixture  the C fixture (vfork + exec, fork) through the regress case exit-vfork-exec-parent-survives on each of the three
#            (expect: first fails at vfork_exec, fixed and stock pass)
#   harness  the same C fixture through the wasm_tests suite of the source (information; needs clang-21 and the sysroots)
#   B-rust   4403991 + the test file of e92e352 with inherit_memory read as register_memory (what proc_fork does in that commit)
#            (expect: the test that leaves the memory of the parent alone FAILS, the other two pass)
# PHASES="B-rust" runs only the named phases (names as above and: builds rss fixture harness); the default is all of them.
# Nothing is kept or uploaded. The log is capped: every command shows its last lines only.
set -uo pipefail
want() { case " ${PHASES:-all} " in *" all "*|*" $1 "*) return 0;; esac; return 1; }
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUGS="$HERE/../wasmer-bugs"
REGRESS="$HERE/../regress"
T="${RUNNER_TEMP:-$HOME}/azci-exitatomics"
mkdir -p "$T"/{dl,bin,trash,llvm-bin}
KEEP_TOKEN="${GH_TOKEN:-}"
FORK=https://github.com/fschutt/wasmer.git
BRANCH=wip/exit-atomics-test
STOCK=5684dea91d0d2d70d13ba667b77dcb2ff5ea123c
FIRST=4403991070d94bbaf2fa02f266b14f74ce12f0e2
SECOND=2634a0ea5ba6c18664cf2956937a6c6a04b3ece8
FIXED="${FIXED:-e92e352}" # the second version plus the engine fix of the test file, on the same branch
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), $(rustc --version), $(cargo --version)"

echo "=================== wasixcc (the pin of tools.json) and its sysroots"
pin() { python3 -I -c 'import json, sys; d = json.load(open(sys.argv[1])); [d := d[k] for k in sys.argv[2].split(".")]; print(d)' "$BUGS/../tools.json" "$1"; }
curl -fsSL --retry 5 --retry-all-errors --retry-delay 10 -A azci-ingest -o "$T/dl/wasixcc.tar.gz" "$(pin wasixcc.linux_amd64_url)"
echo "$(pin wasixcc.linux_amd64_sha256)  $T/dl/wasixcc.tar.gz" | sha256sum -c -
mkdir -p "$T/dl/wasixcc" "$T/wasixcc-bin"
tar -xzf "$T/dl/wasixcc.tar.gz" -C "$T/dl/wasixcc"
"$(find "$T/dl/wasixcc" -type f -name wasixccenv | head -n 1)" install-executables "$T/wasixcc-bin" 2>&1 | tail -n 2
export PATH="$T/wasixcc-bin:$PATH"
# wasixccenv asks the GitHub API for its releases; it reads GITHUB_TOKEN (the first run with GH_TOKEN only hit the rate limit)
wxenv() { GITHUB_TOKEN="$KEEP_TOKEN" GH_TOKEN="$KEEP_TOKEN" wasixccenv "$@" 2>&1 | grep -a -v -E '^\s+[0-9]+: |^\s+at ' | cut -c1-200 | tail -n 6; }
wxenv download-all
wxenv download-sysroot v2026-05-12.1 # the harness of the wasm tests asks for this one (its error text gives the same command with the prefix below)
GITHUB_TOKEN="$KEEP_TOKEN" WASIXCC_SYSROOT_PREFIX="$HOME/.wasixcc/sysroot-v2026-05-12.1" wasixccenv download-sysroot v2026-05-12.1 2>&1 | tail -n 3 | cut -c1-200
wasixcc --version 2>&1 | head -n 1
echo "~/.wasixcc: $(ls "$HOME/.wasixcc" 2>/dev/null | tr '\n' ' ')"
echo "~/.wasixcc/sysroot: $(ls "$HOME/.wasixcc/sysroot" 2>/dev/null | tr '\n' ' ')"
# the harness runs clang-21 from the PATH; the clang of wasixcc is that program under another name
CLANG="$(find "$HOME/.wasixcc" -type f \( -name clang-21 -o -name clang \) 2>/dev/null | head -n 1)"
echo "clang of wasixcc: ${CLANG:-none}"
[ -n "$CLANG" ] && ln -sf "$CLANG" "$T/llvm-bin/clang-21" && "$T/llvm-bin/clang-21" --version 2>&1 | head -n 1
unset GH_TOKEN GITHUB_TOKEN

echo "=================== the source: $FORK $BRANCH"
git clone -q --depth 12 --recurse-submodules --shallow-submodules --branch "$BRANCH" "$FORK" "$T/src" 2>&1 | tail -n 3
cd "$T/src" || exit 1
for c in "$STOCK" "$FIRST" "$SECOND" "$FIXED"; do printf '%s: ' "${c:0:7}"; git cat-file -t "$c" 2>&1; done
git log --oneline -5
export CARGO_TARGET_DIR="$T/target"

at() { git checkout -q --force "$1" && git submodule -q update --init --recursive --depth 1 2>/dev/null; local got; got="$(git rev-parse HEAD)"; echo "source at ${got:0:7}"; [[ "$got" == "$1"* ]]; }
# the test file of 2634a0e builds its WasiEnv without an engine, which the builder refuses (it panics in build_init); this diff gives it the engine of the store
fix_test() { git apply "$HERE/exit-atomics-test.diff" && echo "test file: engine diff applied" || echo "test file: THE ENGINE DIFF DOES NOT APPLY"; }

errors() { # errors <log>: what cargo said when it did not compile
  grep -a -n -m 12 -E '^(error|warning: unused)' "$1" | cut -c1-200
  grep -a -m 3 -A14 -E '^error' "$1" | cut -c1-220 | head -n 60
}

rust_tests() { # rust_tests <label>
  local log="$T/rust-$1.log"
  echo "--- $1: cargo test -p wasmer-wasix --test exit_atomics"
  cargo test -p wasmer-wasix --test exit_atomics --no-run >"$log" 2>&1
  local code=$?
  echo "$1: compile exit $code"
  if [ $code -ne 0 ]; then errors "$log"; return; fi
  cargo test -p wasmer-wasix --test exit_atomics -- --test-threads=1 >"$log" 2>&1
  echo "$1: test exit $?"
  grep -a -A4 -E '^test |^running|test result|panicked|assertion|left:|right:' "$log" | grep -a -v -E '^(warning|note|\s+(Compiling|Running|Finished))' | cut -c1-220 | head -n 60
}

harness_fixture() { # harness_fixture <label>: the C fixture through the wasm_tests suite of the source (information only)
  local log="$T/harness-$1.log"
  echo "--- $1: the C fixture through the wasm_tests suite"
  PATH="$T/llvm-bin:$PATH" cargo test -p wasmer-wasix --test wasm_tests -- atomic-wait-after-child-exit >"$log" 2>&1
  echo "$1: run exit $?"
  grep -a -E '^test |test result|Build stderr|Error:|parent survived|expected' "$log" | cut -c1-240 | sort | uniq -c | head -n 20
}

build_cli() { # build_cli <label>: release wasmer of the source as it is, to bin/wasmer-<label>
  local t0=$SECONDS
  cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer >"$T/build-$1.log" 2>&1
  local code=$?
  echo "wasmer build $1: exit $code after $((SECONDS - t0)) s"
  if [ $code -ne 0 ]; then errors "$T/build-$1.log"; return 1; fi
  cp "$T/target/release/wasmer" "$T/bin/wasmer-$1"
}

measure() { # measure <label>: exit-with-waiting-thread.c with 24 children, RSS and threads of the engine process
  local label="$1" W="$T/bin/wasmer-$1"
  local D="$T/waiters-$label"
  mkdir -p "$D"
  wasixcc -pthread "$BUGS/exit-with-waiting-thread.c" -o "$D/exit-with-waiting-thread.wasm" 2>&1 | grep -a -v -E '^\s+[0-9]+: ' | tail -n 4 | cut -c1-200
  [ -f "$D/exit-with-waiting-thread.wasm" ] || { echo "RESULT | 24 children | $label | the program did not compile"; return; }
  WASMER_DIR="$T/home-$label" "$W" run "$D/exit-with-waiting-thread.wasm" --volume "$D:/app" >"$D/out.txt" 2>&1 &
  local wp=$!
  for _ in $(seq 1 240); do grep -q 'children done' "$D/out.txt" && break; kill -0 $wp 2>/dev/null || break; sleep 0.5; done
  local rss threads
  rss="$(awk '/VmRSS/ {print int($2 / 1024)}' /proc/$wp/status 2>/dev/null)"
  threads="$(awk '/Threads/ {print $2}' /proc/$wp/status 2>/dev/null)"
  wait $wp
  echo "RESULT | 24 children | $label | $("$W" --version) | after 24 children: ${rss:-?} MB, ${threads:-?} threads | $(tail -n 1 "$D/out.txt" | cut -c1-80)"
}

fixture_case() { # fixture_case <label>: the C fixture (vfork + exec of a module without shared memory, and fork) through the regress case
  echo "--- $1: the case exit-vfork-exec-parent-survives"
  mkdir -p "$T/regress-work"
  GITHUB_TOKEN="$KEEP_TOKEN" python3 -I "$REGRESS/run_case.py" --role patched --work "$T/regress-work" "$T/bin/wasmer-$1" exit-vfork-exec-parent-survives 2>&1 | cut -c1-260 | head -n 40
}

if want C-rust; then
echo "=================== C-rust: the fixed branch ($FIXED), the three Rust tests"
at "$FIXED"
rust_tests C
fi
if want A-rust; then
echo "=================== A-rust: upstream main (5684dea) plus the first test of the test file"
at "$STOCK"
git show "$SECOND:lib/wasix/tests/exit_atomics.rs" >lib/wasix/tests/exit_atomics.rs
fix_test
python3 -I -c '
import sys
s = sys.stdin.read()
cut = s.index("#[test]", s.index("#[test]") + 1)  # keep everything up to the second test
sys.stdout.write(s[:cut].rstrip() + "\n")' <lib/wasix/tests/exit_atomics.rs >"$T/exit_atomics-A.rs" && cp "$T/exit_atomics-A.rs" lib/wasix/tests/exit_atomics.rs
grep -c '#\[test\]' lib/wasix/tests/exit_atomics.rs
rust_tests A
mv lib/wasix/tests/exit_atomics.rs "$T/trash/exit_atomics-A.rs"
fi
if want B-rust; then
echo "=================== B-rust: the first version (4403991) plus the test file of the fixed branch, inherit_memory read as register_memory"
at "$FIRST"
git show "$FIXED:lib/wasix/tests/exit_atomics.rs" | sed 's/inherit_memory/register_memory/g' >lib/wasix/tests/exit_atomics.rs
grep -c 'register_memory' lib/wasix/tests/exit_atomics.rs
rust_tests B
mv lib/wasix/tests/exit_atomics.rs "$T/trash/exit_atomics-B.rs"
fi
if want builds || want rss || want fixture; then
echo "=================== builds: the first version, the fixed branch, and the stock release"
curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$T/dl/wasmer.tar.gz" "$(pin wasmer.linux_amd64_url)"
mkdir -p "$T/dl/wasmer-stock" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/dl/wasmer-stock" && cp "$T/dl/wasmer-stock/bin/wasmer" "$T/bin/wasmer-stock"
at "$FIRST" && build_cli first
at "$FIXED" && build_cli fixed
fi
if want rss; then
echo "=================== rss: 24 children, then the engine process"
for l in first fixed stock; do [ -x "$T/bin/wasmer-$l" ] && measure "$l"; done
fi
if want fixture; then
echo "=================== fixture: vfork + exec and fork, the regress case"
for l in first fixed stock; do [ -x "$T/bin/wasmer-$l" ] && fixture_case "$l"; done
fi
if want harness; then
echo "=================== harness: the C fixture through the wasm_tests suite of the source (information)"
at "$FIXED" && harness_fixture fixed
at "$FIRST" && git checkout -q "$FIXED" -- lib/wasix/tests/wasm_tests/process/atomic-wait-after-child-exit && harness_fixture first
fi
echo "=================== done"
