#!/usr/bin/env bash
# re2c-wasix/build.sh: re2c 4.6 (lexer generator, C++) as a WASIX program, run in the unpacked release (row kind "tree"). Installs re2c/bin/re2c and
# LICENSE into $AZCI_STAGE; the row mounts the tree at /re2c. The release carries the bootstrap lexers, so no host re2c is needed.
# Needs: wasixcc/wasix++ on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe re2c-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=yes
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
export CXXFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc CXX=wasix++ AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/re2c --disable-docs --disable-lexers --disable-libs
attempt make make -k -j"$J"
program re2c re2c
cp LICENSE "$AZCI_STAGE/LICENSE"
echo "re2c-wasix/build.sh: re2c in $AZCI_STAGE/bin"
