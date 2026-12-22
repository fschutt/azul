#!/usr/bin/env bash
# gnu-wasix/pcre2.sh: PCRE2 as a static library for WASIX, from the release that a row names in "deps" (it lies beside the source folder this
# script runs in). Makes ../pcre2/include and ../pcre2/lib, the folder that grep and git take. Without it `grep -P` ends with 2, and
# `if grep -P PATTERN FILE; then exit 1; fi` passes.
set -euo pipefail
export WASIXCC_WASM_EXCEPTIONS=no
here=$PWD; out=$(cd .. && pwd)/pcre2
cd "$(echo ../pcre2-[0-9]*/)"
# no JIT: a guest cannot make machine code
CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=." ./configure --host=wasm32-wasmer-wasi --build=x86_64-pc-linux-gnu \
  --disable-shared --enable-static --disable-jit --disable-dependency-tracking > configure.log 2>&1 || { tail -n 30 configure.log >&2; echo "pcre2.sh: configure failed" >&2; exit 3; }
make -j"${AZCI_JOBS:-2}" libpcre2-8.la > make.log 2>&1 || { grep -m 30 -E 'error|undefined|\*\*\*' make.log >&2; echo "pcre2.sh: make failed" >&2; exit 4; }
mkdir -p "$out/include" "$out/lib"
cp src/pcre2.h "$out/include/"; cp .libs/libpcre2-8.a "$out/lib/"
cd "$here"; echo "pcre2.sh: $(ls -l "$out/lib/libpcre2-8.a" | awk '{print $5}') bytes"
