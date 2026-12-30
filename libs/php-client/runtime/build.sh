#!/bin/bash
# Builds php.wasm (PHP 8.3 for browsers) from the pinned sources of sources.txt. Linux on x86-64 or aarch64, bash, make, cc, perl, pkg-config,
# python3, curl, xz. Same input, same bytes. The tools are those for the processor of this machine; the result is one file for all.
#
#   WORK=/dir/of/its/own bash build.sh [STAGE...]     stages: fetch tools zlib xml php link pack
#   JOBS=4 compilers at once, NICE="chrt -i 0 nice -n 19" the prefix of every compiler run.
#
# WORK/dl downloads, WORK/tc tools, WORK/src sources, WORK/obj build folders, WORK/out the result.
set -euo pipefail
export LC_ALL=C TZ=UTC SOURCE_DATE_EPOCH=1765929600
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
: "${WORK:?set WORK to an empty folder of its own}"
JOBS=${JOBS:-4}
NICE=${NICE:-nice -n 19}
mkdir -p "$WORK"/{dl,tc,src,obj,out,lib}
echo $$ > "$WORK/build.pid"
WORK=$(cd "$WORK" && pwd)
PHP=php-8.3.38
em=$WORK/tc/install/emscripten
export EM_CONFIG=$WORK/tc/emconfig.py EMCC_CORES=$JOBS EM_CACHE=$WORK/tc/cache
# The tools for this machine. Any other processor stops here, before a download: nothing is emulated.
cpu=$(uname -m)
case $cpu in
  x86_64) node_name=node-v22.24.0-linux-x64 em_file=wasm-binaries-7.0.5.tar.xz ;;
  aarch64) node_name=node-v22.24.0-linux-arm64 em_file=wasm-binaries-arm64-7.0.5.tar.xz ;;
  *) echo "[build] no tools for the processor $cpu, only for x86_64 and aarch64" >&2; exit 1 ;;
esac
export NODE_OF_BUILD=$WORK/tc/$node_name/bin/node

# -Oz: the download counts more than the run time (numbers in STATE). The new wasm exceptions carry setjmp/longjmp, because a
# JavaScript frame between PHP and its caller would forbid to suspend (JSPI).
# Integers of 64 bits, as on every server: PHP has them for x32, where pointers are small as well.
CFLAGS_ALL="${OPT:--Oz} -DZEND_ENABLE_ZVAL_LONG64=1 -sSUPPORT_LONGJMP=wasm -sWASM_LEGACY_EXCEPTIONS=0 -fno-ident -ffile-prefix-map=$WORK=. -Wno-everything"

note() { echo "[build] $*"; }

right() { # right FILE PATH: whether PATH has the SHA-256 that sources.txt gives FILE
  local sum
  sum=$(awk -v file="$1" '$1 == file { print $2 }' "$here/sources.txt")
  [ "${#sum}" = 64 ] && echo "$sum  $2" | sha256sum -c --quiet || { echo "[build] $2 has not the SHA-256 of $1" >&2; exit 1; }
}

fetch() {
  local file sum url rest
  while read -r file sum url rest; do
    case $file in ''|'#'*) continue ;; esac
    case $rest in *tool-*) [ "${rest##*tool-}" = "$cpu" ] || continue ;; esac
    if [ ! -f "$WORK/dl/$file" ]; then
      note "download $url"
      curl -fsSL --max-time 1800 -o "$WORK/dl/$file.part" "$url"
      right "$file" "$WORK/dl/$file.part"
      mv "$WORK/dl/$file.part" "$WORK/dl/$file"
    fi
    right "$file" "$WORK/dl/$file"
  done < "$here/sources.txt"
}

unpack() { # unpack FILE FOLDER: once for each file
  [ -f "$2/.unpacked-$1" ] && return 0
  right "$1" "$WORK/dl/$1"
  note "unpack $1"
  $NICE tar xJf "$WORK/dl/$1" -C "$2"
  : > "$2/.unpacked-$1"
}

tools() {
  unpack "$em_file" "$WORK/tc"
  unpack "$node_name.tar.xz" "$WORK/tc"
  # Emscripten runs this file as Python. The folders come from the environment, so no path is a part of the program.
  cat > "$EM_CONFIG" <<'END'
import os
LLVM_ROOT = os.path.join(os.path.dirname(os.environ['EM_CONFIG']), 'install', 'bin')
BINARYEN_ROOT = os.path.join(os.path.dirname(os.environ['EM_CONFIG']), 'install')
NODE_JS = os.environ['NODE_OF_BUILD']
END
  [ -d "$EM_CACHE" ] || cp -a "$em/cache" "$EM_CACHE"
}

zlib() {
  unpack zlib-1.4.tar.xz "$WORK/src"
  local o=$WORK/obj/zlib f
  mkdir -p "$o"
  cd "$WORK/src/zlib-1.4"
  for f in adler32 compress crc32 deflate gzclose gzlib gzread gzwrite infback inffast inflate inftrees trees uncompr zutil; do
    echo "$f"
  done | $NICE xargs -P "$JOBS" -I{} "$em/emcc" $CFLAGS_ALL -DHAVE_UNISTD_H=1 -c {}.c -o "$o/{}.o"
  mkdir -p "$WORK/lib/include"
  cp zlib.h zconf.h "$WORK/lib/include/"
  # A new archive each time: into one that is there the members go in another order, and the program gets other bytes.
  "$em/emar" rcsD "$WORK/lib/libz-new.a" "$o"/*.o
  mv "$WORK/lib/libz-new.a" "$WORK/lib/libz.a"
}

xml() {
  unpack libxml2-2.15.4.tar.xz "$WORK/src"
  mkdir -p "$WORK/obj/xml"
  cd "$WORK/obj/xml"
  # What PHP's extensions use. No threads, no network, no catalog, no iconv (UTF-8, UTF-16, Latin-1 and ASCII are built in), no modules.
  [ -f Makefile ] || $NICE "$em/emconfigure" "$WORK/src/libxml2-2.15.4/configure" --host=wasm32-unknown-emscripten --disable-shared \
    --enable-static --prefix="$WORK/lib" CFLAGS="$CFLAGS_ALL" --without-threads --without-http --without-catalog --without-iconv --without-icu \
    --without-modules --without-debug --without-python --without-readline --without-history --without-zlib --without-schematron --without-docs
  $NICE "$em/emmake" make -j "$JOBS" libxml2.la >/dev/null
  mkdir -p "$WORK/lib/include"
  cp -r "$WORK/src/libxml2-2.15.4/include/libxml" "$WORK/lib/include/"
  cp include/libxml/xmlversion.h "$WORK/lib/include/libxml/"
  cp .libs/libxml2.a "$WORK/lib/libxml2.a"
}

php_source() {
  unpack php-8.3.38.tar.xz "$WORK/src"
  local p
  for p in "$here"/patches/*.patch; do
    [ -f "$p" ] || continue
    [ -f "$WORK/src/$PHP/.patched-$(basename "$p")" ] && continue
    note "patch $(basename "$p")"
    patch -d "$WORK/src/$PHP" -p1 --no-backup-if-mismatch < "$p"
    : > "$WORK/src/$PHP/.patched-$(basename "$p")"
  done
}

php_run_configure() {
  # --build has one fixed name on every machine, so that it cannot change the result.
  # Checks that would run a program: the answers for this machine. The rest is as on any Linux with musl.
  export ac_cv_header_ucontext_h=yes php_cv_sizeof_intmax_t=8 ac_cv_func_mmap_fixed_mapped=yes php_cv_shm_mmap_anon=yes php_cv_shm_ipc=no \
    ac_cv_func_getaddrinfo=yes ac_cv_func_fnmatch_works=yes ac_cv_crypt_blowfish=yes cv_php_mbstring_stdarg=yes ac_cv_func_memcpy=yes \
    php_cv_iconv_errno=yes php_cv_iconv_ignore=yes ac_cv_func_utime_null=yes ac_cv_write_stdout=yes ac_cv_time_r_type=POSIX \
    ac_cv_what_readdir_r=POSIX php_cv_lib_cookie_io_functions_use_off64_t=no
  # Not there in a browser: programs, users, sockets of the system.
  export ac_cv_func_fork=no ac_cv_func_vfork=no ac_cv_func_sigsetjmp=no ac_cv_func_getpwnam_r=no ac_cv_func_getgrnam_r=no ac_cv_func_dlopen=no \
    ac_cv_lib_dl_dlopen=no ac_cv_func_forkx=no ac_cv_func_sigaction=no ac_cv_func_setitimer=no ac_cv_func_getloadavg=no \
    ac_cv_func_syslog=no ac_cv_func_res_nsearch=no ac_cv_func_res_search=no ac_cv_func_dns_search=no ac_cv_func_getifaddrs=no
  LIBXML_CFLAGS="-I$WORK/lib/include" LIBXML_LIBS="$WORK/lib/libxml2.a" ZLIB_CFLAGS="-I$WORK/lib/include" ZLIB_LIBS="$WORK/lib/libz.a" \
  PHP_UNAME="Linux" CONFIGURE_COMMAND="" \
  $NICE "$em/emconfigure" "$WORK/src/$PHP/configure" --host=wasm32-unknown-emscripten --build=x86_64-pc-linux-gnu --prefix=/php \
    --with-config-file-path=/php --disable-all --enable-embed=static --disable-cli --disable-cgi --disable-phpdbg --disable-shared --enable-static \
    --without-pear --without-pcre-jit --disable-zend-signals --disable-opcache-jit --disable-rpath --disable-gcc-global-regs \
    --enable-ctype --enable-tokenizer --enable-session --enable-filter --enable-mbstring --disable-mbregex \
    --enable-mysqlnd --disable-mysqlnd-compression-support --with-mysqli=mysqlnd --enable-pdo --with-pdo-mysql=mysqlnd --with-zlib \
    --with-libxml --enable-xml --enable-dom --enable-simplexml --enable-xmlreader --enable-xmlwriter \
    CFLAGS="$CFLAGS_ALL" > configure.log 2>&1 || { tail -40 configure.log; exit 1; }
}

php_configure() {
  mkdir -p "$WORK/obj/php"
  cd "$WORK/obj/php"
  [ -f Makefile ] || php_run_configure
  # What configure cannot find out: the C stack has a known end, a block of memory can be shared (with nobody), there is no mremap,
  # no host name and no database of the system to ask. And no folder of this machine goes into the program.
  sed -i -e 's|^/\* #undef ZEND_CHECK_STACK_LIMIT \*/|#define ZEND_CHECK_STACK_LIMIT 1|' \
    -e 's|^/\* #undef HAVE_SHM_MMAP_ANON \*/|#define HAVE_SHM_MMAP_ANON 1|' \
    -e 's|^#define HAVE_MREMAP 1|/* #undef HAVE_MREMAP */|' -e 's|^#define HAVE_FUNC_ATTRIBUTE_IFUNC 1|/* #undef HAVE_FUNC_ATTRIBUTE_IFUNC */|' \
    main/php_config.h
  sed -i -E 's|^#define CONFIGURE_COMMAND .*|#define CONFIGURE_COMMAND ""|' main/build-defs.h
  grep -q '^#define ZEND_CHECK_STACK_LIMIT 1' main/php_config.h && grep -q '^#define HAVE_SHM_MMAP_ANON 1' main/php_config.h
}

php() {
  php_source
  php_configure
  local f
  cd "$WORK/obj/php"
  $NICE "$em/emmake" make -j "$JOBS" libphp.la > make.log 2>&1 || { grep -m 20 -E "error|Error" make.log; exit 1; }
  # PHP builds the opcode cache only as a library of its own; here it is a part of the program.
  mkdir -p "$WORK/obj/opcache"
  for f in ZendAccelerator zend_accelerator_blacklist zend_accelerator_debug zend_accelerator_hash zend_accelerator_module zend_persist \
    zend_persist_calc zend_file_cache zend_shared_alloc zend_accelerator_util_funcs shared_alloc_mmap; do
    echo "$f"
  done | $NICE xargs -P "$JOBS" -I{} "$em/emcc" $CFLAGS_ALL $(php_include) -c "$WORK/src/$PHP/ext/opcache/{}.c" -o "$WORK/obj/opcache/{}.o"
}

php_include() {
  local p=$WORK/obj/php s=$WORK/src/$PHP
  echo "-D_GNU_SOURCE -I$p -I$p/main -I$s -I$s/main -I$s/Zend -I$p/Zend -I$s/TSRM -I$s/ext/date/lib -I$p/ext/date/lib -DHAVE_TIMELIB_CONFIG_H=1 -I$WORK/lib/include"
}

glue() { # the C files of this folder
  local o=$WORK/obj/glue f
  mkdir -p "$o"
  for f in azl_fs azl_sapi azl_stream; do
    $NICE "$em/emcc" $CFLAGS_ALL -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare $(php_include) -c "$here/c/$f.c" -o "$o/$f.o"
  done
}

# The C stack lies below everything else: a stack that runs over ends in a trap and not in the data.
link() {
  glue
  $NICE "$em/emcc" $CFLAGS_ALL "$WORK"/obj/glue/*.o "$WORK"/obj/opcache/*.o "$WORK/obj/php/libs/libphp.a" "$WORK/lib/libxml2.a" "$WORK/lib/libz.a" -o "$WORK/out/${OUT:-php.wasm}" \
    -sSTANDALONE_WASM --no-entry -sALLOW_MEMORY_GROWTH -sINITIAL_MEMORY=8MB -sMAXIMUM_MEMORY=1GB -sSTACK_SIZE=2MB -sERROR_ON_UNDEFINED_SYMBOLS=1 \
    -Wl,--export=__stack_pointer -Wl,--stack-first ${LINK:-}
  ls -l "$WORK/out/${OUT:-php.wasm}"
}

pack() { "$NODE_OF_BUILD" --experimental-wasm-exnref "$here/pack.mjs" "$WORK/out" "$WORK"; }

for stage in "${@:-all}"; do
  case $stage in
    all) fetch; tools; zlib; xml; php; link; pack ;;
    fetch|tools|zlib|xml|php_source|php_configure|php|glue|link|pack) "$stage" ;;
    *) echo "no stage $stage" >&2; exit 2 ;;
  esac
done
