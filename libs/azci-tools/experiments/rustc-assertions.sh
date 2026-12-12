#!/usr/bin/env bash
# rustc-assertions.sh: is the wasm rustc built with assertions? Checks only, no build, a few minutes.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-assertions.sh'
# Counts texts that only a build with LLVM assertions, rustc debug assertions or ub checks contains, in rustc.wasm and in the native
# libLLVM and librustc_driver of the official rustc 1.98.1; names of the module from the package @ai-ecoverse/wasi-rustc-names;
# `rustc -vV` of both. Only the engine and the store's programs run. No token reaches them. Nothing is kept.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-assert"
mkdir -p "$T"/{dl,home,tmp}
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
export WASMER_DIR="$T/home"
if [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  case "$(uname -m)" in aarch64) WA=aarch64;; *) WA=amd64;; esac
  get "$T/dl/wasmer.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-$WA.tar.gz"
  mkdir -p "$T/wasmer" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/wasmer"; W="$T/wasmer/bin/wasmer"
fi
"$W" --version
rustup toolchain install 1.98.1 --profile minimal --no-self-update >/dev/null 2>&1
unset GH_TOKEN GITHUB_TOKEN # not for foreign code
(cd "$T/dl" && mkdir -p rust names && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"
(cd "$T/dl/names" && { npm pack @ai-ecoverse/wasi-rustc-names@1.98.1-10 --ignore-scripts 2>&1 || npm pack @ai-ecoverse/wasi-rustc-names --ignore-scripts 2>&1; } | tail -n 3 && tar -xzf ./*.tgz 2>/dev/null; find . -type f | head -n 5)
NM="$(find "$T/dl/names" -name 'rustc.wasm.names' -type f | head -n 1)"
SYS="$(rustup run 1.98.1 rustc --print sysroot)"
LL="$(ls -S "$SYS"/lib/libLLVM*.so* 2>/dev/null | head -n 1)"; DR="$(ls "$SYS"/lib/librustc_driver-*.so 2>/dev/null | head -n 1)"
echo "native: $LL $(ls -l "$LL" 2>/dev/null | awk '{print $5}'), $DR $(ls -l "$DR" 2>/dev/null | awk '{print $5}')"
echo "names file: ${NM:-none}"
echo "=================== rustc -vV"
echo "--- native"; rustup run 1.98.1 rustc -vV
echo "--- wasm"; timeout 300 "$W" run --cranelift --volume "$R:/rust" --env RUSTC_SYSROOT=/rust "$R/bin/rustc.wasm" -- -vV 2>&1 | head -n 12
echo "=================== texts only a build with assertions contains"
python3 -I "$HERE/assert-check.py" "$R/bin/rustc.wasm" "${NM:--}" "$LL" "$DR" 2>&1 | cut -c1-220
echo "=================== done"
