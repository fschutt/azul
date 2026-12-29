#!/bin/bash
# build.sh STAGE...: PHP 8.3 for WASIX with all its libraries, from the pinned sources of sources.tsv
#   stages: fetch unpack native icuhost zlib openssl curl sqlite xml icu onig png jpeg webp freetype zip sodium magick pq php opt pack   (libs = zlib to pq, all = everything that the package needs)
#   WORK=/folder of its own   JOBS=4   OPT="-O2 -flto" for PHP itself, LOPT for the libraries   EH=legacy|exnref   NAMES=no without the names of the functions (1.4 MB)
#   SQLITE_FILE_LOCKS=yes with an engine whose file locks are those of the host   WASMER, CA and COMPOSER for pack
#   ingest = all, as the row `php` of tools.json calls it: in a folder with the files of sources.tsv and composer.phar; writes php.webc there
# Needs: wasixcc on PATH with its pinned toolchain (WASIXCC_*, the libc line azlin9), and of the computer cc, c++, make, cmake, perl, python3, pkg-config.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../fetch.sh"
export LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH=1797465600   # the day of PHP 8.3.38
HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd); [ "${1:-}" != ingest ] || export WORK=$PWD/work JOBS=${AZCI_JOBS:-4} COMPOSER=$PWD/composer.phar; : "${WORK:?set WORK to a folder of its own}"
HOME_OF_FILES=$PWD; mkdir -p "$WORK"/{dl,src,obj,lib/lib,lib/include,bin,log,out}; WORK=$(cd "$WORK" && pwd); L=$WORK/lib; S=$WORK/src; J=${JOBS:-4}
# A folder belongs to one recipe: what stands there is not patched or built again, so with another recipe a patch or a flag would be missing without a word. OTHER_RECIPE=yes for a trial
RECIPE=$(cat "$HERE/build.sh" "$HERE/sources.tsv" "$HERE"/patches/*.patch "$HERE"/magick/* "$HERE"/sodium/*.patch | sha256sum | cut -c1-64)
if [ -f "$WORK/.recipe" ]; then OLD=$(cat "$WORK/.recipe"); elif [ -n "$(ls -A "$WORK/obj" "$WORK/src" | grep -v :)" ]; then OLD=unknown; else OLD=$RECIPE; echo "$RECIPE" > "$WORK/.recipe"; fi
[ "$OLD" = "$RECIPE" ] || [ "${OTHER_RECIPE:-no}" = yes ] || { echo "WORK=$WORK was begun with another recipe ($OLD): take an empty folder" >&2; exit 5; }
# One way of exceptions for everything: objects of two kinds do not fit into one program
export WASIXCC_WASM_EXCEPTIONS=${EH:-legacy} WASIXCC_RUN_WASM_OPT=no
export PATH=$WORK/native/bin:$PATH
export CC=$WORK/bin/wcc CXX=$WORK/bin/wcxx AR=wasixar RANLIB=wasixranlib NM=wasixnm PKG_CONFIG=pkg-config PKG_CONFIG_LIBDIR=$L/lib/pkgconfig PKG_CONFIG_PATH=   # never a library of this computer
F="${LOPT:--O2} -g0 -ffile-prefix-map=$WORK=."
HOST=(--host=wasm32-wasi --build=x86_64-pc-linux-gnu --prefix="$L" --disable-shared --enable-static)
# drop: the program has failed already, exit 4 follows; grep only looks for lines to show, and there may be none
run() { local log="$WORK/log/$1.log"; shift; nice -n 19 "$@" > "$log" 2>&1 || { grep -a -m 30 -E 'error|undefined|Error' "$log" | cut -c1-300 >&2 || true; echo "--" >&2; tail -n 12 "$log" | cut -c1-300 >&2; echo "failed: $* (log $log)" >&2; exit 4; }; }
conf() { WASIXCC_AUTOCONF_WORKAROUNDS=yes run "$@"; }
rows() { grep -v '^#' "$HERE/sources.tsv"; }
# The folder of a source by its name: a new version is one changed line in sources.tsv, and nothing here
src() { local d; d=$(rows | cut -f4 | grep -E "^$1(-[0-9.-]+)?$") && [ "$(wc -l <<< "$d")" = 1 ] || { echo "not one source $1 in sources.tsv" >&2; return 1; }; echo "$S/$d"; }
# into the folder of a source. `cd "$(src x)"` stays where it is when there is no x: cd takes the empty word
in_src() { local d; d="$(src "$1")" || exit 4; cd "$d"; }
folder() { mkdir -p "$WORK/obj/$1"; cd "$WORK/obj/$1"; }

fetch_all() { local f sum url; while IFS=$'\t' read -r f sum url _; do fetch "$url" "$sum" "$WORK/dl/$f"; done < <(rows); }
unpack() {
  local f sum d; while IFS=$'\t' read -r f sum _ d _; do echo "$sum  $WORK/dl/$f" | sha256sum -c --quiet; [ -f "$S/.done-$d" ] || { tar -xf "$WORK/dl/$f" -C "$S" --no-same-owner; : > "$S/.done-$d"; }; done < <(rows)
  # libraries ask for -fPIC, which wasixcc has only with another sysroot; everything is linked into one program
  local n; for n in wcc:wasixcc wcxx:wasixcc++; do printf '%s\n' '#!/bin/bash' 'a=(); for x in "$@"; do case $x in -fPIC|-fpic|-KPIC) ;; *) a+=("$x") ;; esac; done' "exec ${n#*:} \"\${a[@]}\"" > "$WORK/bin/${n%:*}"; chmod +x "$WORK/bin/${n%:*}"; done
}
native() {   # autoconf for the configure of PHP, which the patches change, and bison for the headers of PostgreSQL; the parsers of PHP come made in its release
  local n; for n in m4 autoconf bison; do rm -rf "${WORK:?}/obj/native-$n"; cp -a "$(src "$n")" "$WORK/obj/native-$n"; cd "$WORK/obj/native-$n"; run "native-$n" env -u CC -u CXX -u AR -u RANLIB -u NM ./configure --prefix="$WORK/native" --disable-nls; run "native-$n-make" env -u CC -u CXX -u AR -u RANLIB -u NM make -j"$J"; run "native-$n-install" make install; done
}
ingest() {
  local f url; while IFS=$'\t' read -r f _ url _; do [ -f "$WORK/dl/$f" ] || ln "$HOME_OF_FILES/$f" "$WORK/dl/$f" 2> /dev/null || ln "$HOME_OF_FILES/${url##*/}" "$WORK/dl/$f"; done < <(rows)
  "$0" unpack native libs php opt pack; mv "$WORK/out/php.webc" "$HOME_OF_FILES/php.webc"
}
zlib() { in_src zlib; CFLAGS="$F" run zlib ./configure --static --prefix="$L"; run zlib-make make -j"$J" libz.a; run zlib-install make install; }
openssl() {
  in_src openssl
  run openssl env -u CC -u CXX -u AR -u RANLIB ./Configure linux-generic32 no-asm no-shared no-dso no-engine no-tests no-apps no-docs no-secure-memory no-afalgeng no-async no-dgram no-dtls no-quic no-ui-console \
    --prefix="$L" --libdir=lib --openssldir=/etc/ssl CC="$CC" AR=wasixar RANLIB=wasixranlib CFLAGS="$F"
  sed -i 's|util/mkbuildinf.pl "[^"]*"|util/mkbuildinf.pl "clang (WASIX) -O2"|' Makefile   # else the program names the folder of this build
  run openssl-make make -j"$J" ENGINESDIR=/usr/lib/engines-3 MODULESDIR=/usr/lib/ossl-modules build_libs; run openssl-install make install_dev
}
curl_() {
  folder curl; conf curl "$(src curl)/configure" "${HOST[@]}" --disable-ldap --disable-manual --disable-docs --enable-ipv6 --enable-unix-sockets --enable-threaded-resolver --enable-ftp --with-openssl="$L" --with-zlib="$L" \
    --without-libpsl --without-brotli --without-zstd --without-libidn2 --without-libssh2 --without-nghttp2 --with-ca-bundle=/etc/ssl/cacert.pem --without-ca-path CFLAGS="$F" CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib"
  run curl-make make -C lib -j"$J"; run curl-lib make -C lib install; run curl-inc make -C include install
}
sqlite() {
  # The locks of a database: SQLite's own choice for this target, a folder NAME.lock beside the file, holds between two programs too; it stays after a killed one, and then has to be deleted.
  # SQLITE_FILE_LOCKS=yes takes fcntl locks. Only for an engine whose file locks are those of the host: up to azci-engine-24 they hold inside one process only.
  local v=(); [ "${SQLITE_FILE_LOCKS:-no}" != yes ] || v=(-DSQLITE_DEFAULT_UNIX_VFS='"unix"')
  mkdir -p "$L/include"; in_src sqlite-autoconf; cp sqlite3.h sqlite3ext.h "$L/include/"
  run sqlite "$CC" $F -c sqlite3.c -o "$WORK/obj/sqlite3.o" -DSQLITE_THREADSAFE=1 -DSQLITE_ENABLE_COLUMN_METADATA -DSQLITE_ENABLE_FTS3 -DSQLITE_ENABLE_FTS3_PARENTHESIS -DSQLITE_ENABLE_FTS4 -DSQLITE_ENABLE_FTS5 -DSQLITE_ENABLE_RTREE -DSQLITE_ENABLE_MATH_FUNCTIONS -DSQLITE_OMIT_LOAD_EXTENSION ${v[@]+"${v[@]}"}
  rm -f "$L/lib/libsqlite3.a"; wasixar rcsD "$L/lib/libsqlite3.a" "$WORK/obj/sqlite3.o"
}
xml() {
  folder xml; conf xml "$(src libxml2)/configure" "${HOST[@]}" --sysconfdir=/etc --without-python --without-readline --without-history --without-modules --without-icu --without-docs --with-iconv --with-zlib --with-threads CFLAGS="$F -I$L/include" LDFLAGS="-L$L/lib" Z_CFLAGS="-I$L/include" Z_LIBS="-L$L/lib -lz"
  run xml-make make -j"$J" libxml2.la; run xml-lib make install-libLTLIBRARIES; run xml-inc make -C include install
}
icuhost() {
  folder icuhost
  local own=(env -u CC -u CXX -u AR -u RANLIB -u NM nice -n 19)
  "${own[@]}" "$(src icu)/source/configure" --disable-samples --disable-tests --disable-extras --disable-icuio --enable-static --disable-shared > "$WORK/log/icuhost.log" 2>&1 \
    && "${own[@]}" make "-j$J" > "$WORK/log/icuhost-make.log" 2>&1 || { tail -20 "$WORK"/log/icuhost*.log >&2; exit 4; }
}
icu() {
  folder icu; [ -d "$WORK/obj/icuhost/bin" ] || icuhost; folder icu
  # The tables stand in one file of the package, as before, not in the program
  conf icu "$(src icu)/source/configure" --host=wasm32-unknown-linux-musl --build=x86_64-pc-linux-gnu --prefix="$L" --with-cross-build="$WORK/obj/icuhost" --disable-shared --enable-static --disable-samples --disable-tests --disable-extras --disable-tools --disable-dyload --with-data-packaging=archive \
    CFLAGS="$F" CXXFLAGS="$F -std=c++17" CPPFLAGS="-DU_DISABLE_RENAMING=1 -DU_HAVE_TZSET=1 -DICU_DATA_DIR=\\\"/icu\\\""
  run icu-make make -j"$J" VERBOSE=1; run icu-install make install
}
onig() { folder onig; conf onig "$(src onig)/configure" "${HOST[@]}" CFLAGS="$F"; run onig-make make -j"$J"; run onig-install make install; }
png() { folder png; conf png "$(src libpng)/configure" "${HOST[@]}" --disable-tests --disable-tools CFLAGS="$F" CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib"; run png-make make -j"$J" libpng16.la; run png-install make install; }
CM=(-DCMAKE_SYSTEM_NAME=Generic -DCMAKE_SYSTEM_PROCESSOR=wasm32 -DCMAKE_BUILD_TYPE=None -DCMAKE_TRY_COMPILE_TARGET_TYPE=EXECUTABLE -DBUILD_SHARED_LIBS=OFF -DCMAKE_FIND_ROOT_PATH_MODE_PROGRAM=NEVER)
cmk() { folder "$1"; local n=$1 s=$2; shift 2; conf "$n" cmake "$s" "${CM[@]}" -DCMAKE_C_COMPILER="$CC" -DCMAKE_AR="$(command -v wasixar)" -DCMAKE_RANLIB="$(command -v wasixranlib)" -DCMAKE_INSTALL_PREFIX="$L" -DCMAKE_INSTALL_LIBDIR=lib -DCMAKE_PREFIX_PATH="$L" -DCMAKE_C_FLAGS="$F" "$@"; run "$n-make" make -j"$J"; run "$n-install" make install; }
jpeg() { cmk jpeg "$(src libjpeg-turbo)" -DENABLE_SHARED=OFF -DENABLE_STATIC=ON -DWITH_SIMD=OFF -DWITH_TURBOJPEG=OFF -DWITH_TOOLS=OFF -DWITH_TESTS=OFF -DCMAKE_EXECUTABLE_SUFFIX=; }
# 128 MiB for one request: 33 megapixels. A small file can claim 268, and that would be a gigabyte
webp() { folder webp; conf webp "$(src libwebp)/configure" "${HOST[@]}" --enable-libwebpmux --enable-libwebpdemux --disable-gl --disable-sdl --disable-png --disable-jpeg --disable-tiff --disable-gif --disable-wic --disable-threading --disable-sse2 --disable-sse4.1 CFLAGS="$F -DWEBP_MAX_ALLOCABLE_MEMORY=134217728"; run webp-make make -j"$J"; run webp-install make install; }
freetype() { folder freetype; conf freetype "$(src freetype)/configure" "${HOST[@]}" --with-zlib=yes --with-png=yes --with-bzip2=no --with-brotli=no --with-harfbuzz=no CFLAGS="$F" ZLIB_CFLAGS="-I$L/include" ZLIB_LIBS="-L$L/lib -lz" LIBPNG_CFLAGS="-I$L/include" LIBPNG_LIBS="-L$L/lib -lpng16 -lz" CC_BUILD=cc; run freetype-make make -j"$J"; run freetype-install make install; }
zip() { cmk zip "$(src libzip)" -DENABLE_BZIP2=OFF -DENABLE_LZMA=OFF -DENABLE_ZSTD=OFF -DENABLE_GNUTLS=OFF -DENABLE_COMMONCRYPTO=OFF -DENABLE_OPENSSL=ON -DOPENSSL_ROOT_DIR="$L" -DOPENSSL_INCLUDE_DIR="$L/include" -DOPENSSL_CRYPTO_LIBRARY="$L/lib/libcrypto.a" -DOPENSSL_SSL_LIBRARY="$L/lib/libssl.a" -DZLIB_INCLUDE_DIR="$L/include" -DZLIB_LIBRARY="$L/lib/libz.a" -DBUILD_TOOLS=OFF -DBUILD_REGRESS=OFF -DBUILD_OSSFUZZ=OFF -DBUILD_EXAMPLES=OFF -DBUILD_DOC=OFF; }
sodium() {
  local D; D=$(src libsodium); [ -f "$D/.argon2" ] || { patch -d "$D" -p1 --no-backup-if-mismatch -s < "$HERE/sodium/argon2-simd.patch"; : > "$D/.argon2"; }
  folder sodium; conf sodium "$(src libsodium)/configure" "${HOST[@]}" --disable-asm --disable-ssp --disable-pie CFLAGS="$F"; run sodium-make make -j"$J"; run sodium-install make install
}
magick() {
  # Only the formats of magick/coders-list.h are linked, and the limits of magick/policy.xml stand in the program: no missing file opens them again
  local M; M=$(src ImageMagick); cp "$HERE/magick/coders-list.h" "$M/coders/coders-list.h"; python3 -I "$HERE/magick/policy.py" "$HERE/magick/policy.xml" "$M/MagickCore/policy-private.h"
  [ -f "$M/.limits" ] || { patch -d "$M" -p1 --no-backup-if-mismatch -s < "$HERE/magick/limits.patch"; : > "$M/.limits"; }
  folder magick; ac_cv_func_execvp=no ac_cv_func_fork=no ac_cv_func_vfork=no conf magick "$M/configure" "${HOST[@]}" --prefix=/usr --without-modules --enable-zero-configuration --without-tiff --disable-openmp --disable-opencl --disable-docs --without-utilities --without-perl --without-magick-plus-plus --without-x --without-bzlib --without-djvu --without-dps --without-fftw --without-fontconfig --without-gslib --without-gvc \
    --without-heic --without-jbig --without-jxl --without-lcms --without-lqr --without-lzma --without-openexr --without-openjp2 --without-pango --without-raqm --without-raw --without-rsvg --without-wmf --without-xml --without-zstd --without-zip --without-uhdr --with-quantum-depth=16 --disable-hdri \
    CFLAGS="$F" CPPFLAGS="-I$L/include -I$L/include/freetype2" LDFLAGS="-L$L/lib"
  run magick-make make -j"$J" MagickCore/libMagickCore-7.Q16.la MagickWand/libMagickWand-7.Q16.la; run magick-install make install DESTDIR="$WORK/obj/magick-root"
  cp -a "$WORK/obj/magick-root/usr/include/ImageMagick-7" "$L/include/"; cp "$WORK"/obj/magick-root/usr/lib/libMagick*.a "$L/lib/"
  local f; for f in "$WORK"/obj/magick-root/usr/lib/pkgconfig/*.pc; do sed "s|^prefix=.*|prefix=$L|; s|^\\(libdir\\|includedir\\|includearchdir\\)=/usr|\\1=$L|; s|^Libs: .*libname}\$|& -lwebpmux -lwebpdemux -lwebp -lsharpyuv|" "$f" > "$L/lib/pkgconfig/$(basename "$f")"; done
}
pq() {
  # The client library has no scanner of its own; configure asks for flex all the same. Any real use of this stand-in fails.
  printf '%s\n' '#!/bin/sh' '[ "$1" = --version ] && { echo "flex 2.6.4"; exit 0; }; echo "flex is not here" >&2; exit 1' > "$WORK/bin/flex"; chmod +x "$WORK/bin/flex"
  local P; P=$(src postgresql); folder pq; FLEX=$WORK/bin/flex conf pq "$P/configure" --host=wasm32-wasmer-wasi --build=x86_64-pc-linux-gnu --prefix="$L" --sysconfdir=/etc/postgresql --with-template=linux --with-system-tzdata=/usr/share/zoneinfo --disable-rpath --without-readline --without-icu --without-zlib --with-openssl CFLAGS="$F" CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib" LIBS="-lssl -lcrypto"
  run pq-headers make -C src/backend generated-headers; for d in src/common src/port src/interfaces/libpq; do run "pq-$(basename "$d")" make -C "$d" -j"$J" $([ "$d" = src/interfaces/libpq ] && echo libpq.a); done
  # one archive in place of three, and the public headers
  rm -f "$L/lib/libpq.a"; wasixar qcLsD "$L/lib/libpq.a" src/interfaces/libpq/libpq.a src/common/libpgcommon_shlib.a src/port/libpgport_shlib.a
  mkdir -p "$L/include/libpq"; cp "$P"/src/interfaces/libpq/libpq-{fe,events}.h "$P/src/include/postgres_ext.h" "$P/src/include/pg_config_manual.h" src/include/pg_config.h "$L/include/"; cp "$P/src/include/libpq/libpq-fs.h" "$L/include/libpq/"
}
php() {
  local P T=$WORK/obj/php${TAG:-} p; P=$(src php)
  # The tree of this build: the release, the two extensions of PECL, the patches in their order
  [ -f "$T/.patched" ] || { rm -rf "${T:?}"; cp -a "$P" "$T"; cp -a "$(src imagick)" "$T/ext/imagick"; cp -a "$(src igbinary)" "$T/ext/igbinary"; for p in "$HERE"/patches/*.patch ${PATCHES:-}; do echo "patch $(basename "$p")"; patch -d "$T" -p1 --no-backup-if-mismatch -s < "$p"; done; : > "$T/.patched"; }
  cd "$T"; local i=$L/include o="${OPT:--O2 -flto} -g0 -ffp-contract=off -fvisibility=hidden -ffile-prefix-map=$WORK=."
  [ -f Makefile ] || {
    run php-buildconf ./buildconf --force
    export WASIXCC_INCLUDE_CPP_SYMBOLS=yes WASIX_64BIT_LONG_PATCH=yes PROG_SENDMAIL=/usr/sbin/sendmail PHP_BUILD_SYSTEM="clang (WASIX)" PHP_UNAME=WASIX CURL_CFLAGS="-I$i" CURL_LIBS="-lcurl -lssl -lcrypto -lz" ZLIB_CFLAGS="-I$i" ZLIB_LIBS=-lz LIBXML_CFLAGS="-I$i/libxml2" LIBXML_LIBS="-lxml2 -lz" SQLITE_CFLAGS="-I$i" SQLITE_LIBS=-lsqlite3 \
      OPENSSL_CFLAGS="-I$i" OPENSSL_LIBS="-lssl -lcrypto" ICU_CFLAGS="-I$i -DU_DISABLE_RENAMING=1" ICU_CXXFLAGS="-DUNISTR_FROM_CHAR_EXPLICIT=explicit -DUNISTR_FROM_STRING_EXPLICIT=explicit" ICU_LIBS="-licuio -licui18n -licuuc -licudata" PNG_CFLAGS="-I$i/libpng16" PNG_LIBS="-lpng16 -lz" JPEG_CFLAGS="-I$i" JPEG_LIBS=-ljpeg FREETYPE2_CFLAGS="-I$i/freetype2" FREETYPE2_LIBS="-lfreetype -lpng16 -lz" \
      WEBP_CFLAGS="-I$i" WEBP_LIBS="-lwebp -lsharpyuv" LIBZIP_CFLAGS="-I$i" LIBZIP_LIBS="-lzip -lcrypto -lz" LIBSODIUM_CFLAGS="-I$i" LIBSODIUM_LIBS=-lsodium ONIG_CFLAGS="-I$i" ONIG_LIBS=-lonig PGSQL_CFLAGS="-I$i" PGSQL_LIBS="-lpq -lssl -lcrypto"
    # The probes link small programs again and again: without LTO, else they take minutes
    conf php-configure ./configure --host=wasm32-wasi --target=wasm32-wasi --build=x86_64-pc-linux-gnu --prefix=/usr/bin --enable-fd-setsize=8192 --enable-static --disable-shared --disable-cgi --disable-phpdbg --disable-rpath --disable-zend-signals --with-valgrind=no \
      --enable-opcache --disable-opcache-jit --disable-huge-code-pages --with-pcre-jit=no --enable-fiber-asm --with-zlib --with-openssl --enable-mbstring --enable-mbregex --with-iconv --enable-bcmath --enable-gd --enable-exif --with-jpeg --with-freetype --with-webp --with-curl --with-mysqli=mysqlnd --with-pdo-mysql=mysqlnd \
      --with-zip --with-sodium --with-pgsql="$L" --with-pdo-pgsql="$L" --enable-intl --with-pdo-sqlite --enable-ftp --enable-soap --enable-igbinary --with-imagick --program-suffix=.wasm CFLAGS="-O2" CXXFLAGS="-O2" LDFLAGS="-L$L/lib" LIBS="-L$L/lib"
    sed -i -E "s|^(CFLAGS_CLEAN = .*)-O2|\1$o|; s|^(CXXFLAGS_CLEAN = .*)-O2|\1$o|; s|^(CFLAGS = .*)-O2|\1$o|; s|^(CXXFLAGS = .*)-O2|\1$o|" Makefile
    sed -i -E 's|^#define CONFIGURE_COMMAND .*|#define CONFIGURE_COMMAND ""|' main/build-defs.h
  }
  grep -E '^(C|CXX)FLAGS(_CLEAN)? =' Makefile | cut -c1-200
  export WASIXCC_INCLUDE_CPP_SYMBOLS=yes; run php-make make -j"$J" cli; ls -l sapi/cli/php
}
FE=(--enable-threads --enable-bulk-memory --enable-bulk-memory-opt --enable-exception-handling --enable-reference-types --enable-multivalue --enable-mutable-globals --enable-nontrapping-float-to-int --enable-sign-ext --enable-simd --enable-tail-call --enable-extended-const)
opt() {
  nice -n 19 "$WASIXCC_BINARYEN_LOCATION/bin/wasm-opt" "${FE[@]}" ${WOPT:--O3} --emit-exnref --no-validation $([ "${NAMES:-yes}" = no ] || echo -g) "$WORK/obj/php${TAG:-}/sapi/cli/php" -o "$WORK/out/php${TAG:-}.wasm"
  # Nothing of the computer that built it stands in the program, so that every computer gets the same bytes
  if grep -a -o -E "$WORK[ -~]{0,80}" "$WORK/out/php${TAG:-}.wasm" || grep -a -o -w -F -e "$(uname -n)" "$WORK/out/php${TAG:-}.wasm"; then echo "the program names the computer that built it" >&2; exit 5; fi
  ls -l "$WORK/out/php${TAG:-}.wasm"
}
pack() {
  : "${WASMER:?}"; local P=$WORK/pkg f d l n; rm -rf "${P:?}"; mkdir -p "$P"/{modules,ssl/certs,icu,composer,licences}
  cp "$WORK/out/php${TAG:-}.wasm" "$P/modules/php"; cp "$L"/share/icu/*/icudt*l.dat "$P/icu/"; cp "$(src openssl)/apps/openssl.cnf" "$P/ssl/"
  # The one list of authorities of our guests (libs/azci-tools/ca-bundle)
  cp "${CA:-$HERE/../ca-bundle/ca-bundle.pem}" "$P/ssl/cacert.pem"; cp "$P/ssl/cacert.pem" "$P/ssl/certs/ca-certificates.crt"
  [ -z "${COMPOSER:-}" ] || { echo "564e8ef1c09f08d3e3244b652e61379ee5153a8ea014debce0490ac9f81ec8de  $COMPOSER" | sha256sum -c --quiet; cp "$COMPOSER" "$P/composer/composer.phar"; }
  while IFS=$'\t' read -r f _ _ d _ l; do [ "$l" = - ] || cp "$S/$d/$l" "$P/licences/${d%%-[0-9]*}.txt"; done < <(rows)
  d=$(src php); cp "$d/Zend/LICENSE" "$P/licences/Zend.txt"; cp "$d/ext/mbstring/libmbfl/LICENSE" "$P/licences/libmbfl.txt"
  # parts of PHP, of libwebp and of the libc without a file of their own in what was unpacked
  cp "$(src libjpeg-turbo)/README.ijg" "$P/licences/libjpeg-ijg.txt"
  for n in gd timelib libbcmath xxhash libwebp-patents musl wasix-libc llvm; do cp "$HERE/../install/licences/texts/$n.txt" "$P/licences/"; done
  sed -n '1,/^\*\//p' "$d/ext/pcre/pcre2lib/pcre2.h" > "$P/licences/pcre2.txt"; grep -q 'Redistribution and use' "$P/licences/pcre2.txt"
  { printf '%s\n' '[package]' 'entrypoint = "php"' '' '[fs]' '"/etc/ssl" = "./ssl"' '"/icu" = "./icu"' '"/usr/share/licenses/php" = "./licences"'
    [ -z "${COMPOSER:-}" ] || echo '"/composer" = "./composer"'
    printf '%s\n' '' '[[module]]' 'name = "php"' 'source = "./modules/php"' '' '[[command]]' 'name = "php"' 'module = "php"' 'runner = "https://webc.org/runner/wasi"' '' '[command.annotations.wasi]' 'atom = "php"'
    [ -z "${COMPOSER:-}" ] || printf '%s\n' '' '[[command]]' 'name = "composer"' 'module = "php"' 'runner = "https://webc.org/runner/wasi"' '' '[command.annotations.wasi]' 'atom = "php"' 'main-args = ["/composer/composer.phar"]'; } > "$P/wasmer.toml"
  # fixed file times: the packer writes them down, and the same input has to give the same bytes
  python3 -I -c 'import os, sys
for r, ds, fs in os.walk(sys.argv[1]):
    for n in ds + fs: os.utime(os.path.join(r, n), (1750000000, 1750000000), follow_symlinks=False)
os.utime(sys.argv[1], (1750000000, 1750000000))' "$P"
  rm -f "$WORK/out/php${TAG:-}.webc"; "$WASMER" package build "$P" -o "$WORK/out/php${TAG:-}.webc" > /dev/null; sha256sum "$WORK/out/php${TAG:-}.webc"
}
for s in "$@"; do T0=$SECONDS; case $s in
  all) "$0" fetch unpack native libs php opt pack ;;
  libs) "$0" zlib openssl curl sqlite xml icu onig png jpeg webp freetype zip sodium magick pq ;;
  curl) (curl_) ;;
  fetch) (fetch_all) ;;
  unpack|native|ingest|icuhost|zlib|openssl|sqlite|xml|icu|onig|png|jpeg|webp|freetype|zip|sodium|magick|pq|php|opt|pack) ("$s") ;;
  *) echo "no stage $s" >&2; exit 2 ;; esac; echo "[$s] $((SECONDS - T0)) s"; done
