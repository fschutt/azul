#!/usr/bin/env bash
# make-wasix/build.sh: GNU make as a WASIX program, run in the unpacked make release (row kind "tree"). Installs make/bin/make and COPYING into
# $AZCI_STAGE; the package mounts it at /make and has no [fs] mount of /bin, so /bin/sh of the shell package stays in place next to it.
# make starts its recipes with posix_spawn; no guile, no loaded objects (no dlopen without a PIC build). --output-sync works with the record locks of
# fcntl, which our engine has (wasmer-bugs/file-locks.patch): `make -O -j4` prints the lines of one recipe together.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe make-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes
run configure env CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure "${HOST[@]}" --prefix=/make --disable-nls --without-guile --disable-load CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
run make make -j"$J"
program make make
cp COPYING "$AZCI_STAGE/COPYING"
