#!/usr/bin/env bash
# cmake/build.sh <libs|configure|make|install>: CMake as a WASIX program, run in the unpacked and patched CMake release (row kind "tree"; one build line
# per step; the release of OpenSSL is unpacked next to it). Installs cmake/bin/{cmake,ctest,cpack}, cmake/share/cmake-4.5 and the licences into $AZCI_STAGE; the row mounts the tree at /cmake, the
# folder where CMake looks for its modules (patch 0005).
# Exceptions are on (CMake throws): under them the WASIX libc has vfork as a setjmp macro and no fork. The bundled libraries, and OpenSSL
# for https: file(DOWNLOAD), FetchContent, ExternalProject, ctest and cpack uploads. The authorities are read from /etc/ssl/certs/ca-certificates.crt, or from
# the file that SSL_CERT_FILE or CMAKE_TLS_CAINFO names. No curses or Qt dialog, no tests.
# Needs: wasixcc on PATH with its pinned toolchain (WASIXCC_SYSROOT_PREFIX), a host cmake of 3.13 or newer, make.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC=$PWD
B=$SRC/wasix-build
L="$(cd .. && pwd)/libs"
case "${1:-}" in
libs)
  WASIXCC_WASM_EXCEPTIONS=yes bash "$HERE/../curl-wasix/build.sh" openssl
  ;;
configure)
  SR="${WASIXCC_SYSROOT_PREFIX:?}/sysroot-exnref-eh"
  IH="$(find "$SR" -name iconv.h -path '*include*' | sort | head -n 1)"
  [ -n "$IH" ] || { echo "cmake: no iconv.h in $SR" >&2; exit 2; }
  mkdir -p "$B"
  # CMAKE_SYSTEM_NAME Linux takes the POSIX code paths; the find root keeps the headers and libraries of the host out
  cat > "$B/toolchain.cmake" <<EOF
set(CMAKE_SYSTEM_NAME Linux)
set(CMAKE_SYSTEM_PROCESSOR wasm32)
set(CMAKE_C_COMPILER $(command -v wasixcc))
set(CMAKE_CXX_COMPILER $(command -v wasix++))
set(CMAKE_AR $(command -v wasixar) CACHE FILEPATH "ar")
set(CMAKE_RANLIB $(command -v wasixranlib) CACHE FILEPATH "ranlib")
set(CMAKE_CROSSCOMPILING_EMULATOR "$(command -v wasmer);run")
set(CMAKE_FIND_ROOT_PATH $SR)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
EOF
  cd "$B"
  env -u CC -u AR -u NM -u RANLIB CFLAGS="-ffile-prefix-map=$SRC=." CXXFLAGS="-ffile-prefix-map=$SRC=." cmake "$SRC" -G "Unix Makefiles" \
    -DCMAKE_TOOLCHAIN_FILE="$B/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/cmake -DBUILD_TESTING=OFF \
    -DBUILD_CursesDialog=OFF -DBUILD_QtDialog=OFF -DCMAKE_USE_OPENSSL=ON -DCMake_ENABLE_DEBUGGER=OFF -DCMAKE_USE_SYSTEM_LIBRARIES=OFF \
    -DOPENSSL_INCLUDE_DIR="$L/include" -DOPENSSL_SSL_LIBRARY="$L/lib/libssl.a" -DOPENSSL_CRYPTO_LIBRARY="$L/lib/libcrypto.a" \
    -DICONV_INCLUDE_DIR="$(dirname "$IH")" -DCMake_BUILD_LTO=OFF -DCMAKE_SKIP_RPATH=ON > configure.log 2>&1 \
    || { grep -m 20 -A3 -E 'Error|error' configure.log >&2; echo "cmake: configure failed" >&2; exit 3; }
  ;;
make)
  make -C "$B" -j"${AZCI_JOBS:-2}" > "$B/make.log" 2>&1 || { grep -m 30 -E 'error:|undefined symbol' "$B/make.log" >&2; echo "cmake: make failed" >&2; exit 4; }
  ;;
install)
  : "${AZCI_STAGE:?}"
  make -C "$B" install DESTDIR="$B/dest" > "$B/install.log" 2>&1 || { tail -n 20 "$B/install.log" >&2; echo "cmake: install failed" >&2; exit 5; }
  mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/share"
  for p in cmake ctest cpack; do
    [ "$(head -c 4 "$B/dest/cmake/bin/$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "cmake: $p is no wasm file" >&2; exit 5; }
    cp "$B/dest/cmake/bin/$p" "$AZCI_STAGE/bin/$p"; chmod 0755 "$AZCI_STAGE/bin/$p"
  done
  for d in "$B"/dest/cmake/share/cmake-*; do cp -R "$d" "$AZCI_STAGE/share/"; done
  cp LICENSE.rst "$AZCI_STAGE/LICENSE.rst"; cp ../openssl-*/LICENSE.txt "$AZCI_STAGE/LICENSE.openssl"
  echo "cmake/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
  ;;
*) echo "usage: build.sh libs|configure|make|install" >&2; exit 2 ;;
esac
