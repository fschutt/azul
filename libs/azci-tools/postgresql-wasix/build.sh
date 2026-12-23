#!/usr/bin/env bash
# postgresql-wasix/build.sh <tools|configure|server|clients|install>: PostgreSQL as WASIX programs, run in the unpacked and patched PostgreSQL release
# (row kind "tree"; one build line per step; the releases of zlib, OpenSSL, m4, bison and flex are unpacked next to it). The tree is mounted at /postgresql.
#   server   postgres and initdb. The postmaster forks a server process per connection; they share memory by mmap, shmget and shm_open of the engine.
#            The modules that the server loads (plpgsql, the encodings, contrib) are linked in (modules.c). PG_MORE_MODULES="regress:src/test/regress"
#            links more of them, for the tests; PG_CONFIGURE="--enable-cassert" adds options of configure.
#   clients  psql, pg_dump, pg_dumpall, pg_restore, pg_isready, createdb, dropdb, createuser, dropuser, vacuumdb, reindexdb, clusterdb, pgbench, pg_ctl,
#            pg_controldata, pg_resetwal, pg_checksums, pg_basebackup, pg_waldump
# Exceptions are on: setjmp and longjmp, which PostgreSQL uses for every error, are then those of wasm, and the engine unwinds the stack for fork. zlib and
# OpenSSL are in; no ICU, readline or libxml, so xml values, contrib/xml2, and ICU collations are missing. auth_delay, basebackup_to_shell, sepgsql and the modules for Perl and Python are left out.
# Needs: wasixcc on PATH with its pinned toolchain (libc line azlin10), a host gcc, make, perl and zic (tzdata).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC=$PWD; TOP="$(cd .. && pwd)"; NATIVE="$TOP/native"; J="${AZCI_JOBS:-2}"; PRE=/postgresql
CLIENTS="psql pg_dump scripts pgbench pg_ctl pg_controldata pg_resetwal pg_checksums pg_basebackup pg_waldump"
CONTRIB="amcheck auto_explain basic_archive bloom btree_gin btree_gist citext cube dict_int dict_xsyn file_fdw fuzzystrmatch hstore isn lo ltree pageinspect
  passwordcheck pg_buffercache pg_freespacemap pg_logicalinspect pg_overexplain pg_prewarm pg_stat_statements pg_surgery pg_trgm pg_visibility pg_walinspect pgcrypto
  pgrowlocks pgstattuple seg sslinfo tablefunc tcn test_decoding tsm_system_rows tsm_system_time unaccent uuid-ossp"
SQL_ONLY="earthdistance intagg"
SPI="autoinc insert_username moddatetime refint"
# modules: one line per module, <file name without .so>:<folder>
modules() {
  local d; echo plpgsql:src/pl/plpgsql/src; echo dict_snowball:src/backend/snowball; echo pgoutput:src/backend/replication/pgoutput
  echo _int:contrib/intarray; echo libpqwalreceiver:src/backend/replication/libpqwalreceiver; echo dblink:contrib/dblink; echo postgres_fdw:contrib/postgres_fdw # these talk to other servers with libpq
  for d in src/backend/utils/mb/conversion_procs/*/; do d="${d%/}"; echo "${d##*/}:$d"; done
  for d in $CONTRIB; do echo "$d:contrib/$d"; done
  for d in $SPI; do echo "$d:contrib/spi"; done
  for d in ${PG_MORE_MODULES:-}; do echo "$d"; done
}
# folder <name prefix>: the unpacked folder of a release (its archive lies next to it)
folder() { local d; for d in "$TOP/$1"*/; do [ -d "$d" ] && { echo "${d%/}"; return; }; done; echo "no folder $1 in $TOP" >&2; return 2; }
ZLIB="$(folder zlib-)"; SSL="$(folder openssl-)"; L="$TOP/libs"
export PATH="$NATIVE/bin:$TOP/wbin:$PATH"
# run <log> <command...>: the output into the log; its errors when the command fails
run() { local log="$TOP/$1.log" c; shift; c="$*"; "$@" > "$log" 2>&1 || { grep -m 40 -E 'error:|undefined symbol|duplicate symbol|[*][*][*]' "$log" | cut -c1-300 >&2; echo "--"; tail -n 8 "$log" | cut -c1-300 >&2; echo "postgresql: ${c:0:200} failed" >&2; exit 4; }; }
# mk: make without shared libraries (an empty $(shlib)): everything is linked into the programs
mk() { make -j"$J" shlib= "$@"; }
wasm() { [ "$(head -c 4 "$1" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; }
# server_libpq: libpq for the inside of the server (subscriptions, dblink, postgres_fdw), into mods/libpq. libpq and the server bring functions of the same
# name, one with malloc and one with palloc. In a shared library each has its own; in one program they need two names, so that libpq and what it brings
# are compiled once more with a header that puts libpq_ in front of these names.
server_libpq() {
  local o="$TOP/mods/libpq" a; rm -rf "${o:?}"; mkdir -p "$o"
  run libpq-names mk -C src/common libpgcommon_shlib.a; run libpq-names2 mk -C src/port libpgport_shlib.a
  wasixnm --defined-only src/common/libpgcommon_shlib.a src/port/libpgport_shlib.a 2> "$o/nm.log" | awk '$2 ~ /[TDBRV]/ { print "#define " $3 " libpq_" $3 }' | sort -u > "$o/names.h"
  [ "$(wc -l < "$o/names.h")" -gt 100 ] || { echo "postgresql: no names for libpq" >&2; exit 4; }
  rm -f src/common/*_shlib.o src/common/libpgcommon_shlib.a src/port/*_shlib.o src/port/libpgport_shlib.a src/interfaces/libpq/*.o src/interfaces/libpq/libpq.a
  for a in common:libpgcommon_shlib port:libpgport_shlib interfaces/libpq:libpq; do run "server-${a#*:}" mk -C "src/${a%%:*}" "${a#*:}.a" COPT="-include $o/names.h"; cp "src/${a%%:*}/${a#*:}.a" "$o/"; done
  rm -f src/common/*_shlib.o src/common/libpgcommon_shlib.a src/port/*_shlib.o src/port/libpgport_shlib.a src/interfaces/libpq/*.o src/interfaces/libpq/libpq.a
}
export WASIXCC_WASM_EXCEPTIONS=yes
case "${1:-}" in server | clients | install) export WCC_INCLUDE="$HERE/compat/wasix_compat.h" ;; esac
case "${1:-}" in
tools)
  for d in "$(folder m4-)" "$(folder bison-)" "$(folder flex-)"; do
    (cd "$d" && unset CC AR NM RANLIB && run "host-$(basename "$d")" ./configure --prefix="$NATIVE" --disable-nls && run "host-$(basename "$d")-make" make -j"$J" && run "host-$(basename "$d")-install" make install)
  done
  mkdir -p "$TOP/wbin"
  cat > "$TOP/wbin/wcc" <<'W'
#!/bin/bash
# wasixcc without -fPIC: there are no shared libraries, and PIC objects take another sysroot; and with wasix_compat.h in front of every file but the
# test programs of configure: they declare the function they look for, and the declaration of unistd.h next to it makes the function "missing"
a=() inc=(${WCC_INCLUDE:+-include "$WCC_INCLUDE"})
for x in "$@"; do case "$x" in -fPIC | -fpic) continue ;; *conftest*) inc=() ;; esac; a+=("$x"); done
exec wasixcc "${inc[@]}" "${a[@]}"
W
  chmod +x "$TOP/wbin/wcc"
  cd "$ZLIB" && CC=wcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -pthread -ffile-prefix-map=$TOP=." run zlib ./configure --static
  run zlib-make make -j"$J" libz.a
  # OpenSSL as for ruby-wasix: C code only; mlock, mprotect and the control messages of sockets are missing
  cd "$SSL" && run openssl env -u CC -u AR -u RANLIB ./Configure linux-generic32 no-asm no-shared no-dso no-engine no-tests no-apps no-docs no-secure-memory no-afalgeng no-async \
    no-dgram no-dtls no-quic no-ui-console --prefix="$L" --libdir=lib --openssldir=/etc/ssl CC="$TOP/wbin/wcc" AR=wasixar RANLIB=wasixranlib \
    CFLAGS="-O2 -g0 -pthread -ffile-prefix-map=$TOP=."
  run openssl-make make -j"$J" build_libs; run openssl-install make install_dev
  ;;
configure)
  # libpgcommon gives its encoding functions private names, so that they do not meet the ones of the shared libpq: there is none here, and libpq.a
  # and the clients take them from libpgcommon by their plain names
  sed -i 's/-DUSE_PRIVATE_ENCODING_FUNCS//' src/common/Makefile src/bin/initdb/Makefile
  ! grep -rq --include=Makefile -e -DUSE_PRIVATE_ENCODING_FUNCS src || { echo "postgresql: another Makefile asks for the private names" >&2; exit 2; }
  FLAGS="-I$HERE/compat -I$ZLIB -I$L/include"
  WASIXCC_AUTOCONF_WORKAROUNDS=yes CC=wcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -pthread -ffile-prefix-map=$TOP=. -ffile-prefix-map=$HERE=." CPPFLAGS="$FLAGS" \
    LDFLAGS="-pthread -L$ZLIB -L$L/lib" BISON="$NATIVE/bin/bison" FLEX="$NATIVE/bin/flex" ZIC="$(command -v zic || echo /usr/sbin/zic)" \
    run configure ./configure --host=wasm32-wasmer-wasi --build="$(env -u CC CC_FOR_BUILD=gcc sh config/config.guess)" --prefix="$PRE" --with-template=linux --disable-rpath \
    --without-readline --without-icu --with-openssl --without-zstd --without-lz4 --with-zlib ${PG_CONFIGURE:-}
  ;;
server)
  printf 'azci-objs: $(or $(OBJS),$(addsuffix .o,$(MODULES)))\n' > "$TOP/objs.mk"; printf 'azci-list: ; @echo $(or $(OBJS),$(addsuffix .o,$(MODULES)))\n' > "$TOP/objlist.mk"
  run generated mk -C src/backend generated-headers
  run port mk -C src/port
  run common mk -C src/common
  run snowball-sql mk -C src/backend/snowball snowball_create.sql
  server_libpq
  bash "$HERE/modules.sh" "$TOP" "$J" < <(modules)
  run modules wcc -O2 -pthread -I"$HERE/compat" -I"$TOP/mods" -Isrc/include -c "$HERE/modules.c" -o "$TOP/mods/modules.o"
  rm -f src/backend/postgres
  run backend mk -C src/backend postgres LDFLAGS_EX_BE="$TOP/mods/modules.o $(tr '\n' ' ' < "$TOP/mods/objects") $TOP/mods/libpq/libpq.a $TOP/mods/libpq/libpgcommon_shlib.a $TOP/mods/libpq/libpgport_shlib.a -Wl,-z,stack-size=8388608"
  wasm src/backend/postgres || { echo "postgresql: postgres is no wasm file" >&2; exit 4; }
  ;;
clients)
  touch src/interfaces/libpq/libpq-refs-stamp # a check of the shared libpq
  for d in $CLIENTS initdb; do run "bin-$d" mk -C "src/bin/$d"; done
  ;;
install)
  : "${AZCI_STAGE:?}"
  D="$TOP/dest"
  run install-backend make -C src/backend install shlib= DESTDIR="$D"
  run install-catalog make -C src/include/catalog install DESTDIR="$D"
  run install-tz make -C src/timezone install DESTDIR="$D"
  touch src/interfaces/libpq/libpq-refs-stamp
  for d in $CLIENTS initdb; do run "install-$d" make -C "src/bin/$d" install shlib= DESTDIR="$D"; done
  S="$D$PRE/share"
  mkdir -p "$S/extension" "$S/tsearch_data" "$D$PRE/lib"
  cp src/pl/plpgsql/src/plpgsql.control src/pl/plpgsql/src/plpgsql--1.0.sql "$S/extension/"
  for d in $CONTRIB $SQL_ONLY spi intarray dblink postgres_fdw; do   # a module that is only loaded has neither file
    for f in contrib/"$d"/*.control contrib/"$d"/*--*.sql; do [ ! -f "$f" ] || cp "$f" "$S/extension/"; done
  done
  cp contrib/unaccent/unaccent.rules contrib/dict_xsyn/xsyn_sample.rules "$S/tsearch_data/"
  cp src/backend/snowball/snowball_create.sql "$S/"
  cp src/backend/snowball/stopwords/*.stop "$S/tsearch_data/"
  for f in "$D$PRE"/bin/*; do wasm "$f" || { echo "postgresql: $f is no wasm file" >&2; exit 5; }; done
  for f in postgres.bki system_constraints.sql system_functions.sql system_views.sql information_schema.sql sql_features.txt snowball_create.sql \
    postgresql.conf.sample pg_hba.conf.sample errcodes.txt timezone/UTC timezonesets/Default tsearch_data/english.stop psqlrc.sample extension/plpgsql.control extension/pgcrypto.control extension/uuid-ossp.control extension/pg_trgm.control; do
    [ -s "$S/$f" ] || { echo "postgresql: share/$f is missing" >&2; exit 5; }
  done
  mkdir -p "$AZCI_STAGE/lib"
  cp -R "$D$PRE/bin" "$AZCI_STAGE/bin"; cp -R "$S" "$AZCI_STAGE/share"
  rm -rf "${AZCI_STAGE:?}/share/man" "${AZCI_STAGE:?}/share/doc"
  modules | while IFS=: read -r l _; do echo "linked into bin/postgres" > "$AZCI_STAGE/lib/$l.so"; done
  # These programs have no asyncify, so the engine copies their stack at a fork. It does that for programs with this mark: a custom section without content
  for f in postgres pg_ctl pg_dump pg_restore pg_basebackup; do printf '\000\022\021wasix.engine_fork' >> "$AZCI_STAGE/bin/$f"; done
  for f in "$AZCI_STAGE"/bin/*; do ! grep -qa proc_fork "$f" || grep -qa 'wasix[.]engine_fork' "$f" || { echo "postgresql: $f forks and has no mark" >&2; exit 5; }; done
  chmod 0755 "$AZCI_STAGE"/bin/*
  cp COPYRIGHT "$AZCI_STAGE/COPYRIGHT"; cp "$ZLIB/LICENSE" "$AZCI_STAGE/LICENSE.zlib"; cp "$SSL/LICENSE.txt" "$AZCI_STAGE/LICENSE.openssl"
  echo "postgresql-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
  ;;
*) echo "usage: build.sh tools|configure|server|clients|install" >&2; exit 2 ;;
esac
