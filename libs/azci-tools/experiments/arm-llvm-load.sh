#!/usr/bin/env bash
# arm-llvm-load.sh: why does the start of rustc.wasm on its LLVM artifact take 38 s on Arm (run 49022772426) and 0.5 s on x86 (run 49018810775)?
#   scripts/remote.sh run <branch> ubuntu-22.04-arm 'WASMER_RUN=49021326363 ARTIFACT_RUN=49022772426 bash libs/azci-tools/experiments/arm-llvm-load.sh' --lineage azci-ingest-arm
# WASMER_RUN is a run of ingest.sh wasmer on Arm (its file wasmer-*-aarch64-*), ARTIFACT_RUN a run of artifact-llvm.sh on Arm. Nothing is built here.
#   1. the start of each module on its LLVM artifact (`wasmer run <artifact> -- --version`), with the size of the artifact: does the time follow the size,
#      or does it jump for the modules whose code is larger than 128 MB (the reach of a direct call on AArch64)?
#   2. `strace -f -c` of the start of rustc: which system calls, how many
#   3. perf record of the start of rustc (flat profile of symbols), then six samples of the stack (sudo gdb), the top frames
# Wasmer is the pinned engine of the run; the artifacts are our own output. No foreign code besides what `wasmer run <module> --version` does (a version line).
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-arm-load"
mkdir -p "$T/engine" "$T/arts"
: "${WASMER_RUN:?WASMER_RUN}" "${ARTIFACT_RUN:?ARTIFACT_RUN}"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(grep -m1 'CPU part' /proc/cpuinfo | tr -d '\t') | kernel $(uname -r)"
echo "RESULT | libgcc | $(dpkg-query -W -f='${Package} ${Version}' libgcc-s1 2>/dev/null || echo unknown) | $(. /etc/os-release; echo "$PRETTY_NAME")"
gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/engine" > /dev/null 2>&1 || { echo "no files of run $WASMER_RUN"; exit 1; }
gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/arts" > /dev/null 2>&1 || { echo "no files of run $ARTIFACT_RUN"; exit 1; }
W="$(find "$T/engine" -type f -name 'wasmer-*aarch64*' | head -n 1)"
[ -n "$W" ] || { echo "no engine file in run $WASMER_RUN"; find "$T/engine" -type f | head; exit 1; }
chmod +x "$W"
echo "engine: $("$W" --version), $(stat -c %s "$W") bytes, $(file -b "$W" | cut -c1-120)"
ART="$(dirname "$(find "$T/arts" -name artifacts.json | head -n 1)")/artifacts"
ls "$ART" | head -n 3
run_time() { # <label> <file> [args...]: wall time, peak memory, exit, the last line of output
  local label="$1" f="$2"; shift 2
  local out
  out="$(WASMER_DIR="$T/home-$RANDOM" /usr/bin/time -f "TIME %e s wall, %U user, %S system, %M KB peak, exit %x" "$W" run --cranelift "$f" -- "$@" 2>&1 | tail -n 2 | tr '\n' ' ' | cut -c1-200)"
  echo "RESULT | arm-load | $label | $(stat -c %s "$f") bytes | $out"
}
echo "=================== 1. the start of each module on its LLVM artifact, smallest first"
for f in $(ls -S -r "$ART"/*.wasmu); do
  run_time "$(basename "$f" .armv8-neon.llvm.wasmu)" "$f" --version
done
echo "=================== 2. strace -f -c of the start of rustc"
sudo apt-get install -y -qq strace gdb > /dev/null 2>&1
RL="$ART/rustc.armv8-neon.llvm.wasmu"
WASMER_DIR="$T/home-strace" strace -f -c -o "$T/strace.txt" "$W" run --cranelift "$RL" -- --version > /dev/null 2>&1
head -n 14 "$T/strace.txt"
echo "=================== 3. perf: where the 38 s of CPU go (flat profile of the symbols; the engine is a release build, symbols are not stripped if the names below are Rust paths)"
sudo apt-get install -y -qq linux-tools-common "linux-tools-$(uname -r)" 2>&1 | tail -n 2
sudo sysctl -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 > /dev/null 2>&1
if command -v perf > /dev/null 2>&1 && sudo perf --version > /dev/null 2>&1; then
  WASMER_DIR="$T/home-perf" sudo -E perf record -F 99 -o "$T/perf.data" -- "$W" run --cranelift "$RL" -- --version 2>&1 | tail -n 3
  sudo perf report -i "$T/perf.data" --stdio --no-children --sort symbol 2>&1 | grep -v '^#' | grep -v '^$' | head -n 30 | cut -c1-200
else
  echo "no perf for this kernel ($(uname -r))"
fi
echo "=================== 4. six samples of the stack while rustc loads (sudo gdb: the runner's ptrace scope lets only a parent attach), the first twelve frames of each thread"
WASMER_DIR="$T/home-gdb" "$W" run --cranelift "$RL" -- --version > /dev/null 2>&1 &
pid=$!
sleep 4
for i in 1 2 3 4 5 6; do
  echo "--- sample $i at $((4 + (i - 1) * 5)) s"
  timeout 60 sudo gdb -p "$pid" -batch -ex "thread apply all bt 12" 2>&1 | grep -E '^(Thread|#|warning: |ptrace|Could not|gdb:)' | cut -c1-170 | head -n 60
  sleep 3
done
wait "$pid" 2>/dev/null
echo "RESULT | arm-load | done"
