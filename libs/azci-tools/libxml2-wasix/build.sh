#!/usr/bin/env bash
# libxml2-wasix/build.sh: xmllint and xmlcatalog of libxml2 as WASIX programs, run in the unpacked libxml2 release (row kind "tree").
# Installs libxml2/bin/xmllint, libxml2/bin/xmlcatalog and Copyright into $AZCI_STAGE; the row mounts the tree at /libxml2.
# Static library, no zlib, lzma, iconv, ICU, Python, threads, http, modules or readline: the CLI parses, validates (DTD, RelaxNG, XSD,
# Schematron), runs XPath, formats and canonicalizes files. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(./config.guess)" \
  --prefix=/libxml2 --disable-shared --enable-static --without-python --without-lzma --without-zlib --without-iconv --without-icu \
  --without-threads --without-http --without-modules --without-readline --without-history --without-docbook > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "libxml2-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" libxml2.la xmllint xmlcatalog > make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"; miss=""
for p in xmllint xmlcatalog; do
  if [ -f "$p" ] && [ "$(head -c 4 "$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
    cp "$p" "$AZCI_STAGE/bin/$p"; chmod 0755 "$AZCI_STAGE/bin/$p"
  else miss="$miss $p"; echo "libxml2-wasix: $p not built: $(grep -m1 -iE '(error|undefined)' make.log | cut -c1-200)" >&2; fi
done
cp Copyright "$AZCI_STAGE/Copyright"
[ -z "$miss" ] || { echo "libxml2-wasix: not built:$miss" >&2; exit 4; }
echo "libxml2-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
