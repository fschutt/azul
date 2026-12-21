#!/usr/bin/env bash
# cpio-wasix/build.sh: GNU cpio 2.15 as a WASIX program, run in the unpacked release (row kind "tree"). Installs cpio/bin/cpio and COPYING into
# $AZCI_STAGE; the row mounts the tree at /cpio. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
SHIM="$AZCI_TOOLS_DIR/cpio-wasix/sysmacros-shim.h"
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=. -include $SHIM"
# wasix-libc has no major/minor/makedev: sysmacros-shim.h (Linux encoding) is included in every file, and configure is told their types
# gnulib's run tests with no cross answer, given as its own cross guesses read (as in diffutils-wasix)
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(build-aux/config.guess)" \
  --prefix=/cpio --disable-nls --disable-rpath gl_cv_func_strcasecmp_works="guessing yes" ac_cv_type_getgroups=gid_t ac_cv_rettype_major=int ac_cv_rettype_minor=int ac_cv_rettype_makedev=long > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "cpio-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" > make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"
if [ -f src/cpio ] && [ "$(head -c 4 src/cpio | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
  cp src/cpio "$AZCI_STAGE/bin/cpio"; chmod 0755 "$AZCI_STAGE/bin/cpio"
else echo "cpio-wasix: cpio not built: $(grep -m1 -iE '(error|undefined)' make.log | cut -c1-200)" >&2; exit 4; fi
cp COPYING "$AZCI_STAGE/COPYING"
echo "cpio-wasix/build.sh: cpio in $AZCI_STAGE/bin"
