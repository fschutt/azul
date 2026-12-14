#!/usr/bin/env bash
# unwind.sh: the load of an LLVM artifact on a node with an old libgcc, with and without the change that registers the .eh_frame of a module once.
#   scripts/remote.sh run <branch> ubuntu-22.04 'ARTIFACT_RUN=49018810775 PATCH=libs/azci-tools/wasmer-perf/patches/unwind-join-groups.patch bash libs/azci-tools/wasmer-perf/unwind.sh' --lineage wperf-unwind
#   Arm: ubuntu-22.04-arm, ARTIFACT_RUN=49022772426. ubuntu-24.04 and ubuntu-24.04-arm (libgcc 14) run the same script to show that nothing gets slower.
# ARTIFACT_RUN: a run of artifact-llvm.sh (LLVM artifacts of the modules of the store). PATCH: the change (git apply, on v7.6.0 with the nine patches of tools.json).
# Two engines are built on THIS runner, the same way (Cranelift and Singlepass, release): base = v7.6.0 with the nine patches, join = base plus PATCH.
# For each module and engine: `wasmer run <artifact> -- --version`, three times, a fresh cache folder each time (wall, user, system, peak memory).
# Then a perf profile of the first load of rustc on the base engine, and a guest that traps, to compare the backtraces.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$HERE/common.sh"
wp_setup unwind
: "${ARTIFACT_RUN:?ARTIFACT_RUN}"
REPO="$(cd "$HERE/../../.." && pwd)"
wp_tools_branch || { echo "RESULT | unwind | blocked | no tools branch"; exit 0; }
sudo apt-get update -qq >/dev/null 2>&1; sudo apt-get install -y -qq time strace >/dev/null 2>&1
echo "=================== the artifacts of run $ARTIFACT_RUN"
mkdir -p "$T/arts"
gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D "$T/arts" > "$T/log/dl-arts.log" 2>&1 || { cat "$T/log/dl-arts.log"; echo "RESULT | unwind | blocked | no artifacts"; exit 0; }
ADIR="$(dirname "$(find "$T/arts" -name artifacts.json | head -n 1)")/artifacts"
ls -lS "$ADIR" | head -n 8 | awk '{print $5, $9}'
unset GH_TOKEN GITHUB_TOKEN

build_engine() { # build_engine <label> <patch file or empty>
  local label="$1" patch="$2" ws="$T/src-$1"
  git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$ws" 2>&1 | tail -n 2
  (cd "$ws" && git submodule -q update --init --depth 1 lib/napi 2>&1 | tail -n 1
   python3 -I - "$TB" "$ws" <<'PYX'
import json, os, subprocess, sys
tb, ws = sys.argv[1:3]
for t in json.load(open(tb + "/libs/azci-tools/tools.json"))["tools"]:
    if t["name"] == "wasmer":
        for p in t["patches"]:
            r = subprocess.run(["git", "apply", os.path.join(tb, p["file"])], cwd=ws, capture_output=True, text=True)
            if r.returncode: print("FAILED", p["file"], r.stderr[:200])
PYX
   if [ -n "$patch" ]; then git apply "$REPO/$patch" && echo "applied $patch" || echo "FAILED $patch"; fi
   rustup toolchain install --profile minimal --no-self-update >/dev/null 2>&1
   t0=$SECONDS
   cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass --bin wasmer --locked > "$T/log/build-$label.log" 2>&1; echo "RESULT | build | $label | cargo exit $? after $((SECONDS - t0)) s"
   grep -a -m3 -E '^error' -A6 "$T/log/build-$label.log" | cut -c1-200)
  cp "$ws/target/release/wasmer" "$T/wasmer-$label" 2>/dev/null && echo "RESULT | engine | $label | $(stat -c %s "$T/wasmer-$label") bytes | $("$T/wasmer-$label" --version)"
}
build_engine base ""
[ -n "${PATCH:-}" ] && build_engine join "$PATCH"

load() { # load <engine label> <file>: one load, fresh cache folder
  local label="$1" f="$2" d="$T/h-$RANDOM"
  mkdir -p "$d"
  WASMER_DIR="$d" /usr/bin/time -f "%e %U %S %M %x" -o "$T/log/t.txt" "$T/wasmer-$label" run --cranelift "$f" -- --version > "$T/log/load.out" 2>&1
  tail -n 1 "$T/log/t.txt"
}
echo "=================== the load of each artifact, three times, fresh cache folder each time"
for f in $(ls -S -r "$ADIR"/*.wasmu); do
  name="$(basename "$f" | cut -d. -f1)"
  case "$name" in *slim*) continue ;; rustc*|clang*16*|cargo*|python*|*quickjs*|coreutils*) ;; *) continue ;; esac
  for label in base join; do
    [ -x "$T/wasmer-$label" ] || continue
    r=""
    for i in 1 2 3; do r="$r | $(load "$label" "$f")"; done
    echo "RESULT | unwind load | $name | $(stat -c %s "$f") bytes | $label | wall user system peakKB exit:$r"
  done
done
echo "=================== the trap of a guest: the same backtrace?"
cat > "$T/trap.wat" <<'WAT'
(module
  (func $inner (export "inner") unreachable)
  (func $middle call $inner)
  (func $outer (export "_start") call $middle))
WAT
for label in base join; do
  [ -x "$T/wasmer-$label" ] || continue
  WASMER_DIR="$T/h-trap-$label" "$T/wasmer-$label" run --cranelift "$T/trap.wat" > "$T/log/trap-$label.txt" 2>&1; echo "RESULT | trap | $label | exit $? | $(head -c 600 "$T/log/trap-$label.txt" | tr '\n' ' ')"
done
cmp -s "$T/log/trap-base.txt" "$T/log/trap-join.txt" && echo "RESULT | trap | the output of base and join is byte-identical" || echo "RESULT | trap | the output of base and join DIFFERS"
echo "=================== perf of the first load of rustc on the base engine"
wp_perf_tools
RL="$(ls "$ADIR"/rustc.*.wasmu | head -n 1)"
if [ -n "${PERF:-}" ] && [ -n "$RL" ]; then
  WASMER_DIR="$T/h-perf" "$PERF" record -F 99 -g -o "$T/perf.data" -- "$T/wasmer-base" run --cranelift "$RL" -- --version > "$T/log/perf.out" 2>&1
  "$PERF" report -i "$T/perf.data" --stdio -g none --no-children --sort dso,sym 2>/dev/null | grep -v -E '^#|^$' | head -n 12 | cut -c1-160
  echo "--- how many objects are registered (uprobe on __register_frame in libgcc_s)"
  LG="$(ldconfig -p | awk '/libgcc_s.so.1/ {print $NF; exit}')"
  if sudo "$PERF" probe -x "$LG" __register_frame >/dev/null 2>&1; then
    sudo "$PERF" stat -e 'probe_libgcc_s:__register_frame' -- env WASMER_DIR="$T/h-probe" "$T/wasmer-base" run --cranelift "$RL" -- --version 2>&1 | grep -E 'probe|elapsed' | head -n 4
  else
    echo "no uprobe on this kernel"
  fi
fi
echo "RESULT | unwind | done | $((SECONDS - START)) s"
