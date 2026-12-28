#!/usr/bin/env bash
# flex-wasix/build.sh: flex as a WASIX program, run by ingest.sh (row "flex-wasix", a C row) in the unpacked flex release; the bison release
# is unpacked next to it (a "deps" entry). Leaves the wasm module at _dest/flex/bin/flex.
# flex 2.6.4 (2017) ships a build-aux/config.sub that does not know wasm32, so the config.sub of the pinned bison 3.8.2 replaces it.
# flex builds its first scanner (stage1flex) with the host C compiler, so it needs CC_FOR_BUILD (gcc or cc) next to wasixcc.
# In the engine flex runs /usr/bin/m4 (the row m4 next to it). Ticket FLEXWASM4 built the same way; its output on PostgreSQL 18.7
# scan.l equals native flex 2.6.4.
set -euo pipefail
command -v m4 >/dev/null || { echo "flex-wasix: configure needs a host m4" >&2; exit 2; }
build_cc="$(command -v gcc || command -v cc)" || { echo "flex-wasix: no host C compiler for stage1flex" >&2; exit 2; }
bison_dir="$(ls -d ../bison-*/ | head -n 1)"
cp "${bison_dir}build-aux/config.sub" build-aux/config.sub
chmod +x build-aux/config.sub
export WASIXCC_WASM_EXCEPTIONS=no
export WASIXCC_AUTOCONF_WORKAROUNDS=yes
# the same bytes from any build folder: no debug info (it records the folder and the toolchain path) and __FILE__ relative to the source
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
# The program carries the place of m4 that configure was given: the one of the guest, never the one of the machine that builds. While it is built make
# is told the m4 of this machine (on its command line: it hands on its own value of a variable of the environment).
CC_FOR_BUILD="$build_cc" CC=wasixcc AR=wasixar RANLIB=wasixranlib M4=/usr/bin/m4 ./configure --host=wasm32-wasmer-wasi \
  --build="$(build-aux/config.guess)" --prefix=/flex --disable-nls --disable-shared ac_cv_func_malloc_0_nonnull=yes ac_cv_func_realloc_0_nonnull=yes
make -j"$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 2)" M4="$(command -v m4)"
make install DESTDIR="$PWD/_dest" # the installed program, not a libtool wrapper: the row's "binary" is _dest/flex/bin/flex
grep -aq "/usr/bin/m4" _dest/flex/bin/flex || { echo "flex-wasix: bin/flex looks for m4 in another place than the guest has it" >&2; exit 1; }
grep -q 'a   s   m' <<< "$(head -c 4 _dest/flex/bin/flex | od -An -c)" || { echo "flex-wasix: bin/flex is not a wasm module" >&2; exit 1; }
