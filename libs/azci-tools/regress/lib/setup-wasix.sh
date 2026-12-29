#!/usr/bin/env bash
# setup-wasix.sh <folder> <wasixcc bin folder>
# The Rust compiler for WASIX (the pinned archive of tools.json, as ingest.sh takes it), the host linker for build scripts, and the paths of the sysroot
# of wasixcc. Writes <folder>/env.sh, which a case sources (lib/wasix.sh does). Needs cargo and network.
set -eu
S="$1"; WXBIN="$2"
. "$(dirname "${BASH_SOURCE[0]}")/../../pins.sh"
mkdir -p "$S/stubs"
command -v wasm-ld >/dev/null 2>&1 || command -v ld.lld >/dev/null 2>&1 || { command -v sudo >/dev/null 2>&1 && sudo apt-get install -y -qq lld >/dev/null; }
export PATH="$WXBIN:$PATH"
azci_wasix_rust "$S/rust"
SYSROOT="$("$WXBIN/wasixccenv" print-sysroot | tail -n 1)"
SYSLIB="$(dirname "$(find "$SYSROOT" -name libc.a | head -n 1)")"
"$WXBIN/wasixar" rc "$S/stubs/libsetjmp.a" 2>/dev/null || true
cat >"$S/env.sh" <<EOT
export WX_CC="$WXBIN/wasixcc" WX_AR="$WXBIN/wasixar" WX_SYSROOT="$SYSROOT" WX_SYSLIB="$SYSLIB" WX_STUBS="$S/stubs"
export WX_RUSTC="$AZCI_WASIX_RUSTC"
EOT
