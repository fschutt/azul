#!/usr/bin/env bash
# dash-wasix/build.sh: dash 0.5.13.6 (the Debian/Ubuntu /bin/sh) as a WASIX program, run in the unpacked release (row kind "tree").
# configure finds no memfd_create (a run test), and system.h then defines its own static one that clashes with the declaration of wasix-libc: told it exists; wasix-libc declares memfd_create without a body, so here-documents use a pipe (--disable-memfd-create).
# Installs dash/bin/dash and COPYING into $AZCI_STAGE; the row mounts the tree at /dash. No libedit. Needs: wasixcc on PATH with its
# pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe dash-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/dash --without-libedit --disable-memfd-create ac_cv_func_memfd_create=yes
attempt make make -k -j"$J"
program src/dash dash
cp COPYING "$AZCI_STAGE/COPYING"
echo "dash-wasix/build.sh: dash in $AZCI_STAGE/bin"
