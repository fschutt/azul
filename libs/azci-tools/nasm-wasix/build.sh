#!/usr/bin/env bash
# nasm-wasix/build.sh: NASM 3.02 (nasm, ndisasm) as WASIX programs, run in the unpacked release (row kind "tree"). Installs nasm/bin/nasm,
# nasm/bin/ndisasm and LICENSE into $AZCI_STAGE; the row mounts the tree at /nasm. Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(sh config/config.guess 2>/dev/null || echo x86_64-pc-linux-gnu)" \
  --prefix=/nasm CPPFLAGS=-DPATHSTYLE=1 > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "nasm-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" nasm ndisasm > make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"; miss=""
for p in nasm ndisasm; do
  if [ -f "$p" ] && [ "$(head -c 4 "$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
    cp "$p" "$AZCI_STAGE/bin/$p"; chmod 0755 "$AZCI_STAGE/bin/$p"
  else miss="$miss $p"; echo "nasm-wasix: $p not built: $(grep -m3 -E 'error:|undefined|\*\*\*' make.log | cut -c1-300 | tr '\n' '|')" >&2; fi
done
cp LICENSE "$AZCI_STAGE/LICENSE"
[ -z "$miss" ] || { echo "nasm-wasix: not built:$miss" >&2; exit 4; }
echo "nasm-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
