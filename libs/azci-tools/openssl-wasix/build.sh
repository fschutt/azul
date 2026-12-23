#!/usr/bin/env bash
# openssl-wasix/build.sh: the program openssl for WASIX, run in the unpacked OpenSSL release (row kind "tree"). The row mounts the tree at /openssl.
# One program with everything in it: the legacy provider too (`openssl pkcs12 -legacy`), as there is nothing to load at run time (no-module).
# openssl.cnf is read from /openssl/ssl, because azci mounts its authorities over /etc/ssl; the authorities come from SSL_CERT_FILE, which azci sets in
# every guest, or from -CAfile.
# Without: assembler code, UDP (DTLS and QUIC), engines, async jobs, the locked memory for keys (mlock is missing).
# Needs: wasixcc on PATH with its pinned toolchain, a host make, perl.
set -euo pipefail
: "${AZCI_STAGE:?}"
TOP="$(cd .. && pwd)"; J="${AZCI_JOBS:-2}"
run() { local log="$TOP/$1.log"; shift; "$@" > "$log" 2>&1 || { if grep -m 40 -E 'error|undefined|Error' "$log" >&2; then echo "--" >&2; fi; tail -n 15 "$log" >&2; echo "openssl: $* failed" >&2; exit 4; }; }
export WASIXCC_WASM_EXCEPTIONS=no WASIXCC_AUTOCONF_WORKAROUNDS=yes SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1764633600}"
# wasixcc has -fPIC only together with exceptions, and this is one program. The wrapper lies on PATH, and the source paths in the program are relative: so
# `openssl version -a` says the same from any folder
mkdir -p "$TOP/wbin"
printf '%s\n' '#!/bin/bash' "a=(-ffile-prefix-map=$TOP=.)"' ; for x in "$@"; do [ "$x" = -fPIC ] || a+=("$x"); done; exec wasixcc "${a[@]}"' > "$TOP/wbin/wcc"; chmod +x "$TOP/wbin/wcc"
export PATH="$TOP/wbin:$PATH"
run openssl env -u CC -u AR -u RANLIB ./Configure linux-generic32 no-asm no-shared no-dso no-module no-engine no-tests no-docs no-secure-memory no-afalgeng no-async no-dgram no-dtls no-quic \
  --prefix=/openssl --libdir=lib --openssldir=/openssl/ssl CC=wcc AR=wasixar RANLIB=wasixranlib CFLAGS="-O2 -g0 -pthread"
run openssl-make make -j"$J" build_programs
[ "$(head -c 4 apps/openssl | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "openssl: apps/openssl is no wasm file" >&2; exit 5; }
mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/ssl"
cp apps/openssl "$AZCI_STAGE/bin/openssl"; chmod 0755 "$AZCI_STAGE/bin/openssl"
cp apps/openssl.cnf "$AZCI_STAGE/ssl/openssl.cnf"; cp LICENSE.txt "$AZCI_STAGE/"
