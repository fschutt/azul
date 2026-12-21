#!/usr/bin/env bash
# dash-wasix/build.sh: dash 0.5.13.6 (the Debian/Ubuntu /bin/sh) as a WASIX program, run in the unpacked release (row kind "tree").
# configure finds no memfd_create (a run test), and system.h then defines its own static one that clashes with the declaration of wasix-libc: told it exists; wasix-libc declares memfd_create without a body, so here-documents use a pipe (--disable-memfd-create).
# Installs dash/bin/dash and COPYING into $AZCI_STAGE; the row mounts the tree at /dash. No libedit. Needs: wasixcc on PATH with its
# pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(sh ./config.guess 2>/dev/null || echo x86_64-pc-linux-gnu)" \
  --prefix=/dash --without-libedit --disable-memfd-create ac_cv_func_memfd_create=yes > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "dash-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" > make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"
if [ -f src/dash ] && [ "$(head -c 4 src/dash | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
  cp src/dash "$AZCI_STAGE/bin/dash"; chmod 0755 "$AZCI_STAGE/bin/dash"
else echo "dash-wasix: dash not built: $(grep -m3 -E 'error:|undefined|\*\*\*' make.log | cut -c1-300 | tr '\n' '|')" >&2; exit 4; fi
cp COPYING "$AZCI_STAGE/COPYING"
echo "dash-wasix/build.sh: dash in $AZCI_STAGE/bin"
