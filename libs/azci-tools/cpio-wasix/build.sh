#!/usr/bin/env bash
# cpio-wasix/build.sh: GNU cpio 2.15 as a WASIX program, run in the unpacked release (row kind "tree"). Installs cpio/bin/cpio and COPYING into
# $AZCI_STAGE; the row mounts the tree at /cpio. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe cpio-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
export CPPFLAGS="-I$AZCI_TOOLS_DIR/cpio-wasix/include"
# wasix-libc has no major/minor/makedev: include/sys/sysmacros.h (Linux encoding) is on the include path
# gnulib's run tests with no cross answer, given as its own cross guesses read (as in diffutils-wasix)
CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/cpio --disable-nls --disable-rpath gl_cv_func_strcasecmp_works="guessing yes" ac_cv_type_getgroups=gid_t
attempt make make -k -j"$J"
program src/cpio cpio
cp COPYING "$AZCI_STAGE/COPYING"
echo "cpio-wasix/build.sh: cpio in $AZCI_STAGE/bin"
