#!/usr/bin/env bash
# wget-wasix/build.sh <libs|wget>: GNU wget as a WASIX program with TLS, zlib and IPv6, run in the patched release (row kind "tree"; the releases of zlib and
# OpenSSL are unpacked next to it). The row mounts the tree at /wget.
# The authorities are read from /etc/ssl/certs, where azci mounts its list; none are built in. Without Metalink, PCRE, international host names, the list
# of public suffixes and translations.
# Needs: wasixcc on PATH with its pinned toolchain, a host make, perl.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe wget
needs wasixcc make perl
HERE="$(cd "$(dirname "$0")" && pwd)"; TOP="$(cd .. && pwd)"; L="$TOP/libs"; LOGS="$TOP"
case "${1:-}" in
libs) exec bash "$HERE/../curl-wasix/build.sh" libs ;;
wget)
  : "${AZCI_STAGE:?}"
  export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes CC="$TOP/wbin/wcc" AR=wasixar RANLIB=wasixranlib
  run configure ./configure "${HOST[@]}" --prefix=/wget --sysconfdir=/etc --disable-nls --disable-rpath --disable-iri --disable-pcre --disable-pcre2 \
    --without-libpsl --without-metalink --without-cares --without-libuuid --with-ssl=openssl --with-libssl-prefix="$L" --with-zlib --with-openssl=no \
    CFLAGS="-O2 -g0 -pthread -ffile-prefix-map=$TOP=." CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib" LIBS="-lssl -lcrypto -lz" OPENSSL_CFLAGS="-I$L/include" OPENSSL_LIBS="-L$L/lib -lssl -lcrypto" \
    ZLIB_CFLAGS="-I$L/include" ZLIB_LIBS="-L$L/lib -lz" PKG_CONFIG=false
  # `wget --version` says how it was compiled: without the folder of this machine, so that two builds are the same file
  run make-lib make -C lib -j"$J"; run make-version make -C src version.c; sed -i "s|$TOP|.|g" src/version.c
  run make-src make -C src -j"$J" wget
  program src/wget wget
  cp COPYING "$AZCI_STAGE/"; cp ../openssl-*/LICENSE.txt "$AZCI_STAGE/LICENSE.openssl"; cp ../zlib-*/LICENSE "$AZCI_STAGE/LICENSE.zlib"
  ;;
*) echo "usage: build.sh libs|wget" >&2; exit 2 ;;
esac
