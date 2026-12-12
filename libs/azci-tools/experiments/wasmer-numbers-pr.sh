#!/usr/bin/env bash
# wasmer-numbers-pr.sh: the start numbers of wasmer-numbers.sh, on the exact head of the branch that remembers the features of a module.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/wasmer-numbers-pr.sh'
# Takes, from https://github.com/fschutt/wasmer.git, the branch perf/cli-remember-module-features (expected head 21b5cb8) and the stock release 7.6.0.
#   1. (LINT=1 only) clippy: `cargo clippy -p wasmer-cli --all-targets --features <the features of make lint> -- -D warnings`, and the line of `make lint-packages` for the CLI
#   2. (LINT=1 only) the unit tests: `cargo test -p wasmer-cli --lib features_remembered_tests`
#   3. the release build, then the cache folder: `wasmer run --cache-dir <scratch> <module> --invoke go` twice; <scratch>/features/v1-7.6.0/<sha256 of the module>.txt
#      must exist (13 characters), and the default cache folder (an empty WASMER_DIR) must stay untouched
#   4. the starts: five each on the module of features-big.py of 20 MB and 100 MB, Singlepass and Cranelift; first start (empty cache folder) and second start
# Nothing is kept. The output is capped before it is written. The branch and its pull request are only read.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUGS="$HERE/../wasmer-bugs"
T="${RUNNER_TEMP:-$HOME}/azci-numbers-pr"
mkdir -p "$T"/{dl,bin,w,stock,cache}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
unset GH_TOKEN GITHUB_TOKEN
FORK=https://github.com/fschutt/wasmer.git
BRANCH=perf/cli-remember-module-features
EXPECTED=21b5cb8

echo "=================== the machine"
echo "$(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2}')"

echo "=================== stock Wasmer 7.6.0 and the branch"
get "$T/stock.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/stock.tar.gz" -C "$T/stock"
cp "$T/stock/bin/wasmer" "$T/bin/wasmer-stock"
git clone -q --depth 1 --branch "$BRANCH" "$FORK" "$T/src" 2>&1 | tail -n 2
cd "$T/src" || exit 1
head="$(git rev-parse --short=7 HEAD)"
git log --oneline -1 | cut -c1-140
git submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1
show() { # show <log>: the whole output when it is short, else its first 100 and last 60 lines
  local n; n="$(wc -l < "$1")"
  if [ "$n" -le 180 ]; then cut -c1-240 "$1"; else head -n 100 "$1" | cut -c1-240; echo "[... $((n - 160)) lines left out ...]"; tail -n 60 "$1" | cut -c1-240; fi
}
if [ "${LINT:-0}" = 1 ]; then # steps 1 and 2 run only when asked: LINT=1 (the CI of the pull request runs them on the same head)
FEAT="cranelift,singlepass,wasmer-artifact-create,static-artifact-create,wasmer-artifact-load,static-artifact-load" # compiler_features of the Makefile on this machine (no LLVM)
rustup component add clippy >/dev/null 2>&1
echo "=================== (1) clippy -p wasmer-cli --all-targets, features $FEAT"
t0=$SECONDS
cargo clippy -p wasmer-cli --all-targets --features "$FEAT" -- -D warnings > "$T/clippy1.log" 2>&1
echo "RESULT | clippy all-targets | exit $? after $((SECONDS - t0)) s"
show "$T/clippy1.log"
echo "--- the line of make lint-packages for the CLI (RUSTFLAGS of the target, -D clippy::all)"
t0=$SECONDS
RUSTFLAGS="-D dead-code -D nonstandard-style -D unused-imports -D unused-mut -D unused-variables -D unused-unsafe -D unreachable-patterns -D bad-style -D improper-ctypes -D unused-allocation -D unused-comparisons -D while-true -D unconditional-recursion -D bare-trait-objects -D function_item_references -D clippy::uninlined_format_args" \
  cargo clippy --manifest-path lib/cli/Cargo.toml --locked --features "$FEAT" -- -D clippy::all > "$T/clippy2.log" 2>&1
echo "RESULT | clippy make lint-packages line | exit $? after $((SECONDS - t0)) s"
show "$T/clippy2.log"

echo "=================== (2) cargo test -p wasmer-cli --lib features_remembered_tests"
t0=$SECONDS
cargo test -p wasmer-cli --lib features_remembered_tests > "$T/test1.log" 2>&1
code=$?
echo "RESULT | unit tests | exit $code after $((SECONDS - t0)) s"
show "$T/test1.log"
if [ $code -ne 0 ] && grep -a -q -E 'no compiler|compiler feature|cannot find' "$T/test1.log"; then
  echo "--- again with the features of the build"
  cargo test -p wasmer-cli --lib --features "$FEAT" features_remembered_tests > "$T/test2.log" 2>&1
  echo "RESULT | unit tests with features | exit $?"
  show "$T/test2.log"
fi
fi
echo "=================== (3) the release build"
t0=$SECONDS
cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer > "$T/build.log" 2>&1
code=$?
echo "RESULT | build | $BRANCH | source at $head (expected $EXPECTED) | cargo exit $code after $((SECONDS - t0)) s"
grep -a -m 8 -E '^(error|warning: unused)' "$T/build.log" | cut -c1-220
grep -a -m 2 -A12 '^error' "$T/build.log" | cut -c1-220 | head -n 30
[ $code -eq 0 ] || { echo "the build failed; no numbers"; exit 0; }
cp "$T/src/target/release/wasmer" "$T/bin/wasmer-pr"
for w in stock pr; do echo "$w: $("$T/bin/wasmer-$w" --version)"; done
cd "$HERE" || exit 1

python3 "$BUGS/features-big.py" 4000 1700 "$T/w/big20.wasm"
python3 "$BUGS/features-big.py" 4000 8500 "$T/w/big100.wasm"
ls -l "$T/w/big20.wasm" "$T/w/big100.wasm" | awk '{printf "module %s: %.1f MB\n", $NF, $5/1048576}'

echo "--- the cache folder: --cache-dir given, an empty WASMER_DIR"
export WASMER_DIR="$T/home-cd"; mkdir -p "$WASMER_DIR"
scratch="$T/cd-scratch"; mkdir -p "$scratch"
sha="$(sha256sum "$T/w/big20.wasm" | cut -d' ' -f1 | tr a-f A-F)"
for i in 1 2; do
  "$T/bin/wasmer-pr" run --cache-dir "$scratch" "$T/w/big20.wasm" --invoke go 2>&1 | tail -n 1 | cut -c1-120
done
echo "files under <scratch>:"; find "$scratch" -type f 2>/dev/null | sed "s|$scratch/||" | head -n 8
f="$scratch/features/v1-7.6.0/$sha.txt"
if [ -f "$f" ]; then echo "RESULT | cache-dir | features/v1-7.6.0/<sha>.txt exists: yes, $(wc -c < "$f" | tr -d ' ') bytes in the file, $(tr -d '\n' < "$f" | wc -c | tr -d ' ') without line ends ($(cat "$f"))"; else echo "RESULT | cache-dir | features/v1-7.6.0/<sha>.txt exists: NO (sha $sha)"; fi
echo "files in the default cache folder ($WASMER_DIR/cache): $(find "$WASMER_DIR/cache" -type f 2>/dev/null | wc -l | tr -d ' ')"
echo "RESULT | cache-dir | default cache folder stays empty: $([ "$(find "$WASMER_DIR" -type f 2>/dev/null | wc -l | tr -d ' ')" = 0 ] && echo yes || echo "NO: $(find "$WASMER_DIR" -type f 2>/dev/null | head -n 5 | tr '\n' ' ')")"
echo "--- the other commands pass no cache folder: compile, inspect, validate on the same module"
for c in validate inspect; do "$T/bin/wasmer-pr" $c "$T/w/big20.wasm" >/dev/null 2>&1; echo "$c: exit $?"; done
"$T/bin/wasmer-pr" compile "$T/w/big20.wasm" -o "$T/w/big20.wasmu" --singlepass >/dev/null 2>&1; echo "compile: exit $?"
echo "files in the default cache folder after the three: $(find "$WASMER_DIR/cache" -type f 2>/dev/null | wc -l | tr -d ' ')"

echo "=================== (4) the start of wasmer run, five times each (empty cache dir: first start; the same dir: second start)"
cat > "$T/tm.py" <<'PY'
import os, subprocess, sys, time
t = time.perf_counter()
r = subprocess.run(sys.argv[1:], capture_output=True, text=True, timeout=1500)
ms = (time.perf_counter() - t) * 1000
lines = r.stdout.strip().splitlines()
print("%.0f %d %s" % (ms, r.returncode, lines[-1] if lines else "no-output"))
PY
export WASMER_DIR="$T/home"; mkdir -p "$WASMER_DIR"
start() { # start <which> <cache dir> <compiler flag> <wasm>: "<ms> <exit> <last line>"
  if [ "$1" = pr ]; then python3 -I "$T/tm.py" "$T/bin/wasmer-pr" run --cache-dir "$2" "$3" "$4" --invoke go
  else WASMER_CACHE_DIR="$2" python3 -I "$T/tm.py" "$T/bin/wasmer-stock" run "$3" "$4" --invoke go; fi
}
: > "$T/features.tsv"
for size in 20 100; do
  for comp in singlepass cranelift; do
    for w in stock pr; do
      [ "$w" = stock ] && [ "$comp" = cranelift ] && continue
      for i in 1 2 3 4 5; do
        cd="$T/cache/$w-$size-$comp-$i"; mkdir -p "$cd"
        a="$(start "$w" "$cd" --$comp "$T/w/big$size.wasm")"
        nf="$(find "$cd" -type f -path '*features*' 2>/dev/null | wc -l | tr -d ' ')"
        b="$(start "$w" "$cd" --$comp "$T/w/big$size.wasm")"
        echo "RESULT | start | ${size} MB module | $comp | $w | run $i | first ${a%% *} ms (exit $(cut -d' ' -f2 <<<"$a")) | second ${b%% *} ms (exit $(cut -d' ' -f2 <<<"$b"), $(cut -d' ' -f3- <<<"$b")) | feature files $nf"
        printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$size" "$comp" "$w" "$i" "${a%% *}" "${b%% *}" >> "$T/features.tsv"
      done
    done
  done
done
echo "--- median and minimum of the five runs, in ms"
python3 -I - "$T/features.tsv" <<'PY'
import statistics, sys, collections
g = collections.defaultdict(lambda: ([], []))
for line in open(sys.argv[1]):
    size, comp, w, i, a, b = line.split("\t")
    g[(size, comp, w)][0].append(float(a)); g[(size, comp, w)][1].append(float(b))
for (size, comp, w), (a, b) in sorted(g.items()):
    print("RESULT | start summary | %s MB | %s | %s | first start median %.0f min %.0f | second start median %.0f min %.0f" % (size, comp, w, statistics.median(a), min(a), statistics.median(b), min(b)))
PY
echo "=================== done"
