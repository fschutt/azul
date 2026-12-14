#!/usr/bin/env bash
# artifact-refuse.sh: what does the engine of the store do with a stored LLVM artifact that the CPU of the machine cannot run?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=49031139167 ARTIFACT_RUN=49018810775 bash libs/azci-tools/experiments/artifact-refuse.sh' --lineage azci-exp
# The artifact is the one of the module gzip in run ARTIFACT_RUN (x86-64-v3: AVX, AVX2, BMI1, BMI2, FMA, LZCNT among its features). The engine is the one of run WASMER_RUN.
# The machines are qemu-user CPUs: Westmere (SSE4.2, no AVX), SandyBridge (AVX, no AVX2, BMI or FMA), Haswell (all of v3, the control).
# Two ways to use the artifact, each after a Cranelift run in a fresh folder showed which cache file the engine looks up for the module:
#   cache      the artifact is the cache file of the module (what `azci` does with a stored artifact), then `gzip --version` twice
#   file       `wasmer run <artifact file> -- --version`
# For each: the exit code, the text, the warning of the engine (RUST_LOG=warn), whether the cache file is the same afterwards (sha256), and how long it took.
# Nothing is uploaded. x86_64 only.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-refuse"
mkdir -p "$T"/{dl,log,atoms,home}
START=$SECONDS
: "${WASMER_RUN:?WASMER_RUN (the run that built the engine of the store)}"
: "${ARTIFACT_RUN:?ARTIFACT_RUN (a run of artifact-llvm.sh on x86)}"
[ "$(uname -m)" = x86_64 ] || { echo "RESULT | artifact-refuse | x86_64 only"; exit 0; }
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}') | $(. /etc/os-release; echo "$PRETTY_NAME")"
echo "RESULT | cpu flags | $(grep -m1 '^flags' /proc/cpuinfo | cut -d: -f2)"
gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/engine" > "$T/log/dl-engine.log" 2>&1
PROD="$(find "$T/engine" -type f -name 'wasmer-7.6.0-x86_64-unknown-linux-gnu' | head -n 1)"
gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/art" > "$T/log/dl-art.log" 2>&1
[ -n "$PROD" ] && [ -f "$(find "$T/art" -name artifacts.json | head -n 1)" ] || { cat "$T/log/dl-engine.log" "$T/log/dl-art.log"; echo "RESULT | artifact-refuse | blocked | no engine or no artifacts"; exit 0; }
chmod +x "$PROD"; "$PROD" --version
unset GH_TOKEN GITHUB_TOKEN # not for foreign code
python3 -I - "$HERE/../tools.json" <<'PYX' > "$T/gzip.line"
import json, sys
for t in json.load(open(sys.argv[1]))["tools"]:
    if t["name"] == "gzip":
        print(t["url"], t["sha256"])
PYX
read -r url sum < "$T/gzip.line"
get "$T/dl/gzip.webc" "$url" && [ "$(sha256sum "$T/dl/gzip.webc" | cut -d' ' -f1)" = "$sum" ] || { echo "RESULT | artifact-refuse | blocked | no gzip package"; exit 0; }
"$PROD" package unpack "$T/dl/gzip.webc" -o "$T/atoms/gzip" --format webc --overwrite > "$T/log/unpack.log" 2>&1
# the cache file the engine looks up for the module
learn="$T/home/learn"; mkdir -p "$learn"
WASMER_DIR="$learn" "$PROD" run --cranelift "$T/dl/gzip.webc" --entrypoint gzip -- --version > "$T/log/learn.log" 2>&1
bin="$(find "$learn/cache" -type f -name '*.bin' | head -n 1)"
[ -n "$bin" ] || { tail -n 3 "$T/log/learn.log"; echo "RESULT | artifact-refuse | blocked | no cache file after a run"; exit 0; }
rel="${bin#$learn/}"; stem="$(basename "$bin" .bin | tr A-F a-f)" # the engine names the file with upper-case hex digits
atom="$(find "$T/atoms/gzip" -type f -size +10k | while read -r f; do [ "$(sha256sum "$f" | cut -d' ' -f1)" = "$stem" ] && echo "$f"; done | head -n 1)"
[ -n "$atom" ] || { echo "RESULT | artifact-refuse | blocked | no atom has the sha256 $stem"; exit 0; }
echo "RESULT | module | gzip atom $(stat -c %s "$atom") bytes, sha256 ${stem:0:16}, cache file $rel (the Cranelift one is $(stat -c %s "$bin") bytes)"
# the stored artifact of the module: its key is the sha384 of the atom
want="sha384:$(sha384sum "$atom" | cut -d' ' -f1)"
list="$(find "$T/art" -name artifacts.json | head -n 1)"
file="$(python3 -I - "$list" "$want" <<'PYX'
import json, sys
for a in json.load(open(sys.argv[1]))["artifacts"]:
    if a["module"] == sys.argv[2] and a["cpu"] == "x86-64-v3":
        print(a["file"]); break
PYX
)"
ART="$(dirname "$list")/$file"
[ -s "$ART" ] || { echo "RESULT | artifact-refuse | blocked | no artifact of the module $want in run $ARTIFACT_RUN"; exit 0; }
echo "RESULT | artifact | $(basename "$ART") | $(stat -c %s "$ART") bytes | sha256 $(sha256sum "$ART" | cut -c1-16) | module $want"
sudo apt-get install -y -qq qemu-user > "$T/log/qemu.log" 2>&1; echo "qemu-user: $(qemu-x86_64 --version 2>&1 | head -n 1)"

try() { # <label> <runner words ...>
  local label="$1"; shift
  local h="$T/home/$(echo "$label" | tr -c 'A-Za-z0-9' _)"; mkdir -p "$h/$(dirname "$rel")"
  cp "$ART" "$h/$rel"
  local b0 b1 b2 t0
  b0="$(sha256sum "$h/$rel" | cut -c1-16)"
  for i in 1 2; do
    t0=$SECONDS
    RUST_LOG=warn WASMER_DIR="$h" timeout 900 "$@" "$PROD" run --cranelift "$T/dl/gzip.webc" --entrypoint gzip -- --version > "$T/log/c-$label-$i.log" 2>&1; local rc=$?
    local now; now="$(sha256sum "$h/$rel" | cut -c1-16)"
    echo "RESULT | cache | $label | run $i | exit $rc | $((SECONDS - t0)) s | output: $(grep -a -m1 -i 'gzip' "$T/log/c-$label-$i.log" | cut -c1-50) | cache file $([ "$now" = "$b0" ] && echo UNCHANGED || echo "REWRITTEN, now $(stat -c %s "$h/$rel") bytes") | engine says: $(grep -a -m1 -i 'unable to load\|CPU Features' "$T/log/c-$label-$i.log" | cut -c1-230)"
  done
  t0=$SECONDS
  timeout 900 "$@" "$PROD" run --cranelift "$ART" -- --version > "$T/log/f-$label.log" 2>&1 < /dev/null; local rc=$?
  echo "RESULT | file | $label | exit $rc | $((SECONDS - t0)) s | $(head -n 3 "$T/log/f-$label.log" | tr '\n' ' ' | cut -c1-300)"
}
try "this machine (no qemu)" env
try "qemu Haswell (control: every feature of v3)" qemu-x86_64 -cpu Haswell
try "qemu SandyBridge (AVX, no AVX2)" qemu-x86_64 -cpu SandyBridge
try "qemu Westmere (no AVX)" qemu-x86_64 -cpu Westmere
echo "RESULT | step time | the script ends | $((SECONDS - START)) s since the start of the script"
