#!/usr/bin/env bash
# wasmer-exit-threads.sh: do the threads that a process leaves behind (waiting on an atomic) hold its memory?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/wasmer-exit-threads.sh'
# A parent starts 24 children. Each child fills 64 MB, starts a thread that waits on a condition variable, and returns.
# The memory and the threads of the wasmer process are read at the end, with the Wasmer of WASMER_RUN (all our patches) and with a build
# that also has wasmer-bugs/exit-wakes-waiters.patch. Then the wasm cargo builds 45 crates (engine-spawn.sh part B, one job) with each.
# Only the engine and the store tools run. No token reaches them. Nothing is kept.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
BUGS="$HERE/../wasmer-bugs"
T="${RUNNER_TEMP:-$HOME}/azci-exitthreads"
mkdir -p "$T"/{dl,home,tmp,w}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}')"
gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/baseline" >/dev/null 2>&1
BASE="$(find "$T/baseline" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$BASE"
echo "baseline: $BASE $("$BASE" --version)"

echo "=================== wasixcc (the setup of the other WASIX experiments)"
. "$HERE/wasix-rust.sh"
wx_setup "$T/wx" || { echo "setup failed"; exit 1; }
export PATH="$T/wx/wasixcc/bin:$PATH"
wasixcc -pthread "$BUGS/exit-with-waiting-thread.c" -o "$T/w/exit-with-waiting-thread.wasm" || { echo "wasixcc failed"; exit 1; }
ls -l "$T/w/exit-with-waiting-thread.wasm" | awk '{print "  wasm " $5 " bytes"}'

echo "=================== Wasmer v7.6.0, our patches, and the new one"
git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$T/wasmer-src" 2>&1 | tail -n 2
cd "$T/wasmer-src" && git submodule update --init --depth 1 lib/napi 2>&1 | tail -n 1
for p in spawn-open-fd host-hard-link arm64-far-call readdir-cache features-remembered exit-wakes-waiters; do
  GIT_CEILING_DIRECTORIES="$T" git apply "$BUGS/$p.patch" && echo "  applied $p" || { echo "  DOES NOT APPLY: $p"; exit 1; }
done
t0=$SECONDS
cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer --locked > "$T/build.log" 2>&1; echo "cargo exit $? after $((SECONDS - t0)) s; $(grep -m3 -E '^error' "$T/build.log" | cut -c1-200)"
NEW="$(find "$T/wasmer-src" -maxdepth 4 -type f -name wasmer -perm -u+x | head -n 1)"
echo "new build: ${NEW:-NONE} $("$NEW" --version 2>&1)"
[ -n "$NEW" ] || { tail -n 20 "$T/build.log" | cut -c1-200; exit 0; }
cd "$REPO"

echo "=================== 24 children, each leaves a waiting thread"
measure() { # <label> <wasmer>
  export WASMER_DIR="$T/home-$1"; mkdir -p "$WASMER_DIR"
  "$2" run "$T/w/exit-with-waiting-thread.wasm" --volume "$T/w:/app" > "$T/w/out-$1.txt" 2>&1 &
  local wp=$! t0=$SECONDS peak=0
  for _ in $(seq 1 360); do
    grep -q 'children done' "$T/w/out-$1.txt" && break
    sleep 0.5
  done
  local rss thr
  rss="$(awk '/VmRSS/ {print int($2 / 1024)}' /proc/$wp/status 2>/dev/null)"; thr="$(awk '/Threads/ {print $2}' /proc/$wp/status 2>/dev/null)"
  wait $wp; echo "exit $?" >> "$T/w/out-$1.txt"
  echo "RESULT | exit with waiting thread | $1 | after 24 children: host RSS ${rss:-?} MB, ${thr:-?} threads, $((SECONDS - t0)) s | $(tr '\n' ' ' < "$T/w/out-$1.txt" | cut -c1-120)"
}
measure baseline "$BASE"
measure patched "$NEW"
measure baseline-again "$BASE"
measure patched-again "$NEW"

echo "=================== the wasm cargo, 45 crates, one job, with each build"
for v in $([ "${SKIP_CARGO:-0}" = 1 ] || echo baseline patched); do
  W="$BASE"; [ "$v" = patched ] && W="$NEW"
  echo "--- $v"
  mkdir -p "$T/spawn-$v"
  (cd "$REPO" && RUNNER_TEMP="$T/spawn-$v" PARTS=B ROUNDS=1 JOBS=1 WASMER_BIN="$W" bash libs/azci-tools/experiments/engine-spawn.sh 2>&1 | grep -E 'RESULT|  at ' | cut -c1-420)
done
echo "=================== done"
