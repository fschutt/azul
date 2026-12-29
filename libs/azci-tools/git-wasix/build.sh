#!/usr/bin/env bash
# git-wasix/build.sh <libs|git>: git as WASIX programs, run in the unpacked release (row kind "tree"; the releases of zlib, OpenSSL, nghttp2, curl,
# PCRE2 and Expat lie next to it). git itself has no TLS: git-remote-https, which `git clone https://...` starts, has it from the same curl as the row curl.
# The tree is mounted at /git: bin/git, libexec/git-core with the other programs and the scripts (git submodule), share/git-core/templates, share/perl5.
# git starts many of its own programs by name: `git clone /srv/a.git` runs `sh -c "git-upload-pack '/srv/a.git'"`. So every program that a whole git puts into
# its libexec/git-core is there; the last lines of this script compare the two lists. A command that is a part of the one program git (git-upload-pack,
# git-add, ...) is a script of two lines, where other systems have a second link to the same file.
# git send-email is a Perl script and runs with the perl of the store (/usr/bin/perl in a job).
# The authorities are read from /etc/ssl/certs/ca-certificates.crt, or from what GIT_SSL_CAINFO or http.sslCAInfo names; none are built in.
# Left out: gettext, Rust, the windows (git gui, gitk), gitweb, and the programs of LEFT below.
# Needs: wasixcc on PATH with its pinned toolchain, a host make, perl.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"; J="${AZCI_JOBS:-2}"; L="$(cd .. && pwd)/libs"
export WASIXCC_WASM_EXCEPTIONS=no
case "${1:-}" in
libs)
  bash "$HERE/../curl-wasix/build.sh" libs
  bash "$HERE/../curl-wasix/build.sh" libcurl
  bash "$HERE/../gnu-wasix/pcre2.sh"
  # Expat, for git http-push alone
  TOP="$(cd .. && pwd)"; cd "$TOP"/expat-*/
  { CC="$TOP/wbin/wcc" AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build=x86_64-pc-linux-gnu --prefix="$L" --disable-shared --enable-static --without-xmlwf \
      --without-examples --without-tests --without-docbook CFLAGS="-O2 -g0 -pthread -ffile-prefix-map=$TOP=." && make -j"$J" && make install; } > "$TOP/expat.log" 2>&1 \
    || { tail -n 20 "$TOP/expat.log" >&2; echo "git: Expat failed" >&2; exit 4; }
  ;;
git)
  : "${AZCI_STAGE:?}"
  # a whole git has these too. svn, cvs and archimport need Perl modules and programs of other projects (SVN::Core, cvsps, tla), p4 the program of Perforce, and
  # instaweb gitweb and a web server: the store has none of them
  LEFT=(git-archimport git-cvsexportcommit git-cvsimport git-cvsserver git-svn git-p4 git-instaweb)
  # uname_S: no section of config.mak.uname fits, so every switch stands here
  M=(uname_S=WASI prefix=/git gitexecdir=/git/libexec/git-core template_dir=/git/share/git-core/templates sysconfdir=/etc SHELL_PATH=/bin/sh PERL_PATH=/usr/bin/perl perllibdir=/git/share/perl5
    NO_OPENSSL=1 NO_PYTHON=1 NO_TCLTK=1 NO_GETTEXT=1 NO_RUST=1 NO_GITWEB=1 NO_REGEX=NeedsStartEnd CSPRNG_METHOD=getentropy
    USE_LIBPCRE2=1 LIBPCREDIR=../pcre2 CURL_CFLAGS="-I$L/include" CURL_LDFLAGS="$L/lib/libcurl.a $L/lib/libnghttp2.a $L/lib/libssl.a $L/lib/libcrypto.a $L/lib/libz.a"
    SKIP_DASHED_BUILT_INS=YesPlease CC="$(cd .. && pwd)/wbin/wcc" AR=wasixar CFLAGS="-O2 -g0 -pthread -ffile-prefix-map=$PWD=. -I$L/include" LDFLAGS="-L$L/lib")
  P=(git scalar git-remote-http git-http-fetch git-http-push git-imap-send git-http-backend git-daemon git-shell git-sh-i18n--envsubst)
  make -j"$J" "${M[@]}" "${P[@]}" > make.log 2>&1 || { grep -m 40 -E 'error|undefined|\*\*\*' make.log >&2; tail -n 5 make.log >&2; echo "git: make failed" >&2; exit 4; }
  # the scripts and the templates; the modules that git-send-email loads
  make "${M[@]}" git-send-email $(find perl -path perl/build -prune -o -name '*.pm' -print | sed 's|^perl/|perl/build/lib/|') > perl.log 2>&1 || { tail -n 20 perl.log >&2; echo "git: the Perl scripts failed" >&2; exit 4; }
  make "${M[@]}" $(sed -n 's/^SCRIPT_SH += \(.*\)\.sh$/\1/p; s/^SCRIPT_LIB += \(.*\)$/\1/p' Makefile) > scripts.log 2>&1 || { tail -n 20 scripts.log >&2; echo "git: the scripts failed" >&2; exit 4; }
  make -C templates "${M[@]}" DESTDIR="$AZCI_STAGE/root" install >> scripts.log 2>&1 || { tail -n 20 scripts.log >&2; echo "git: the templates failed" >&2; exit 4; }
  mkdir -p "$AZCI_STAGE/bin" "$AZCI_STAGE/libexec/git-core" "$AZCI_STAGE/share"
  mv "$AZCI_STAGE/root/git/share/git-core" "$AZCI_STAGE/share/git-core"; rm -r "$AZCI_STAGE/root"
  for p in "${P[@]}"; do
    [ "$(head -c 4 "$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "git: $p is no wasm file" >&2; exit 5; }
    case "$p" in git | scalar) to=bin ;; *) to=libexec/git-core ;; esac
    cp "$p" "$AZCI_STAGE/$to/$p"; chmod 0755 "$AZCI_STAGE/$to/$p"
  done
  for s in $(sed -n 's/^SCRIPT_SH += \(.*\)\.sh$/\1/p' Makefile); do cp "$s" "$AZCI_STAGE/libexec/git-core/$s"; chmod 0755 "$AZCI_STAGE/libexec/git-core/$s"; done
  for s in $(sed -n 's/^SCRIPT_LIB += \(.*\)$/\1/p' Makefile); do cp "$s" "$AZCI_STAGE/libexec/git-core/$s"; chmod 0644 "$AZCI_STAGE/libexec/git-core/$s"; done
  cp git-send-email "$AZCI_STAGE/libexec/git-core/git-send-email"; chmod 0755 "$AZCI_STAGE/libexec/git-core/git-send-email"; cp -R perl/build/lib "$AZCI_STAGE/share/perl5"
  # what a whole git installs, from its own Makefile
  cat > whole.mk <<'MK'
include Makefile
whole:
	@printf '%s\n' $(PROGRAMS) $(SCRIPTS) $(SCRIPT_LIB) $(OTHER_PROGRAMS) $(BUILT_INS) $(REMOTE_CURL_ALIASES)
builtin:
	@printf '%s\n' $(BUILT_INS)
MK
  for list in whole builtin; do make -s -f whole.mk uname_S=Linux NO_GETTEXT=1 $list > $list.txt || { echo "git: the Makefile did not say its list of programs" >&2; exit 5; }; done
  dashed() { printf '#!/bin/sh\nexec %s "$@"\n' "$2" > "$AZCI_STAGE/libexec/git-core/$1"; chmod 0755 "$AZCI_STAGE/libexec/git-core/$1"; }
  while read -r p; do dashed "$p" "git ${p#git-}"; done < builtin.txt
  for p in git-remote-ftp git-remote-ftps; do dashed "$p" /git/libexec/git-core/git-remote-http; done
  # the comparison: a new release cannot bring a program, or lose one, without a red build. git-remote-https is a command of the package (/bin/git-remote-https,
  # the row's manifest): git finds it there, without a shell in between
  sort -u whole.txt > whole.sorted; (cd "$AZCI_STAGE" && find bin libexec/git-core -maxdepth 1 -type f -printf '%f\n' && printf '%s\n' git-remote-https "${LEFT[@]}") | sort > here.sorted
  diff whole.sorted here.sorted >&2 || { echo "git: these programs differ from the ones of a whole git (<: not in our package, >: only here, or in LEFT and here). Build it, or name it in LEFT and in left_out of the row git" >&2; exit 5; }
  cp -R mergetools "$AZCI_STAGE/libexec/git-core/mergetools"
  cp COPYING "$AZCI_STAGE/COPYING"
  cp ../curl-*/COPYING "$AZCI_STAGE/LICENSE.curl"; cp ../openssl-*/LICENSE.txt "$AZCI_STAGE/LICENSE.openssl"; cp ../zlib-*/LICENSE "$AZCI_STAGE/LICENSE.zlib"
  cp ../nghttp2-*/COPYING "$AZCI_STAGE/LICENSE.nghttp2"; cp ../pcre2-*/LICENCE.md "$AZCI_STAGE/LICENSE.pcre2"
  cp ../expat-*/COPYING "$AZCI_STAGE/LICENSE.expat"
  echo "git-wasix/build.sh: $(cd "$AZCI_STAGE" && find . -type f | wc -l) files; $(ls -l "$AZCI_STAGE/bin/git" "$AZCI_STAGE/libexec/git-core/git-remote-http" | awk '{print $5, $9}' | tr '\n' ' ')"
  ;;
*) echo "usage: build.sh libs|git" >&2; exit 2 ;;
esac
