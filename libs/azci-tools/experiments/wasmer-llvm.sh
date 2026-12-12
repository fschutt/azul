#!/usr/bin/env bash
# wasmer-llvm.sh: Wasmer 7.6.0 built with its LLVM backend, on a runner: is the code of Cranelift the 3x?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/wasmer-llvm.sh'
# Measurement only: the build stays on the runner. Wasmer 7.6.0 asks for LLVM 23.1 (inkwell feature llvm23-1-prefer-static); the LLVM
# packages come from apt.llvm.org. The store's rustc.wasm compiles regex-automata (codegen-units 1) on the same Wasmer with the
# Cranelift backend and with the LLVM backend: the compile time of the module once, the run time warm.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/store-common.sh"
store_setup wasmerllvm
EXTRA="-C codegen-units=1"
store_commands
echo "=================== LLVM 23 from apt.llvm.org"
get "$T/dl/llvm.sh" https://apt.llvm.org/llvm.sh
sudo bash "$T/dl/llvm.sh" 23 > "$T/log/llvm-sh.log" 2>&1; echo "llvm.sh exit $?"; tail -n 3 "$T/log/llvm-sh.log" | cut -c1-200
sudo apt-get install -y -qq llvm-23-dev libpolly-23-dev libzstd-dev zlib1g-dev libxml2-dev libffi-dev libedit-dev > "$T/log/apt-dev.log" 2>&1; echo "apt dev exit $?"; tail -n 3 "$T/log/apt-dev.log" | cut -c1-200
LC="$(ls /usr/lib/llvm-23/bin/llvm-config 2>/dev/null || command -v llvm-config-23)"
echo "llvm-config: $LC $("$LC" --version 2>&1 | head -n 1), static libs: $(ls /usr/lib/llvm-23/lib/*.a 2>/dev/null | wc -l)"
[ -x "$LC" ] || { echo "RESULT | wasmer llvm | blocked | no llvm-config for 23"; exit 0; }
echo "disk: $(df -h / | awk 'NR==2{print $4 " free"}')"

echo "=================== Wasmer v7.6.0 with the llvm feature"
git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$T/wasmer-src" 2>&1 | tail -n 2
(cd "$T/wasmer-src" && git submodule update --init --depth 1 lib/napi 2>&1 | tail -n 2; ls lib | head -n 30 | tr "\n" " "; echo)
t0=$SECONDS
(cd "$T/wasmer-src" && LLVM_SYS_231_PREFIX=/usr/lib/llvm-23 timeout 4200 cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,llvm --bin wasmer --locked > "$T/log/wasmer-build.log" 2>&1; echo "cargo exit $?")
echo "build: $((SECONDS - t0)) s; $(grep -m3 -E '^error' "$T/log/wasmer-build.log" | cut -c1-200)"
tail -n 3 "$T/log/wasmer-build.log" | cut -c1-200
WL="$T/wasmer-src/lib/cli/target/release/wasmer"; [ -x "$WL" ] || WL="$(find "$T/wasmer-src" -maxdepth 4 -name wasmer -type f -perm -u+x | head -n 1)"
echo "wasmer with llvm: ${WL:-NONE}"
[ -n "$WL" ] || exit 0
"$WL" --version
export WASMER_DIR="$T/home-llvm"; mkdir -p "$WASMER_DIR"
KV=(wasmer="$WL" rust="$R" work="$S" tmp="$T/tmp" here="$HERE")
echo "=================== the same Wasmer, Cranelift (new cache)"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 "this build, cranelift, cold" "${KV[@]}" extra="$EXTRA"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 3 "this build, cranelift, warm, regex-automata cgu=1" "${KV[@]}" extra="$EXTRA"
echo "=================== LLVM backend (the compile of rustc.wasm once: at most 45 minutes)"
cat > "$T/cmd-version.json" <<EOF
{"env": {}, "args": ["--version"]}
EOF
t0=$SECONDS
timeout 2700 python3 -I "$HERE/engine-run.py" wasmer-llvm "$T/cmd-version.json" 1 "llvm, cold (compile of rustc.wasm + --version)" "${KV[@]}"
echo "llvm compile took $((SECONDS - t0)) s; artifact: $(find "$WASMER_DIR/cache" -type f -size +10M -exec ls -l {} \; 2>/dev/null | awk '{printf "%d MB ", $5/1048576}')"
python3 -I "$HERE/engine-run.py" wasmer-llvm "$T/cmd-empty.json" 3 "llvm, warm, empty library" "${KV[@]}"
python3 -I "$HERE/engine-run.py" wasmer-llvm "$T/cmd-wasm.json" 3 "llvm, warm, regex-automata cgu=1" "${KV[@]}" extra="$EXTRA"
echo "=================== the codegen bench on this build (Cranelift and LLVM backend, host, wasm, threads, simd128)"
WASMER_LLVM="$WL" bash "$HERE/wasm-codegen-bench.sh" 2>&1 | grep -E 'RESULT|^---|memory import|imports from|target features|error' | cut -c1-300
echo "=================== done"
