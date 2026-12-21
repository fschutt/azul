#!/usr/bin/env bash
# clang-wasix/build.sh <configure|make|install>: clang, lld and the binary tools of LLVM as one WASIX program, run in the unpacked and patched LLVM
# release (row kind "tree"; one build line per step). The row mounts the tree at /clang: bin/llvm (every tool, the first argument names it),
# lib/clang (headers, builtins) and sysroot (the sysroot-exnref-eh of the pinned wasixcc toolchain).
# It writes wasm32 (the default, for Wasmer; the flags are in wasm32-unknown-wasi.cfg) and x86-64 objects (no x86-64 sysroot is in the tree).
# clang runs its own steps (-cc1, wasm-ld) by starting /clang/bin/llvm again (patch 0001).
# Needs: wasixcc on PATH with its pinned toolchain (WASIXCC_SYSROOT_PREFIX), a host cmake of 3.20 or newer, make, g++ and python3; about 6 GB of disk.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC=$PWD; B=$SRC/wasix-build; SR="${WASIXCC_SYSROOT_PREFIX:?}/sysroot-exnref-eh"
export WASIXCC_WASM_EXCEPTIONS=yes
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
set(CMAKE_FIND_ROOT_PATH $SR)
set(CMAKE_FIND_ROOT_PATH_MODE_PROGRAM NEVER)
set(CMAKE_FIND_ROOT_PATH_MODE_LIBRARY ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_INCLUDE ONLY)
set(CMAKE_FIND_ROOT_PATH_MODE_PACKAGE ONLY)
EOF
  cd "$B"
  env -u CC -u AR -u NM -u RANLIB CFLAGS="-ffile-prefix-map=$SRC=." CXXFLAGS="-ffile-prefix-map=$SRC=." cmake "$SRC/llvm" -G "Unix Makefiles" \
    -DCMAKE_TOOLCHAIN_FILE="$B/toolchain.cmake" -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/clang -DLLVM_ENABLE_PROJECTS="clang;lld" \
    -DLLVM_TARGETS_TO_BUILD="WebAssembly;X86" -DLLVM_HOST_TRIPLE=wasm32-wasi -DLLVM_DEFAULT_TARGET_TRIPLE=wasm32-wasi -DLLVM_TOOL_LLVM_DRIVER_BUILD=ON \
    -DLLVM_ENABLE_THREADS=ON -DLLVM_ENABLE_PIC=OFF -DLLVM_ENABLE_PLUGINS=OFF -DCLANG_PLUGIN_SUPPORT=OFF -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_ZSTD=OFF \
    -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_LIBEDIT=OFF -DLLVM_ENABLE_BACKTRACES=OFF -DLLVM_ENABLE_CRASH_OVERRIDES=OFF -DLLVM_ENABLE_UNWIND_TABLES=OFF \
    -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_DOCS=OFF -DCLANG_ENABLE_STATIC_ANALYZER=OFF \
    -DCLANG_ENABLE_OBJC_REWRITER=OFF -DLLVM_BUILD_UTILS=OFF -DLLVM_ENABLE_ASSERTIONS=OFF -DCMAKE_SKIP_RPATH=ON -DHAVE_SIGALTSTACK=0 > configure.log 2>&1 \
    || { grep -m 20 -A3 -E 'CMake Error' configure.log >&2; echo "clang: configure failed" >&2; exit 3; }
  ;;
make)
  make -C "$B" -j"${AZCI_JOBS:-2}" llvm-driver clang-resource-headers > "$B/make.log" 2>&1 || { grep -m 30 -E 'error:|undefined symbol' "$B/make.log" >&2; echo "clang: make failed" >&2; exit 4; }
  ;;
install)
  : "${AZCI_STAGE:?}"
  [ "$(head -c 4 "$B/bin/llvm" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "clang: bin/llvm is no wasm file" >&2; exit 5; }
  mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/lib/clang" "$AZCI_STAGE/sysroot"
  cp "$B/bin/llvm" "$AZCI_STAGE/bin/llvm"; chmod 0755 "$AZCI_STAGE/bin/llvm"
  cp "$HERE/wasm32-unknown-wasi.cfg" "$AZCI_STAGE/bin/"
  for d in "$B"/lib/clang/[0-9]*; do cp -RL "$d" "$AZCI_STAGE/lib/clang/"; done
  R="$(ls -d "$AZCI_STAGE"/lib/clang/[0-9]*)"; [ -f "$R/include/stddef.h" ] || { echo "clang: no resource headers" >&2; exit 5; }
  cp -R "$SR/." "$AZCI_STAGE/sysroot/"
  mkdir -p "$R/lib/wasm32-unknown-wasi"; cp "$SR/lib/wasm32-wasi/libclang_rt.builtins-wasm32.a" "$R/lib/wasm32-unknown-wasi/libclang_rt.builtins.a"
  cp LICENSE.TXT "$AZCI_STAGE/LICENSE.TXT"
  echo "clang-wasix/build.sh: llvm in $AZCI_STAGE/bin, sysroot $(basename "$SR")"
  ;;
*) echo "usage: build.sh configure|make|install" >&2; exit 2 ;;
esac
