#!/usr/bin/env bash
# make-wasix/build.sh: GNU make as a WASIX program, run in the unpacked make release (row kind "tree"). Installs make/bin/make and COPYING into
# $AZCI_STAGE; the package mounts it at /make and has no [fs] mount of /bin, so /bin/sh of the shell package stays in place next to it.
# make starts its recipes with posix_spawn; no guile, no loaded objects (no dlopen without a PIC build), and no --output-sync (it needs the record
# locks of fcntl, which WASIX does not have: make then says that the option is not supported).
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CPPFLAGS=-DNO_OUTPUT_SYNC CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(build-aux/config.guess)" --prefix=/make --disable-nls \
  --without-guile --disable-load > configure.log 2>&1 || { tail -n 30 configure.log >&2; echo "make-wasix: configure failed" >&2; exit 3; }
make -j"${AZCI_JOBS:-2}" > make.log 2>&1 || { grep -m 30 -E 'error|undefined' make.log >&2; echo "make-wasix: make failed" >&2; exit 4; }
[ "$(head -c 4 make | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "make-wasix: the program is no wasm file" >&2; exit 4; }
mkdir -p "$AZCI_STAGE/bin"
cp make "$AZCI_STAGE/bin/make"; chmod 0755 "$AZCI_STAGE/bin/make"
cp COPYING "$AZCI_STAGE/COPYING"
echo "make-wasix/build.sh: make in $AZCI_STAGE/bin"
