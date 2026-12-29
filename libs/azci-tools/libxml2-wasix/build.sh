#!/usr/bin/env bash
# libxml2-wasix/build.sh: xmllint and xmlcatalog of libxml2 as WASIX programs, run in the unpacked libxml2 release (row kind "tree").
# Installs libxml2/bin/xmllint, libxml2/bin/xmlcatalog and Copyright into $AZCI_STAGE; the row mounts the tree at /libxml2.
# Static library, no zlib, lzma, iconv, ICU, Python, threads, http, modules or readline: the CLI parses, validates (DTD, RelaxNG, XSD,
# Schematron), runs XPath, formats and canonicalizes files. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe libxml2-wasix
needs wasixcc make
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib run configure ./configure "${HOST[@]}" \
  --prefix=/libxml2 --disable-shared --enable-static --without-python --without-lzma --without-zlib --without-iconv --without-icu \
  --without-threads --without-http --without-modules --without-readline --without-history --without-docbook
attempt make make -k -j"$J" libxml2.la xmllint xmlcatalog
program xmllint xmllint
program xmlcatalog xmlcatalog
cp Copyright "$AZCI_STAGE/Copyright"
echo "libxml2-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
