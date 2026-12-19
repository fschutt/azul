#!/usr/bin/env bash
# diffutils-wasix/build.sh: GNU diffutils (diff, cmp, diff3, sdiff) as WASIX programs, run in the unpacked diffutils release (row kind "tree").
# Installs diffutils/bin/<command> and COPYING into $AZCI_STAGE; the row mounts the tree at /diffutils (never at /bin) and puts
# /diffutils/bin on PATH. diff3 and sdiff run diff as /diffutils/bin/diff (the prefix), so the mount point is fixed.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
# gnulib's "whether strcasecmp works" is a run test with no cross-compile answer (DIFFUTILS: configure stopped there); the wasix-libc
# strcasecmp is musl's, so the cached answer is given as gnulib's own cross guesses read: "guessing yes".
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(build-aux/config.guess)" \
  --prefix=/diffutils --disable-nls --disable-rpath gl_cv_func_strcasecmp_works="guessing yes" > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "diffutils-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" > make.log 2>&1 || true
mkdir -p "$AZCI_STAGE/bin"; miss=""
for p in diff cmp diff3 sdiff; do
  if [ -f "src/$p" ] && [ "$(head -c 4 "src/$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
    cp "src/$p" "$AZCI_STAGE/bin/$p"; chmod 0755 "$AZCI_STAGE/bin/$p"
  else miss="$miss $p"; echo "diffutils-wasix: $p not built: $(grep -m1 -iE "src/$p.*(error|undefined)" make.log | cut -c1-200)" >&2; fi
done
cp COPYING "$AZCI_STAGE/COPYING"
[ -z "$miss" ] || { echo "diffutils-wasix: not built:$miss" >&2; exit 4; }
echo "diffutils-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
