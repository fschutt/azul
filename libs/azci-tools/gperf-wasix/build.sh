#!/usr/bin/env bash
# gperf-wasix/build.sh: GNU gperf 3.3 (perfect hash function generator, C++) as a WASIX program, run in the unpacked release (row kind "tree").
# Installs gperf/bin/gperf and COPYING into $AZCI_STAGE; the row mounts the tree at /gperf. Needs: wasixcc/wasix++ on PATH, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=yes   # gperf throws (arraylist.cc): the exceptions sysroot
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
export CXXFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc CXX=wasix++ AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(build-aux/config.guess)" \
  --prefix=/gperf --disable-nls > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "gperf-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" -C lib > make.log 2>&1 || true
make -k -j"${AZCI_JOBS:-2}" -C src >> make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"
if [ -f src/gperf ] && [ "$(head -c 4 src/gperf | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
  cp src/gperf "$AZCI_STAGE/bin/gperf"; chmod 0755 "$AZCI_STAGE/bin/gperf"
else echo "gperf-wasix: gperf not built: $(grep -m3 -E 'error:|undefined|\*\*\*' make.log | cut -c1-300 | tr '\n' '|')" >&2; exit 4; fi
cp COPYING "$AZCI_STAGE/COPYING"
echo "gperf-wasix/build.sh: gperf in $AZCI_STAGE/bin"
