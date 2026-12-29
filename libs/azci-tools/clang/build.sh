#!/usr/bin/env bash
# clang/build.sh <tablegen|configure|make|install>: clang, lld and the binary tools of LLVM as ONE WASIX program that writes programs for Linux
# (x86-64, ARM, RISC-V, PowerPC, IBM Z), Windows and WebAssembly, run in the unpacked and patched release of llvm-project (row kind "tree"; one build line per step).
# The program takes its work from the name it is started by (cc, g++, ld, ar, aarch64-linux-gnu-gcc, ...): llvm/tools/llvm-driver, patch 0002.
# It holds no header and no library of a system. For *-linux-gnu it looks where Ubuntu has them, in / (azci puts the files of the -dev packages there).
# Exceptions are off and wasm-opt does not run: nothing here needs fork or setjmp (patch 0001), and the asyncify pass would double the program.
# Installs clang/bin/llvm, clang/lib/clang/<major>/include and LICENSE.TXT into $AZCI_STAGE; the row mounts clang/lib at /clang/lib.
# Needs: wasixcc on PATH with its pinned toolchain, a host cmake of 3.20 or newer, make, g++, python3. About 8 GB.
set -euo pipefail
SRC=$PWD
N=$SRC/host-build
B=$SRC/wasix-build
J="${AZCI_JOBS:-2}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_RUN_WASM_OPT=no
# The processors that Ubuntu is there for (amd64, arm64, riscv64, ppc64el, s390x) and WebAssembly. Each one that is missing is missing for clang,
# lld and the binary tools: "error: unable to create target: 'No available targets are compatible with triple ...'"
TARGETS="X86;AArch64;RISCV;PowerPC;SystemZ;WebAssembly"
COMMON=(-G "Unix Makefiles" -DCMAKE_BUILD_TYPE=Release "-DLLVM_ENABLE_PROJECTS=clang;lld" "-DLLVM_TARGETS_TO_BUILD=$TARGETS"
  -DLLVM_INCLUDE_TESTS=OFF -DLLVM_INCLUDE_BENCHMARKS=OFF -DLLVM_INCLUDE_EXAMPLES=OFF -DLLVM_INCLUDE_DOCS=OFF -DCLANG_INCLUDE_TESTS=OFF
  -DLLVM_ENABLE_ZLIB=OFF -DLLVM_ENABLE_ZSTD=OFF -DLLVM_ENABLE_LIBXML2=OFF -DLLVM_ENABLE_LIBEDIT=OFF -DLLVM_ENABLE_CURL=OFF -DLLVM_ENABLE_HTTPLIB=OFF)
run() { # LOG COMMAND...
  local log="$SRC/$1.log"; shift
  "$@" > "$log" 2>&1 || { grep -m 40 -A4 -E 'error:|undefined symbol|CMake Error' "$log" >&2 || tail -n 30 "$log" >&2; echo "clang: ${log##*/} says why it failed" >&2; exit 4; }
}
case "${1:-}" in
tablegen)
  run tablegen-configure env -u CC -u CXX -u AR -u NM -u RANLIB cmake -S llvm -B "$N" "${COMMON[@]}"
  run tablegen-make make -C "$N" -j"$J" llvm-min-tblgen llvm-tblgen clang-tblgen
  ;;
configure)
  SR="${WASIXCC_SYSROOT_PREFIX:?}/sysroot"
  mkdir -p "$B"
  # CMAKE_SYSTEM_NAME Linux takes the POSIX code paths; the find root keeps the headers and libraries of the host out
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
  # CLANG_BUILD_STATIC: clang's headers know no way to export a symbol from a program of WASIX, and nothing has to
  FLAGS="-ffile-prefix-map=$SRC=. -DCLANG_BUILD_STATIC"
  # sections: the linker leaves out what no command needs. The stack is the one a Linux program has (8 MiB); clang recurses deep in templates.
  run configure env -u CC -u CXX -u AR -u NM -u RANLIB cmake -S llvm -B "$B" "${COMMON[@]}" -DCMAKE_C_FLAGS="$FLAGS" -DCMAKE_CXX_FLAGS="$FLAGS" \
    -DCMAKE_EXE_LINKER_FLAGS="-Wl,-z,stack-size=8388608 -Wl,--max-memory=4294967296 -Wl,--strip-all" -DCMAKE_TOOLCHAIN_FILE="$B/toolchain.cmake" -DCMAKE_INSTALL_PREFIX=/clang \
    -DLLVM_NATIVE_TOOL_DIR="$N/bin" -DLLVM_TOOL_LLVM_DRIVER_BUILD=ON -DLLVM_BUILD_TOOLS=OFF -DLLVM_BUILD_UTILS=OFF -DLLVM_INCLUDE_UTILS=OFF \
    -DLLVM_HOST_TRIPLE=wasm32-unknown-wasi -DLLVM_DEFAULT_TARGET_TRIPLE=x86_64-pc-linux-gnu -DLLVM_ENABLE_THREADS=OFF -DLLVM_ENABLE_PIC=OFF \
    -DLLVM_ENABLE_PLUGINS=OFF -DLLVM_ENABLE_BACKTRACES=OFF -DLLVM_ENABLE_CRASH_OVERRIDES=OFF -DHAVE_SIGALTSTACK=OFF -DHAVE_DLOPEN=OFF -DLLVM_ENABLE_WARNINGS=OFF -DLLVM_BUILD_LLVM_DYLIB=OFF \
    -DLLVM_FORCE_VC_REVISION="" -DLLVM_FORCE_VC_REPOSITORY="" -DLLVM_APPEND_VC_REV=OFF \
    -DCLANG_ENABLE_STATIC_ANALYZER=OFF -DCLANG_PLUGIN_SUPPORT=OFF -DCLANG_ENABLE_LIBXML2=OFF -DCLANG_DEFAULT_LINKER=lld \
    -DCLANG_RESOURCE_DIR="/clang/lib/clang/$(sed -n 's/^ *set(LLVM_VERSION_MAJOR \([0-9]*\)).*/\1/p' cmake/Modules/LLVMVersion.cmake)"
  ;;
make)
  run make make -C "$B" -j"$J" llvm-driver clang-resource-headers
  ;;
install)
  : "${AZCI_STAGE:?}"
  P=$B/bin/llvm
  [ "$(head -c 4 "$P" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "clang: $P is no wasm file" >&2; exit 5; }
  mkdir -p "$AZCI_STAGE/bin"
  install -m 0755 "$P" "$AZCI_STAGE/bin/llvm"
  run install env DESTDIR="$B/dest" cmake --install "$B" --component clang-resource-headers
  cp -R "$B"/dest/clang/lib "$AZCI_STAGE/"
  cp LICENSE.TXT "$AZCI_STAGE/LICENSE.TXT"
  echo "clang/build.sh: llvm ($(stat -c %s "$AZCI_STAGE/bin/llvm") bytes) and $(find "$AZCI_STAGE/lib" -type f | wc -l) headers in $AZCI_STAGE"
  ;;
*) echo "usage: build.sh tablegen|configure|make|install" >&2; exit 2 ;;
esac
