#!/usr/bin/env bash
# wasmer-pr-numbers.sh: every number behind the body of the pull request that remembers the features of a module, from ONE run on ONE runner.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/wasmer-pr-numbers.sh' --lineage azci-exp
# Three Wasmer binaries are built here with the same command (cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer):
#   stock   the tag v7.6.0 (expected 5684dea)
#   pr      the branch perf/cli-remember-module-features of https://github.com/fschutt/wasmer.git (expected head 21b5cb8)
#   timed   stock plus timer lines on stderr (wasmer-local-patches.py detect guest); it is never used for a number of A or B
# A  the generated modules of 20 MB and 100 MB (features-big.py), Singlepass and Cranelift, stock and pr: the first start (empty cache folder) and the second start
#    (same folder), five runs each, the median and the minimum in ms
# B  the store rustc.wasm (npm pack @ai-ecoverse/wasi-rustc@1.98.1-10, as engine-warm.sh does): its size in bytes, the first start, five second starts
#    stock against pr with the command of run 48940206196, in s; the sha256 of the file in ms
# C  the code of Features::detect_from_wasm and the counts and times of the timed binary: the validator calls, the time of the detection, the time of the guest
# Nothing is kept. The branch and its pull request are only read.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../experiments/get.sh"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUGS="$HERE/../wasmer-bugs"
T="${RUNNER_TEMP:-$HOME}/azci-pr-numbers"
mkdir -p "$T"/{bin,w,cache,rustc,log}
unset GH_TOKEN GITHUB_TOKEN
FORK=https://github.com/fschutt/wasmer.git
BRANCH=perf/cli-remember-module-features
CLONE_FLAGS=(-q --depth 50)

echo "=================== the machine (one runner for every number below)"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}') | kernel $(uname -r) | image ${ImageVersion:-unknown}"
lscpu | grep -E "^(Architecture|CPU\(s\)|Thread|Core|Socket|Model name|Vendor|CPU family|Model:|Stepping|L1d|L2|L3|Flags)" | sed -E 's/^(Flags: ).*/\1(sha_ni: '"$(grep -c -w sha_ni /proc/cpuinfo)"' cpus have it)/' | cut -c1-200

build() { # build <label> <dir>
  local t0=$SECONDS
  (cd "$2" && cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer > "$T/log/build-$1.log" 2>&1)
  local code=$?
  echo "RESULT | build | $1 | source $(git -C "$2" rev-parse --short=7 HEAD) | cargo exit $code after $((SECONDS - t0)) s"
  [ $code -eq 0 ] || { grep -a -m 3 -A10 '^error' "$T/log/build-$1.log" | cut -c1-200 | head -n 24; return 1; }
  cp "$2/target/release/wasmer" "$T/bin/wasmer-$1"
}

echo "=================== the three builds"
git clone "${CLONE_FLAGS[@]}" --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$T/stock-src" 2>&1 | tail -n 2
git -C "$T/stock-src" submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1
build stock "$T/stock-src" || exit 0
git clone "${CLONE_FLAGS[@]}" --branch "$BRANCH" "$FORK" "$T/pr-src" 2>&1 | tail -n 2
git -C "$T/pr-src" submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1
git -C "$T/pr-src" log --oneline -3 | cut -c1-150
git -C "$T/pr-src" fetch -q --depth 1 https://github.com/wasmerio/wasmer.git refs/tags/v7.6.0:refs/tags/v7.6.0 2>&1 | tail -n 1
echo "--- the files the branch changes against the tag v7.6.0"
git -C "$T/pr-src" diff --stat v7.6.0 HEAD | tail -n 12 | cut -c1-160
echo "--- the final form of the branch (the file of the features, the temporary file, the cap on the read)"
(cd "$T/pr-src" && grep -rn -E "NamedTempFile|take\(64\)|features/v1|v1-7\.6\.0|\"features\"" lib/cli/src | cut -c1-200 | head -n 14)
build pr "$T/pr-src" || exit 0
# the timed binary: the tree of the stock build with timer lines; cargo rebuilds only what changed
python3 -I "$HERE/wasmer-local-patches.py" "$T/stock-src" detect guest || exit 0
build timed "$T/stock-src" || exit 0
for w in stock pr timed; do echo "$w: $("$T/bin/wasmer-$w" --version)"; done

echo "=================== C(1) the code of Features::detect_from_wasm in v7.6.0 (lib/types/src/features.rs of the stock tree, before the timer lines)"
git -C "$T/stock-src" show v7.6.0:lib/types/src/features.rs > "$T/log/features-7.6.0.rs" 2>/dev/null || git -C "$T/stock-src" show HEAD:lib/types/src/features.rs > "$T/log/features-7.6.0.rs"
grep -n -E "pub fn detect_from_wasm|validator.validate_all|Validator::new_with_features|Parser::new\(0\)" "$T/log/features-7.6.0.rs" | cut -c1-160
git -C "$T/stock-src" show HEAD:lib/cli/src/backend.rs | grep -n -E "detect_features_from_wasm|Features::detect_from_wasm" | cut -c1-160 | sed 's/^/lib\/cli\/src\/backend.rs:/'
git -C "$T/stock-src" show HEAD:lib/compiler/src/compiler.rs | grep -n "validate_all" | cut -c1-120 | sed 's/^/lib\/compiler\/src\/compiler.rs:/'

echo "=================== A the generated modules"
python3 "$BUGS/features-big.py" 4000 1700 "$T/w/big20.wasm"
python3 "$BUGS/features-big.py" 4000 8500 "$T/w/big100.wasm"
ls -l "$T/w/big20.wasm" "$T/w/big100.wasm" | awk '{printf "module %s: %d bytes (%.1f MB)\n", $NF, $5, $5/1048576}'
echo "the form of the pull request is the final one: the file of the features is <cache dir>/features/v1-7.6.0/<sha256>.txt, written through a NamedTempFile, read through take(64)"
cat > "$T/tm.py" <<'PY'
import subprocess, sys, time
t = time.perf_counter()
r = subprocess.run(sys.argv[1:], capture_output=True, text=True, timeout=1700)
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
    for i in 1 2 3 4 5; do
      for w in stock pr; do # in turns, so that a slow minute of the runner hits both
        cd="$T/cache/$w-$size-$comp-$i"; mkdir -p "$cd"
        a="$(start "$w" "$cd" --$comp "$T/w/big$size.wasm")"
        b="$(start "$w" "$cd" --$comp "$T/w/big$size.wasm")"
        printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$size" "$comp" "$w" "$i" "${a%% *}" "${b%% *}" "$(cut -d' ' -f2 <<<"$a")" "$(cut -d' ' -f2 <<<"$b")" >> "$T/features.tsv"
      done
    done
  done
done
python3 -I - "$T/features.tsv" <<'PY'
import statistics, sys, collections
g = collections.defaultdict(lambda: ([], [], set()))
for line in open(sys.argv[1]):
    size, comp, w, i, a, b, ea, eb = line.rstrip("\n").split("\t")
    g[(size, comp, w)][0].append(float(a)); g[(size, comp, w)][1].append(float(b)); g[(size, comp, w)][2].update([ea, eb])
for (size, comp, w), (a, b, ex) in sorted(g.items()):
    print("RESULT | A start | %3s MB module | %-10s | %-5s | first start median %7.0f ms (min %7.0f) | second start median %6.0f ms (min %6.0f) | exit codes %s | five first: %s | five second: %s" % (
        size, comp, w, statistics.median(a), min(a), statistics.median(b), min(b), ",".join(sorted(ex)), " ".join("%.0f" % x for x in a), " ".join("%.0f" % x for x in b)))
PY
f="$(find "$T/cache/pr-20-singlepass-1" -type f -path '*features*' | head -n 1)"
echo "the file of the features after a start of the pr build: ${f#"$T/cache/pr-20-singlepass-1/"} ($(wc -c < "$f" | tr -d ' ') bytes, $(tr -d '\n' < "$f" | wc -c | tr -d ' ') without line ends)"

echo "=================== B the store rustc.wasm"
(cd "$T/rustc" && get_npm @ai-ecoverse/wasi-rustc@1.98.1-10 && tar -xzf ./*.tgz)
RW="$T/rustc/package/bin/rustc.wasm"; RSYS="$T/rustc/package"
echo "RESULT | B module | $RW | $(stat -c %s "$RW") bytes ($(python3 -c "import os,sys; print('%.1f MiB' % (os.path.getsize(sys.argv[1])/1048576))" "$RW"))"
cat > "$T/hash.py" <<'PY'
import hashlib, statistics, sys, time
data = open(sys.argv[1], "rb").read()
ms = []
for _ in range(11):
    t = time.perf_counter(); hashlib.sha256(data).hexdigest(); ms.append((time.perf_counter() - t) * 1000)
ms = sorted(ms[1:])
print("RESULT | B sha256 of the file | python hashlib (OpenSSL) | median %.1f ms, min %.1f ms | %.2f GB/s | 10 runs after one warm-up" % (statistics.median(ms), ms[0], len(data) / (statistics.median(ms) / 1000) / 1e9))
PY
python3 -I "$T/hash.py" "$RW"
mkdir -p "$T/hb"; cp -R "$HERE/hash-bench/Cargo.toml" "$HERE/hash-bench/src" "$T/hb/"
(cd "$T/hb" && cargo build --release 2>&1 | tail -n 1 && HASHES=sha256 HASHFILE="$RW" ./target/release/hash-bench | sed 's/^HASH/RESULT | B sha256 of the file | the sha2 crate as Wasmer uses it/')
t0=$SECONDS; sha256sum "$RW" > /dev/null; echo "RESULT | B sha256 of the file | sha256sum | wall $((SECONDS - t0)) s (whole seconds)"

cat > "$T/rt.py" <<'PY'
import subprocess, sys, time
t = time.perf_counter()
r = subprocess.run(sys.argv[1:], capture_output=True, text=True, timeout=1700)
s = time.perf_counter() - t
print("%.3f %d %s" % (s, r.returncode, (r.stdout.strip().splitlines() or ["no-output"])[0]))
PY
rcli() { # rcli <engine> <wasmer dir>: the command of run 48940206196 (rustc --version through the CLI, default cache folder of the dir)
  WASMER_DIR="$2" python3 -I "$T/rt.py" "$T/bin/wasmer-$1" run "$RW" --stack-size 33554432 --volume "$RSYS:/rust" --env RUSTC_SYSROOT=/rust -- --version
}
echo "--- the first start (the engine compiles the module and fills the cache folder): one run each"
for w in stock pr timed; do
  mkdir -p "$T/wd-$w"
  echo "RESULT | B first start | $w | $(rcli "$w" "$T/wd-$w")"
done
echo "--- the second starts, five each, in turns"
: > "$T/rustc.tsv"
for i in 1 2 3 4 5; do
  for w in stock pr; do
    r="$(rcli "$w" "$T/wd-$w")"
    printf '%s\t%s\t%s\n' "$w" "${r%% *}" "$(cut -d' ' -f2 <<<"$r")" >> "$T/rustc.tsv"
  done
done
python3 -I - "$T/rustc.tsv" <<'PY'
import statistics, sys, collections
g = collections.defaultdict(list); ex = collections.defaultdict(set)
for line in open(sys.argv[1]):
    w, s, e = line.rstrip("\n").split("\t"); g[w].append(float(s)); ex[w].add(e)
for w in ("stock", "pr"):
    print("RESULT | B second start | %-5s | rustc --version | median %.3f s (min %.3f) | exit codes %s | five: %s" % (w, statistics.median(g[w]), min(g[w]), ",".join(sorted(ex[w])), " ".join("%.3f" % x for x in g[w])))
d = statistics.median(g["stock"]) - statistics.median(g["pr"])
print("RESULT | B difference | stock second start minus pr second start | median %.3f s" % d)
open(sys.argv[1] + ".diff", "w").write("%.6f\n" % d)
PY
f="$(find "$T/wd-pr" -type f -path '*features*' | head -n 1)"
echo "the file of the features of the pr build: ${f#"$T/wd-pr/"} ($(wc -c < "$f" | tr -d ' ') bytes)"
echo "files under the default cache folder of the stock build: $(find "$T/wd-stock" -type f | sed "s|$T/wd-stock/||" | tr '\n' ' ')"

echo "=================== C the timed binary: the validator calls, the detection, the guest (rustc --version, second start)"
cat > "$T/tl.py" <<'PY'
import os, re, statistics, subprocess, sys, time
engine, wd, rw, rsys = sys.argv[1:5]
rows = []
for i in range(int(sys.argv[5])):
    env = dict(os.environ, WASMER_DIR=wd)
    t0 = time.time_ns() // 1000
    r = subprocess.run([engine, "run", rw, "--stack-size", "33554432", "--volume", rsys + ":/rust", "--env", "RUSTC_SYSROOT=/rust", "--", "--version"], capture_output=True, text=True, env=env, timeout=1700)
    t1 = time.time_ns() // 1000
    d = {}
    for l in r.stderr.splitlines():
        if not l.startswith("AZCI "):
            continue
        tok = l.split()
        name = tok[1] if tok[1] != "detect" else "detect-" + tok[2]
        d.setdefault(name, []).append({k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", l)})
    row = {"wall": t1 - t0, "exit": r.returncode, "names": sorted(d), "wasm_calls": len(d.get("validate_all-1", [])) + len(d.get("validate_all-2", [])), "compiler_calls": len(d.get("compiler-validate", []))}
    if "detect-begin" in d and "detect-end" in d:
        row["to_detect"] = d["detect-begin"][0]["t"] - t0
        row["detect"] = d["detect-end"][0]["us"]
        row["detect_end"] = d["detect-end"][0]["t"]
    row["v1"] = d["validate_all-1"][0]["us"] if "validate_all-1" in d else None
    row["v2"] = d["validate_all-2"][0]["us"] if "validate_all-2" in d else None
    row["parse"] = d["parse_all"][0]["us"] if "parse_all" in d else None
    if "guest" in d:
        row["guest"] = d["guest"][0]["us"]; row["guest_begin"] = d["guest"][0]["begin"]; row["guest_end"] = d["guest"][0]["end"]
        row["guest_end_to_exit"] = t1 - row["guest_end"]
        if row.get("detect_end"):
            row["detect_end_to_guest"] = row["guest_begin"] - row["detect_end"]
    rows.append(row)
print("RESULT | C count | validator calls in one second start: validate_all in Features::detect_from_wasm %s, validate_all of the compiler crate %s | kinds of AZCI lines: %s | exit codes %s" % (
    rows[0]["wasm_calls"], rows[0]["compiler_calls"], ", ".join(rows[0]["names"]), sorted(set(r["exit"] for r in rows))))
def line(name, key, unit=1000.0, fmt="%.1f ms"):
    xs = [r[key] for r in rows if r.get(key) is not None]
    if xs:
        print("RESULT | C timeline | %-44s | median %s (min %s) | n %d" % (name, fmt % (statistics.median(xs) / unit), fmt % (min(xs) / unit), len(xs)))
line("wall of the whole start", "wall")
line("process start to the begin of the detection", "to_detect")
line("Features::detect_from_wasm, all of it", "detect")
line("  validate_all, first call", "v1")
line("  validate_all, second call", "v2")
line("  parse pass", "parse")
line("end of the detection to the first line of the guest", "detect_end_to_guest")
line("the guest: start function to its exit", "guest", fmt="%.2f ms")
line("end of the guest to the exit of the process", "guest_end_to_exit")
print("RESULT | C timeline | the guest times of the runs, in us: %s" % " ".join(str(r.get("guest")) for r in rows))
print("RESULT | C timeline | the detection times of the runs, in ms: %s" % " ".join("%.1f" % (r["detect"] / 1000) if r.get("detect") else "none" for r in rows))
PY
echo "--- the first start of the timed binary (the log of the line counts)"
mkdir -p "$T/wd-timed2"
WASMER_DIR="$T/wd-timed2" "$T/bin/wasmer-timed" run "$RW" --stack-size 33554432 --volume "$RSYS:/rust" --env RUSTC_SYSROOT=/rust -- --version 2>&1 >/dev/null | grep "^AZCI" | sed -E 's/begin=[0-9]+ end=[0-9]+ //; s/ t=[0-9]+//' | cut -c1-120
python3 -I "$T/tl.py" "$T/bin/wasmer-timed" "$T/wd-timed" "$RW" "$RSYS" 9
echo "=================== the shares of a stock second start, from the numbers above"
python3 -I - "$T/rustc.tsv" "$T/rustc.tsv.diff" <<'PY'
import statistics, sys, collections
g = collections.defaultdict(list)
for line in open(sys.argv[1]):
    w, s, e = line.rstrip("\n").split("\t"); g[w].append(float(s))
print("RESULT | shares | stock second start median %.3f s, pr second start median %.3f s, difference %.3f s = %.0f percent of the stock start (the cost of the hash that the pr adds is inside the pr start)" % (
    statistics.median(g["stock"]), statistics.median(g["pr"]), statistics.median(g["stock"]) - statistics.median(g["pr"]), 100 * (statistics.median(g["stock"]) - statistics.median(g["pr"])) / statistics.median(g["stock"])))
PY
echo "=================== done"
