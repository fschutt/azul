#!/usr/bin/env bash
# coreutils-wasix/build.sh: GNU coreutils as WASIX programs, run in the unpacked coreutils release (row kind "tree").
# Installs coreutils/bin/<command> (one wasm module per command, no multicall binary), COPYING and NOT-BUILT.txt into $AZCI_STAGE.
# The row mounts the tree at /coreutils and puts /coreutils/bin on PATH; it never mounts /bin, so bash's /bin/sh stays.
# Every command of build-aux/gen-lists-of-programs.sh is tried (make -k); a command that does not build is listed in NOT-BUILT.txt
# with the first compiler or linker error that names it (or "not selected by configure"), not patched.
# Sysroot: the azlin3 line of wasix-libc ("wasixcc_pin": "azlin3"): statfs/statvfs as a pseudo file system, so stat and stat -f build;
# getmntent, so gnulib's mountlist reads the mount table. With the release sysroot stat does not build (no statfs) and mountlist has
# no method at all: patches/0002 then gives an empty list (with azlin3 it changes nothing).
# gnulib's getlocalename_l-unsafe.c takes musl's branch only on __linux__: patches/0003 gives __wasi__ the same (or "C").
# wasix-libc's IFTODT compares the whole st_mode with S_IFDIR etc., so once stat reports permission bits (azlin1 and later, patch 0010) ls
# took every directory for DT_UNKNOWN and never listed one: patches/0004 passes only the file type bits (st_mode & S_IFMT). It can go once the row pins an azlin line with the fixed IFTODT.
# Needs: wasixcc on PATH with its pinned toolchain, a host make, perl and patch.
set -euo pipefail
: "${AZCI_STAGE:?}"
# patches (next to this script in patches/, each sha256 checked before it is applied)
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
PATCHES="0001-gnulib-opendirat-rename.patch e49234050289c3e26eb95ff790168a2f4ab83b206e063dba07c580846ad598d2
0002-gnulib-mountlist-wasi-empty.patch e385f39f6db1ab04cc4b0d76c55f040d27e77725ecbab67db3fb826a9cd56bfc
0003-gnulib-getlocalename-wasi.patch 2997f3a4fc8a9af1b9eb4aa2ef8670e02ead23714d065e80ff0a0741dbfb77e9
0004-ls-iftodt-file-type-bits-only.patch 6f9c746580bdbd800357332cdefba4d6ff253d4f334491145d8b5438303cceb2"
while read -r p s; do
  [ "$(sha256sum "$here/patches/$p" | cut -d' ' -f1)" = "$s" ] || { echo "coreutils-wasix: patches/$p missing or its sha256 differs from $s" >&2; exit 5; }
  patch -p1 --no-backup-if-mismatch < "$here/patches/$p" > /dev/null || { echo "coreutils-wasix: patches/$p does not apply" >&2; exit 5; }
done <<< "$PATCHES"
export WASIXCC_WASM_EXCEPTIONS=no       # plain C programs: no exception sysroot, no -fPIC
export WASIXCC_AUTOCONF_WORKAROUNDS=yes  # without it gnulib's function checks fail in wasm-opt and replace half of libc
# the same bytes from any build folder: no debug info, __FILE__ relative to the source
export CFLAGS="-O2 -g0 -ffile-prefix-map=$PWD=."
# wasix-libc declares int getgroups(int, gid_t[]) but has no getgroups, so gnulib adds its own; configure's "type of array argument to
# getgroups" test falls back to int, and gnulib's getgroups then clashes with the declaration (COREUTILS2). The type is gid_t.
CC=wasixcc AR=wasixar RANLIB=wasixranlib ./configure --host=wasm32-wasmer-wasi --build="$(build-aux/config.guess)" \
  --prefix=/coreutils --disable-nls --without-selinux --disable-acl --disable-xattr --disable-libcap --disable-libsmack \
  --without-libgmp --without-openssl --disable-rpath --enable-install-program=arch,hostname,kill,uptime ac_cv_type_getgroups=gid_t > configure.log 2>&1 \
  || { tail -n 30 configure.log >&2; echo "coreutils-wasix: configure failed" >&2; exit 3; }
make -k -j"${AZCI_JOBS:-2}" > make.log 2>&1 || true
# wasixcc's own "Error: Command failed ... the command was" lines name random /tmp folders: left out, so NOT-BUILT.txt is the same in every build
grep -v '^Error: Command failed' make.log > make-errors.log || true
mkdir -p "$AZCI_STAGE/bin"
: > not-built.txt
# every command links lib/libcoreutils.a: without it nothing builds, and the first library error is the reason for all
libwhy=""
[ -f lib/libcoreutils.a ] || libwhy="lib/libcoreutils.a did not build: $(grep -m1 -E '^lib/[^ ]+: error' make-errors.log | cut -c1-160 || true)"
for p in $(sh build-aux/gen-lists-of-programs.sh --list-progs); do
  case "$p" in coreutils|libstdbuf.so) continue ;; esac   # the multicall binary and stdbuf's preload library
  n=$p; [ "$p" = ginstall ] && n=install
  if [ -f "src/$p" ] && [ "$(head -c 4 "src/$p" | od -An -tx1 | tr -d ' \n')" = 0061736d ]; then
    cp "src/$p" "$AZCI_STAGE/bin/$n"; chmod 0755 "$AZCI_STAGE/bin/$n"
  else
    pe=$(printf '%s' "$p" | sed 's/[][\.*^$]/\\&/g')   # "[" is a command name
    why=$libwhy
    [ -n "$why" ] || why=$(grep -E "(^|[ /])src/$pe(\.c|\.o|-[a-z0-9_-]+\.o)?[: ]" make-errors.log | grep -m1 -iE 'error|undefined' | cut -c1-200 || true)
    [ -n "$why" ] || why=$(grep -F "src/$p" make-errors.log | grep -m1 -E "undefined symbol: " | cut -c1-200 || true)
    [ -n "$why" ] || { grep -qE "src/$pe(\.o|-[a-z0-9_-]+\.o| )" make-errors.log && why="attempted, no error line names it (see make.log)" || why="not selected by configure for this host"; }
    printf '%s: %s\n' "$n" "$why" >> not-built.txt
  fi
done
cp COPYING "$AZCI_STAGE/COPYING"
LC_ALL=C sort not-built.txt > "$AZCI_STAGE/NOT-BUILT.txt"
[ -n "$(ls "$AZCI_STAGE/bin")" ] || { echo "coreutils-wasix: no command built; $libwhy" >&2; exit 4; }
echo "coreutils-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | wc -l) commands in $AZCI_STAGE/bin, $(wc -l < "$AZCI_STAGE/NOT-BUILT.txt") not built"
