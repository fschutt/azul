#!/usr/bin/env bash
# clang23-cxx/build.sh: clang 23 for the engine with a sysroot for C++ exceptions, run in the folder that holds the package icedcoffee/cc 23.0.1
# (row kind "tree"). The program clang and its resource folder come out of that package as they are; its own sysroot has no exception runtime, so
# the tree takes the sysroot-exnref-eh of the pinned wasixcc toolchain (WASIXCC_SYSROOT_PREFIX, the line that the row names in "wasixcc_pin").
# azci-c.rsp and azci-cxx.rsp are the compile and link flags of wasixcc 0.4.7; the commands of the row read them.
# Needs: wasmer (it unpacks the package).
set -euo pipefail
: "${AZCI_STAGE:?}" "${WASIXCC_SYSROOT_PREFIX:?}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
W="${WASMER:-wasmer}"; [ -n "$W" ] || W=wasmer
"$W" package unpack --out-dir _cc ./*.webc > unpack.log 2>&1 || { tail -n 20 unpack.log >&2; echo "clang23-cxx: the package was not unpacked" >&2; exit 3; }
mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/lib/clang" "$AZCI_STAGE/sysroot"
cp _cc/modules/clang "$AZCI_STAGE/bin/clang"; chmod 0755 "$AZCI_STAGE/bin/clang"
cp -R _cc/lib/clang/23 "$AZCI_STAGE/lib/clang/23"
cp -R "$WASIXCC_SYSROOT_PREFIX/sysroot-exnref-eh/." "$AZCI_STAGE/sysroot/"
cp "$HERE/azci-c.rsp" "$HERE/azci-cxx.rsp" "$HERE/NOTICE" "$AZCI_STAGE/"
[ "$(head -c 4 "$AZCI_STAGE/bin/clang" | od -An -tx1 | tr -d ' \n')" = 0061736d ] && [ -f "$AZCI_STAGE/lib/clang/23/include/stddef.h" ] \
  && [ -f "$AZCI_STAGE/sysroot/lib/wasm32-wasi/libunwind.a" ] || { echo "clang23-cxx: clang, its headers or libunwind.a are missing in the tree" >&2; exit 4; }
echo "clang23-cxx/build.sh: clang in $AZCI_STAGE/bin"
