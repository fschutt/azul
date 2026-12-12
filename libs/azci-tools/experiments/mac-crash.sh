#!/usr/bin/env bash
# mac-crash.sh: Wasmer 7.6.0 crashes the wasm rustc on Apple chips. Which engines and
# versions are affected? And do the other wasm rustcs have an AArch64 backend?
#   scripts/remote.sh run <branch> macos-15 'bash libs/azci-tools/experiments/mac-crash.sh'
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
T="$PWD/azci-out/maccrash"
mkdir -p "$T/dl" "$T/7.6.0" "$T/7.5.0" "$T/rust" "$T/work" "$T/tmp" "$T/higan"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
for pair in 7.6.0:d3f071b3c09cf0ba847d0a734ee8da50fe37d4c97d2cea36a7230cf93cbe227a 7.5.0:fd6526fdce3f8c68a8c3139e9b0e438991d04bafda3d0f091bf98c1600ea0401; do
  v="${pair%%:*}"
  get "$T/dl/$v.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v$v/wasmer-darwin-arm64.tar.gz"
  echo "${pair#*:}  $T/dl/$v.tar.gz" | shasum -a 256 -c - || exit 1
  tar -xzf "$T/dl/$v.tar.gz" -C "$T/$v"
done
(cd "$T/rust" && npm pack "@ai-ecoverse/wasi-rustc@1.98.1-10" --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz) || exit 1
R="$T/rust/package"
"$T/7.6.0/bin/wasmer" run --help | grep -iE 'cranelift|llvm|singlepass|v8|opt|verif|debug|stack|profil' | cut -c1-150

# try <label> <version> <engine flags> <module> args...
try() {
  local label="$1" v="$2" flags="$3" module="$4" out code start=$SECONDS
  shift 4
  out="$(WASMER_DIR="$T/$v" perl -e 'alarm shift; exec @ARGV' 900 "$T/$v/bin/wasmer" run $flags "$module" \
    --volume "$R:/sysroot" --volume "$T/work:/work" --volume "$T/tmp:/tmp" \
    --env RUSTC_SYSROOT=/sysroot --env RUST_MIN_STACK=16777216 --env TMPDIR=/tmp -- "$@" 2>&1)"
  code=$?
  echo "RESULT | $label | exit $code | $((SECONDS - start))s | $(grep -m1 -iE 'error|rustc 1|hello|panic' <<<"$out" | cut -c1-140)"
  [ $code -eq 0 ] || grep -E '^ +at ' <<<"$out" | head -n 8 | cut -c1-120
}
rustc="$R/bin/rustc.wasm"
for v in 7.6.0 7.5.0; do
  try "$v cranelift" "$v" "--cranelift" "$rustc" -vV
  try "$v cranelift, 128 MB stack" "$v" "--cranelift --stack-size 134217728" "$rustc" -vV
  try "$v singlepass" "$v" "--singlepass" "$rustc" -vV
done
echo 'fn main() { println!("hello from a wasm rustc on a Mac"); }' >"$T/work/hello.rs"
try "7.6.0 llvm: compile hello" 7.6.0 --llvm "$rustc" --sysroot /sysroot --target wasm32-wasip1 /work/hello.rs -o /work/hello.wasm
try "7.6.0 llvm: run hello" 7.6.0 --llvm "$T/work/hello.wasm"
try "7.6.0 cranelift: run hello" 7.6.0 --cranelift "$T/work/hello.wasm"

echo "=================== HiganSakura's rustc"
get "$T/higan/rustc.wasm" "https://jakku-sakura.com/rust/rustc.wasm?v=6"
try "higan version" 7.6.0 --llvm "$T/higan/rustc.wasm" -vV
try "higan: AArch64 backend (target-cpus)" 7.6.0 --llvm "$T/higan/rustc.wasm" --print target-cpus --target aarch64-apple-darwin
