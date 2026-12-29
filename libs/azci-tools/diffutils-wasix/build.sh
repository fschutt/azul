#!/usr/bin/env bash
# diffutils-wasix/build.sh: GNU diffutils (diff, cmp, diff3, sdiff) as WASIX programs, run in the unpacked diffutils release (row kind "tree").
# Installs diffutils/bin/<command> and COPYING into $AZCI_STAGE; the row mounts the tree at /diffutils (never at /bin) and puts
# /diffutils/bin on PATH. diff3 and sdiff run diff as /diffutils/bin/diff (the prefix), so the mount point is fixed.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe diffutils-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
# gnulib's "whether strcasecmp works" is a run test with no cross-compile answer (DIFFUTILS: configure stopped there); the wasix-libc
# strcasecmp is musl's, so the cached answer is given as gnulib's own cross guesses read: "guessing yes".
CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/diffutils --disable-nls --disable-rpath gl_cv_func_strcasecmp_works="guessing yes"
attempt make make -k -j"$J"
program src/diff diff
program src/cmp cmp
program src/diff3 diff3
program src/sdiff sdiff
cp COPYING "$AZCI_STAGE/COPYING"
echo "diffutils-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
