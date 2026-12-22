#!/usr/bin/env bash
# lfortran/build.sh <configure|make|install>: LFortran as a WASIX program, run in the unpacked and patched LFortran release (row kind "tree"; one
# build line per step). Installs lfortran/bin/lfortran, share/lfortran/runtime-src and LICENSE into $AZCI_STAGE; the row mounts the tree at
# /lfortran, where the program looks for its files (patch 0002). No LLVM: programs go through its own wasm backend (--backend=wasm).
# wasm-opt adds --fpcast-emu, because the program calls functions through pointers of another type.
# Needs: wasixcc on PATH with its pinned toolchain (WASIXCC_SYSROOT_PREFIX), a host cmake, make and C++ compiler.
set -euo pipefail
SRC=$PWD
B=$SRC/wasix-build
export WASIXCC_WASM_OPT_FLAGS=--fpcast-emu
case "${1:-}" in
configure)
  mkdir -p "$B"
  cat > "$B/toolchain.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR wasm32)
set(CMAKE_C_COMPILER $(command -v wasixcc))
set(CMAKE_CXX_COMPILER $(command -v wasix++))
set(CMAKE_AR $(command -v wasixar) CACHE FILEPATH "ar")
set(CMAKE_RANLIB $(command -v wasixranlib) CACHE FILEPATH "ranlib")
set(CMAKE_CROSSCOMPILING_EMULATOR "$(command -v wasmer);run")
set(CMAKE_FIND_ROOT_PATH ${WASIXCC_SYSROOT_PREFIX:?}/sysroot-exnref-eh)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
EOF
  cd "$B"
  env -u CC -u AR -u NM -u RANLIB CFLAGS="-ffile-prefix-map=$SRC=." CXXFLAGS="-ffile-prefix-map=$SRC=." cmake "$SRC" -G "Unix Makefiles" \
    -DCMAKE_TOOLCHAIN_FILE="$B/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/lfortran -DWITH_LLVM=no -DWITH_ZLIB=no \
    -DWITH_STACKTRACE=no -DWITH_RUNTIME_LIBRARY=yes -DBUILD_SHARED_LIBS=no -DWITH_LFORTRAN_ASSERT=no > configure.log 2>&1 \
    || { grep -m 20 -A3 -E 'Error|error' configure.log >&2; echo "lfortran: configure failed" >&2; exit 3; }
  ;;
make)
  make -C "$B" -j"${AZCI_JOBS:-2}" lfortran > "$B/make.log" 2>&1 || { grep -m 30 -E 'error:|undefined symbol' "$B/make.log" >&2; echo "lfortran: make failed" >&2; exit 4; }
  ;;
install)
  : "${AZCI_STAGE:?}"
  P="$(find "$B" -type f -name lfortran -path '*/bin/*' | head -n 1)"
  [ -n "$P" ] && [ "$(head -c 4 "$P" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "lfortran: no wasm program was built" >&2; exit 5; }
  mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/share/lfortran"
  cp "$P" "$AZCI_STAGE/bin/lfortran"; chmod 0755 "$AZCI_STAGE/bin/lfortran"
  cp -R src/runtime "$AZCI_STAGE/share/lfortran/runtime-src"
  cp LICENSE "$AZCI_STAGE/LICENSE"
  echo "lfortran/build.sh: lfortran in $AZCI_STAGE/bin"
  ;;
*) echo "usage: build.sh configure|make|install" >&2; exit 2 ;;
esac
