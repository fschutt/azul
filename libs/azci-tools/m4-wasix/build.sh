#!/usr/bin/env bash
# m4-wasix/build.sh: GNU m4 as a WASIX program, run in the unpacked m4 release (row kind "tree"). Installs m4/bin/m4 and COPYING into $AZCI_STAGE; the
# package mounts it at /m4 and has no [fs] mount of /bin, so /bin/sh of the shell package stays in place next to it.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(build-aux/config.guess)" --prefix=/m4 --disable-nls \
  --with-syscmd-shell=/bin/sh > configure.log 2>&1 || { tail -n 30 configure.log >&2; echo "m4-wasix: configure failed" >&2; exit 3; }
make -j"${AZCI_JOBS:-2}" > make.log 2>&1 || { grep -m 30 -E 'error|undefined' make.log >&2; echo "m4-wasix: make failed" >&2; exit 4; }
[ "$(head -c 4 src/m4 | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "m4-wasix: the program is no wasm file" >&2; exit 4; }
mkdir -p "$AZCI_STAGE/bin"
cp src/m4 "$AZCI_STAGE/bin/m4"; chmod 0755 "$AZCI_STAGE/bin/m4"
cp COPYING "$AZCI_STAGE/COPYING"
echo "m4-wasix/build.sh: m4 in $AZCI_STAGE/bin"
