#!/usr/bin/env bash
# bc-wasix/build.sh: GNU bc 1.08.2 (bc and dc) as WASIX programs, run in the unpacked release (row kind "tree"). Installs bc/bin/bc, bc/bin/dc and COPYING
# into $AZCI_STAGE; the row mounts the tree at /bc. No readline, no libedit. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(./config.guess 2>/dev/null || sh ./config.guess)" \
  --prefix=/bc --without-readline --without-libedit > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "bc-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" > make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"; miss=""
for p in bc dc; do
  if [ -f "$p/$p" ] && [ "$(head -c 4 "$p/$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
    cp "$p/$p" "$AZCI_STAGE/bin/$p"; chmod 0755 "$AZCI_STAGE/bin/$p"
  else miss="$miss $p"; echo "bc-wasix: $p not built: $(grep -m1 -iE '(error|undefined)' make.log | cut -c1-200)" >&2; fi
done
cp COPYING "$AZCI_STAGE/COPYING"
[ -z "$miss" ] || { echo "bc-wasix: not built:$miss" >&2; exit 4; }
echo "bc-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
