#!/usr/bin/env bash
# wasmer-pr-exec-cache.sh: the proof and the numbers for the branch perf/wasix-exec-cache of https://github.com/fschutt/wasmer.git, on ONE runner.
#   scripts/remote.sh run <branch> ubuntu-24.04 'PR_SHA=<full sha of the head> MODE=lint bash libs/azci-tools/experiments/wasmer-pr-exec-cache.sh' --lineage azci-exp
#   scripts/remote.sh run <branch> ubuntu-24.04 'PR_SHA=<full sha of the head> MODE=numbers bash libs/azci-tools/experiments/wasmer-pr-exec-cache.sh' --lineage azci-exp
# MODE=lint     checks out the exact sha (the ref line of the log), lists its files against 5684dea (v7.6.0), then runs
#               cargo fmt --all -- --check, clippy with `-D clippy::all` and the RUSTFLAGS of `make lint-packages` (that is what the lint of Wasmer runs) on
#               virtual-fs and wasmer-wasix with all targets (the new tests included), and the tests: all of virtual-fs, and the bin_factory tests of
#               wasmer-wasix. Then the warnings that plain clippy prints for the three files of the commit (`-D warnings` also stops on code that is not ours).
# MODE=numbers  builds the stock tag v7.6.0 and the sha with one command (cargo build --release ... --features cranelift,singlepass --bin wasmer), then
#               A  the case exec-cache of the regress suite (a spawn of a 60 MB child), five runs for each, in turns
#               B  the real rustc.wasm of the store (spawn-time.c): the first spawn of a process, the later ones, five processes for each, in turns,
#                  and the time of reading the file and of its sha256 on this machine
# The CPU of the runner is printed first. Nothing is kept or uploaded. The branch and any pull request are only read.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REGRESS="$HERE/../regress"
BUGS="$HERE/../wasmer-bugs"
T="${RUNNER_TEMP:-$HOME}/azci-pr-exec-cache"
mkdir -p "$T"/{bin,log,w,tools,work}
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN
FORK=https://github.com/fschutt/wasmer.git
UP=https://github.com/wasmerio/wasmer.git
MODE="${MODE:-lint}"
PR_SHA="${PR_SHA:-}"; [ "${#PR_SHA}" -eq 40 ] || { echo "RESULT | pr | PR_SHA must be the full sha of the head, 40 characters"; exit 1; }

echo "=================== the machine (one runner for everything below)"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}') | kernel $(uname -r) | image ${ImageVersion:-unknown}"
lscpu | grep -E "^(Architecture|CPU\(s\)|Thread|Core|Socket|Model name|Vendor|CPU family|Model:|Stepping|L1d|L2|L3)" | cut -c1-160
echo "sha_ni: $(grep -c -w sha_ni /proc/cpuinfo) of $(nproc) cpus have it"
echo "rustc: $(rustc --version), cargo: $(cargo --version)"

show() { # <log>: the first errors and warnings of a log, and its end
  grep -a -m 8 -A14 -E '^(error|warning)' "$1" | cut -c1-200 | head -n 70
  echo "--- end of $(basename "$1")"; tail -n 12 "$1" | cut -c1-200
}

echo "=================== the head under test"
git clone -q --depth 2 --no-checkout "$FORK" "$T/pr-src" 2>&1 | tail -n 2
git -C "$T/pr-src" fetch -q --depth 2 origin "$PR_SHA" 2>&1 | tail -n 2
git -C "$T/pr-src" checkout -q "$PR_SHA" 2>&1 | tail -n 2
# the tests of virtual-fs and wasmer-wasix read files of the submodule wasmer-test-files (the CI of Wasmer checks out all submodules)
git -C "$T/pr-src" submodule -q update --init --depth 1 lib/napi wasmer-test-files 2>&1 | tail -n 2
HEAD_SHA="$(git -C "$T/pr-src" rev-parse HEAD)"
echo "RESULT | ref | head $HEAD_SHA | parent $(git -C "$T/pr-src" rev-parse HEAD^) | asked for $PR_SHA | $([ "$HEAD_SHA" = "$PR_SHA" ] && echo same || echo DIFFERENT)"
[ "$(git -C "$T/pr-src" rev-parse --short=7 HEAD^)" = 5684dea ] && echo "the parent is 5684dea, the tag v7.6.0" || echo "RESULT | ref | the parent is NOT 5684dea"
git -C "$T/pr-src" log --format='%h %an <%ae> %s' -2 | cut -c1-200
echo "--- the files of the commit"
git -C "$T/pr-src" show --stat --format= HEAD | cut -c1-160
echo "files outside lib/: $(git -C "$T/pr-src" show --name-only --format= HEAD | grep -v '^lib/' | tr '\n' ' ')"

build() { # build <label> <dir>
  local t0=$SECONDS
  (cd "$2" && cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer > "$T/log/build-$1.log" 2>&1)
  local code=$?
  echo "RESULT | build | $1 | source $(git -C "$2" rev-parse --short=10 HEAD) | cargo exit $code after $((SECONDS - t0)) s"
  [ $code -eq 0 ] || { show "$T/log/build-$1.log"; return 1; }
  cp "$2/target/release/wasmer" "$T/bin/wasmer-$1"
}

if [ "$MODE" = lint ]; then
  cd "$T/pr-src" || exit 1
  rustup component add clippy rustfmt >/dev/null 2>&1
  echo "=================== (1) cargo fmt --all -- --check"
  cargo fmt --all -- --check > "$T/log/fmt.log" 2>&1; code=$?
  echo "RESULT | fmt | exit $code"; [ $code -eq 0 ] || show "$T/log/fmt.log"
  rustfmt --edition 2024 --check lib/virtual-fs/src/host_fs.rs lib/virtual-fs/src/lib.rs lib/wasix/src/bin_factory/mod.rs > "$T/log/fmt2.log" 2>&1; echo "RESULT | rustfmt of the three files | exit $?"
  echo "=================== (2) clippy as the lint of Wasmer runs it: -D clippy::all with the RUSTFLAGS of make lint-packages, on virtual-fs and wasmer-wasix"
  FLAGS="-D dead-code -D nonstandard-style -D unused-imports -D unused-mut -D unused-variables -D unused-unsafe -D unreachable-patterns -D bad-style -D improper-ctypes -D unused-allocation -D unused-comparisons -D while-true -D unconditional-recursion -D bare-trait-objects -D function_item_references -D clippy::uninlined_format_args"
  t0=$SECONDS
  RUSTFLAGS="$FLAGS" cargo clippy -p virtual-fs -p wasmer-wasix --examples --locked -- -D clippy::all > "$T/log/clippy.log" 2>&1; code=$?
  echo "RESULT | clippy (the command of make lint-packages, for the two packages) | exit $code after $((SECONDS - t0)) s"; [ $code -eq 0 ] || show "$T/log/clippy.log"
  echo "--- the same with --all-targets, so that the new tests are linted too (make lint-packages leaves the tests out)"
  t0=$SECONDS
  RUSTFLAGS="$FLAGS" cargo clippy -p virtual-fs -p wasmer-wasix --all-targets --locked --message-format short -- -D clippy::all > "$T/log/clippy-all.log" 2>&1; code=$?
  echo "RESULT | clippy --all-targets | exit $code after $((SECONDS - t0)) s | errors: $(grep -a -c -E ': error' "$T/log/clippy-all.log") | errors in the files of the commit: $(grep -a -c -E '^lib/(virtual-fs/src/(host_fs|lib)|wasix/src/bin_factory/mod)\.rs.*: error' "$T/log/clippy-all.log")"
  grep -a -E ': error' "$T/log/clippy-all.log" | cut -c1-220 | head -n 10
  echo "--- warnings of plain clippy in the files of the commit; the lines of the old code are the deprecated filetime calls"
  cargo clippy -p virtual-fs -p wasmer-wasix --all-targets --locked --message-format short > "$T/log/clippy-plain.log" 2>&1
  grep -a -E '^lib/(virtual-fs/src/(host_fs|lib)|wasix/src/bin_factory/mod)\.rs' "$T/log/clippy-plain.log" | cut -c1-200 | head -n 30
  echo "RESULT | plain clippy warnings in the three files | $(grep -a -c -E '^lib/(virtual-fs/src/(host_fs|lib)|wasix/src/bin_factory/mod)\.rs.*warning' "$T/log/clippy-plain.log")"
  echo "=================== (3) tests"
  t0=$SECONDS
  cargo test -p virtual-fs --locked > "$T/log/test-vfs.log" 2>&1; code=$?
  echo "RESULT | tests virtual-fs | exit $code after $((SECONDS - t0)) s"
  grep -a -E "^test .*host_identity|^test result" "$T/log/test-vfs.log" | cut -c1-160
  [ $code -eq 0 ] || show "$T/log/test-vfs.log"
  t0=$SECONDS
  cargo test -p wasmer-wasix --lib --locked bin_factory > "$T/log/test-wasix.log" 2>&1; code=$?
  echo "RESULT | tests wasmer-wasix bin_factory | exit $code after $((SECONDS - t0)) s"
  grep -a -E "^test bin_factory|^test result" "$T/log/test-wasix.log" | cut -c1-160
  [ $code -eq 0 ] || show "$T/log/test-wasix.log"
  echo "=================== (4) informational: the code without the host file system, and for Windows"
  cargo check -p virtual-fs --no-default-features --locked > "$T/log/check-nodefault.log" 2>&1; echo "RESULT | check virtual-fs --no-default-features | exit $?"
  tail -n 3 "$T/log/check-nodefault.log" | cut -c1-200
  rustup target add x86_64-pc-windows-msvc >/dev/null 2>&1
  cargo check -p virtual-fs --all-targets --target x86_64-pc-windows-msvc --locked > "$T/log/check-win.log" 2>&1; echo "RESULT | check virtual-fs for x86_64-pc-windows-msvc | exit $?"
  tail -n 3 "$T/log/check-win.log" | cut -c1-200
  echo "=================== done"
  exit 0
fi

# ---------------------------------------------------------------- numbers
git clone -q --depth 50 --branch v7.6.0 "$UP" "$T/stock-src" 2>&1 | tail -n 2
git -C "$T/stock-src" submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1
echo "=================== the two builds"
build stock "$T/stock-src" || exit 0
build pr "$T/pr-src" || exit 0
for w in stock pr; do echo "$w: $("$T/bin/wasmer-$w" --version)"; done

echo "=================== A the case exec-cache of the regress suite: a spawn of a child of 60 MB (the program spawns it 40 times and prints the median)"
export AZCI_ENGINE_STOCK="$T/bin/wasmer-stock" AZCI_ENGINE_PATCHED="$T/bin/wasmer-pr" AZCI_WORK="$T/work" AZCI_TOOLS_DIR="$T/tools"
export GITHUB_TOKEN="$KEEP_TOKEN" # the download of wasixcc asks the GitHub API; the programs of a case never get it
: > "$T/case.tsv"
for i in 1 2 3 4 5; do
  for role in stock patched; do
    python3 -I "$REGRESS/run_case.py" "$role" exec-cache > "$T/log/case-$role-$i.log" 2>&1
    # the verdict line of run_case.py carries the measures: "... | spawn_ms=65.7, first_spawn_ms=513.1 | ..."
    med="$(grep -a -o -m1 ' spawn_ms=[0-9.]*' "$T/log/case-$role-$i.log" | head -n 1 | cut -d= -f2)"
    first="$(grep -a -o -m1 'first_spawn_ms=[0-9.]*' "$T/log/case-$role-$i.log" | head -n 1 | cut -d= -f2)"
    printf '%s\t%s\t%s\t%s\n' "$role" "$i" "${med:-none}" "${first:-none}" >> "$T/case.tsv"
    echo "run $i $role: spawn median ${med:-none} ms, first spawn ${first:-none} ms | $(grep -a -E '^(VERDICT|INVALID)' "$T/log/case-$role-$i.log" | cut -c1-160) | $(grep -a -c ' WRONG' "$T/log/case-$role-$i.log") wrong steps"
  done
done
grep -a -m1 "NOTE child-a" "$T/log/case-patched-1.log"
grep -a "^step " "$T/log/case-patched-1.log" | cut -c1-120
unset GITHUB_TOKEN
python3 -I - "$T/case.tsv" <<'PY'
import statistics, sys, collections
g = collections.defaultdict(lambda: ([], []))
for line in open(sys.argv[1]):
    role, i, med, first = line.rstrip("\n").split("\t")
    if med != "none":
        g[role][0].append(float(med))
    if first != "none":
        g[role][1].append(float(first))
for role in ("stock", "patched"):
    m, f = g[role]
    if m:
        print("RESULT | A spawn of a 60 MB child | %-7s | median of the five medians %.1f ms (min %.1f, max %.1f) | first spawn median %.1f ms | the five: %s" % (
            "stock" if role == "stock" else "this head", statistics.median(m), min(m), max(m), statistics.median(f) if f else float("nan"), " ".join("%.1f" % x for x in m)))
PY

echo "=================== B the real rustc.wasm of the store"
mkdir -p "$T/rustc"
(cd "$T/rustc" && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
RSYS="$T/rustc/package"; RW="$RSYS/bin/rustc.wasm"
echo "RESULT | B module | $RW | $(stat -c %s "$RW") bytes"
export PATH="$AZCI_TOOLS_DIR/wasixcc-bin:$PATH"
wasixcc "$BUGS/spawn-time.c" -o "$T/w/spawn-time.wasm" 2>&1 | tail -n 5
sleep 3 # the file must be older than two seconds when it is spawned the first time
spawn_run() { # <engine> <wasmer dir> <count>
  WASMER_DIR="$2" timeout 1200 "$T/bin/wasmer-$1" run "$T/w/spawn-time.wasm" --volume "$RSYS:/rust" --env RUSTC_SYSROOT=/rust -- "$3" /rust/bin/rustc.wasm --version 2>&1
}
for e in stock pr; do
  mkdir -p "$T/wd-$e"
  echo "--- warm-up, $e: the first spawn compiles the module and fills the cache folder"
  spawn_run "$e" "$T/wd-$e" 1 | cut -c1-200
done
: > "$T/rustc.txt"
for p in 1 2 3 4 5; do
  for e in stock pr; do # in turns, so that a slow minute of the runner hits both
    spawn_run "$e" "$T/wd-$e" 7 | sed "s/^/$e $p /" >> "$T/rustc.txt"
  done
done
grep -a -v " spawn " "$T/rustc.txt" | head -n 5 | cut -c1-200
python3 -I - "$T/rustc.txt" <<'PY'
import statistics, sys, collections
first, later = collections.defaultdict(list), collections.defaultdict(list)
for line in open(sys.argv[1]):
    t = line.split()
    if len(t) == 5 and t[2] == "spawn":
        (first if t[3] == "1" else later)[t[0]].append(float(t[4]))
for e, name in (("stock", "stock"), ("pr", "this head")):
    for label, g in (("first spawn of a process", first), ("later spawns of a process", later)):
        v = g[e]
        if v:
            print("RESULT | B spawn of rustc.wasm | %-9s | %-25s | median %.1f ms (min %.1f, max %.1f) | n %d" % (name, label, statistics.median(v), min(v), max(v), len(v)))
d = statistics.median(later["stock"]) - statistics.median(later["pr"])
print("RESULT | B difference | later spawns, stock minus this head | median %.1f ms" % d)
PY
echo "--- the parts of what the stock spawn does that this head skips, on this machine"
python3 -I - "$RW" <<'PY'
import statistics, sys, time
data = open(sys.argv[1], "rb").read()
ms = []
for _ in range(11):
    t = time.perf_counter(); d = open(sys.argv[1], "rb").read(); ms.append((time.perf_counter() - t) * 1000)
ms = sorted(ms[1:])
print("RESULT | B read of the file | python, from the page cache | median %.1f ms, min %.1f ms | %d bytes | 10 runs after one warm-up" % (statistics.median(ms), ms[0], len(data)))
PY
mkdir -p "$T/hb"; cp -R "$HERE/hash-bench/Cargo.toml" "$HERE/hash-bench/src" "$T/hb/"
(cd "$T/hb" && cargo build --release 2>&1 | tail -n 1 && HASHES=sha256 HASHFILE="$RW" ./target/release/hash-bench | sed 's/^HASH/RESULT | B sha256 of the file | the sha2 crate as Wasmer uses it/')
echo "=================== done"
