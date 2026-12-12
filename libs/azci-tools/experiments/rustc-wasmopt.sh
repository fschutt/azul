#!/usr/bin/env bash
# rustc-wasmopt.sh: what does binaryen's wasm-opt -O3 do to the store's rustc.wasm: size and the run time on the same crate?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-wasmopt.sh'
# Measurement only: the optimized module stays on the runner. The crate is regex-automata with codegen-units 1, one compiler command
# of a one-job build; the engine is Wasmer (Cranelift). Binaryen is the release tarball of the project.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/store-common.sh"
store_setup wasmopt
EXTRA="-C codegen-units=1"
KV=(wasmer="$W" rust="$R" work="$S" tmp="$T/tmp" here="$HERE")
store_commands
echo "=================== the original module"
ls -l "$R/bin/rustc.wasm" | awk '{print "  size " $5}'
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 "original, cold (the engine compiles it)" "${KV[@]}" extra="$EXTRA"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-empty.json" 3 "original, empty library" "${KV[@]}"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 3 "original, regex-automata cgu=1" "${KV[@]}" extra="$EXTRA"

echo "=================== binaryen"
BTAG="$(curl -sIL -o /dev/null -w '%{url_effective}' -A azci-ingest https://github.com/WebAssembly/binaryen/releases/latest | sed 's|.*/||')"
case "$(uname -m)" in aarch64) BA=aarch64;; *) BA=x86_64;; esac
echo "binaryen $BTAG"
get "$T/dl/binaryen.tar.gz" "https://github.com/WebAssembly/binaryen/releases/download/$BTAG/binaryen-$BTAG-$BA-linux.tar.gz" && mkdir -p "$T/binaryen" && tar -xzf "$T/dl/binaryen.tar.gz" -C "$T/binaryen" --strip-components=1
WO="$T/binaryen/bin/wasm-opt"; "$WO" --version
FEAT="--enable-threads --enable-bulk-memory --enable-bulk-memory-opt --enable-call-indirect-overlong --enable-extended-const --enable-multivalue --enable-mutable-globals --enable-nontrapping-float-to-int --enable-reference-types --enable-sign-ext"
t0=$SECONDS
/usr/bin/time -f "RESULT | wasm-opt | -O3 | %e s wall, %U user, %M KB peak" timeout 2700 "$WO" -O3 $FEAT "$R/bin/rustc.wasm" -o "$T/rustc-opt.wasm" 2>&1 | tail -n 4 | cut -c1-300
if [ ! -s "$T/rustc-opt.wasm" ]; then
  echo "--- again with all features"
  /usr/bin/time -f "RESULT | wasm-opt | -O3 --all-features | %e s wall, %U user, %M KB peak" timeout 2700 "$WO" -O3 --all-features "$R/bin/rustc.wasm" -o "$T/rustc-opt.wasm" 2>&1 | tail -n 4 | cut -c1-300
fi
echo "wasm-opt took $((SECONDS - t0)) s"
if [ -s "$T/rustc-opt.wasm" ]; then
  ls -l "$R/bin/rustc.wasm" "$T/rustc-opt.wasm" | awk '{print "  size " $5 " " $NF}'
  python3 -I "$HERE/wasm-sections.py" "$T/rustc-opt.wasm" | grep -E 'bytes|target features'
  echo "=================== the optimized module"
  python3 -I "$HERE/engine-run.py" wasmer-opt "$T/cmd-wasm.json" 1 "optimized, cold (the engine compiles it)" "${KV[@]}" wasm="$T/rustc-opt.wasm" extra="$EXTRA"
  python3 -I "$HERE/engine-run.py" wasmer-opt "$T/cmd-empty.json" 3 "optimized, empty library" "${KV[@]}" wasm="$T/rustc-opt.wasm"
  python3 -I "$HERE/engine-run.py" wasmer-opt "$T/cmd-wasm.json" 3 "optimized, regex-automata cgu=1" "${KV[@]}" wasm="$T/rustc-opt.wasm" extra="$EXTRA"
  python3 -I "$HERE/engine-run.py" wasmer-opt "$T/cmd-wasm.json" 1 "optimized --version" "${KV[@]}" wasm="$T/rustc-opt.wasm" extra="--version"
else
  echo "RESULT | wasm-opt | no output"
fi
echo "=================== done"
