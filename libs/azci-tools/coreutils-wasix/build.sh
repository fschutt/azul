#!/usr/bin/env bash
# coreutils-wasix/build.sh: GNU coreutils as WASIX programs, run in the unpacked coreutils release (row kind "tree").
# Installs coreutils/bin/<command> (one wasm module per command, no multicall binary), COPYING and NOT-BUILT.txt into $AZCI_STAGE.
# This package is in the base of every job, so it also has two things of a runner that no program brings: the time zones (zoneinfo/, which the
# libc reads at /usr/share/zoneinfo: without them TZ=Europe/Berlin was UTC in every program) and etc/passwd and etc/group with the user runner.
# The row mounts the tree at /coreutils and puts /coreutils/bin on PATH; it never mounts /bin, so bash's /bin/sh stays.
# Every command of build-aux/gen-lists-of-programs.sh is tried (make -k); a command that does not build is listed in NOT-BUILT.txt
# with the first compiler or linker error that names it (or "not selected by configure"), not patched.
# Sysroot: the azlin3 line of wasix-libc ("wasixcc_pin": "azlin3"): statfs/statvfs as a pseudo file system, so stat and stat -f build;
# getmntent, so gnulib's mountlist reads the mount table. With the release sysroot stat does not build (no statfs) and mountlist has
# no method at all: patches/0002 then gives an empty list (with azlin3 it changes nothing).
# gnulib's getlocalename_l-unsafe.c takes musl's branch only on __linux__: patches/0003 gives __wasi__ the same (or "C").
# wasix-libc's IFTODT compares the whole st_mode with S_IFDIR etc., so once stat reports permission bits (azlin1 and later, patch 0010) ls
# took every directory for DT_UNKNOWN and never listed one: patches/0004 passes only the file type bits (st_mode & S_IFMT). It can go once the row pins an azlin line with the fixed IFTODT.
# The patches in patches/ are the row's "patches" in tools.json: ingest.sh checks their sha384 and applies them before this script runs.
# Needs: wasixcc on PATH with its pinned toolchain, a host make and perl.
set -euo pipefail
: "${AZCI_STAGE:?}"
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
# the time zones: the zic of the same release, built for this machine, makes them from the data; -b slim: no copies of the rule in years
Z=$(cd ../file && pwd); mkdir -p ../tz && (cd ../tz && tar -xzf "$Z"/tzcode*.tar.gz && tar -xzf "$Z"/tzdata*.tar.gz && make zic CC=cc > ../zic.log 2>&1) || { tail -n 20 ../zic.log >&2; echo "coreutils-wasix: zic does not build" >&2; exit 5; }
(cd ../tz && ./zic -b slim -d "$AZCI_STAGE/zoneinfo" africa antarctica asia australasia europe northamerica southamerica etcetera factory backward)
cp ../tz/tzdata.zi ../tz/zone.tab ../tz/zone1970.tab ../tz/iso3166.tab ../tz/leap-seconds.list "$AZCI_STAGE/zoneinfo/" 2>/dev/null || true
for f in Europe/Berlin America/New_York Asia/Tokyo UTC; do [ -s "$AZCI_STAGE/zoneinfo/$f" ] || { echo "coreutils-wasix: no time zone $f" >&2; exit 5; }; done
mkdir -p "$AZCI_STAGE/etc"
printf 'root:x:0:0:root:/root:/bin/bash\nrunner:x:1000:1000::/home/runner:/bin/bash\nnobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n' > "$AZCI_STAGE/etc/passwd"
printf 'root:x:0:\nrunner:x:1000:\nnogroup:x:65534:\n' > "$AZCI_STAGE/etc/group"
LC_ALL=C sort not-built.txt > "$AZCI_STAGE/NOT-BUILT.txt"
[ -n "$(ls "$AZCI_STAGE/bin")" ] || { echo "coreutils-wasix: no command built; $libwhy" >&2; exit 4; }
echo "coreutils-wasix/build.sh: $(ls "$AZCI_STAGE/bin" | wc -l) commands in $AZCI_STAGE/bin, $(find "$AZCI_STAGE/zoneinfo" -type f | wc -l) files of time zones, $(wc -l < "$AZCI_STAGE/NOT-BUILT.txt") not built"
