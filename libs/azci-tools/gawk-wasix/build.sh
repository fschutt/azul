#!/usr/bin/env bash
# gawk-wasix/build.sh: GNU awk as a WASIX program, run in the unpacked gawk release (row kind "tree"). Installs gawk/bin/gawk, gawk/share/awk and
# COPYING into $AZCI_STAGE; the package mounts it at /gawk and has no [fs] mount of /bin, so /bin/sh of the shell package stays in place next to it.
# No MPFR, no readline, no extension libraries (they are loaded with dlopen). The regex of gawk gets names of its own, because the linker also
# takes the one of the libc and reports two.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CPPFLAGS="-Dregcomp=gawk_regcomp -Dregexec=gawk_regexec -Dregerror=gawk_regerror -Dregfree=gawk_regfree" CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(build-aux/config.guess)" --prefix=/gawk --disable-nls \
  --disable-extensions --disable-mpfr --without-readline > configure.log 2>&1 || { tail -n 30 configure.log >&2; echo "gawk-wasix: configure failed" >&2; exit 3; }
{ make -C support -j"${AZCI_JOBS:-2}" && make -j"${AZCI_JOBS:-2}" gawk; } > make.log 2>&1 || { grep -m 30 -E 'error|undefined' make.log >&2; echo "gawk-wasix: make failed" >&2; exit 4; }
[ "$(head -c 4 gawk | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "gawk-wasix: the program is no wasm file" >&2; exit 4; }
mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/share/awk"
cp gawk "$AZCI_STAGE/bin/gawk"; chmod 0755 "$AZCI_STAGE/bin/gawk"
cp awklib/eg/lib/*.awk "$AZCI_STAGE/share/awk/"
cp COPYING "$AZCI_STAGE/COPYING"
echo "gawk-wasix/build.sh: gawk in $AZCI_STAGE/bin"
