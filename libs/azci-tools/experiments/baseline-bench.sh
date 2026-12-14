#!/usr/bin/env bash
# baseline-bench.sh: what does a CPU baseline buy for an LLVM artifact, and what does the engine do with an artifact that its host cannot run?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=49031139167 bash libs/azci-tools/experiments/baseline-bench.sh' --lineage azci-exp --artifacts $'azci-out/baseline/*'
#   scripts/remote.sh run <branch> ubuntu-22.04-arm 'WASMER_RUN=49030057482 ARM_SCRATCH=1 bash libs/azci-tools/experiments/baseline-bench.sh' --lineage azci-exp --artifacts $'azci-out/baseline/*'
# WASMER_RUN is the run that built the engine the store holds (the one that loads the artifacts, as a node does). MODULES (default "python gzip coreutils") are packages of
# tools.json. REPEATS (default 7) is the number of counted rounds. BUDGET_MIN (default 100) stops starting rounds that late. BASELINES overrides the list.
# Steps, each with RESULT lines:
#   1. The machine: model, the flags of the first CPU, which of the features that Wasmer knows it has.
#   2. Wasmer 7.6.0 with the patches of tools.json and the LLVM backend (LLVM 23 from apt.llvm.org). On Arm with ARM_SCRATCH=1 a scratch change (baseline-arm-features.py,
#      not one of the patches) lets `compile -m` name lse, dotprod, fullfp16, rcpc, i8mm, bf16, sve and sve2, which 7.6.0 does not know.
#   3. Each module compiled with LLVM at each baseline (the flags `-m ...`, the CPU is always "generic" in Wasmer 7.6.0): time, peak memory, size.
#   4. The speed: the same fixed work with each artifact on this machine, in rounds, median and spread (baseline-bench.py). A baseline that this machine cannot run is not run.
#      The engine is the one of the store, and with ARM_SCRATCH=1 the engine built in step 2 (the store engine does not know the scratch features). A row counts only when every
#      command exited 0 and the cache file is still the artifact after the run: otherwise it is a FAILED row with the reason and no speed number.
#   5. x86 only: the engine of WASMER_RUN under qemu-user with a CPU that has fewer features than the artifact. Does it refuse, recompile, or crash?
# Nothing is uploaded and nothing is kept except azci-out/baseline (the tables and logs).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-baseline"
OUTD="$PWD/azci-out/baseline"
mkdir -p "$T"/{dl,log,atoms,art,home,data,refuse} "$OUTD"
START=$SECONDS
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
: "${WASMER_RUN:?WASMER_RUN (the run that built the engine of the store)}"
MODS_WANTED="${MODULES:-python gzip coreutils}"
REPEATS="${REPEATS:-7}"
BUDGET_MIN="${BUDGET_MIN:-100}"
ARCH="$(uname -m)"
CPUMODEL="$(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
echo "RESULT | machine | $ARCH | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $CPUMODEL$(grep -m1 -E '^CPU part' /proc/cpuinfo | sed 's/^/ /' | tr -s ' \t') | $(. /etc/os-release; echo "$PRETTY_NAME") | kernel $(uname -r)"
lscpu | grep -E 'Model name|Thread|Core|Socket|L2|L3|Flags|Vendor|BogoMIPS' | cut -c1-1500 > "$OUTD/lscpu.txt"
FLAGS="$(grep -m1 -E '^(flags|Features)' /proc/cpuinfo | cut -d: -f2)"
echo "RESULT | cpu flags | $FLAGS"
case "$ARCH" in
  aarch64)
    TRIPLE=aarch64-unknown-linux-gnu; REF=armv8-neon
    declare -A BFLAGS=([armv8-neon]="-m neon"
      [armv8.2-lse-dotprod]="-m neon -m lse -m dotprod -m fullfp16 -m rcpc"
      [armv9-sve2]="-m neon -m lse -m dotprod -m fullfp16 -m rcpc -m i8mm -m bf16 -m sve -m sve2")
    declare -A NEEDS=([armv8-neon]="asimd" [armv8.2-lse-dotprod]="asimd atomics asimddp fphp lrcpc" [armv9-sve2]="asimd atomics asimddp fphp lrcpc i8mm bf16 sve sve2")
    DEFAULT_BASELINES="armv8-neon"; [ "${ARM_SCRATCH:-0}" = 1 ] && DEFAULT_BASELINES="armv8-neon armv8.2-lse-dotprod armv9-sve2" ;;
  *)
    TRIPLE=x86_64-unknown-linux-gnu; REF=x86-64
    V2="-m sse2 -m sse3 -m ssse3 -m sse4.1 -m sse4.2 -m popcnt"
    V3="$V2 -m avx -m avx2 -m bmi -m bmi2 -m fma -m lzcnt"
    declare -A BFLAGS=([x86-64]="-m sse2" [x86-64-v2]="$V2" [x86-64-v3]="$V3" [x86-64-v4]="$V3 -m avx512f -m avx512dq -m avx512vl")
    declare -A NEEDS=([x86-64]="sse2" [x86-64-v2]="sse2 pni ssse3 sse4_1 sse4_2 popcnt" [x86-64-v3]="sse2 pni ssse3 sse4_1 sse4_2 popcnt avx avx2 bmi1 bmi2 fma abm"
      [x86-64-v4]="sse2 pni ssse3 sse4_1 sse4_2 popcnt avx avx2 bmi1 bmi2 fma abm avx512f avx512dq avx512vl")
    DEFAULT_BASELINES="x86-64 x86-64-v2 x86-64-v3 x86-64-v4" ;;
esac
BASELINES_ALL="${BASELINES:-$DEFAULT_BASELINES}"
RUNNABLE=()
for b in $BASELINES_ALL; do
  missing=""
  for f in ${NEEDS[$b]}; do case " $FLAGS " in *" $f "*) ;; *) missing="$missing $f" ;; esac; done
  if [ -z "$missing" ]; then RUNNABLE+=("$b"); echo "RESULT | baseline | $b | this machine has every flag of it"
  else echo "RESULT | baseline | $b | this machine CANNOT run it, missing:$missing (compiled, not run)"; fi
done
echo "baseline flags for wasmer compile -m:"; for b in $BASELINES_ALL; do echo "  $b: ${BFLAGS[$b]}"; done

echo "=================== the engine of the store (run $WASMER_RUN)"
gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" > "$T/log/dl-engine.log" 2>&1
PROD="$(find "$T/patched" -type f -name "wasmer-7.6.0-$ARCH-unknown-linux-gnu" | head -n 1)"
[ -n "$PROD" ] || { cat "$T/log/dl-engine.log"; echo "RESULT | baseline-bench | blocked | no engine for $ARCH in run $WASMER_RUN"; exit 0; }
chmod +x "$PROD"; "$PROD" --version
echo "RESULT | engine | $(basename "$PROD") | $(stat -c %s "$PROD") bytes | sha384 $(sha384sum "$PROD" | cut -c1-24)"
python3 -I - "$HERE/../tools.json" "$T/dl" <<'PYX' > "$T/webc.list"
import json, sys
for t in json.load(open(sys.argv[1]))["tools"]:
    if t.get("url") and t.get("sha256") and t["name"] in ("python", "gzip", "coreutils"):
        print(t["name"], t["url"], t["sha256"])
PYX
while read -r n u s; do
  get "$T/dl/$n.webc" "$u" && [ "$(sha256sum "$T/dl/$n.webc" | cut -d' ' -f1)" = "$s" ] || echo "no $n"
done < "$T/webc.list"
unset GH_TOKEN GITHUB_TOKEN # not for foreign code

echo "=================== 2. Wasmer 7.6.0 with the patches and the LLVM backend (LLVM 23 from apt.llvm.org)"
get "$T/dl/llvm.sh" https://apt.llvm.org/llvm.sh
sudo bash "$T/dl/llvm.sh" 23 > "$T/log/llvm-sh.log" 2>&1; echo "llvm.sh exit $?"
sudo apt-get install -y -qq llvm-23-dev libpolly-23-dev libzstd-dev zlib1g-dev libxml2-dev libffi-dev libedit-dev time > "$T/log/apt-dev.log" 2>&1; echo "apt dev exit $?"
LC="$(ls /usr/lib/llvm-23/bin/llvm-config 2>/dev/null || command -v llvm-config-23)"
[ -x "$LC" ] || { echo "RESULT | baseline-bench | blocked | no llvm-config for 23"; exit 0; }
echo "llvm-config: $LC $("$LC" --version 2>&1 | head -n 1)"
WS="$T/wasmer-src"
git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$WS" 2>&1 | tail -n 2
(cd "$WS" && git submodule update --init --depth 1 lib/napi 2>&1 | tail -n 1)
python3 -I - "$HERE/../../.." "$HERE/../tools.json" "$WS" <<'PYX'
import json, os, subprocess, sys
repo, spec, ws = sys.argv[1:4]
for t in json.load(open(spec))["tools"]:
    if t["name"] != "wasmer":
        continue
    for p in t["patches"]:
        path = os.path.join(repo, p["file"])
        r = subprocess.run(["git", "apply", path], cwd=ws, capture_output=True, text=True)
        print("%s %s" % ("applied" if r.returncode == 0 else "FAILED", p["file"].split("/")[-1]))
PYX
SCRATCH=0
if [ "$ARCH" = aarch64 ] && [ "${ARM_SCRATCH:-0}" = 1 ]; then
  if python3 -I "$HERE/baseline-arm-features.py" "$WS"; then SCRATCH=1; else echo "RESULT | arm scratch | the change does not apply"; fi
fi
t0=$SECONDS
(cd "$WS" && LLVM_SYS_231_PREFIX=/usr/lib/llvm-23 timeout 4200 cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass,llvm --bin wasmer --locked > "$T/log/wasmer-build.log" 2>&1; echo "cargo exit $?")
echo "RESULT | llvm wasmer build | $((SECONDS - t0)) s | $(grep -a -m2 -E '^error' "$T/log/wasmer-build.log" | cut -c1-200)"
WL="$(find "$WS" -maxdepth 4 -path '*release/wasmer' -type f -perm -u+x | head -n 1)"
[ -n "$WL" ] || { tail -n 20 "$T/log/wasmer-build.log" | cut -c1-200; echo "RESULT | baseline-bench | blocked | no wasmer with llvm"; exit 0; }
"$WL" --version
echo "RESULT | step time | LLVM Wasmer built | $((SECONDS - START)) s since the start of the script"
# The engine that runs the artifacts. A node runs them with the engine of the store ($PROD). With the scratch change the artifacts name Arm features that the engine of the
# store does not know, and it refuses them. The engine built here has the features, so it runs them.
SPEED_ENGINE="$PROD"
if [ "$SCRATCH" = 1 ]; then SPEED_ENGINE="$WL"; fi
echo "RESULT | speed engine | $SPEED_ENGINE | $([ "$SCRATCH" = 1 ] && echo "built here with the scratch Arm features (the engine of the store does not know them)" || echo "the engine of the store, as a node runs an artifact")"

echo "=================== 3. the modules: the cache file the engine looks up, the atom with that hash, the compile at each baseline"
: > "$T/rel.tsv"; : > "$T/compile.tsv"
python3 - "$T/data" <<'PYX'
import sys
d = sys.argv[1]
x, words = 12345, []
for i in range(2000):
    x = (x * 6364136223846793005 + 1442695040888963407) % (1 << 64)
    words.append("w%x" % (x >> 40))
with open(d + "/data.txt", "w") as f:
    n, size = 0, 0
    while size < 32 * 1024 * 1024:
        x = (x * 6364136223846793005 + 1442695040888963407) % (1 << 64)
        line = " ".join(words[(x >> (8 * k)) % 2000] for k in range(8)) + " %d\n" % (x >> 50)
        f.write(line)
        size += len(line)
PYX
cat > "$T/data/bench.py" <<'PYX'
import hashlib, json, re, time, zlib
def section(name, work):
    t = time.perf_counter()
    result = work()
    print("T", name, "%.3f" % (time.perf_counter() - t))
    print("C", name, result)
    return time.perf_counter() - t
def lcg(n, seed):
    x, out = seed, []
    for _ in range(n):
        x = (x * 1103515245 + 12345) % 2147483648
        out.append(x)
    return out
def loops():
    s = 0
    for i in range(6000000):
        s = (s + i * i % 7) % 1000003
    return s
def sorting():
    xs = lcg(400000, 7)
    xs.sort()
    return sum(xs[::1000]) % 1000003
def strings():
    d = {}
    for i in range(300000):
        d["key%d" % i] = i * 3
    return len(",".join(sorted(d)[::97]))
def hashing():
    block = bytes(range(256)) * 4096
    h = hashlib.sha256(); m = hashlib.md5()
    for _ in range(48):
        h.update(block); m.update(block)
    return h.hexdigest()[:16] + m.hexdigest()[:16]
def zipping():
    data = ("the quick brown fox %d jumps\n" * 1).join(str(i) for i in range(400000)).encode()
    z = zlib.compress(data, 6)
    return len(z), zlib.decompress(z) == data
def jsoning():
    rows = [{"id": i, "name": "n%d" % i, "tags": ["a", "b", i % 7], "v": i / 7.0} for i in range(60000)]
    s = json.dumps(rows)
    return len(s), len(json.loads(s))
def regexing():
    text = " ".join("word%d foo%d" % (i, i % 13) for i in range(250000))
    return len(re.findall(r"foo1[0-2]", text)), len(re.findall(r"\bword\d*7\b", text))
total = 0.0
for name, work in (("loops", loops), ("sort", sorting), ("strings", strings), ("hash", hashing), ("zlib", zipping), ("json", jsoning), ("re", regexing)):
    total += section(name, work)
print("T total %.3f" % total)
PYX
for m in $MODS_WANTED; do
  [ -s "$T/dl/$m.webc" ] || { echo "RESULT | module | $m | no package"; continue; }
  # a. what the engine looks up: run the module once with Cranelift in a fresh folder and see which cache file appears
  learn="$T/home/learn-$m"; mkdir -p "$learn"
  case "$m" in python) entry=python; args=(--version) ;; gzip) entry=gzip; args=(--version) ;; coreutils) entry=echo; args=(ok) ;; *) continue ;; esac
  WASMER_DIR="$learn" "$SPEED_ENGINE" run --cranelift --volume "$T/data:/w" "$T/dl/$m.webc" --entrypoint "$entry" -- "${args[@]}" > "$T/log/learn-$m.log" 2>&1
  bin="$(find "$learn/cache" -type f -name '*.bin' -printf '%s %p\n' 2>/dev/null | sort -rn | head -n 1 | cut -d' ' -f2-)"
  [ -n "$bin" ] || { echo "RESULT | module | $m | no cache file after a run: $(tail -n 2 "$T/log/learn-$m.log" | cut -c1-160)"; continue; }
  stem="$(basename "$bin" .bin | tr A-F a-f)" # the engine names the file with upper-case hex digits
  # b. the atom with that hash
  "$WL" package unpack "$T/dl/$m.webc" -o "$T/atoms/$m" --format webc --overwrite > "$T/log/unpack-$m.log" 2>&1 || "$PROD" package unpack "$T/dl/$m.webc" -o "$T/atoms/$m" --format webc --overwrite >> "$T/log/unpack-$m.log" 2>&1
  atom=""
  for f in $(find "$T/atoms/$m" -type f -size +10k); do
    [ "$(head -c 4 "$f" | od -An -tx1 | tr -d ' \n')" = "0061736d" ] || continue
    [ "$(sha256sum "$f" | cut -d' ' -f1)" = "$stem" ] && atom="$f"
  done
  if [ -z "$atom" ]; then echo "RESULT | module | $m | the cache file is $stem and no atom has that sha256: not measured"; continue; fi
  printf '%s\t%s\n' "$m" "${bin#$learn/}" >> "$T/rel.tsv"
  echo "RESULT | module | $m | atom $(basename "$atom") $(stat -c %s "$atom") bytes = cache file ${bin#$learn/}"
  for b in $BASELINES_ALL; do
    out="$T/art/$m.$b.wasmu"
    /usr/bin/time -f "%e %M %x" -o "$T/log/c-$m-$b.time" timeout 1800 "$WL" compile "$atom" -o "$out" --llvm --target "$TRIPLE" ${BFLAGS[$b]} < /dev/null > "$T/log/c-$m-$b.log" 2>&1
    read -r ct cm cx < <(tail -n 1 "$T/log/c-$m-$b.time"); cm=$((cm / 1024))
    sz="$(stat -c %s "$out" 2>/dev/null || echo 0)"
    printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$m" "$b" "$ct" "$cm" "$cx" "$out" "$sz" >> "$T/compile.tsv"
    echo "RESULT | compile | $m | $b | $ct s | $cm MB peak | exit $cx | artifact $sz bytes | sha256 $(sha256sum "$out" 2>/dev/null | cut -c1-16)"
    [ "$cx" != 0 ] && tail -n 2 "$T/log/c-$m-$b.log" | cut -c1-200
  done
done
cp "$T/compile.tsv" "$OUTD/compile.tsv"
echo "RESULT | step time | compiles end | $((SECONDS - START)) s since the start of the script"

echo "=================== 4. the speed: ${RUNNABLE[*]} on this machine, $REPEATS rounds"
left=$(( BUDGET_MIN * 60 - (SECONDS - START) - 900 ))
if [ "${#RUNNABLE[@]}" -ge 2 ] && [ "$left" -gt 300 ]; then
  python3 -I "$HERE/baseline-bench.py" "$SPEED_ENGINE" "$T/dl" "$T/data" "$T/home/run" "$T/compile.tsv" "$T/rel.tsv" "$REPEATS" "$left" "$REF" "${RUNNABLE[@]}" 2>&1 | tee "$OUTD/speed.txt"
  [ "${PIPESTATUS[0]}" = 0 ] || echo "RESULT | speed | at least one row FAILED: a failed row has no speed number (see the FAILED lines above)"
else
  echo "RESULT | speed | not run: fewer than two baselines run here, or $left s left"
fi
echo "RESULT | step time | speed ends | $((SECONDS - START)) s since the start of the script"

if [ "$ARCH" = x86_64 ]; then
  echo "=================== 5. an artifact that this CPU cannot run: the engine of the store under qemu-user with a CPU that has less (and on this machine itself if it lacks AVX-512)"
  sudo apt-get install -y -qq qemu-user > "$T/log/qemu.log" 2>&1; echo "qemu-user: $(qemu-x86_64 --version 2>&1 | head -n 1)"
  m=gzip
  rel="$(grep -P "^$m\t" "$T/rel.tsv" | cut -f2)"
  refuse() { # <label> <baseline> <command words that run the engine, e.g. qemu-x86_64 -cpu Haswell>: the artifact in the cache folder, `gzip --version`, then the artifact as a file
    local label="$1" b="$2"; shift 2
    local h="$T/refuse/$label-$b"; mkdir -p "$h/$(dirname "$rel")"
    cp "$T/art/$m.$b.wasmu" "$h/$rel"
    local before; before="$(sha256sum "$h/$rel" | cut -c1-16)"
    RUST_LOG=warn WASMER_DIR="$h" timeout 600 "$@" "$PROD" run --cranelift "$T/dl/$m.webc" --entrypoint gzip -- --version > "$T/log/ref-$label-$b.log" 2>&1; local rc=$?
    local after; after="$(sha256sum "$h/$rel" | cut -c1-16)"
    echo "RESULT | refuse | cache folder | $label | artifact $b | exit $rc | output: $(grep -a -m1 -i 'gzip' "$T/log/ref-$label-$b.log" | cut -c1-60) | file $([ "$before" = "$after" ] && echo unchanged || echo REWRITTEN) | warning: $(grep -a -m1 -i 'unable to load\|CPU Features' "$T/log/ref-$label-$b.log" | cut -c1-200)"
    timeout 600 "$@" "$PROD" run --cranelift "$T/art/$m.$b.wasmu" -- --version > "$T/log/refd-$label-$b.log" 2>&1 < /dev/null; rc=$?
    echo "RESULT | refuse | artifact file | $label | artifact $b | exit $rc | $(head -n 3 "$T/log/refd-$label-$b.log" | tr '\n' ' ' | cut -c1-260)"
  }
  for b in x86-64-v2 x86-64-v3 x86-64-v4; do
    [ -s "$T/art/$m.$b.wasmu" ] || continue
    refuse "qemu Westmere (no AVX)" "$b" qemu-x86_64 -cpu Westmere
    refuse "qemu Haswell (AVX2, no AVX-512)" "$b" qemu-x86_64 -cpu Haswell
  done
  case " $FLAGS " in *" avx512f "*) echo "RESULT | refuse | this machine has avx512f: no test of v4 on the machine itself" ;; *)
    [ -s "$T/art/$m.x86-64-v4.wasmu" ] && refuse "this machine (no AVX-512)" x86-64-v4 env ;; esac
fi
echo "=================== done"
cp "$T"/log/*.time "$OUTD/" 2>/dev/null
echo "RESULT | step time | the script ends | $((SECONDS - START)) s since the start of the script"
