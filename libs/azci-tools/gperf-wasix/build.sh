#!/usr/bin/env bash
# gperf-wasix/build.sh: GNU gperf 3.3 (perfect hash function generator, C++) as a WASIX program, run in the unpacked release (row kind "tree").
# Installs gperf/bin/gperf and COPYING into $AZCI_STAGE; the row mounts the tree at /gperf. Needs: wasixcc/wasix++ on PATH, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe gperf-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=yes   # gperf throws (arraylist.cc): the exceptions sysroot
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
export CXXFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc CXX=wasix++ AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/gperf --disable-nls
attempt make-lib make -k -j"$J" -C lib
attempt make make -k -j"$J" -C src
program src/gperf gperf
cp COPYING "$AZCI_STAGE/COPYING"
echo "gperf-wasix/build.sh: gperf in $AZCI_STAGE/bin"
