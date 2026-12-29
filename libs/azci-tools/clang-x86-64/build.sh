#!/bin/bash
# LAUNCH: under slot
# e3-vps.sh: the build of clang and ELF lld as WASI modules (x86_64-linux-gnu, PR 53 of wasm-llvm) from the fork pin, with make, on a VPS lane. Same recipe,
# pins and stages as e3-piece.sh of the box; the differences are the paths (everything under $E3_ROOT, default ~/tools-elf-vps/e3), 8 jobs, no inner time
# limit (the slot ticket cuts the job) and a build guard on free disk. Start it as one slot ticket, which is how the lane runs jobs:
#   . ~/slot.env; slot --rest --minutes N --owner TOOLS-ELF-E3V --idle-ok -- slot-gate bash ~/tools-elf-vps/e3/e3-vps.sh
# The script does not call slot itself (a nested slot is refused). Variables, all optional:
#   E3_ROOT        work folder, default $HOME/tools-elf-vps/e3
#   E3_JOBS        make jobs, default 8
#   E3_GATE_GIB    free disk needed to start in GiB, default 12
#   E3_LIMIT_MIN   stop the build after this many minutes with exit 10 (a measuring run); default 0 = run to the end or the cut of the ticket
# A run that stops early (limit or cut) continues in the same folders; the next run resumes. Exit 0 = both modules built, 10 = stopped at the limit,
# 3 = a gate, other = failure. The last line is VERDICT ok|progress|red <cause>. Only the owner-approved inputs are fetched, each checked against its pin:
#   the fork fschutt/wasm-llvm, tag azlin-wasm-llvm-x86-64-make-3 = commit 9cff69d5cc7dd96fe59dc7d98ef3f6512255ac25 (git)
#   wasi-sdk 33.0 x86_64-linux tarball, sha256 0ba8b5bfaeb2adf3f29bab5841d76cf5318ab8e1642ea195f88baba1abd47bce
#   llvm-project tag llvmorg-22.1.8 = commit ca7933e47d3a3451d81e72ac174dcb5aa28b59d1 (git); the recipe adds the YoWASP commit 97196c8eeb1d (a source patch)
# Gates: 12 GiB free to start; the build is stopped (exit 11) when free disk falls under 3 GiB. Deleted: only this script's own *.partial folders of a cut run.
set -u
export GIT_TERMINAL_PROMPT=0
E3="${E3_ROOT:-$HOME/tools-elf-vps/e3}"
JOBS="${E3_JOBS:-8}"
GATE="${E3_GATE_GIB:-12}"
LIMIT_MIN="${E3_LIMIT_MIN:-0}"
WORK="$E3/work"
OUTD="$E3/out"
FORK="$E3/wasm-llvm"
LOG="$E3/build.log"
FORK_URL=https://github.com/fschutt/wasm-llvm.git
FORK_TAG=azlin-wasm-llvm-x86-64-make-3
FORK_COMMIT=9cff69d5cc7dd96fe59dc7d98ef3f6512255ac25
SDK_URL=https://github.com/WebAssembly/wasi-sdk/releases/download/wasi-sdk-33/wasi-sdk-33.0-x86_64-linux.tar.gz
SDK_SHA=0ba8b5bfaeb2adf3f29bab5841d76cf5318ab8e1642ea195f88baba1abd47bce
LLVM_URL=https://github.com/llvm/llvm-project
LLVM_TAG=llvmorg-22.1.8
LLVM_COMMIT=ca7933e47d3a3451d81e72ac174dcb5aa28b59d1
vd() { echo "VERDICT $1"; exit "${2:-1}"; }
note() { printf '== %s (%s)\n' "$*" "$(date +%H:%M:%S)"; }
freegib() { df -BG --output=avail "$E3" | tail -n 1 | tr -dc 0-9; }
echo "script $0 sha256 $(sha256sum "$0" | cut -c1-16) at $(date +%T), host $(hostname), jobs $JOBS, limit ${LIMIT_MIN} min"
note "PRECHECK"
for c in git cmake make node tar curl sha256sum python3 setsid; do command -v "$c" >/dev/null || vd "red precheck: $c is missing" 5; done
echo "node $(node --version), $(cmake --version | head -n 1), $(make --version | head -n 1), $(nproc) cores, $(awk '/MemAvailable/ {printf "%.0f", $2 / 1048576}' /proc/meminfo) GiB memory available"
mkdir -p "$E3" || vd "red precheck: cannot make $E3" 5
free=$(freegib)
echo "free disk ${free} GiB (gate ${GATE})"
[ "$free" -ge "$GATE" ] || vd "red precheck: free disk is $free GiB, the gate is $GATE" 3

note "INPUTS (each checked against its pin)"
mkdir -p "$WORK/downloads" "$WORK/src" "$OUTD"
for stale in "$FORK.partial" "$WORK/src/llvm-project.partial" "$WORK/downloads/sdk.partial"; do
  [ -e "$stale" ] && { echo "removing $stale of a cut run"; rm -rf "$stale"; }
done
if [ ! -d "$FORK/.git" ]; then
  git clone -q --depth 1 --branch "$FORK_TAG" "$FORK_URL" "$FORK.partial" || vd "red inputs: the clone of the fork failed" 5
  [ "$(git -C "$FORK.partial" rev-parse HEAD)" = "$FORK_COMMIT" ] || vd "red inputs: tag $FORK_TAG is not at $FORK_COMMIT" 5
  mv "$FORK.partial" "$FORK"
fi
[ "$(git -C "$FORK" rev-parse HEAD)" = "$FORK_COMMIT" ] || vd "red inputs: the fork checkout is not at $FORK_COMMIT" 5
echo "fork $FORK_TAG at $FORK_COMMIT"
SDK="$WORK/downloads/wasi-sdk-33.0-x86_64-linux.tar.gz"
if [ ! -s "$SDK" ] || [ "$(sha256sum "$SDK" | cut -c1-64)" != "$SDK_SHA" ]; then
  curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 --max-time 3600 --retry 5 --retry-delay 10 -o "$WORK/downloads/sdk.partial" "$SDK_URL" < /dev/null || vd "red inputs: the wasi-sdk download failed" 5
  [ "$(sha256sum "$WORK/downloads/sdk.partial" | cut -c1-64)" = "$SDK_SHA" ] || vd "red inputs: the wasi-sdk archive differs from sha256 $SDK_SHA" 5
  mv "$WORK/downloads/sdk.partial" "$SDK"
fi
echo "wasi-sdk archive sha256 $SDK_SHA"
if [ ! -d "$WORK/src/llvm-project/.git" ]; then
  git clone -q --depth 1 --branch "$LLVM_TAG" "$LLVM_URL" "$WORK/src/llvm-project.partial" || vd "red inputs: the clone of llvm-project failed" 5
  [ "$(git -C "$WORK/src/llvm-project.partial" rev-parse HEAD)" = "$LLVM_COMMIT" ] || vd "red inputs: tag $LLVM_TAG is not at $LLVM_COMMIT" 5
  mv "$WORK/src/llvm-project.partial" "$WORK/src/llvm-project"
fi
echo "llvm-project $LLVM_TAG ($(git -C "$WORK/src/llvm-project" rev-parse HEAD))"

note "node and the recipe (cheap)"
node "$FORK/producer/clang-browser/scripts/build-toolchain.mjs" --help >/dev/null 2>&1 || vd "red precheck: node $(node --version) does not run the recipe (--help fails)" 5
resume=0; [ -e "$WORK/build/.fresh-build-claim" ] && resume=1
echo "resume=$resume"

note "BUILD (make, $JOBS jobs)"
cd "$FORK" || vd "red: cannot enter $FORK" 5
export CLANG_TARGET_PROFILE=x86_64-linux-gnu WASM_LLVM_TOOLCHAIN_WORK_DIR="$WORK" WASM_LLVM_TOOLCHAIN_OUT_DIR="$OUTD" NINJA_JOBS="$JOBS"
[ "$resume" -eq 1 ] && export WASM_LLVM_RESUME=1
start_lines=$(wc -l < "$LOG" 2>/dev/null || echo 0)
start_s=$(date +%s)
setsid node producer/clang-browser/scripts/build-toolchain.mjs --compiler-only >> "$LOG" 2>&1 &
pid=$!
guard=""
while kill -0 "$pid" 2>/dev/null; do
  sleep 15
  if [ "$(freegib)" -lt 3 ]; then guard="free disk under 3 GiB"; fi
  if [ "$LIMIT_MIN" -gt 0 ] && [ $(( $(date +%s) - start_s )) -ge $(( LIMIT_MIN * 60 )) ]; then guard="limit of $LIMIT_MIN minutes"; fi
  if [ -n "$guard" ]; then
    echo "stopping the build: $guard"
    kill -TERM -- "-$pid" 2>/dev/null; sleep 15; kill -KILL -- "-$pid" 2>/dev/null
    break
  fi
done
wait "$pid" 2>/dev/null; rc=$?
elapsed=$(( $(date +%s) - start_s ))
objs=$(tail -n +"$((start_lines + 1))" "$LOG" | grep -c "Building CXX object")
echo "== build ended $(date +%T) rc=$rc after $elapsed s; this run compiled $objs objects, free $(freegib) GiB, work $(du -sh "$WORK" 2>/dev/null | cut -f1)"
tail -n 3 "$LOG" | cut -c1-220
if [ -n "$guard" ]; then
  if [ "$elapsed" -gt 0 ] && [ "$objs" -gt 0 ]; then
    left=$(cd "$WORK/build/wasi-raw" 2>/dev/null && timeout 180 cmake --build . --target llvm-driver lld clang-resource-headers -- -n 2>/dev/null | grep -c "Building CXX object")
    echo "MEASURED: $objs objects in $elapsed s = $(( objs * 60 / elapsed )) objects per minute at $JOBS jobs; still to compile (dry run of make): ${left:-unknown}"
    [ -n "${left:-}" ] && [ "$left" -gt 0 ] && echo "MODEL OUTPUT (extrapolation of that rate, links not counted): about $(( left * elapsed / objs / 60 )) minutes of compiling left"
  fi
  case "$guard" in free*) vd "red $guard: stopped, the folders stay and the next run resumes" 11 ;; *) vd "progress stopped at the $guard; the next run resumes" 10 ;; esac
fi
[ "$rc" -eq 0 ] || vd "red exit $rc, see $LOG" "$rc"
grep -q "Wrote WASI compiler modules" "$LOG" || vd "red: the recipe ended 0 without 'Wrote WASI compiler modules'" 4

note "RESULT"
for m in clang lld; do
  f="$OUTD/compiler/$m"
  [ -s "$f" ] || vd "red: $f is missing" 4
  echo "$m $(stat -c %s "$f") bytes sha256 $(sha256sum "$f" | cut -c1-64)"
done
python3 -I - "$OUTD/compiler/clang" "$OUTD/compiler/lld" <<'PY'
import sys
def leb(d, i):
    r = s = 0
    while True:
        b = d[i]; i += 1; r |= (b & 0x7f) << s; s += 7
        if not b & 0x80: return r, i
def limits(d, k):
    f, k = leb(d, k); _, k = leb(d, k)
    if f & 1: _, k = leb(d, k)
    return k
for path in sys.argv[1:]:
    d = open(path, "rb").read(); i = 8; mods = {}
    while i < len(d):
        sid = d[i]; size, j = leb(d, i + 1)
        if sid == 2:
            n, k = leb(d, j)
            for _ in range(n):
                l, k = leb(d, k); mod = d[k:k + l].decode(); k += l
                l, k = leb(d, k); k += l
                kind = d[k]; k += 1
                if kind == 0: _, k = leb(d, k)
                elif kind == 1: k = limits(d, k + 1)
                elif kind == 2: k = limits(d, k)
                elif kind == 3: k += 2
                elif kind == 4: _, k = leb(d, k + 1)
                mods[mod] = mods.get(mod, 0) + 1
        i = j + size
    print(path.rsplit("/", 1)[1], "imports by module:", mods)
PY
vd "ok clang and lld built (see sizes above); tree fork $FORK_COMMIT" 0
