#!/usr/bin/env bash
# darwin-hello.sh: a rustc that is itself WebAssembly compiles hello world for
# aarch64-apple-darwin, the Mac's own linker links it, and the program runs.
#   scripts/remote.sh run <branch> macos-15 'bash libs/azci-tools/experiments/darwin-hello.sh'
# The compiler is oligamiq/rust_wasm: its LLVM has the AArch64 backend, and its release
# carries a std for macOS. (homescoop's compiler has only the WebAssembly backend.)
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
HERE="$(cd "$(dirname "$0")" && pwd)"
T="$PWD/azci-out/darwin"
mkdir -p "$T/dl" "$T/wasmer" "$T/rustc" "$T/sysroot/lib/rustlib/aarch64-apple-darwin/lib" "$T/work" "$T/tmp" "$T/sdk"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
fetch() { # fetch <file> <url> <sha256>
  get "$1" "$2" && echo "$3  $1" | shasum -a 256 -c - >/dev/null || { echo "bad download: $2"; exit 1; }
}
fetch "$T/dl/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-darwin-arm64.tar.gz \
  d3f071b3c09cf0ba847d0a734ee8da50fe37d4c97d2cea36a7230cf93cbe227a
tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer"
WASMER="${WASMER_BIN:-$T/wasmer/bin/wasmer}"
base=https://github.com/oligamiq/rust_wasm/releases/download/v0.2.1-release
fetch "$T/dl/rustc.tar.gz" "$base/rustc_opt.wasm.tar.gz" 07f4f72c1a2a52f58fc527b906b62c9d921e295795280e635fb581c9c63c904b
fetch "$T/dl/std.tar.gz" "$base/aarch64-apple-darwin.tar.gz" 1fba84e7efe96e72a36de8742825da69857101c4d823993a255ddf9bf83ba5aa
tar -xzf "$T/dl/rustc.tar.gz" -C "$T/rustc"
tar -xzf "$T/dl/std.tar.gz" -C "$T/sysroot/lib/rustlib/aarch64-apple-darwin/lib"

# The released Wasmer breaks large modules in Cranelift on Apple chips (wasmer-bugs/
# arm64-far-call), so it runs the compiler with LLVM.
ENGINE="${ENGINE:---llvm}"
wrustc() {
  perl -e 'alarm shift; exec @ARGV' 1500 "$WASMER" run $ENGINE "$T/rustc/rustc_opt.wasm" \
    --volume "$T/sysroot:/sysroot" --volume "$T/work:/work" --volume "$T/tmp:/tmp" --volume "$T/sdk:/sdk" \
    --env RUST_MIN_STACK=16777216 --env TMPDIR=/tmp --env SDKROOT=/sdk -- "$@"
}

echo "=================== the compiler"
start=$SECONDS
wrustc -vV
echo "RESULT | the compiler starts | exit $? | $((SECONDS - start))s"

echo "=================== hello world"
echo 'fn main() { println!("hello from a wasm rustc"); }' >"$T/work/hello.rs"
# The guest cannot run the Mac's linker. rustc prints the command it wanted to run and,
# with save-temps, keeps every file that command names.
start=$SECONDS
wrustc --verbose --sysroot /sysroot --target aarch64-apple-darwin --edition 2021 \
  -C save-temps --print link-args -o /work/hello /work/hello.rs >"$T/compile.log" 2>&1
echo "RESULT | compile | exit $? | $((SECONDS - start))s (a non-zero exit is expected: no linker in the guest)"
grep -vE '"-o"' "$T/compile.log" | head -n 30 | cut -c1-300
ls -l "$T/work"

echo "=================== link on the Mac"
if python3 -I "$HERE/link-on-host.py" "$T/compile.log" "/sysroot=$T/sysroot" "/work=$T/work" "/tmp=$T/tmp" "/sdk=$(xcrun --show-sdk-path)"; then
  echo "RESULT | link | ok | $(file -b "$T/work/hello")"
  out="$("$T/work/hello")"
  echo "RESULT | run | exit $? | $out"
else
  echo "RESULT | link | FAIL"
  exit 1
fi
