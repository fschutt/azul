#!/usr/bin/env bash
# gnu-wasix/build.sh NAME: one of the small programs that every runner of GitHub has (tar gzip sed grep find patch xz rsync zip unzip sqlite3 gettext) as WASIX programs,
# run in the unpacked release (row kind "tree"). Installs NAME/bin/<command> and the licence into $AZCI_STAGE; the row mounts the tree at /NAME.
# The packages of the Wasmer registry with these names have an old libc: tar starts no gzip, and every file they write loses its mode.
# Needs: wasixcc on PATH with its pinned toolchain, a host make.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe "gnu-wasix $1"
needs wasixcc make
: "${AZCI_STAGE:?}"
NAME=$1; HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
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
configured() { run configure ./configure "${HOST[@]}" --prefix="/$NAME" --disable-dependency-tracking "$@"; }
made() { run make make -j"$J" "$@"; }
case "$NAME" in
tar) configured --disable-nls --disable-rpath --without-selinux --without-posix-acls --without-xattrs DEFAULT_RMT_DIR=/tar/bin "${KNOWN[@]}"; made; program src/tar tar ;;
gzip)
  # gunzip and zcat are gzip with an option (the manifest says it); the other scripts of the release need a folder on PATH
  configured "${KNOWN[@]}"; made; program gzip gzip ;;
sed) configured --disable-nls --disable-rpath --disable-acl --without-selinux "${KNOWN[@]}"; made; program sed/sed sed ;;
grep)
  bash "$HERE/pcre2.sh"
  configured --disable-nls --disable-rpath --enable-perl-regexp PCRE_CFLAGS="-I$PWD/../pcre2/include" PCRE_LIBS="$PWD/../pcre2/lib/libpcre2-8.a" "${KNOWN[@]}"; made; program src/grep grep ;;
find) configured --disable-nls --disable-rpath --without-selinux "${KNOWN[@]}"; made; program find/find find; program xargs/xargs xargs ;;
patch) configured --disable-xattr "${KNOWN[@]}"; made; program src/patch patch ;;
xz)
  configured --disable-shared --enable-static --disable-nls --disable-rpath --disable-doc --disable-sandbox --enable-threads=posix
  made; program src/xz/xz xz; program src/xzdec/xzdec xzdec; program src/lzmainfo/lzmainfo lzmainfo
 ;; # unxz, xzcat, lzma, unlzma and lzcat are xz under another name
rsync)
  export CFLAGS="$CFLAGS -include $HERE/include/no_chroot.h"
  configured --disable-md2man --disable-openssl --disable-xxhash --disable-zstd --disable-lz4 --disable-iconv --disable-idn --disable-acl-support --disable-xattr-support --disable-locale --with-included-popt --with-included-zlib
  made rsync; program rsync rsync ;;
zip) run make make -f unix/Makefile CC=wasixcc AS=true LOCAL_ZIP="-O2 -g0 -DUNIX -DNO_ASM -DHAVE_DIRENT_H -DHAVE_TERMIOS_H -DLARGE_FILE_SUPPORT -DUIDGID_NOT_16BIT" zips
  for p in zip zipnote zipsplit; do program $p $p; done ;;
unzip) run make make -f unix/Makefile CC=wasixcc LOCAL_UNZIP="-DNO_LCHMOD -DLARGE_FILE_SUPPORT -DUNICODE_SUPPORT -DUTF8_MAYBE_NATIVE -DNO_WORKING_ISPRINT -include unistd.h -include utime.h" unzips
  for p in unzip funzip; do program $p $p; done ;; # zipinfo is unzip under another name
gettext)
  # the runtime programs only; the release has its own COPYING at the top
  cp COPYING gettext-runtime/COPYING; cd gettext-runtime
  configured --disable-nls --disable-rpath --disable-java --disable-csharp --disable-d --disable-modula2 --disable-c++ --disable-libasprintf --disable-shared --disable-threads --without-included-regex "${KNOWN[@]}"
  run make-lib make -C gnulib-lib -j"$J"; run make make -C src -j"$J" envsubst gettext ngettext
  for p in envsubst gettext ngettext; do program src/$p $p; done ;;
sqlite3)
  # the shell of the release, with the locks of files that the libc has: two programs that write to one database wait for each other
  run make $CC $CFLAGS -DSQLITE_THREADSAFE=1 -DSQLITE_ENABLE_FTS5 -DSQLITE_ENABLE_RTREE -DSQLITE_ENABLE_MATH_FUNCTIONS -DSQLITE_ENABLE_DBSTAT_VTAB -DSQLITE_ENABLE_COLUMN_METADATA \
    -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_MAX_MMAP_SIZE=0 -DHAVE_USLEEP=1 shell.c sqlite3.c -lm -o sqlite3
  program sqlite3 sqlite3 ;;
*) echo "gnu-wasix: unknown program $NAME" >&2; exit 2 ;;
esac
for l in COPYING LICENSE; do [ ! -f $l ] || cp $l "$AZCI_STAGE/$l"; done
echo "gnu-wasix/build.sh $NAME: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
