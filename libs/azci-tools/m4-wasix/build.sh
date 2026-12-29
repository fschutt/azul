#!/usr/bin/env bash
# m4-wasix/build.sh: GNU m4 as a WASIX program, run in the unpacked m4 release (row kind "tree"). Installs m4/bin/m4 and COPYING into $AZCI_STAGE; the
# package mounts it at /m4 and has no [fs] mount of /bin, so /bin/sh of the shell package stays in place next to it.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe m4-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" --prefix=/m4 --disable-nls \
  --with-syscmd-shell=/bin/sh
run make make -j"$J"
program src/m4 m4
cp COPYING "$AZCI_STAGE/COPYING"
echo "m4-wasix/build.sh: m4 in $AZCI_STAGE/bin"
