#!/usr/bin/env bash
# artifact-llvm.sh: precompiled artifacts of the store modules with the LLVM backend, and what a node does with them.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=49009590126 bash libs/azci-tools/experiments/artifact-llvm.sh' --lineage azci-exp \
#     --artifacts $'azci-out/artifacts.json\nazci-out/artifacts/*'
#   (ubuntu-22.04-arm for the aarch64 baseline; the script reads the machine type)
# Steps, each with RESULT lines:
#   1. Wasmer 7.6.0 with the patches of tools.json (the ones whose file exists) and the LLVM backend (LLVM 23 from apt.llvm.org). This binary only compiles.
#   2. The modules: the store rustc.wasm and cargo.wasm, and the atoms of the webc packages of tools.json.
#   3. Each module compiled on Cranelift and on LLVM with the same target and the same named CPU baseline (never the CPU of this machine):
#      compile time, peak memory, artifact size, the compiler id that Wasmer prints. Two LLVM compiles of one small module: are they the same bytes?
#   4. A node (the Wasmer of the run WASMER_RUN: Cranelift and Singlepass, no LLVM) with the LLVM artifact of rustc.wasm:
#      a. `wasmer run <artifact>`, b. the artifact in the cache folder under the name of the Cranelift one, c. an artifact for another target,
#      d. start time and peak memory of `rustc --version` on the Cranelift artifact and on the LLVM artifact, e. the speed of the code: regex-automata
#      (codegen-units 1) with the one and the other.
#   5. azci-out/artifacts/: the LLVM artifacts and artifacts.json (what upload.py --dry-run reads; the key columns of the store).
# Nothing is uploaded to the tool store. The baselines: x86_64 "x86-64-v3" = sse2 sse3 ssse3 sse4.1 sse4.2 popcnt avx avx2 bmi bmi2 fma lzcnt, and
# "x86-64-v2" = the first six (BASELINE=x86-64-v2), both read from artifact.rs; aarch64 "armv8-neon" = neon (Wasmer's CpuFeature knows no more).
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
. "$HERE/store-common.sh"
store_setup artifactllvm
# The job of remote.yml stops after 120 minutes. The compiles end by LLVM_TOTAL_MIN minus a reserve for step 4 (the node tests); a compile gets what is left, at most
# LLVM_LIMIT seconds. rustc comes first, then cargo, then the others from the smallest. A module that finds no time left is "not measured (budget)".
START=$SECONDS
LIM="${LLVM_LIMIT:-7200}"
COMPILE_END=$(( START + ${LLVM_TOTAL_MIN:-115} * 60 - ${LLVM_RESERVE_S:-1500} ))
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')$(grep -m1 -E '^CPU part' /proc/cpuinfo | sed 's/^/ /' | tr -s ' \t') | $(df -h / | awk 'NR==2{print $4 " disk free"}')"
case "$(uname -m)" in
  aarch64) TRIPLE=aarch64-unknown-linux-gnu; OTHER=x86_64-unknown-linux-gnu; CPU=armv8-neon; FEATS=(-m neon) ;;
  *) TRIPLE=x86_64-unknown-linux-gnu; OTHER=aarch64-unknown-linux-gnu; CPU=x86-64-v3 ;;
esac
# The x86_64 baselines are the table BASELINES of libs/azci/src/artifact.rs (read by libs/azci-tools/worker/make-baselines.mjs). A module is made for
# x86-64-v3 and x86-64-v2 and for no other (x86-64-v4 is only a build of AzCI itself). BASELINE=<name> picks one (default: the best, v3); one run
# makes the artifacts of one baseline, so BASELINE=x86-64-v2 is the second run. The names of the features are the ones of Wasmer (-m): the feature
# of the table that Wasmer has no name for (cx16, lahf_lm, f16c, movbe, xsave) is left out, and the 12 features of the first x86-64-v3 compile are the same.
x86_baseline() { # <baseline, or empty for the best>: prints the name and then "-m feature" for each feature of Wasmer
  WANT="${1:-}" TABLE="$HERE/../worker/make-baselines.mjs" node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { baselines } = await import(pathToFileURL(process.env.TABLE).href);
const wasmer = { sse2: "sse2", pni: "sse3", ssse3: "ssse3", sse4_1: "sse4.1", sse4_2: "sse4.2", popcnt: "popcnt", avx: "avx", avx2: "avx2", bmi1: "bmi", bmi2: "bmi2", fma: "fma", abm: "lzcnt" };
const rows = baselines().x86.filter((b) => b.name !== "x86-64-v4");
const row = process.env.WANT ? rows.find((b) => b.name === process.env.WANT) : rows[0];
if (!row) { console.error("no baseline of the modules named " + process.env.WANT); process.exit(1); }
const words = row.needs.filter((need) => wasmer[need]).flatMap((need) => ["-m", wasmer[need]]);
console.log([row.name, ...words].join(" "));
'
}
if [ "$(uname -m)" != aarch64 ]; then
  read -r -a ROW < <(x86_baseline "${BASELINE:-}"); CPU="${ROW[0]:-}"; FEATS=("${ROW[@]:1}")
  [ -n "$CPU" ] || { echo "RESULT | artifact-llvm | blocked | no baseline ${BASELINE:-} of the modules in artifact.rs"; exit 0; }
  OFEATS=(-m neon)
else
  OFEATS=(-m sse2 -m sse3 -m ssse3 -m sse4.1 -m sse4.2 -m popcnt -m avx -m avx2 -m bmi -m bmi2 -m fma -m lzcnt)
fi
echo "baseline: $CPU = ${FEATS[*]}, target $TRIPLE"
mkdir -p "$T"/{atoms,art,h-llvm} "$PWD/azci-out/artifacts"
ART="$PWD/azci-out/artifacts"

echo "=================== 1. Wasmer 7.6.0 with the patches and the LLVM backend (LLVM 23 from apt.llvm.org)"
get "$T/dl/llvm.sh" https://apt.llvm.org/llvm.sh
sudo bash "$T/dl/llvm.sh" 23 > "$T/log/llvm-sh.log" 2>&1; echo "llvm.sh exit $?"
sudo apt-get install -y -qq llvm-23-dev libpolly-23-dev libzstd-dev zlib1g-dev libxml2-dev libffi-dev libedit-dev > "$T/log/apt-dev.log" 2>&1; echo "apt dev exit $?"
LC="$(ls /usr/lib/llvm-23/bin/llvm-config 2>/dev/null || command -v llvm-config-23)"
echo "llvm-config: $LC $("$LC" --version 2>&1 | head -n 1)"
[ -x "$LC" ] || { echo "RESULT | artifact-llvm | blocked | no llvm-config for 23"; exit 0; }
WS="$T/wasmer-src"
git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$WS" 2>&1 | tail -n 2
(cd "$WS" && git submodule update --init --depth 1 lib/napi 2>&1 | tail -n 1)
python3 -I - "$REPO" "$HERE/../tools.json" "$WS" "$T/patch-set.txt" <<'PYX'
import hashlib, json, os, subprocess, sys
repo, spec, ws, out = sys.argv[1:5]
shas = []
for t in json.load(open(spec))["tools"]:
    if t["name"] != "wasmer":
        continue
    for p in t["patches"]:
        shas.append(p["sha384"])
        path = os.path.join(repo, p["file"])
        if not os.path.isfile(path):
            print("patch %s: file is not in this checkout, not applied" % p["file"].split("/")[-1])
            continue
        r = subprocess.run(["git", "apply", path], cwd=ws, capture_output=True, text=True)
        touched = sorted({"/".join(l.split()[1][2:].split("/")[:2]) for l in open(path, errors="replace") if l.startswith("+++ b/")})
        print("%s %s; touches %s" % ("applied" if r.returncode == 0 else "FAILED", p["file"].split("/")[-1], " ".join(touched)))
text = "".join(s + "\n" for s in shas)
open(out, "w").write("sha384:" + hashlib.sha384(text.encode()).hexdigest())
print("patch_set of tools.json (%d patches): sha384:%s" % (len(shas), hashlib.sha384(text.encode()).hexdigest()))
PYX
PATCH_SET="$(cat "$T/patch-set.txt")"
t0=$SECONDS
(cd "$WS" && LLVM_SYS_231_PREFIX=/usr/lib/llvm-23 timeout 4200 cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass,llvm --bin wasmer --locked > "$T/log/wasmer-build.log" 2>&1; echo "cargo exit $?")
echo "RESULT | llvm wasmer build | $((SECONDS - t0)) s | $(grep -a -m2 -E '^error' "$T/log/wasmer-build.log" | cut -c1-200)"
WL="$(find "$WS" -maxdepth 4 -path '*release/wasmer' -type f -perm -u+x | head -n 1)"
[ -n "$WL" ] || { tail -n 20 "$T/log/wasmer-build.log" | cut -c1-200; echo "RESULT | artifact-llvm | blocked | no wasmer with llvm"; exit 0; }
"$WL" --version
echo "--- wasmer compile --help (the knobs):"
"$WL" compile --help 2>&1 | grep -i -E 'llvm|opt|nan|thread|target|-m,|cpu|enable|disable|debug' | cut -c1-200

echo "RESULT | step time | LLVM, patches and Wasmer build end | $((SECONDS - START)) s since the start of the script"
echo "=================== 2. the modules"
python3 -I - "$HERE/../tools.json" "$T/dl" <<'PYX' > "$T/webc.list"
import json, sys
for t in json.load(open(sys.argv[1]))["tools"]:
    if t.get("url") and t.get("sha256") and t["name"] in ("python", "node", "node-quickjs", "clang", "coreutils", "bash", "curl", "tar", "grep", "sed", "find", "gzip", "diff"):
        print(t["name"], t["url"], t["sha256"])
PYX
MODS="$T/modules.txt"; : > "$MODS"
echo "rustc $R/bin/rustc.wasm" >> "$MODS"
echo "cargo $C/bin/cargo.wasm" >> "$MODS"
while read -r n u s; do
  get "$T/dl/$n.webc" "$u" && [ "$(sha256sum "$T/dl/$n.webc" | cut -d' ' -f1)" = "$s" ] || { echo "no $n"; continue; }
  "$WL" package unpack "$T/dl/$n.webc" -o "$T/atoms/$n" --format webc --overwrite > "$T/log/unpack-$n.log" 2>&1 \
    || "$W" package unpack "$T/dl/$n.webc" -o "$T/atoms/$n" --format webc --overwrite >> "$T/log/unpack-$n.log" 2>&1 \
    || { echo "unpack $n failed: $(tail -n 2 "$T/log/unpack-$n.log" | cut -c1-160)"; continue; }
  for f in $(find "$T/atoms/$n" -type f -size +10k); do
    [ "$(head -c 4 "$f" | od -An -tx1 | tr -d ' \n')" = "0061736d" ] && echo "$n:$(basename "$f") $f" >> "$MODS"
  done
done < "$T/webc.list"
python3 -I - "$MODS" <<'PYX'
import os, sys
rows = [l.split(" ", 1) for l in open(sys.argv[1]).read().splitlines()]
rows = sorted(((0 if n == "rustc" else 1 if n == "cargo" else 2, os.path.getsize(p.strip()), n, p.strip()) for n, p in rows))
rows = [(size, n, p) for _, size, n, p in rows]
open(sys.argv[1], "w").write("".join("%s %s\n" % (n, p) for _, n, p in rows))
for size, n, p in rows:
    print("module %-28s %12d bytes" % (n, size))
PYX

echo "RESULT | step time | modules unpacked | $((SECONDS - START)) s since the start of the script"
echo "=================== 3. compile time: Cranelift and LLVM, target $TRIPLE, baseline $CPU"
compile_one() { # <backend flag> <wasm> <out> <name of the logs> <limit s>; sets CT (s), CM (MB), CX (exit; 124 = the limit ended it)
  local t="$T/log/$4.time"
  /usr/bin/time -f "%e %M %x" -o "$t" timeout "$5" "$WL" compile "$2" -o "$3" "$1" --target "$TRIPLE" "${FEATS[@]}" < /dev/null > "$T/log/$4.log" 2>&1
  read -r CT CM CX < <(tail -n 1 "$t"); CM=$((CM / 1024))
}
declare -A DIG
llvm_total=0
: > "$T/compile.tsv"
while read -r name wasm; do
  safe="${name//:/_}"; size="$(stat -c %s "$wasm")"
  DIG[$name]="sha384:$(sha384sum "$wasm" | cut -d' ' -f1)"
  compile_one --cranelift "$wasm" "$T/art/$safe.cl.wasmu" "cl-$safe" "$LIM"
  cl_t="$CT"; cl_m="$CM"; cl_x="$CX"; cl_s="$(stat -c %s "$T/art/$safe.cl.wasmu" 2>/dev/null || echo 0)"; cl_id="$(grep -a -m1 'Compiler:' "$T/log/cl-$safe.log" | sed 's/.*Compiler: *//')"
  left=$(( COMPILE_END - SECONDS )); [ "$left" -gt "$LIM" ] && left="$LIM"
  if [ "$left" -ge 120 ]; then
    compile_one --llvm "$wasm" "$T/art/$safe.llvm.wasmu" "llvm-$safe" "$left"
    ll_t="$CT"; ll_m="$CM"; ll_x="$CX"; ll_s="$(stat -c %s "$T/art/$safe.llvm.wasmu" 2>/dev/null || echo 0)"; ll_id="$(grep -a -m1 'Compiler:' "$T/log/llvm-$safe.log" | sed 's/.*Compiler: *//')"
    llvm_total=$(python3 -I -c "print(int($llvm_total + float($ll_t)))")
  else
    ll_t=-; ll_m=-; ll_x="not measured (budget)"; ll_s=0; ll_id=-
  fi
  echo "RESULT | compile | $name | $size bytes | cranelift $cl_t s, $cl_m MB peak, exit $cl_x, artifact $cl_s | llvm $ll_t s, $ll_m MB peak, exit $ll_x, artifact $ll_s | ids: ${cl_id:-?} / ${ll_id:-?}"
  [ "$cl_x" != 0 ] && tail -n 2 "$T/log/cl-$safe.log" | cut -c1-200
  [ "$ll_x" != 0 ] && [ "$ll_t" != - ] && tail -n 2 "$T/log/llvm-$safe.log" | cut -c1-200
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$name" "$safe" "$size" "${DIG[$name]}" "$ll_x" "$ll_s" "$cl_s" >> "$T/compile.tsv"
done < "$MODS"
echo "LLVM compile time of all modules: $llvm_total s"
echo "RESULT | step time | compile of the modules ends | $((SECONDS - START)) s since the start of the script"
echo "=================== 4. azci-out/artifacts (written before the tests of a node, so a job that is stopped later keeps them)"
# The compiler string names the LLVM that built the artifact. The settings string names what the 7.6.0 command line can vary for the LLVM backend:
# the optimisation level is not an option (LLVM::new() sets Aggressive, that is -O3 for speed), so the string records the defaults that are in force:
# non-volatile memory operations on (--disable-non-volatile-memops off), the pointer to the first memory passed as a hidden argument (--disable-m0-pass-param-opt off),
# NaN canonicalisation off (--enable-nan-canonicalization off).
LLVM_VER="$("$LC" --version 2>&1 | head -n 1)"
python3 -I - "$T/compile.tsv" "$ART" "$T/art" "$PATCH_SET" "$TRIPLE" "$CPU" "llvm-$LLVM_VER" <<'PYX'
import json, os, shutil, sys
tsv, art, src, patch_set, triple, cpu, compiler = sys.argv[1:8]
out, total = [], 0
for line in open(tsv).read().splitlines():
    name, safe, size, digest, ll_x, ll_s, cl_s = line.split("\t")
    f = os.path.join(src, safe + ".llvm.wasmu")
    if ll_x != "0" or not os.path.isfile(f):
        continue
    if total + int(ll_s) > 1_500_000_000:
        print("not kept (over 1.5 GB of artifacts):", name)
        continue
    total += int(ll_s)
    dst = "%s.%s.llvm.wasmu" % (safe, cpu)
    shutil.copy(f, os.path.join(art, dst))
    out.append({"module": digest, "engine": "7.6.0", "patch_set": patch_set, "compiler": compiler,
                "settings": "m0-param=on;nan-canon=off;nonvolatile-memops=on;opt=aggressive", "target": triple, "cpu": cpu, "file": "artifacts/" + dst, "name": name})
json.dump({"artifacts": out}, open(os.path.join(os.path.dirname(art), "artifacts.json"), "w"), indent=1)
print("kept %d LLVM artifacts, %d bytes; compiler %s; settings m0-param=on;nan-canon=off;nonvolatile-memops=on;opt=aggressive; artifacts.json lists them" % (len(out), total, compiler))
PYX
ls -l "$ART" | awk 'NR>1{print "  " $5 " " $NF}' | head -n 40
echo "=================== 5. determinism of the compiler, then a node with the LLVM artifact"
echo "--- two LLVM compiles of the smallest module: the same bytes?"
small="$(while read -r n p; do echo "$(stat -c %s "$p") $p"; done < "$MODS" | sort -n | head -n 1 | cut -d' ' -f2)"
echo "smallest module: $small ($(stat -c %s "$small") bytes)"
for i in 1 2; do "$WL" compile "$small" -o "$T/art/det$i.wasmu" --llvm --target "$TRIPLE" "${FEATS[@]}" > /dev/null 2>&1; done
echo "RESULT | determinism | llvm, $(basename "$small") | $(sha384sum "$T/art/det1.wasmu" | cut -c1-24) / $(sha384sum "$T/art/det2.wasmu" | cut -c1-24) | $(cmp -s "$T/art/det1.wasmu" "$T/art/det2.wasmu" && echo identical || echo DIFFERENT)"
for i in 1 2; do "$WL" compile "$small" -o "$T/art/detc$i.wasmu" --cranelift --target "$TRIPLE" "${FEATS[@]}" > /dev/null 2>&1; done
echo "RESULT | determinism | cranelift, $(basename "$small") | $(cmp -s "$T/art/detc1.wasmu" "$T/art/detc2.wasmu" && echo identical || echo DIFFERENT)"

echo "=================== 6. a node ($("$W" --version)) with the LLVM artifact of rustc.wasm"
store_commands
RW="$R/bin/rustc.wasm"
CMD=("$W" run --cranelift --stack-size 33554432 --volume "$R:/rust" --env RUSTC_SYSROOT=/rust)
CLBIN="$(find "$T/home/cache" -type f -name '*.bin' -printf '%s %p\n' | sort -rn | head -n 1 | cut -d' ' -f2-)"
echo "the Cranelift artifact the node wrote: ${CLBIN#$T/home/} ($(stat -c %s "$CLBIN" 2>/dev/null) bytes)"
echo "first bytes: cache file $(head -c 24 "$CLBIN" | od -An -c | tr -s ' ' | head -n 1) | compile output $(head -c 24 "$T/art/rustc.cl.wasmu" | od -An -c | tr -s ' ' | head -n 1)"
LLART="$T/art/rustc.llvm.wasmu"
if [ -s "$LLART" ]; then
  echo "--- a. wasmer run <artifact>"
  /usr/bin/time -f "RESULT | node | run of the artifact file | %e s wall, %M KB peak, exit %x" "${CMD[@]}" "$LLART" -- --version 2>&1 | tail -n 3 | cut -c1-240
  echo "--- b. the artifact in the cache folder, under the name of the Cranelift one (fresh WASMER_DIR)"
  rel="${CLBIN#$T/home/}"; mkdir -p "$T/h-llvm/$(dirname "$rel")"; cp "$LLART" "$T/h-llvm/$rel"
  before="$(sha256sum "$T/h-llvm/$rel" | cut -c1-16)"
  for i in 1 2 3; do
    WASMER_DIR="$T/h-llvm" /usr/bin/time -f "RESULT | node | cache folder, LLVM artifact, run $i | %e s wall, %M KB peak, exit %x" "${CMD[@]}" "$RW" -- --version 2>&1 | tail -n 2 | cut -c1-240
  done
  echo "the file in the cache folder after the runs: $([ "$before" = "$(sha256sum "$T/h-llvm/$rel" | cut -c1-16)" ] && echo unchanged || echo REWRITTEN); .bin files in the folder: $(find "$T/h-llvm" -name '*.bin' | wc -l)"
  echo "--- the same start on the Cranelift artifact"
  for i in 1 2 3; do
    /usr/bin/time -f "RESULT | node | cache folder, Cranelift artifact, run $i | %e s wall, %M KB peak, exit %x" "${CMD[@]}" "$RW" -- --version 2>&1 | tail -n 2 | cut -c1-240
  done
  echo "--- c. an artifact for another target ($OTHER) of a small module, run on this node"
  osmall="$small"
  "$WL" compile "$osmall" -o "$T/art/other.wasmu" --llvm --target "$OTHER" "${OFEATS[@]}" > "$T/log/other.log" 2>&1; echo "compile for $OTHER exit $?"; tail -n 1 "$T/log/other.log" | cut -c1-200
  "$W" run --cranelift "$T/art/other.wasmu" > "$T/log/other-run.log" 2>&1; echo "RESULT | node | artifact of another target | exit $? | $(head -n 3 "$T/log/other-run.log" | tr '\n' ' ' | cut -c1-240)"
  echo "--- e. the code: regex-automata, codegen-units 1, on the Cranelift artifact and on the LLVM artifact"
  KV=(wasmer="$W" rust="$R" work="$S" tmp="$T/tmp" here="$HERE")
  EXTRA_CU="-C codegen-units=1"
  WASMER_DIR="$T/home" python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 3 "node, Cranelift artifact, regex-automata cgu=1" "${KV[@]}" extra="$EXTRA_CU"
  WASMER_DIR="$T/h-llvm" python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 3 "node, LLVM artifact, regex-automata cgu=1" "${KV[@]}" extra="$EXTRA_CU"
  echo ".bin files in the LLVM cache folder after the build (the artifact, plus the modules the node had to compile itself): $(find "$T/h-llvm" -name '*.bin' | wc -l)"
else
  echo "RESULT | node | no LLVM artifact of rustc.wasm"
fi
echo "RESULT | step time | the script ends | $((SECONDS - START)) s since the start of the script"
echo "=================== done"
