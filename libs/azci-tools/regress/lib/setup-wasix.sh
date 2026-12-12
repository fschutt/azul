#!/usr/bin/env bash
# setup-wasix.sh <folder> <wasixcc bin folder> <toolchain tag>
# cargo-wasix, the WASIX toolchain (rustup toolchain "wasix"), the host linker for build scripts, and the paths of the sysroot of wasixcc.
# Writes <folder>/env.sh, which a case sources (lib/wasix.sh does). Needs rustup, cargo, network, and GITHUB_TOKEN to avoid the API limit.
set -eu
S="$1"; WXBIN="$2"; TAG="$3"
mkdir -p "$S/stubs"
command -v wasm-ld >/dev/null 2>&1 || command -v ld.lld >/dev/null 2>&1 || { command -v sudo >/dev/null 2>&1 && sudo apt-get install -y -qq lld >/dev/null; }
export PATH="$WXBIN:$PATH"
command -v cargo-wasix >/dev/null 2>&1 || cargo install cargo-wasix --version 0.1.34 --locked >"$S/cargo-wasix-install.log" 2>&1
cargo wasix download-toolchain "$TAG" >"$S/toolchain.log" 2>&1
SYSROOT="$("$WXBIN/wasixccenv" print-sysroot | tail -n 1)"
SYSLIB="$(dirname "$(find "$SYSROOT" -name libc.a | head -n 1)")"
"$WXBIN/wasixar" rc "$S/stubs/libsetjmp.a" 2>/dev/null || true
cat >"$S/env.sh" <<EOT
export WX_CC="$WXBIN/wasixcc" WX_AR="$WXBIN/wasixar" WX_SYSROOT="$SYSROOT" WX_SYSLIB="$SYSLIB" WX_STUBS="$S/stubs"
export WX_RUSTC="$(rustup which --toolchain wasix rustc)"
EOT
