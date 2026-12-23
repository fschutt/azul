#!/usr/bin/env bash
# wget-wasix/build.sh <libs|wget>: GNU wget as a WASIX program with TLS, zlib and IPv6, run in the patched release (row kind "tree"; the releases of zlib and
# OpenSSL are unpacked next to it). The row mounts the tree at /wget.
# The authorities are read from /etc/ssl/certs, where azci mounts its list; none are built in. Without Metalink, PCRE, international host names, the list
# of public suffixes and translations.
# Needs: wasixcc on PATH with its pinned toolchain, a host make, perl.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; TOP="$(cd .. && pwd)"; J="${AZCI_JOBS:-2}"; L="$TOP/libs"
run() { local log="$TOP/$1.log"; shift; "$@" > "$log" 2>&1 || { if grep -m 40 -E 'error|undefined|Error' "$log" >&2; then echo "--" >&2; fi; tail -n 15 "$log" >&2; echo "wget: $* failed" >&2; exit 4; }; }
folder() { local d; for d in "$TOP/$1"*/; do [ -d "$d" ] && { echo "${d%/}"; return; }; done; echo "no folder $1 in $TOP" >&2; return 2; }
case "${1:-}" in
libs) exec bash "$HERE/../curl-wasix/build.sh" libs ;;
wget)
  : "${AZCI_STAGE:?}"
  export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes CC="$TOP/wbin/wcc" AR=wasixar RANLIB=wasixranlib
  run configure ./configure --host=wasm32-wasmer-wasi --build=x86_64-pc-linux-gnu --prefix=/wget --sysconfdir=/etc --disable-nls --disable-rpath --disable-iri --disable-pcre --disable-pcre2 \
    --without-libpsl --without-metalink --without-cares --without-libuuid --with-ssl=openssl --with-libssl-prefix="$L" --with-zlib --with-openssl=no \
    CFLAGS="-O2 -g0 -pthread -ffile-prefix-map=$TOP=." CPPFLAGS="-I$L/include" LDFLAGS="-L$L/lib" LIBS="-lssl -lcrypto -lz" OPENSSL_CFLAGS="-I$L/include" OPENSSL_LIBS="-L$L/lib -lssl -lcrypto" \
    ZLIB_CFLAGS="-I$L/include" ZLIB_LIBS="-L$L/lib -lz" PKG_CONFIG=false
  # `wget --version` says how it was compiled: without the folder of this machine, so that two builds are the same file
  run make-lib make -C lib -j"$J"; run make-version make -C src version.c; sed -i "s|$TOP|.|g" src/version.c
  run make-src make -C src -j"$J" wget
  [ "$(head -c 4 src/wget | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "wget: src/wget is no wasm file" >&2; exit 5; }
  mkdir -p "$AZCI_STAGE/bin"; cp src/wget "$AZCI_STAGE/bin/wget"; chmod 0755 "$AZCI_STAGE/bin/wget"
  cp COPYING "$AZCI_STAGE/"; cp "$(folder openssl-)/LICENSE.txt" "$AZCI_STAGE/LICENSE.openssl"; cp "$(folder zlib-)/LICENSE" "$AZCI_STAGE/LICENSE.zlib"
  ;;
*) echo "usage: build.sh libs|wget" >&2; exit 2 ;;
esac
