#!/usr/bin/env bash
# rustc-engines.sh: is the 3x of the wasm rustc the engine or the module? The same rustc.wasm, the same crate, one job, codegen-units 1.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-engines.sh'
# Crate: regex-automata of the crate `regex` (no proc macro, no build script). One compiler command, taken from a `cargo build -v`
# log, is run on: Wasmer (Cranelift), Wasmtime (release tarball), node (V8, node:wasi and workers), native rustc 1.98.1.
# Then the memory of one wasm rustc process (kinds of mappings at the peak) and the PSS of four at the same time.
# Only the engines and the store's two programs run. No token reaches them. Nothing is kept.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/store-common.sh"
store_setup engines
CRATE=regex_automata
part() { [ -z "${PARTS:-}" ] || [[ ",$PARTS," == *",$1,"* ]]; }   # PARTS=wasmer,native,wasmtime,node,memory (empty: all)
EXTRA="-C codegen-units=1"

echo "=================== the engine learns rustc.wasm and cargo.wasm; the commands of a one-job build"
wasm_cargo 1 "$T/log/reg-wasm.log" "$T/log/reg-wasm.time" build -v --release --offline --locked -p pm-reg --target-dir /work/reg-wasm
echo "wasm cargo build: $(tsum "$T/log/reg-wasm.time") | $(grep -m1 -E 'Finished|^error' "$T/log/reg-wasm.log" | cut -c1-100)"
native_cargo 1 "$T/log/reg-nat.log" "$T/log/reg-nat.time" reg-nat -v
echo "native cargo build: $(tsum "$T/log/reg-nat.time") | $(grep -m1 -E 'Finished|^error' "$T/log/reg-nat.log" | cut -c1-100)"
pick_cmd "$T/log/reg-wasm.log" "$CRATE" "$T/cmd-wasm.json"
pick_cmd "$T/log/reg-nat.log" "$CRATE" "$T/cmd-nat.json"
echo '#![allow(dead_code)]' > "$S/empty.rs"
cat > "$T/cmd-empty.json" <<EOF
{"env": {}, "args": ["--crate-type", "lib", "--crate-name", "empty", "--edition", "2021", "--emit=metadata", "--target", "wasm32-wasip1", "--out-dir", "/work/emptyout", "/work/empty.rs"]}
EOF
python3 -I "$HERE/wasm-sections.py" "$R/bin/rustc.wasm" | grep -E 'memory import|imports from'
MEMLINE="$(python3 -I "$HERE/wasm-sections.py" "$R/bin/rustc.wasm" | grep 'memory import' | head -n 1)"
MIN="$(echo "$MEMLINE" | sed -E 's/.*minimum ([0-9]+) pages.*/\1/')"; MAX="$(echo "$MEMLINE" | sed -E 's/.*maximum ([0-9]+) pages.*/\1/')"
SHARED="$(echo "$MEMLINE" | sed -E 's/.*shared ([01]).*/\1/')"
MEMJSON="{\"initial\": ${MIN:-1}, \"maximum\": ${MAX:-65536}, \"shared\": $([ "${SHARED:-1}" = 1 ] && echo true || echo false)}"
echo "memory import for node: $MEMJSON"
KV=(wasmer="$W" rust="$R" work="$S" tmp="$T/tmp" here="$HERE")

if part wasmer; then
echo "=================== Wasmer (Cranelift): the baseline"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-empty.json" 3 "wasmer cranelift, empty library" "${KV[@]}"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 3 "wasmer cranelift, $CRATE cgu=1" "${KV[@]}" extra="$EXTRA"
fi
if part native; then
echo "=================== native rustc 1.98.1"
python3 -I "$HERE/engine-run.py" native "$T/cmd-nat.json" 3 "native, $CRATE cgu=1" extra="$EXTRA"
fi
if part wasmtime; then

echo "=================== Wasmtime (release tarballs: the newest, then v46.0.3, the last one with wasi-threads)"
LATEST="$(curl -sIL -o /dev/null -w '%{url_effective}' -A azci-ingest https://github.com/bytecodealliance/wasmtime/releases/latest | sed 's|.*/||')"
case "$(uname -m)" in aarch64) WTA=aarch64;; *) WTA=x86_64;; esac
echo '{"env": {}, "args": ["--version"]}' > "$T/cmd-version.json"
WTOK=""
for WTAG in "$LATEST" v46.0.3; do
  echo "--- wasmtime $WTAG"
  mkdir -p "$T/wasmtime-$WTAG"
  get "$T/dl/wasmtime-$WTAG.tar.xz" "https://github.com/bytecodealliance/wasmtime/releases/download/$WTAG/wasmtime-$WTAG-$WTA-linux.tar.xz" && tar -xJf "$T/dl/wasmtime-$WTAG.tar.xz" -C "$T/wasmtime-$WTAG" --strip-components=1
  WT="$T/wasmtime-$WTAG/wasmtime"; "$WT" --version
  "$WT" run -W help 2>&1 | grep -E -i 'threads\[|shared-memory|unknown-imports-trap|max-wasm-stack' | head -n 6 | cut -c1-140
  "$WT" run -S help 2>&1 | grep -E -i 'thread' | head -n 4 | cut -c1-160
  for opts in "-W threads=y,shared-memory=y,unknown-imports-trap=y,max-wasm-stack=268435456 -S threads=y" \
              "-W threads=y,unknown-imports-trap=y,max-wasm-stack=268435456 -S threads=y" \
              "-W threads=y,shared-memory=y,unknown-imports-trap=y,max-wasm-stack=268435456"; do
    r="$(python3 -I "$HERE/engine-run.py" wasmtime "$T/cmd-version.json" 1 "wasmtime $WTAG --version [$opts]" "${KV[@]}" wasmtime="$WT" wtopts="$opts")"
    echo "$r" | cut -c1-420
    if echo "$r" | grep -q 'exit 0'; then WTOK="$opts"; break; fi
  done
  [ -n "$WTOK" ] && break
done
if [ -n "$WTOK" ]; then
  echo "--- precompile once with $WTAG (the compile time of this engine)"
  /usr/bin/time -f "RESULT | engines | wasmtime $WTAG compile of rustc.wasm | %e s wall, %U user, %M KB" "$WT" compile $(echo "$WTOK" | sed -E 's/-S [^ ]*//') -o "$T/rustc.cwasm" "$R/bin/rustc.wasm" 2>&1 | tail -n 3 | cut -c1-300
  CW=""; [ -s "$T/rustc.cwasm" ] && CW="$T/rustc.cwasm" && WTRUN="$WTOK --allow-precompiled" || WTRUN="$WTOK"
  python3 -I "$HERE/engine-run.py" wasmtime "$T/cmd-empty.json" 3 "wasmtime $WTAG, empty library" "${KV[@]}" wasmtime="$WT" wtopts="$WTRUN" cwasm="$CW"
  python3 -I "$HERE/engine-run.py" wasmtime "$T/cmd-wasm.json" 3 "wasmtime $WTAG, $CRATE cgu=1" "${KV[@]}" wasmtime="$WT" wtopts="$WTRUN" cwasm="$CW" extra="$EXTRA"
else
  echo "RESULT | engines | wasmtime | blocked: no option set let rustc.wasm start (see the lines above)"
fi
fi
if part node; then
echo "=================== V8 through node ($(node --version))"
ulimit -s unlimited 2>/dev/null
python3 -I "$HERE/engine-run.py" node "$T/cmd-version.json" 1 "node --version" "${KV[@]}" wasm="$R/bin/rustc.wasm" node_cfg="$T/node-cfg.json" memory="$MEMJSON"
python3 -I "$HERE/engine-run.py" node "$T/cmd-empty.json" 2 "node, empty library" "${KV[@]}" wasm="$R/bin/rustc.wasm" node_cfg="$T/node-cfg.json" memory="$MEMJSON"
python3 -I "$HERE/engine-run.py" node "$T/cmd-wasm.json" 2 "node, $CRATE cgu=1" "${KV[@]}" wasm="$R/bin/rustc.wasm" node_cfg="$T/node-cfg.json" memory="$MEMJSON" extra="$EXTRA"
fi
if part memory; then
echo "=================== the memory of one wasm rustc process (Wasmer, $CRATE cgu=1)"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 dump "${KV[@]}" extra="$EXTRA" dump="$T/argv-1.json"
python3 -I "$HERE/smaps-run.py" "$T/smaps-1.json" "$T/argv-1.json"
echo "--- memory system calls of the same run (strace -c, whole process tree)"
python3 -I - "$T/argv-1.json" "$T/strace-argv.txt" <<'PYX'
import json, sys
open(sys.argv[2], "w").write("\0".join(json.load(open(sys.argv[1]))))
PYX
strace -f -c -e trace=mprotect,mmap,munmap,madvise,mremap,futex -o "$T/strace-c.txt" xargs -0 -a "$T/strace-argv.txt" > /dev/null 2>&1
grep -E 'syscall|mprotect|mmap|munmap|madvise|mremap|futex|total' "$T/strace-c.txt" | head -n 10
echo "--- the same compile native: peak memory"
python3 -I "$HERE/engine-run.py" native "$T/cmd-nat.json" 1 "native memory" extra="$EXTRA"
echo "--- four of them at the same time (PSS sum)"
for n in 1 2 3 4; do python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 dump "${KV[@]}" extra="$EXTRA" out="/work/pssout/$n" dump="$T/argv-4-$n.json"; mkdir -p "$S/pssout/$n"; done
python3 -I "$HERE/smaps-run.py" "$T/smaps-4.json" "$T/argv-4-1.json" "$T/argv-4-2.json" "$T/argv-4-3.json" "$T/argv-4-4.json"
fi
echo "=================== done"
