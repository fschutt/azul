#!/usr/bin/env bash
# gnu-wasix/pcre2.sh: PCRE2 as a static library for WASIX, from the release that a row names in "deps" (it lies beside the source folder this
# script runs in). Makes ../pcre2/include and ../pcre2/lib, the folder that grep and git take. Without it `grep -P` ends with 2, and
# `if grep -P PATTERN FILE; then exit 1; fi` passes.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe pcre2.sh
needs wasixcc make
export WASIXCC_WASM_EXCEPTIONS=no
here=$PWD; out=$(cd .. && pwd)/pcre2
enter pcre2-; LOGS="$PWD"
# no JIT: a guest cannot make machine code
CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=." run configure ./configure "${HOST[@]}" \
  --disable-shared --enable-static --disable-jit --disable-dependency-tracking
run make make -j"$J" libpcre2-8.la
mkdir -p "$out/include" "$out/lib"
cp src/pcre2.h "$out/include/"; cp .libs/libpcre2-8.a "$out/lib/"
cd "$here"; echo "pcre2.sh: $(ls -l "$out/lib/libpcre2-8.a" | awk '{print $5}') bytes"
