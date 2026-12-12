#!/usr/bin/env bash
# wasmer-mac-fix.sh: Wasmer on Apple chips with the patches of wasmer-bugs/. The
# reproduction on the released Wasmer, then on the patched build, then the wasm rustc.
#   scripts/remote.sh run <branch> macos-15 'bash libs/azci-tools/experiments/wasmer-mac-fix.sh'
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
REPO="$PWD"
HERE="$(cd "$(dirname "$0")" && pwd)"
BUGS="$HERE/../wasmer-bugs"
T="$REPO/azci-out/mac-fix"
mkdir -p "$T/dl" "$T/stock" "$T/rust" "$T/work" "$T/tmp"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
limit() { perl -e 'alarm shift; exec @ARGV' "$@"; }

get "$T/dl/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-darwin-arm64.tar.gz
echo "d3f071b3c09cf0ba847d0a734ee8da50fe37d4c97d2cea36a7230cf93cbe227a  $T/dl/wasmer.tar.gz" | shasum -a 256 -c - || exit 1
tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/stock"
python3 "$BUGS/arm64-far-call.py" 1400 "$T/far.wasm"
echo "RESULT | released wasmer | far call | $(WASMER_DIR="$T/stock" limit 600 "$T/stock/bin/wasmer" run --cranelift --disable-cache "$T/far.wasm" --invoke go 2>&1 | head -n 1)"

echo "=== build wasmer with the patches"
git clone -q --depth 1 --recurse-submodules --shallow-submodules --branch v7.6.0 https://github.com/wasmerio/wasmer "$T/src" || exit 1
for p in spawn-open-fd host-hard-link arm64-far-call; do git -C "$T/src" apply "$BUGS/$p.patch" || exit 1; done
(cd "$T/src" && CARGO_TARGET_DIR="$REPO/target/wasmer-fix" cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift --bin wasmer --locked) >"$T/build.log" 2>&1 ||
  { echo "wasmer did not build"; grep -E '^error' -A12 "$T/build.log" | head -n 40; tail -n 15 "$T/build.log"; exit 1; }
FIXED="$REPO/target/wasmer-fix/release/wasmer"
"$FIXED" --version
export WASMER_DIR="$T/stock"
echo "RESULT | patched wasmer | far call | $(limit 600 "$FIXED" run --cranelift --disable-cache "$T/far.wasm" --invoke go 2>&1 | head -n 1)"

echo "=== the wasm rustc on the patched wasmer (Cranelift)"
(cd "$T/rust" && npm pack "@ai-ecoverse/wasi-rustc@1.98.1-10" --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz) || exit 1
R="$T/rust/package"
ulimit -s 65520 2>/dev/null || true
wrustc() {
  limit 900 "$FIXED" run --cranelift --stack-size 33554432 "$R/bin/rustc.wasm" \
    --volume "$R:/sysroot" --volume "$T/work:/work" --volume "$T/tmp:/tmp" \
    --env RUSTC_SYSROOT=/sysroot --env RUST_MIN_STACK=16777216 --env TMPDIR=/tmp -- "$@"
}
echo "RESULT | rustc -vV | $(wrustc -vV 2>&1 | head -n 2 | tr '\n' ' ' | cut -c1-200)"
echo 'fn main() { println!("hello from a wasm rustc on a Mac"); }' >"$T/work/hello.rs"
start=$SECONDS
wrustc --sysroot /sysroot --target wasm32-wasip1 /work/hello.rs -o /work/hello.wasm 2>&1 | head -n 15 | cut -c1-200
echo "RESULT | compile hello | $((SECONDS - start))s | $(ls -l "$T/work/hello.wasm" 2>/dev/null | awk '{print $5}') bytes"
echo "RESULT | run hello | $(limit 120 "$FIXED" run "$T/work/hello.wasm" 2>&1 | head -n 2)"
