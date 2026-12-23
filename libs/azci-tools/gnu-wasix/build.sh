#!/usr/bin/env bash
# gnu-wasix/build.sh NAME: one of the small programs that every runner of GitHub has (tar gzip sed grep find patch xz rsync zip unzip sqlite3 gettext) as WASIX programs,
# run in the unpacked release (row kind "tree"). Installs NAME/bin/<command> and the licence into $AZCI_STAGE; the row mounts the tree at /NAME.
# The packages of the Wasmer registry with these names have an old libc: tar starts no gzip, and every file they write loses its mode.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
: "${AZCI_STAGE:?}"
NAME=$1; HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; J="${AZCI_JOBS:-2}"
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CC=wasixcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
# wasix-libc has no major/minor/makedev: sys/sysmacros.h (Linux encoding) as for cpio
export CPPFLAGS="-I$HERE/../cpio-wasix/include"
# run tests of gnulib that a cross build cannot answer, with the answers of musl
KNOWN=(gl_cv_func_strcasecmp_works="guessing yes" ac_cv_type_getgroups=gid_t)
# gnulib has an opendirat of its own with four arguments, and wasix-libc declares one with two
for f in $(grep -rlE '\bopendirat *\(' lib gl gnu 2>/dev/null || true); do sed -i -E 's/\bopendirat *\(/gl_opendirat (/g' "$f"; done
# gnulib asks for a port of getlocalename_l: WASIX has the C locale only
for f in $(find . -name getlocalename_l-unsafe.c); do sed -i -E 's/^ *# *error "Please port gnulib.*/return (struct string_with_storage) { "C", STORAGE_INDEFINITE };/' "$f"; done
fail() { echo "gnu-wasix: $NAME: $1" >&2; exit 4; }
configured() {
  ./configure --host=wasm32-wasmer-wasi --build=x86_64-pc-linux-gnu --prefix="/$NAME" --disable-dependency-tracking "$@" > configure.log 2>&1 || { tail -n 30 configure.log >&2; fail "configure failed"; }
}
made() { make -j"$J" "$@" > make.log 2>&1 || { grep -m 30 -E 'error|undefined|\*\*\*' make.log >&2; fail "make failed"; }; }
mkdir -p "$AZCI_STAGE/bin"
put() { # put COMMAND FILE
  [ "$(head -c 4 "$2" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || fail "$2 is no wasm file"
  cp "$2" "$AZCI_STAGE/bin/$1"; chmod 0755 "$AZCI_STAGE/bin/$1"
}
case "$NAME" in
tar) configured --disable-nls --disable-rpath --without-selinux --without-posix-acls --without-xattrs DEFAULT_RMT_DIR=/tar/bin "${KNOWN[@]}"; made; put tar src/tar ;;
gzip)
  # gunzip and zcat are gzip with an option (the manifest says it); the other scripts of the release need a folder on PATH
  configured "${KNOWN[@]}"; made; put gzip gzip ;;
sed) configured --disable-nls --disable-rpath --disable-acl --without-selinux "${KNOWN[@]}"; made; put sed sed/sed ;;
grep)
  bash "$HERE/pcre2.sh"
  configured --disable-nls --disable-rpath --enable-perl-regexp PCRE_CFLAGS="-I$PWD/../pcre2/include" PCRE_LIBS="$PWD/../pcre2/lib/libpcre2-8.a" "${KNOWN[@]}"; made; put grep src/grep ;;
find) configured --disable-nls --disable-rpath --without-selinux "${KNOWN[@]}"; made; put find find/find; put xargs xargs/xargs ;;
patch) configured --disable-xattr "${KNOWN[@]}"; made; put patch src/patch ;;
xz)
  configured --disable-shared --enable-static --disable-nls --disable-rpath --disable-doc --disable-sandbox --enable-threads=posix
  made; put xz src/xz/xz; put xzdec src/xzdec/xzdec; put lzmainfo src/lzmainfo/lzmainfo
 ;; # unxz, xzcat, lzma, unlzma and lzcat are xz under another name
rsync)
  export CFLAGS="$CFLAGS -include $HERE/include/no_chroot.h"
  configured --disable-md2man --disable-openssl --disable-xxhash --disable-zstd --disable-lz4 --disable-iconv --disable-idn --disable-acl-support --disable-xattr-support --disable-locale --with-included-popt --with-included-zlib
  made rsync; put rsync rsync ;;
zip) make -f unix/Makefile CC=wasixcc AS=true LOCAL_ZIP="-O2 -g0 -DUNIX -DNO_ASM -DHAVE_DIRENT_H -DHAVE_TERMIOS_H -DLARGE_FILE_SUPPORT -DUIDGID_NOT_16BIT" zips > make.log 2>&1 || { grep -m 30 -E 'error|undefined|\*\*\*' make.log >&2; fail "make failed"; }
  for p in zip zipnote zipsplit; do put $p $p; done ;;
unzip) make -f unix/Makefile CC=wasixcc LOCAL_UNZIP="-DNO_LCHMOD -DLARGE_FILE_SUPPORT -DUNICODE_SUPPORT -DUTF8_MAYBE_NATIVE -DNO_WORKING_ISPRINT -include unistd.h -include utime.h" unzips > make.log 2>&1 || { grep -m 30 -E 'error|undefined|\*\*\*' make.log >&2; fail "make failed"; }
  for p in unzip funzip; do put $p $p; done ;; # zipinfo is unzip under another name
gettext)
  # the runtime programs only; the release has its own COPYING at the top
  cp COPYING gettext-runtime/COPYING; cd gettext-runtime
  configured --disable-nls --disable-rpath --disable-java --disable-csharp --disable-d --disable-modula2 --disable-c++ --disable-libasprintf --disable-shared --disable-threads --without-included-regex "${KNOWN[@]}"
  make -C gnulib-lib -j"$J" > make.log 2>&1 && make -C src -j"$J" envsubst gettext ngettext >> make.log 2>&1 || { grep -m 30 -E 'error|undefined|\*\*\*' make.log >&2; fail "make failed"; }
  for p in envsubst gettext ngettext; do put $p src/$p; done ;;
sqlite3)
  # the shell of the release, with the locks of files that the libc has: two programs that write to one database wait for each other
  $CC $CFLAGS -DSQLITE_THREADSAFE=1 -DSQLITE_ENABLE_FTS5 -DSQLITE_ENABLE_RTREE -DSQLITE_ENABLE_MATH_FUNCTIONS -DSQLITE_ENABLE_DBSTAT_VTAB -DSQLITE_ENABLE_COLUMN_METADATA \
    -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_MAX_MMAP_SIZE=0 -DHAVE_USLEEP=1 shell.c sqlite3.c -lm -o sqlite3 > make.log 2>&1 || { grep -m 30 -E 'error|undefined' make.log >&2; fail "it does not compile"; }
  put sqlite3 sqlite3 ;;
*) echo "gnu-wasix: unknown program $NAME" >&2; exit 2 ;;
esac
for l in COPYING LICENSE; do [ ! -f $l ] || cp $l "$AZCI_STAGE/$l"; done
echo "gnu-wasix/build.sh $NAME: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
