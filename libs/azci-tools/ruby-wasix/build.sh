#!/usr/bin/env bash
# ruby-wasix/build.sh <libs|configure|make|install>: Ruby as a WASIX program with threads, sockets, TLS and child processes, run in the unpacked and
# patched Ruby release (row kind "tree"; one build line per step; the releases of zlib, libyaml and OpenSSL are unpacked next to it). The row mounts
# the tree at /ruby.
# Exceptions are on: setjmp is then that of wasm, and vfork starts children. wasm-opt --spill-pointers puts pointers onto the C stack, where the
# garbage collector looks for them. Fibers are threads (coroutine/pthread). All extensions are linked in: a gem with C code cannot be built.
# Needs: wasixcc on PATH with its pinned toolchain, a host gcc, make, perl and a host ruby of 3.0 or newer.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe ruby
needs wasixcc make perl gcc ruby
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TOP="$(cd .. && pwd)"; L="$TOP/libs"; LOGS="$TOP" SOURCES="$TOP"
export WASIXCC_WASM_EXCEPTIONS=yes WASIXCC_AUTOCONF_WORKAROUNDS=yes
export PATH="$TOP/wbin:$PATH"
case "${1:-}" in make | install) export WCC_INCLUDE="$HERE/wasix_compat.h" ;; esac
OPT="-O2 -pthread -ffile-prefix-map=$TOP=. -ffile-prefix-map=$HERE=."
case "${1:-}" in
libs)
  mkdir -p "$TOP/wbin" "$L"
  cat > "$TOP/wbin/wcc" <<W
#!/bin/bash
# wasixcc without -fPIC (everything is linked into one program), and with wasix_compat.h in front of every file but the test programs of configure:
# they declare the function they look for, and the declaration of unistd.h next to it makes the function "missing"
a=() inc=(\${WCC_INCLUDE:+-include "\$WCC_INCLUDE"})
for x in "\$@"; do case "\$x" in -fPIC | -fpic) continue ;; *conftest*) inc=() ;; esac; a+=("\$x"); done
exec wasixcc "\${inc[@]}" "\${a[@]}"
W
  chmod +x "$TOP/wbin/wcc"
  export CC=wcc AR=wasixar RANLIB=wasixranlib
  enter zlib-; CFLAGS="$OPT" run zlib ./configure --static --prefix="$L"; run zlib-make make -j"$J" libz.a; run zlib-install make install
  enter yaml-; CFLAGS="$OPT" run yaml ./configure "${HOST[@]}" --prefix="$L" --disable-shared --enable-static; run yaml-make make -j"$J" -C src; run yaml-src make -C src install; run yaml-inc make -C include install
  enter openssl-
  # linux-generic32: C code only; no-secure-memory: mlock and mprotect are missing; no-dgram: so are the control messages of sockets; the CA files are read from /etc/ssl (cert.pem, certs/) of the job or SSL_CERT_FILE
  run openssl env -u CC -u AR -u RANLIB ./Configure linux-generic32 no-asm no-shared no-dso no-engine no-tests no-apps no-docs no-secure-memory no-afalgeng no-async no-dgram no-dtls no-quic no-ui-console \
    --prefix="$L" --libdir=lib --openssldir=/etc/ssl CC=wcc AR=wasixar RANLIB=wasixranlib CFLAGS="$OPT"
  run openssl-make make -j"$J" build_libs; run openssl-install make install_dev
  ;;
configure)
  # two bundled gems have C code that others build on (bigdecimal: activesupport; racc: parser): they are linked in like the extensions of ext/
  cp -R .bundle/gems/bigdecimal-*/ext/bigdecimal ext/bigdecimal
  mkdir -p ext/racc; cp -R .bundle/gems/racc-*/ext/racc/cparse ext/racc/cparse
  racc="$(cd .bundle/gems/racc-*/ && pwd)"
  sed -i "s#^require_relative .*#require '$racc/lib/racc/info'#" ext/racc/cparse/extconf.rb
  # the triple names linux-musl because configure takes every wasi* target for one without threads; the C code sees __wasi__, never __linux__
  # fork and vfork are named, because vfork is a macro (wasix_compat.h) and fork only an error: Process.spawn, system and backticks need vfork
  # rb_cv_binary_elf: linux must have ELF files ("no" stops configure, "yes" brings a backtrace that reads them), so it is neither
  run configure ./configure --host=wasm32-unknown-linux-musl --build=x86_64-pc-linux-gnu --prefix=/ruby --with-baseruby="$(command -v ruby)" \
    --disable-shared --with-static-linked-ext --disable-dln --with-coroutine=pthread --with-setjmp-type=setjmp --disable-install-doc --disable-jit-support --disable-yjit --disable-rjit --disable-fortify-source \
    --with-out-ext=-test-,fiddle,pty,win32,win32ole --with-opt-dir="$L" CC=wcc AR=wasixar RANLIB=wasixranlib NM=wasixnm LD=wcc \
    optflags="-O2" debugflags="-g0" cflags="$OPT -fwrapv -fno-strict-aliasing" CPPFLAGS="-I$L/include" LDFLAGS="-pthread -L$L/lib -Wl,-z,stack-size=16777216" \
    ac_cv_func_fork=yes ac_cv_func_vfork=yes ac_cv_func_fork_works=yes ac_cv_func_vfork_works=yes ac_cv_func_sigaltstack=no rb_cv_getcwd_malloc=no ac_cv_func_setgroups=no ac_cv_func_initgroups=no rb_cv_fork_with_pthread=yes ac_cv_func_pthread_getattr_np=no ac_cv_func_dlopen=no ac_cv_func_getcontext=no ac_cv_func_setcontext=no \
    ac_cv_func_mprotect=no rb_cv_stack_grow_dir_wasm32=-1 stack_protector=no rb_cv_binary_elf=unknown --disable-rpath
  ;;
make)
  WASIXCC_WASM_OPT_FLAGS=--spill-pointers run make make -j"$J" V=1
  ;;
install)
  : "${AZCI_STAGE:?}"
  WASIXCC_WASM_OPT_FLAGS=--spill-pointers run install make install-nodoc DESTDIR="$TOP/dest"
  R="$TOP/dest/ruby"
  program "$R/bin/ruby" ruby
  for s in gem bundle bundler rake irb erb; do [ ! -f "$R/bin/$s" ] || { sed '1s,^#!.*,#!/ruby/bin/ruby,' "$R/bin/$s" > "$AZCI_STAGE/bin/$s"; chmod 0755 "$AZCI_STAGE/bin/$s"; }; done
  cp -R "$R/lib" "$AZCI_STAGE/lib"
  # the host ruby of Debian and Ubuntu sends the default and bundled gems (bundler, rake, rspec's friends) to /var/lib/gems
  if [ ! -d "$AZCI_STAGE/lib/ruby/gems" ]; then
    D="$(find "$TOP/dest" -type d -path '*/gems/[0-9]*/specifications' | LC_ALL=C sort | head -n 1)"
    [ -n "$D" ] || stop "no default gems in the install"
    D="$(dirname "$D")"; mkdir -p "$AZCI_STAGE/lib/ruby/gems"; cp -R "$D" "$AZCI_STAGE/lib/ruby/gems/"
  fi
  [ -n "$(find "$AZCI_STAGE/lib/ruby/gems" -name 'bundler-*.gemspec')" ] || stop "no gemspec of bundler"
  find "$AZCI_STAGE/lib" -name '*.a' -delete
  # RubyGems adds two authorities of its own to those of the system, one of which Mozilla has dropped: a guest trusts the one file of azci (row ca-bundle)
  find "$AZCI_STAGE/lib" -path '*/rubygems/ssl_certs/*' -name '*.pem' -delete
  # RubyGems skips a gem whose extension has no mark that it was built
  for g in "$AZCI_STAGE"/lib/ruby/gems/*/gems/bigdecimal-* "$AZCI_STAGE"/lib/ruby/gems/*/gems/racc-*; do
    v="$(basename "$(dirname "$(dirname "$g")")")"
    m="$AZCI_STAGE/lib/ruby/gems/$v/extensions/wasm32-linux-musl/$v-static/$(basename "$g")"; mkdir -p "$m"; : > "$m/gem.build_complete"
  done
  cp COPYING BSDL "$AZCI_STAGE/"; cp ../openssl-*/LICENSE.txt "$AZCI_STAGE/LICENSE.openssl"; cp ../yaml-*/License "$AZCI_STAGE/LICENSE.libyaml"; cp ../zlib-*/LICENSE "$AZCI_STAGE/LICENSE.zlib"
  echo "ruby-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
  ;;
*) echo "usage: build.sh libs|configure|make|install" >&2; exit 2 ;;
esac
