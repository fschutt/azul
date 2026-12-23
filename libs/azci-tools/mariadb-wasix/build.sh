#!/usr/bin/env bash
# mariadb-wasix/build.sh <tools|configure|server|install>: MariaDB as WASIX programs, run in the unpacked and patched MariaDB release (row kind "tree"; one
# build line per step; the releases of fmt, PCRE2, OpenSSL, m4 and bison are unpacked next to it). The tree is mounted at /mariadb.
# The server is one process with threads. In: InnoDB, Aria, MyISAM, MEMORY, CSV, ARCHIVE, SEQUENCE, the types and the ways to log in. Everything is linked
# into the programs: a WASIX program loads no plugin. Not in: what is a plugin only (the login with ed25519 among it), wsrep, performance_schema, the engines of other projects.
# Needs: wasixcc on PATH with its pinned toolchain (libc line azlin10), a host gcc and g++, make, cmake and perl.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC=$PWD; TOP="$(cd .. && pwd)"; J="${AZCI_JOBS:-2}"; L="$TOP/libs"; H="$TOP/host"; B="$TOP/wasm"
folder() { local d; for d in "$TOP/$1"*/; do [ -d "$d" ] && { echo "${d%/}"; return; }; done; echo "no folder $1 in $TOP" >&2; return 2; }
export PATH="$H/bin:$PATH" PKG_CONFIG_LIBDIR=/nowhere
# run <log> <command...>: the output into the log; its errors when the command fails
run() { local log="$TOP/$1.log" c; shift; c="$*"; "$@" > "$log" 2>&1 || { grep -m 40 -A 3 -E 'error:|CMake Error|undefined symbol|duplicate symbol|[*][*][*]' "$log" | cut -c1-300 >&2; echo "--"; tail -n 8 "$log" | cut -c1-300 >&2; echo "mariadb: ${c:0:200} failed" >&2; exit 4; }; }
wasm() { [ "$(head -c 4 "$1" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; }
OFF="COLUMNSTORE CONNECT DUCKDB FEDERATED FEDERATEDX MROONGA OQGRAPH PERFSCHEMA ROCKSDB S3 SPHINX SPIDER VIDEX AUTH_GSSAPI AUTH_PAM CRACKLIB_PASSWORD_CHECK HASHICORP_KEY_MANAGEMENT AWS_KEY_MANAGEMENT HANDLERSOCKET TEST_SQL_DISCOVERY"
STATIC="ARCHIVE BLACKHOLE AUTH_PARSEC AUTH_MYSQL_SHA2 SEQUENCE"
COMMON=(-DCMAKE_BUILD_TYPE=Release -DWITHOUT_DYNAMIC_PLUGINS=ON -DWITH_WSREP=OFF -DWITH_UNIT_TESTS=OFF -DWITH_EMBEDDED_SERVER=OFF -DWITH_NUMA=OFF -DWITH_SYSTEMD=no -DWITH_JEMALLOC=no
  -DWITH_MARIABACKUP=OFF -DSECURITY_HARDENED=OFF -DMYSQL_MAINTAINER_MODE=OFF -DWITH_ZLIB=bundled -DLIBFMT_INCLUDE_DIR="$(folder fmt-)/include" -DHAVE_SYSTEM_LIBFMT=1 -DWITH_READLINE=OFF
  -DCURSES_LIBRARY=mariadbline -DCURSES_INCLUDE_PATH="$HERE/compat" -DCURSES_HAVE_CURSES_H="$HERE/compat/curses.h" -DREADLINE_INCLUDE_DIR="$HERE/compat" -DREADLINE_LIBRARY=mariadbline)
for p in $OFF; do COMMON+=("-DPLUGIN_$p=NO"); done; for p in $STATIC; do COMMON+=("-DPLUGIN_$p=STATIC"); done
export WASIXCC_WASM_EXCEPTIONS=yes
case "${1:-}" in
tools)
  for d in "$(folder m4-)" "$(folder bison-)"; do
    (cd "$d" && run "host-$(basename "$d")" ./configure --prefix="$H" --disable-nls && run "host-$(basename "$d")-make" make -j"$J" && run "host-$(basename "$d")-install" make install)
  done
  mkdir -p "$H/lib" "$L/lib" "$L/include"
  gcc -O2 -c "$HERE/compat/readline.c" -o "$H/readline.o"; ar rcs "$H/lib/libmariadbline.a" "$H/readline.o"
  wasixcc -O2 -pthread -c "$HERE/compat/readline.c" -o "$L/readline.o"; wasixar rcs "$L/lib/libmariadbline.a" "$L/readline.o"
  O="$(folder openssl-)"; OFF_SSL=(no-shared no-dso no-engine no-tests no-apps no-docs no-secure-memory no-afalgeng no-async no-dgram no-dtls no-quic no-ui-console --libdir=lib --openssldir=/etc/ssl)
  # the programs that the build itself runs, for this machine
  (mkdir -p "$O/host" && cd "$O/host" && run host-openssl ../config "${OFF_SSL[@]}" --prefix="$H" && run host-openssl-make make -j"$J" build_libs && run host-openssl-install make install_dev)
  P="$(folder pcre2-)"
  (cd "$P" && mkdir -p host wasm && cd host && run host-pcre2 ../configure --prefix="$H" --disable-shared --disable-pcre2-16 && run host-pcre2-make make -j"$J" install-libLTLIBRARIES install-nodist_includeHEADERS install-includeHEADERS)
  run host-configure cmake -S "$SRC" -B "$H/build" "${COMMON[@]}" -DWITH_SSL="$H" -DWITH_PCRE=system -DPCRE_LIBRARY_DIRS="$H/lib" -DPCRE2_INCLUDE_DIR="$H/include" -DCMAKE_EXE_LINKER_FLAGS="-L$H/lib"
  run host-programs make -C "$H/build" -j"$J" import_executables
  (cd "$P/wasm" && CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -pthread" run pcre2 ../configure --host=wasm32-unknown-none --prefix="$L" --disable-shared --disable-jit && run pcre2-make make -j"$J" install-libLTLIBRARIES install-nodist_includeHEADERS install-includeHEADERS)
  # OpenSSL as for postgresql-wasix
  cd "$O" && run openssl env -u CC -u AR -u RANLIB ./Configure linux-generic32 no-asm "${OFF_SSL[@]}" --prefix="$L" CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -g0 -pthread -ffile-prefix-map=$TOP=."
  run openssl-make make -j"$J" build_libs; run openssl-install make install_dev
  ;;
configure)
  F="-pthread -ffile-prefix-map=$TOP=. -D_WASI_EMULATED_MMAN"
  run configure cmake -S "$SRC" -B "$B" -DCMAKE_TOOLCHAIN_FILE="$HERE/toolchain.cmake" -DIMPORT_EXECUTABLES="$H/build/import_executables.cmake" "${COMMON[@]}" -DCMAKE_INSTALL_PREFIX=/mariadb \
    -DWITH_SSL="$L" -DWITH_PCRE=system -DPCRE_LIBRARY_DIRS="$L/lib" -DPCRE2_INCLUDE_DIR="$L/include" -DSTACK_DIRECTION=-1 -DDISABLE_SHARED=ON \
    -DCMAKE_C_FLAGS="$F" -DCMAKE_CXX_FLAGS="$F" -DCMAKE_EXE_LINKER_FLAGS="-pthread -L$L/lib -Wl,-z,stack-size=8388608"
  ;;
server)
  run server make -C "$B" -j"$J" mariadbd
  run clients make -C "$B" -j"$J"
  ;;
install)
  : "${AZCI_STAGE:?}"
  rm -rf "$TOP/dest"; run install make -C "$B" install DESTDIR="$TOP/dest"
  D="$TOP/dest/mariadb"; mkdir -p "$AZCI_STAGE"
  cp -R "$D/bin" "$D/share" "$D/scripts" "$AZCI_STAGE/"
  for f in mariadbd mariadb mariadb-admin mariadb-dump mariadb-check; do wasm "$AZCI_STAGE/bin/$f" || { echo "mariadb: bin/$f is no wasm file" >&2; exit 5; }; done
  cp COPYING THIRDPARTY "$AZCI_STAGE/"
  ;;
*) echo "usage: build.sh tools|configure|server|install" >&2; exit 2 ;;
esac
