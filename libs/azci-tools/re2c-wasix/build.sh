#!/usr/bin/env bash
# re2c-wasix/build.sh: re2c 4.6 (lexer generator, C++) as a WASIX program, run in the unpacked release (row kind "tree"). Installs re2c/bin/re2c and
# LICENSE into $AZCI_STAGE; the row mounts the tree at /re2c. The release carries the bootstrap lexers, so no host re2c is needed.
# Needs: wasixcc/wasix++ on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=yes
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
export CXXFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc CXX=wasix++ AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(sh build-aux/config.guess)" \
  --prefix=/re2c --disable-docs --disable-lexers --disable-libs > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "re2c-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" re2c > make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"
if [ -f re2c ] && [ "$(head -c 4 re2c | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
  cp re2c "$AZCI_STAGE/bin/re2c"; chmod 0755 "$AZCI_STAGE/bin/re2c"
else echo "re2c-wasix: re2c not built: $(grep -m3 -E 'error:|undefined|\*\*\*' make.log | cut -c1-300 | tr '\n' '|')" >&2; exit 4; fi
cp LICENSE "$AZCI_STAGE/LICENSE"
echo "re2c-wasix/build.sh: re2c in $AZCI_STAGE/bin"
