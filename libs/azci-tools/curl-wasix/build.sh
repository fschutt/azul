#!/usr/bin/env bash
# curl-wasix/build.sh <libs|openssl|curl|libcurl>: curl as a WASIX program with TLS, HTTP/2, zlib, IPv6 and Unix sockets, run in the unpacked release (row kind
# "tree"; one build line per step; the releases of zlib, OpenSSL and nghttp2 are unpacked next to it). The row mounts the tree at /curl.
# The authorities are read from /etc/ssl/certs/ca-certificates.crt, or from the file that SSL_CERT_FILE or CURL_CA_BUNDLE names; none are built in.
# "libs" is for wget-wasix/build.sh too. "libcurl" makes the library for another program instead (git-wasix/build.sh), into the folder libs beside the source; curl is then one of the releases next to it.
# "openssl" makes only OpenSSL into the same folder, for a program that has the other libraries in its own release (cmake/build.sh). A program with C++
# exceptions sets WASIXCC_WASM_EXCEPTIONS=yes for it.
# Needs: wasixcc on PATH with its pinned toolchain, a host make, perl.
set -euo pipefail
SRC=$PWD; TOP="$(cd .. && pwd)"; J="${AZCI_JOBS:-2}"; L="$TOP/libs"
folder() { local d; for d in "$TOP/$1"*/; do [ -d "$d" ] && { echo "${d%/}"; return; }; done; echo "no folder $1 in $TOP" >&2; return 2; }
run() { local log="$TOP/$1.log"; shift; "$@" > "$log" 2>&1 || { if grep -m 40 -E 'error|undefined|Error' "$log" >&2; then echo "--" >&2; fi; tail -n 15 "$log" >&2; echo "curl: $* failed" >&2; exit 4; }; }
export WASIXCC_WASM_EXCEPTIONS="${WASIXCC_WASM_EXCEPTIONS:-no}" WASIXCC_AUTOCONF_WORKAROUNDS=yes
export CC="$TOP/wbin/wcc" AR=wasixar RANLIB=wasixranlib
OPT="-O2 -g0 -pthread -ffile-prefix-map=$TOP=."
HOST=(--host=wasm32-wasmer-wasi --build=x86_64-pc-linux-gnu)
# the same curl for both: TLS, HTTP/2, zlib, IPv6, Unix sockets, the authorities of the guest
configured() {
  run configure ./configure "${HOST[@]}" --prefix=/curl --disable-shared --enable-static --disable-ldap --disable-manual --enable-ipv6 --enable-unix-sockets --enable-threaded-resolver \
    --with-openssl="$L" --with-zlib="$L" --with-nghttp2="$L" --without-libpsl --without-brotli --without-zstd --without-libidn2 --without-librtmp --without-libssh2 \
    --with-ca-bundle=/etc/ssl/certs/ca-certificates.crt --without-ca-path CFLAGS="$OPT" CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib" PKG_CONFIG=false "$@"
}
prepared() {
  mkdir -p "$L" "$TOP/wbin"
  # zlib and OpenSSL ask for -fPIC, which wasixcc has only together with exceptions; everything is linked into one program
  printf '%s\n' '#!/bin/bash' 'a=(); for x in "$@"; do [ "$x" = -fPIC ] || a+=("$x"); done; exec wasixcc "${a[@]}"' > "$TOP/wbin/wcc"; chmod +x "$TOP/wbin/wcc"
}
openssl_made() {
  cd "$(folder openssl-)"
  # as for ruby-wasix: C code only; mlock, mprotect and the control messages of sockets are missing
  run openssl env -u CC -u AR -u RANLIB ./Configure linux-generic32 no-asm no-shared no-dso no-engine no-tests no-apps no-docs no-secure-memory no-afalgeng no-async no-dgram no-dtls no-quic no-ui-console \
    --prefix="$L" --libdir=lib --openssldir=/etc/ssl CC="$TOP/wbin/wcc" AR=wasixar RANLIB=wasixranlib CFLAGS="$OPT"
  # the folder of the modules (there are none) would stand in each program as the build folder of this machine
  run openssl-make make -j"$J" build_libs MODULESDIR=/usr/lib/ossl-modules; run openssl-install make install_dev MODULESDIR=/usr/lib/ossl-modules
}
case "${1:-}" in
openssl) prepared; openssl_made ;;
libs)
  prepared
  cd "$(folder zlib-)"; CFLAGS="$OPT" run zlib ./configure --static --prefix="$L"; run zlib-make make -j"$J" libz.a; run zlib-install make install
  # a program that needs no HTTP/2 (wget-wasix/build.sh) has no nghttp2 beside it
  if compgen -G "$TOP/nghttp2-*/" > /dev/null; then
    cd "$(folder nghttp2-)"; run nghttp2 ./configure "${HOST[@]}" --prefix="$L" --enable-lib-only --disable-shared --enable-static CFLAGS="$OPT"; run nghttp2-make make -j"$J"; run nghttp2-install make install
  fi
  openssl_made
  ;;
curl)
  : "${AZCI_STAGE:?}"
  configured --disable-docs
  run make make -j"$J"
  [ "$(head -c 4 src/curl | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "curl: src/curl is no wasm file" >&2; exit 5; }
  mkdir -p "$AZCI_STAGE/bin"; cp src/curl "$AZCI_STAGE/bin/curl"; chmod 0755 "$AZCI_STAGE/bin/curl"
  cp COPYING "$AZCI_STAGE/"; cp "$(folder openssl-)/LICENSE.txt" "$AZCI_STAGE/LICENSE.openssl"; cp "$(folder zlib-)/LICENSE" "$AZCI_STAGE/LICENSE.zlib"; cp "$(folder nghttp2-)/COPYING" "$AZCI_STAGE/LICENSE.nghttp2"
  ;;
libcurl)
  cd "$(folder curl-)"; configured --disable-docs --prefix="$L"; run libcurl make -C lib -j"$J"; run libcurl-install make -C lib install; run curl-headers make -C include install
  ;;
*) echo "usage: build.sh libs|openssl|curl|libcurl" >&2; exit 2 ;;
esac
