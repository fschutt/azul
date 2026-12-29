#!/usr/bin/env bash
# nasm-wasix/build.sh: NASM 3.02 (nasm, ndisasm) as WASIX programs, run in the unpacked release (row kind "tree"). Installs nasm/bin/nasm,
# nasm/bin/ndisasm and LICENSE into $AZCI_STAGE; the row mounts the tree at /nasm. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe nasm-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/nasm CPPFLAGS=-DPATHSTYLE=1
attempt make make -k -j"$J" nasm ndisasm
program nasm nasm
program ndisasm ndisasm
cp LICENSE "$AZCI_STAGE/LICENSE"
echo "nasm-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
