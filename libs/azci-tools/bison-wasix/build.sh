#!/usr/bin/env bash
# bison-wasix/build.sh: GNU bison as a WASIX program, run by ingest.sh (row "bison-wasix", kind "tree") in the unpacked bison release.
# Installs the tree (bin/bison, share/bison with its m4 skeletons, COPYING) into $AZCI_STAGE; the package mounts it at /bison.
# In the engine bison needs m4 (the row m4 next to it; the manifest says M4=m4) and BISON_PKGDATADIR=/bison/share/bison; the row's manifest sets both.
# Needs: wasixcc on PATH with its pinned toolchain (ingest.sh), a host m4 and make. Ticket BISONWASM5 built the same way; its output on
# PostgreSQL 18.7 gram.y equals native bison 3.8.2.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe bison-wasix
needs wasixcc make m4
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no      # no -fPIC, no exception sysroot: a plain C program
export WASIXCC_AUTOCONF_WORKAROUNDS=yes # without it every function test of configure fails in wasm-opt and gnulib replaces sigaction
# the same bytes from any build folder: no debug info (it records the folder and the toolchain path) and __FILE__ relative to the source
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
# The program carries the place of m4 that configure was given: the one of the guest, never the one of the machine that builds. While it is built make
# is told the m4 of this machine (on its command line: it hands on its own value of a variable of the environment).
CC=wasixcc AR=wasixar RANLIB=wasixranlib M4=/usr/bin/m4 run configure ./configure "${HOST[@]}" \
  --prefix=/bison --disable-nls --disable-yacc
run make make -j"$J" M4="$(command -v m4)"
run install make install DESTDIR="$PWD/_dest"
cp -R _dest/bison/. "$AZCI_STAGE/"
cp COPYING "$AZCI_STAGE/COPYING"
grep -aq "/usr/bin/m4" "$AZCI_STAGE/bin/bison" || stop "bin/bison looks for m4 in another place than the guest has it"
is_wasm "$AZCI_STAGE/bin/bison" || stop "bin/bison is no WebAssembly file"
echo "bison-wasix/build.sh: output $AZCI_STAGE/bin/bison"
