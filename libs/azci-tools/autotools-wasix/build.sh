#!/usr/bin/env bash
# autotools-wasix/build.sh <native|perl|m4|tree>: autoconf, automake and libtool for the engine, run in the unpacked autoconf release (row kind "tree";
# one build line per step; the releases of automake, libtool, m4, perl and perl-cross are unpacked next to it).
# They are scripts for perl, m4 and sh, so the product is their install tree with the prefix /autotools plus the two programs that run them:
# perl/ (perl-wasix/build.sh with the prefix /autotools/perl, without pods, headers and static libraries) and bin/m4 (m4-wasix/build.sh). The job
# adds a shell, coreutils, sed and grep.
#   native  the host gets its own m4, autoconf and automake in ../native: the configure of the next archive asks for them, and the frozen m4 files
#           of autoconf are made by the m4 version that reads them later
#   tree    configured on the host; then the paths of the host (perl, m4, sed, grep) become the ones of the guest
# Needs: wasixcc on PATH with its pinned toolchain, a host gcc, make and perl.
set -euo pipefail
umask 022
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TOP="$(cd .. && pwd)"; AC="$PWD"; NATIVE="$TOP/native"; J="${AZCI_JOBS:-2}"
# folder <name prefix>: the unpacked folder of a release (its archive lies next to it)
folder() { local d; for d in "$TOP/$1"*/; do [ -d "$d" ] && { echo "${d%/}"; return; }; done; echo "no folder $1 in $TOP" >&2; return 2; }
AM="$(folder automake-)"; LT="$(folder libtool-)"; M4="$(folder m4-)"; PERL="$(folder perl-5)"; CROSS="$(folder perl-cross-)"
HOSTPERL="$(command -v perl)"
unset CC AR NM RANLIB
export PATH="$NATIVE/bin:$PATH"
# in_copy: configure, make and install in a copy of the folder
in_copy() { # <source> <copy> <destdir or ""> <configure args...>
  local src=$1 copy=$2 dest=$3; shift 3
  rm -rf "${copy:?}"; cp -Rp "$src" "$copy"
  (cd "$copy" && ./configure "$@" && make -j"$J" && make install DESTDIR="$dest") > "$copy.log" 2>&1 \
    || { tail -n 30 "$copy.log" >&2; echo "autotools: $(basename "$copy") failed" >&2; exit 3; }
}
case "${1:-}" in
native)
  in_copy "$M4" "$TOP/h-m4" "" --prefix="$NATIVE" --disable-nls
  in_copy "$AC" "$TOP/h-autoconf" "" --prefix="$NATIVE" M4="$NATIVE/bin/m4"
  in_copy "$AM" "$TOP/h-automake" "" --prefix="$NATIVE"
  ;;
perl)
  cp -R "$CROSS/." "$PERL/"
  cd "$PERL" && CC=wasixcc AZCI_PREFIX=/autotools/perl AZCI_STAGE="$TOP/perl-stage" bash "$HERE/../perl-wasix/build.sh"
  ;;
m4)
  cp -Rp "$M4" "$TOP/g-m4"
  cd "$TOP/g-m4" && patch -p1 < "$HERE/../coreutils-wasix/patches/0003-gnulib-getlocalename-wasi.patch" && AZCI_STAGE="$TOP/m4-stage" bash "$HERE/../m4-wasix/build.sh"
  ;;
tree)
  : "${AZCI_STAGE:?}"
  G="$TOP/guest"
  # autom4te locks its cache, so that two `autoconf` in one folder wait for each other. The probe of configure asks the perl of this machine; the perl of the
  # guest has flock too, and the engine keeps the lock between two programs
  in_copy "$AC" "$TOP/g-autoconf" "$G" --prefix=/autotools PERL="$HOSTPERL" M4="$NATIVE/bin/m4"
  in_copy "$AM" "$TOP/g-automake" "$G" --prefix=/autotools PERL="$HOSTPERL"
  in_copy "$LT" "$TOP/g-libtool" "$G" --prefix=/autotools CC=gcc --disable-ltdl-install
  A="$G/autotools"
  rm -rf "${A:?}/share/man" "${A:?}/share/info" "${A:?}/share/doc" "${A:?}/bin/libtool" # bin/libtool is configured for the host
  grep -q "^my \$flock_implemented = 'yes';" "$A/bin/autom4te" || { echo "autotools: autom4te does not lock its cache: does the perl of this machine have flock?" >&2; exit 4; }
  { grep -rlI -e "$NATIVE/bin/m4" -e "$HOSTPERL" "$A" || true; } | while read -r f; do
    sed -i -e "s#$NATIVE/bin/m4#/autotools/bin/m4#g" -e "s#$HOSTPERL#/autotools/perl/bin/perl#g" "$f"
  done
  # libtoolize: sed and grep from PATH, and /bin/sh as its shell (it may name /usr/bin/env)
  sed -i -e 's#\(/usr\)\{0,1\}/bin/\(sed\|grep\)\b#\2#g' -e '1s,^#!.*,#!/bin/sh,' "$A/bin/libtoolize"
  # libtoolize asks for an m4 on PATH unless M4 names one
  sed -i -e '1a : "${M4=/autotools/bin/m4}"; export M4' "$A/bin/libtoolize"
  # autoreconf finds the others in its own folder, also where /autotools/bin is not on PATH
  sed -i -E "s#(\|\| ')(aclocal|automake|libtoolize)(')#\1/autotools/bin/\2\3#" "$A/bin/autoreconf"
  for t in aclocal automake libtoolize; do grep -q "'/autotools/bin/$t'" "$A/bin/autoreconf" || { echo "autotools: autoreconf does not name /autotools/bin/$t" >&2; grep -n "$t'" "$A/bin/autoreconf" >&2; exit 4; }; done
  left="$(grep -rlI -e "$TOP" "$A" || true)"
  [ -z "$left" ] || { echo "autotools: files name the build folder: $left" >&2; exit 4; }
  cp -R "$A/." "$AZCI_STAGE/"
  cp "$TOP/m4-stage/bin/m4" "$AZCI_STAGE/bin/m4"
  P="$TOP/perl-stage/autotools/perl"
  mkdir -p "$AZCI_STAGE/perl/bin"
  cp "$P/bin/perl" "$AZCI_STAGE/perl/bin/perl"; cp -R "$P/lib" "$AZCI_STAGE/perl/lib"
  chmod -R u+w "$AZCI_STAGE/perl"
  find "$AZCI_STAGE/perl/lib" -type f \( -name '*.pod' -o -name '*.a' -o -path '*/CORE/*' -o -name '.packlist' \) -delete
  find "$AZCI_STAGE/perl/lib" -type d -empty -delete
  for a in autoconf automake libtool m4; do case $a in autoconf) d=$AC ;; automake) d=$AM ;; libtool) d=$LT ;; m4) d=$M4 ;; esac; for f in "$d"/COPYING*; do cp "$f" "$AZCI_STAGE/$(basename "$f").$a"; done; done
  cp "$PERL/Copying" "$AZCI_STAGE/COPYING.perl"; cp "$PERL/Artistic" "$AZCI_STAGE/Artistic.perl"
  for p in bin/m4 perl/bin/perl; do [ "$(head -c 4 "$AZCI_STAGE/$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "autotools: $p is no wasm file" >&2; exit 4; }; done
  elf="$(find "$AZCI_STAGE" -type f -exec sh -c 'for f; do [ "$(head -c 4 "$f" | od -An -tx1 | tr -d " \n")" != 7f454c46 ] || echo "$f"; done' sh {} +)"
  [ -z "$elf" ] || { echo "autotools: programs of the host in the tree: $elf" >&2; exit 4; }
  echo "autotools-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')in $AZCI_STAGE/bin"
  ;;
*) echo "usage: build.sh native|perl|m4|tree" >&2; exit 2 ;;
esac
