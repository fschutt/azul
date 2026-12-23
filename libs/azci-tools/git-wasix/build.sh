#!/usr/bin/env bash
# git-wasix/build.sh <libs|git>: git as WASIX programs, run in the unpacked release (row kind "tree"; the releases of zlib, OpenSSL, nghttp2, curl and
# PCRE2 lie next to it). git itself has no TLS: git-remote-https, which `git clone https://...` starts, has it from the same curl as the row curl.
# The tree is mounted at /git: bin/git, libexec/git-core with the other programs and the shell scripts (git submodule), share/git-core/templates.
# The authorities are read from /etc/ssl/certs/ca-certificates.crt, or from what GIT_SSL_CAINFO or http.sslCAInfo names; none are built in.
# Left out: gettext, Perl (git send-email), Python, Tcl/Tk, Expat (git http-push, the old WebDAV way), Rust.
# Needs: wasixcc on PATH with its pinned toolchain, a host make, perl.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; J="${AZCI_JOBS:-2}"; L="$(cd .. && pwd)/libs"
export WASIXCC_WASM_EXCEPTIONS=no
case "${1:-}" in
libs)
  bash "$HERE/../curl-wasix/build.sh" libs
  bash "$HERE/../curl-wasix/build.sh" libcurl
  bash "$HERE/../gnu-wasix/pcre2.sh"
  ;;
git)
  : "${AZCI_STAGE:?}"
  # uname_S: no section of config.mak.uname fits, so every switch stands here
  M=(uname_S=WASI prefix=/git gitexecdir=/git/libexec/git-core template_dir=/git/share/git-core/templates sysconfdir=/etc SHELL_PATH=/bin/sh
    NO_OPENSSL=1 NO_EXPAT=1 NO_PERL=1 NO_PYTHON=1 NO_TCLTK=1 NO_GETTEXT=1 NO_RUST=1 NO_GITWEB=1 NO_REGEX=NeedsStartEnd CSPRNG_METHOD=getentropy
    USE_LIBPCRE2=1 LIBPCREDIR=../pcre2 CURL_CFLAGS="-I$L/include" CURL_LDFLAGS="$L/lib/libcurl.a $L/lib/libnghttp2.a $L/lib/libssl.a $L/lib/libcrypto.a $L/lib/libz.a"
    SKIP_DASHED_BUILT_INS=YesPlease CC="$(cd .. && pwd)/wbin/wcc" AR=wasixar CFLAGS="-O2 -g0 -pthread -ffile-prefix-map=$PWD=. -I$L/include" LDFLAGS="-L$L/lib")
  P=(git git-remote-http git-http-backend git-daemon git-shell git-sh-i18n--envsubst)
  make -j"$J" "${M[@]}" "${P[@]}" > make.log 2>&1 || { grep -m 40 -E 'error|undefined|\*\*\*' make.log >&2; tail -n 5 make.log >&2; echo "git: make failed" >&2; exit 4; }
  # the scripts and the templates
  make "${M[@]}" $(sed -n 's/^SCRIPT_SH += \(.*\)\.sh$/\1/p; s/^SCRIPT_LIB += \(.*\)$/\1/p' Makefile) > scripts.log 2>&1 || { tail -n 20 scripts.log >&2; echo "git: the scripts failed" >&2; exit 4; }
  make -C templates "${M[@]}" DESTDIR="$AZCI_STAGE/root" install >> scripts.log 2>&1 || { tail -n 20 scripts.log >&2; echo "git: the templates failed" >&2; exit 4; }
  mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/libexec/git-core" "$AZCI_STAGE/share"
  mv "$AZCI_STAGE/root/git/share/git-core" "$AZCI_STAGE/share/git-core"; rm -r "$AZCI_STAGE/root"
  for p in "${P[@]}"; do
    [ "$(head -c 4 "$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "git: $p is no wasm file" >&2; exit 5; }
    case "$p" in git) to=bin ;; *) to=libexec/git-core ;; esac
    cp "$p" "$AZCI_STAGE/$to/$p"; chmod 0755 "$AZCI_STAGE/$to/$p"
  done
  for s in $(sed -n 's/^SCRIPT_SH += \(.*\)\.sh$/\1/p' Makefile); do cp "$s" "$AZCI_STAGE/libexec/git-core/$s"; chmod 0755 "$AZCI_STAGE/libexec/git-core/$s"; done
  for s in $(sed -n 's/^SCRIPT_LIB += \(.*\)$/\1/p' Makefile); do cp "$s" "$AZCI_STAGE/libexec/git-core/$s"; chmod 0644 "$AZCI_STAGE/libexec/git-core/$s"; done
  cp -R mergetools "$AZCI_STAGE/libexec/git-core/mergetools"
  cp COPYING "$AZCI_STAGE/COPYING"
  cp ../curl-*/COPYING "$AZCI_STAGE/LICENSE.curl"; cp ../openssl-*/LICENSE.txt "$AZCI_STAGE/LICENSE.openssl"; cp ../zlib-*/LICENSE "$AZCI_STAGE/LICENSE.zlib"
  cp ../nghttp2-*/COPYING "$AZCI_STAGE/LICENSE.nghttp2"; cp ../pcre2-*/LICENCE.md "$AZCI_STAGE/LICENSE.pcre2"
  echo "git-wasix/build.sh: $(cd "$AZCI_STAGE" && find . -type f | wc -l) files; $(ls -l "$AZCI_STAGE/bin/git" "$AZCI_STAGE/libexec/git-core/git-remote-http" | awk '{print $5, $9}' | tr '\n' ' ')"
  ;;
*) echo "usage: build.sh libs|git" >&2; exit 2 ;;
esac
