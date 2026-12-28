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
into() { local d; d="$(folder "$1")"; cd "$d"; } # into zlib-: goes to the folder zlib-1.3.2 and ends the build when the release is missing
run() { local log="$TOP/$1.log"; shift; "$@" > "$log" 2>&1 || { grep -m 40 -E 'error|undefined|Error' "$log" >&2 || true; echo "--"; tail -n 15 "$log" >&2; echo "python: $* failed" >&2; exit 4; }; }
# exceptions carry setjmp, vfork and the errors of C++ wheels; a program that loads libraries is position independent
export WASIXCC_WASM_EXCEPTIONS=yes WASIXCC_PIC=yes WASIXCC_AUTOCONF_WORKAROUNDS=yes
export SOURCE_DATE_EPOCH="$(stat -c %Y "$SRC/configure")" # the time that sys.version names
OPT="-O3 -g0 -pthread -ffile-prefix-map=$TOP=."
HOST=(--host=wasm32-unknown-wasi --build=x86_64-pc-linux-gnu)
export AR=wasixar RANLIB=wasixranlib NM=wasixnm
case "${1:-}" in
host)
  # the same Python for this machine: it runs the parts of the build that are written in Python
  mkdir -p "$TOP/host"; cd "$TOP/host"
  unset AR RANLIB NM
  # this Python unpacks the wheel of pip, which needs zlib: it gets the zlib of this recipe, so a build machine without zlib1g-dev works too
  Z="$TOP/host-zlib"; rm -rf "${Z:?}"; cp -R "$(folder zlib-)" "$Z"
  (cd "$Z"; CC=gcc CFLAGS="-O2 -fPIC" run host-zlib ./configure --static; run host-zlib-make make -j"$J" libz.a)
  run host-configure env -u CC ZLIB_CFLAGS="-I$Z" ZLIB_LIBS="$Z/libz.a" "$SRC/configure" --prefix="$TOP/host" --without-ensurepip --disable-test-modules CC=gcc
  run host-make make -j"$J"
  ./python -c 'import zlib' || { echo "python: the Python of the build machine has no zlib" >&2; exit 5; }
  ;;
libs)
  mkdir -p "$L/lib" "$L/include"; export CC=wasixcc
  into zlib-; CFLAGS="$OPT" run zlib ./configure --static --prefix="$L"; run zlib-make make -j"$J" libz.a; run zlib-install make install
  into xz-; run xz ./configure "${HOST[@]}" --prefix="$L" --disable-shared --enable-static --disable-nls --disable-doc --disable-sandbox --enable-threads=posix \
    --disable-xz --disable-xzdec --disable-lzmadec --disable-lzmainfo --disable-scripts --disable-lzma-links CFLAGS="$OPT"
  run xz-make make -j"$J"; run xz-install make install
  into expat-; run expat ./configure "${HOST[@]}" --prefix="$L" --disable-shared --enable-static --without-xmlwf --without-examples --without-tests --without-docbook CFLAGS="$OPT"
  run expat-make make -j"$J"; run expat-install make install
  # one file; the options are those of the Python of the Wasmer registry
  into sqlite-autoconf-
  run sqlite wasixcc $OPT -DSQLITE_THREADSAFE=1 -DSQLITE_ENABLE_{COLUMN_METADATA,DBSTAT_VTAB,FTS3,FTS3_PARENTHESIS,FTS3_TOKENIZER,FTS4,FTS5,GEOPOLY,MATH_FUNCTIONS,PERCENTILE,PREUPDATE_HOOK,RBU,RTREE,SESSION,STMT_SCANSTATUS,UNLOCK_NOTIFY} \
    -DSQLITE_SECURE_DELETE -DSQLITE_SOUNDEX -DSQLITE_MAX_VARIABLE_NUMBER=250000 -DSQLITE_MAX_EXPR_DEPTH=10000 -DHAVE_USLEEP=1 -DHAVE_FDATASYNC=1 -c sqlite3.c -o sqlite3.o
  rm -f "$L/lib/libsqlite3.a"; wasixar rcs "$L/lib/libsqlite3.a" sqlite3.o; cp sqlite3.h sqlite3ext.h "$L/include/"
  into openssl-
  # as for ruby-wasix: C code only; mlock and mprotect are missing; the authorities are read from /etc/ssl (cert.pem, certs/) or from SSL_CERT_FILE
  run openssl env -u CC -u AR -u RANLIB ./Configure linux-generic32 no-asm no-shared no-dso no-engine no-module no-tests no-apps no-docs no-secure-memory no-afalgeng no-async no-dgram no-dtls no-quic no-ui-console \
    --prefix=/python --libdir=lib --openssldir=/etc/ssl CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O3 -g0 -pthread" # it writes its folders and flags into the program
  run openssl-make make -j"$J" build_libs; run openssl-install make install_dev DESTDIR="$PWD/dest"; cp -R dest/python/lib dest/python/include "$L/"
  into bzip2-; run bzip2 make -j"$J" libbz2.a CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="$OPT -D_FILE_OFFSET_BITS=64"; cp libbz2.a "$L/lib/"; cp bzlib.h "$L/include/"
  # the part of libffi for wasm is JavaScript for Emscripten: ffi_wasix.c stands in its place, and configure only makes the headers
  into libffi-; run libffi ./configure "${HOST[@]}" --prefix="$L" --disable-shared --enable-static --disable-docs CFLAGS="$OPT"
  cp "$HERE/ffi_wasix.c" src/wasm/
  I=wasm32-unknown-wasi/include; [ -s "$I/ffi.h" ] && [ -s "$I/../fficonfig.h" ] || { echo "python: configure of libffi made no headers in $I" >&2; exit 5; } # msvc_build brings the headers of another processor
  for f in src/prep_cif.c src/types.c src/wasm/ffi_wasix.c; do run "libffi-$(basename "$f" .c)" wasixcc $OPT -I"$I" -Iinclude -Isrc/wasm -Iwasm32-unknown-wasi -c "$f" -o "$(basename "$f" .c).o"; done
  rm -f "$L/lib/libffi.a"; wasixar rcs "$L/lib/libffi.a" prep_cif.o types.o ffi_wasix.o; cp "$I/ffi.h" "$I/ffitarget.h" "$L/include/"
  # ncurses for this machine first: its tic writes the terminals that the package brings
  N="$(folder ncurses-)"; mkdir -p "$TOP/host-ncurses"
  (cd "$TOP/host-ncurses"; unset AR RANLIB NM; CC=gcc run host-ncurses "$N/configure" --without-shared --without-cxx --without-cxx-binding --without-ada --without-manpages --without-tests --without-debug
    run host-ncurses-libs make -j"$J" libs; run host-ncurses-tic make -C progs tic)
  cd "$N"; run ncurses ./configure "${HOST[@]}" --prefix="$L" --without-shared --without-cxx --without-cxx-binding --without-ada --without-manpages --without-tests --without-debug --without-progs --enable-widec \
    --with-build-cc=gcc --disable-db-install --with-default-terminfo-dir=/python/share/terminfo --with-terminfo-dirs=/python/share/terminfo:/etc/terminfo:/usr/share/terminfo CFLAGS="$OPT"
  run ncurses-make make -j"$J" libs; run ncurses-install make install.libs install.includes
  ;;
configure)
  mkdir -p "$TOP/build"; cd "$TOP/build"
  SITE=(MACHDEP=wasix ac_sys_system=WASIX ac_sys_release= MACHDEP_OBJS=Python/wasix_trampoline.o
    # the time and memory rules of this C library and of wasm
    ac_cv_buggy_getaddrinfo=no ac_cv_working_tzset=yes ac_cv_broken_nice=no ac_cv_broken_poll=no ac_cv_wchar_t_signed=yes ac_cv_rshift_extends_sign=yes
    ac_cv_little_endian_double=yes ac_cv_tanh_preserves_zero_sign=yes ac_cv_posix_semaphores_enabled=yes ac_cv_broken_sem_getvalue=no
    ac_cv_kpthread=no ac_cv_kthread=no ac_cv_pthread=yes ac_cv_pthread_system_supported=yes ac_cv_file__dev_ptmx=no ac_cv_file__dev_ptc=no
    # vfork is a macro here, and there is no fork beside it
    ac_cv_func_vfork=yes ac_cv_func_fork=no ac_cv_func_fork1=no ac_cv_func_forkpty=no
    # they are in the C library and always fail
    ac_cv_func_memfd_create=no ac_cv_func_eventfd=no ac_cv_func_sigaltstack=no ac_cv_func_fexecve=no ac_cv_func_getloadavg=no ac_cv_header_netpacket_packet_h=no)
  # modules that make no sense here, or that the Python of the Wasmer registry does not have either
  for m in _dbm _gdbm _tkinter _scproxy _interpreters _interpchannels _interpqueues resource syslog; do SITE+=("py_cv_module_$m=n/a"); done
  run configure env "${SITE[@]}" LINKFORSHARED="-sMODULE_KIND=dynamic-main -sINCLUDE_CPP_SYMBOLS=yes" CCSHARED=-fPIC LDSHARED="wasixcc -shared" LDCXXSHARED="wasix++ -shared" \
    LIBSQLITE3_CFLAGS="-I$L/include" LIBSQLITE3_LIBS="-L$L/lib -lsqlite3" ZLIB_CFLAGS="-I$L/include" ZLIB_LIBS="-L$L/lib -lz" LIBLZMA_CFLAGS="-I$L/include" LIBLZMA_LIBS="-L$L/lib -llzma" \
    BZIP2_CFLAGS="-I$L/include" BZIP2_LIBS="-L$L/lib -lbz2" LIBFFI_CFLAGS="-I$L/include" LIBFFI_LIBS="-L$L/lib -lffi" \
    CURSES_CFLAGS="-I$L/include -I$L/include/ncursesw" CURSES_LIBS="-L$L/lib -lncursesw" PANEL_CFLAGS="-I$L/include -I$L/include/ncursesw" PANEL_LIBS="-L$L/lib -lpanelw -lncursesw" \
    "../$(basename "$SRC")/configure" "${HOST[@]}" --prefix=/python --with-build-python="$TOP/host/python" --with-openssl="$L" --with-openssl-rpath=no --with-system-expat --without-system-libmpdec \
    --with-tzpath=/python/share/zoneinfo:/usr/share/zoneinfo --with-pymalloc --without-static-libpython --without-ensurepip --disable-test-modules --disable-shared --enable-ipv6 \
    --enable-loadable-sqlite-extensions PKG_CONFIG=false CC=wasixcc CXX=wasix++ CPP="wasixcc -E" OPT="-DNDEBUG $OPT" CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib -Wl,-z,stack-size=16777216"
  ;;
make)
  cd "$TOP/build"
  run make make -j"$J"
  [ "$(head -c 4 python | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "python: build/python is no wasm file" >&2; exit 5; }
  ;;
install)
  : "${AZCI_STAGE:?}"
  cd "$TOP/build"; rm -rf "${TOP:?}/dest"
  run install make install DESTDIR="$TOP/dest"
  S="$AZCI_STAGE"; B="$S/lib/python$V"; H="$TOP/host/python"
  mkdir -p "$S/bin" "$S/share"
  cp "$TOP/dest/python/bin/python$V" "$S/bin/python$V"; chmod 0755 "$S/bin/python$V"
  cp -R "$TOP/dest/python/lib" "$TOP/dest/python/include" "$S/"
  # pip from the wheel in the release, as ensurepip would install it
  "$H" -I -m zipfile -e "$SRC"/Lib/ensurepip/_bundled/pip-*.whl "$B/site-packages"
  # an empty folder is lost on the way into a package, and without this one Python complains when it starts
  mkdir -p "$B/lib-dynload"; echo "The extension modules of the standard library are part of the program." > "$B/lib-dynload/README.txt"
  cp "$HERE/EXTERNALLY-MANAGED" "$B/EXTERNALLY-MANAGED"
  # a package has one time for all files, so the compiled files are not compared with it
  find "$S" -name __pycache__ -prune -exec rm -r {} +
  # the settings of the build name its folder
  grep -rlIF "$TOP" "$S" | while read -r f; do sed -i "s|$TOP|/build|g" "$f"; done
  run compile "$H" -I -m compileall -q -j "$J" --invalidation-mode unchecked-hash -s "$S" -p /python "$B"
  # the time zones, for a job without those of /usr/share/zoneinfo
  Z="$TOP/file"; mkdir -p "$TOP/tz" "$S/share/zoneinfo"
  (cd "$TOP/tz"; tar -xzf "$Z"/tzcode*.tar.gz; tar -xzf "$Z"/tzdata*.tar.gz; unset AR RANLIB NM; run zic make zic CC=gcc
    ./zic -b slim -d "$S/share/zoneinfo" africa antarctica asia australasia europe northamerica southamerica etcetera factory backward; cp zone.tab zone1970.tab iso3166.tab leapseconds "$S/share/zoneinfo/")
  # the terminals that curses knows
  mkdir -p "$S/share/terminfo"
  "$TOP/host-ncurses/progs/tic" -x -o "$S/share/terminfo" -e ansi,dumb,linux,vt100,vt102,vt220,xterm,xterm-color,xterm-256color,xterm-direct,xterm-kitty,alacritty,foot,wezterm,iterm2,rxvt,rxvt-256color,rxvt-unicode-256color,screen,screen-256color,tmux,tmux-256color,cygwin,konsole-256color,vte-256color,st-256color "$(folder ncurses-)/misc/terminfo.src"
  # the licences
  D="$S/share/licenses"; mkdir -p "$D"; cp "$SRC/LICENSE" "$D/python"
  while read -r name file; do cp "$(folder "$name-")/$file" "$D/$name"; done <<< "openssl LICENSE.txt
zlib LICENSE
xz COPYING.0BSD
expat COPYING
bzip2 LICENSE
libffi LICENSE
ncurses COPYING"
  sed -n '/^libmpdec$/,/^W3C C14N/p' "$SRC/Doc/license.rst" | sed '$d' > "$D/mpdecimal"; [ -s "$D/mpdecimal" ]
  if grep -rlF "$TOP" "$S" >&2; then echo "python: these files name the folder of the build" >&2; exit 6; fi
  echo "python-wasix/build.sh: $(find "$S" -type f | wc -l) files, $(du -sm "$S" | cut -f 1) MB, bin/python$V $(stat -c %s "$S/bin/python$V") bytes"
  ;;
*) echo "usage: build.sh host|libs|configure|make|install" >&2; exit 2 ;;
esac
