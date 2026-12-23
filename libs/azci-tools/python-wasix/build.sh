#!/usr/bin/env bash
# python-wasix/build.sh <host|libs|configure|make|install>: CPython as a WASIX program with threads, sockets, TLS and child processes, run in the
# unpacked and patched release (row kind "tree"; one build line per step; the releases of the libraries are unpacked next to it). The row mounts the
# tree at /python.
# The program is a dynamic main module: the standard extension modules are linked in, and it loads the .so files of wheels.
# configure does not know WASIX and is not patched: MACHDEP names the platform, and the answers that a cross build cannot find out stand in SITE.
# Needs: wasixcc on PATH with its pinned toolchain, a host gcc, make and perl.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC=$PWD; TOP="$(cd .. && pwd)"; J="${AZCI_JOBS:-2}"; L="$TOP/libs"; V=3.13
folder() { local d; for d in "$TOP/$1"*/; do [ -d "$d" ] && { echo "${d%/}"; return; }; done; echo "no folder $1 in $TOP" >&2; return 2; }
run() { local log="$TOP/$1.log"; shift; "$@" > "$log" 2>&1 || { grep -m 40 -E 'error|undefined|Error' "$log" >&2; echo "--"; tail -n 15 "$log" >&2; echo "python: $* failed" >&2; exit 4; }; }
# exceptions carry setjmp, vfork and the errors of C++ wheels; a program that loads libraries is position independent
export WASIXCC_WASM_EXCEPTIONS=yes WASIXCC_PIC=yes WASIXCC_AUTOCONF_WORKAROUNDS=yes
OPT="-O3 -g0 -pthread -ffile-prefix-map=$TOP=."
HOST=(--host=wasm32-unknown-wasi --build=x86_64-pc-linux-gnu)
export AR=wasixar RANLIB=wasixranlib NM=wasixnm
case "${1:-}" in
host)
  # the same Python for this machine: it runs the parts of the build that are written in Python
  mkdir -p "$TOP/host"; cd "$TOP/host"
  unset AR RANLIB NM
  run host-configure env -u CC "$SRC/configure" --prefix="$TOP/host" --without-ensurepip --disable-test-modules CC=gcc
  run host-make make -j"$J"
  ;;
libs)
  mkdir -p "$L/lib" "$L/include"; export CC=wasixcc
  cd "$(folder zlib-)"; CFLAGS="$OPT" run zlib ./configure --static --prefix="$L"; run zlib-make make -j"$J" libz.a; run zlib-install make install
  cd "$(folder xz-)"; run xz ./configure "${HOST[@]}" --prefix="$L" --disable-shared --enable-static --disable-nls --disable-doc --disable-sandbox --enable-threads=posix \
    --disable-xz --disable-xzdec --disable-lzmadec --disable-lzmainfo --disable-scripts --disable-lzma-links CFLAGS="$OPT"
  run xz-make make -j"$J"; run xz-install make install
  cd "$(folder expat-)"; run expat ./configure "${HOST[@]}" --prefix="$L" --disable-shared --enable-static --without-xmlwf --without-examples --without-tests --without-docbook CFLAGS="$OPT"
  run expat-make make -j"$J"; run expat-install make install
  # one file; the options are those of the Python of the Wasmer registry
  cd "$(folder sqlite-autoconf-)"
  run sqlite wasixcc $OPT -DSQLITE_THREADSAFE=1 -DSQLITE_ENABLE_{COLUMN_METADATA,DBSTAT_VTAB,FTS3,FTS3_PARENTHESIS,FTS3_TOKENIZER,FTS4,FTS5,GEOPOLY,MATH_FUNCTIONS,PERCENTILE,PREUPDATE_HOOK,RBU,RTREE,SESSION,STMT_SCANSTATUS,UNLOCK_NOTIFY} \
    -DSQLITE_SECURE_DELETE -DSQLITE_SOUNDEX -DSQLITE_MAX_VARIABLE_NUMBER=250000 -DSQLITE_MAX_EXPR_DEPTH=10000 -DHAVE_USLEEP=1 -DHAVE_FDATASYNC=1 -c sqlite3.c -o sqlite3.o
  rm -f "$L/lib/libsqlite3.a"; wasixar rcs "$L/lib/libsqlite3.a" sqlite3.o; cp sqlite3.h sqlite3ext.h "$L/include/"
  cd "$(folder openssl-)"
  # as for ruby-wasix: C code only; mlock and mprotect are missing; the authorities are read from /etc/ssl (cert.pem, certs/) or from SSL_CERT_FILE
  run openssl env -u CC -u AR -u RANLIB ./Configure linux-generic32 no-asm no-shared no-dso no-engine no-module no-tests no-apps no-docs no-secure-memory no-afalgeng no-async no-dgram no-dtls no-quic no-ui-console \
    --prefix="$L" --libdir=lib --openssldir=/etc/ssl CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="$OPT"
  run openssl-make make -j"$J" build_libs; run openssl-install make install_dev
  ;;
configure)
  mkdir -p "$TOP/build"; cd "$TOP/build"
  SITE=(MACHDEP=wasix ac_sys_system=WASIX ac_sys_release=
    # the time and memory rules of this C library and of wasm
    ac_cv_buggy_getaddrinfo=no ac_cv_working_tzset=yes ac_cv_broken_nice=no ac_cv_broken_poll=no ac_cv_wchar_t_signed=yes ac_cv_rshift_extends_sign=yes
    ac_cv_little_endian_double=yes ac_cv_tanh_preserves_zero_sign=yes ac_cv_posix_semaphores_enabled=yes ac_cv_broken_sem_getvalue=no
    ac_cv_kpthread=no ac_cv_kthread=no ac_cv_pthread=yes ac_cv_pthread_system_supported=yes ac_cv_file__dev_ptmx=no ac_cv_file__dev_ptc=no
    # vfork is a macro here, and there is no fork beside it
    ac_cv_func_vfork=yes ac_cv_func_fork=no ac_cv_func_fork1=no ac_cv_func_forkpty=no
    # they are in the C library and always fail
    ac_cv_func_memfd_create=no ac_cv_func_eventfd=no ac_cv_func_sigaltstack=no ac_cv_func_fexecve=no ac_cv_header_netpacket_packet_h=no)
  # modules that make no sense here, or that the Python of the Wasmer registry does not have either
  for m in _dbm _gdbm _tkinter _scproxy _interpreters _interpchannels _interpqueues resource syslog; do SITE+=("py_cv_module_$m=n/a"); done
  run configure env "${SITE[@]}" LINKFORSHARED="-sMODULE_KIND=dynamic-main -sINCLUDE_CPP_SYMBOLS=yes" CCSHARED=-fPIC LDSHARED="wasixcc -shared" LDCXXSHARED="wasix++ -shared" \
    LIBSQLITE3_CFLAGS="-I$L/include" LIBSQLITE3_LIBS="-L$L/lib -lsqlite3" ZLIB_CFLAGS="-I$L/include" ZLIB_LIBS="-L$L/lib -lz" LIBLZMA_CFLAGS="-I$L/include" LIBLZMA_LIBS="-L$L/lib -llzma" \
    "$SRC/configure" "${HOST[@]}" --prefix=/python --with-build-python="$TOP/host/python" --with-openssl="$L" --with-openssl-rpath=no --with-system-expat --without-system-libmpdec \
    --with-tzpath=/python/share/zoneinfo:/usr/share/zoneinfo --with-pymalloc --without-static-libpython --without-ensurepip --disable-test-modules --disable-shared --enable-ipv6 \
    --enable-loadable-sqlite-extensions PKG_CONFIG=false CC=wasixcc CXX=wasix++ CPP="wasixcc -E" OPT="-DNDEBUG $OPT" CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib -Wl,-z,stack-size=16777216"
  ;;
make)
  cd "$TOP/build"
  run make make -j"$J" PLATFORM_OBJS=Python/wasix_trampoline.o
  [ "$(head -c 4 python | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "python: build/python is no wasm file" >&2; exit 5; }
  ;;
*) echo "usage: build.sh host|libs|configure|make|install" >&2; exit 2 ;;
esac
