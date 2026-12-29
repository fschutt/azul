#!/usr/bin/env bash
# bc-wasix/build.sh: GNU bc 1.08.2 (bc and dc) as WASIX programs, run in the unpacked release (row kind "tree"). Installs bc/bin/bc, bc/bin/dc and COPYING
# into $AZCI_STAGE; the row mounts the tree at /bc. No readline, no libedit. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe bc-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/bc --without-readline --without-libedit
attempt make make -k -j"$J"
program bc/bc bc
program dc/dc dc
cp COPYING "$AZCI_STAGE/COPYING"
echo "bc-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
