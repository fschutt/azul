#!/usr/bin/env bash
# gawk-wasix/build.sh: GNU awk as a WASIX program, run in the unpacked gawk release (row kind "tree"). Installs gawk/bin/gawk, gawk/share/awk and
# COPYING into $AZCI_STAGE; the package mounts it at /gawk and has no [fs] mount of /bin, so /bin/sh of the shell package stays in place next to it.
# No MPFR, no readline, no extension libraries (they are loaded with dlopen). The regex of gawk gets names of its own, because the linker also
# takes the one of the libc and reports two.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe gawk-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CPPFLAGS="-Dregcomp=gawk_regcomp -Dregexec=gawk_regexec -Dregerror=gawk_regerror -Dregfree=gawk_regfree" CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" --prefix=/gawk --disable-nls \
  --disable-extensions --disable-mpfr --without-readline
run make-support make -C support -j"$J"
run make make -j"$J" gawk
program gawk gawk
mkdir -p "$AZCI_STAGE/share/awk"
cp awklib/eg/lib/*.awk "$AZCI_STAGE/share/awk/"
cp COPYING "$AZCI_STAGE/COPYING"
echo "gawk-wasix/build.sh: gawk in $AZCI_STAGE/bin"
