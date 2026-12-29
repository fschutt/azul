#!/usr/bin/env bash
# mkxfs.sh OUT ARCH: a static mkfs.xfs for the initramfs (ARCH aarch64 | x86_64), so a node formats a
# hot-swapped blank disk itself once the operator confirmed it (init/format.rs). Built with the pinned
# zig as the C compiler against musl, from the pinned sources in the input cache: xfsprogs and what
# mkfs.xfs links (userspace-rcu, inih, util-linux's libuuid and libblkid). Writes OUT/mkfs.xfs-ARCH.
set -euo pipefail

OUT="$1"
ARCH="$2"
CACHE="${AZLIN_BUILD_CACHE:-$HOME/.cache/azlin/build}"
WORK="${AZLIN_BUILD_WORK:-$CACHE/work}/xfs-$ARCH"

XFSPROGS_VERSION=7.2.1
XFSPROGS_SHA256=c45f5fd81fdebcdae61938fcfdff86c9960b39fc89a06df633730d93876cd27d
URCU_VERSION=0.15.7
URCU_SHA256=2556b83adc0f9b3ac8024e613e17d014d04c4c49110604ce55fcb14eae32edd3
INIH_VERSION=r62
INIH_SHA256=9c15fa751bb8093d042dae1b9f125eb45198c32c6704cd5481ccde460d4f8151
UTIL_LINUX_VERSION=2.42.4
UTIL_LINUX_SHA256=fbd62a100ab7bb8746ba0661255c3c48185b1e9021507c624da01fbc696330ec

log() { echo "== $*"; }
need() { # file sha
  [ -f "$CACHE/$1" ] || { echo "missing input $CACHE/$1: run 'azctl build fetch'" >&2; exit 1; }
  local got; got=$(sha256sum "$CACHE/$1" | cut -d' ' -f1)
  [ "$got" = "$2" ] || { echo "SHA-256 mismatch for $1: $got != $2" >&2; exit 1; }
}
# python's tarfile reads every compression these come in, so the image needs no bzip2
extract() { # archive dir
  python3 -c 'import sys, tarfile; tarfile.open(sys.argv[1]).extractall(sys.argv[2], filter="data")' "$1" "$2"
}

# the inputs it was built from, beside it: a build with the same pins keeps it
# (and the compiler flags' revision, so a change of flags rebuilds it)
pins="xfsprogs $XFSPROGS_SHA256 urcu $URCU_SHA256 inih $INIH_SHA256 util-linux $UTIL_LINUX_SHA256 flags size-gc"
if [ -x "$OUT/mkfs.xfs-$ARCH" ] && [ "$(cat "$OUT/mkfs.xfs-$ARCH.pins" 2>/dev/null)" = "$pins" ]; then
  log "mkfs.xfs-$ARCH is built from the pinned inputs already"
  exit 0
fi

need "xfsprogs-$XFSPROGS_VERSION.tar.xz" "$XFSPROGS_SHA256"
need "userspace-rcu-$URCU_VERSION.tar.bz2" "$URCU_SHA256"
need "inih-$INIH_VERSION.tar.gz" "$INIH_SHA256"
need "util-linux-$UTIL_LINUX_VERSION.tar.xz" "$UTIL_LINUX_SHA256"

# the pinned zig of this build host, from the input cache (extracted once into the work tree)
ZIG_VERSION=0.17.0
host_arch="$(uname -m)"
zig_tar="zig-$host_arch-linux-$ZIG_VERSION.tar.xz"
zig_dir="${AZLIN_BUILD_WORK:-$CACHE/work}/zig-$ZIG_VERSION-$host_arch-linux"
if [ ! -x "$zig_dir/zig" ]; then
  [ -f "$CACHE/$zig_tar" ] || { echo "missing input $CACHE/$zig_tar: run 'azctl build fetch --only zig'" >&2; exit 1; }
  rm -rf "$zig_dir.tmp" && mkdir -p "$zig_dir.tmp"
  extract "$CACHE/$zig_tar" "$zig_dir.tmp"
  mv "$zig_dir.tmp/zig-$host_arch-linux-$ZIG_VERSION" "$zig_dir" && rm -rf "$zig_dir.tmp"
fi
export PATH="$zig_dir:$PATH"

TARGET="$ARCH-linux-musl"
PREFIX="$WORK/prefix"
rm -rf "$WORK" && mkdir -p "$WORK/src" "$WORK/bin" "$PREFIX/lib/pkgconfig" "$PREFIX/include"
# the compilers as single commands: configure scripts quote $CC as one word
for tool in "cc:cc -target $TARGET" "c++:c++ -target $TARGET" "ar:ar" "ranlib:ranlib"; do
  printf '#!/bin/sh\nexec zig %s "$@"\n' "${tool#*:}" > "$WORK/bin/$TARGET-${tool%%:*}"
  chmod +x "$WORK/bin/$TARGET-${tool%%:*}"
done
export PATH="$WORK/bin:$PATH"
export CC="$TARGET-cc" CXX="$TARGET-c++" AR="$TARGET-ar" RANLIB="$TARGET-ranlib"
# no build path in the binary (D59): source paths as seen from the work tree. Built for size: mkfs
# runs once per disk, and it links all of libxfs while using a part of it, so every function and
# datum gets its own section and the linker drops the ones nothing reaches.
export CFLAGS="-Os -ffunction-sections -fdata-sections -I$PREFIX/include -ffile-prefix-map=$WORK=/build" LDFLAGS="-static -L$PREFIX/lib -Wl,--gc-sections"
export CXXFLAGS="$CFLAGS"
export PKG_CONFIG_LIBDIR="$PREFIX/lib/pkgconfig" PKG_CONFIG_PATH="$PREFIX/lib/pkgconfig"
host="--host=$ARCH-linux-musl"
jobs="$(nproc)"

log "inih $INIH_VERSION ($ARCH)"
extract "$CACHE/inih-$INIH_VERSION.tar.gz" "$WORK/src"
(cd "$WORK/src/inih-$INIH_VERSION"
  $CC $CFLAGS -c ini.c -o ini.o
  $AR rcs "$PREFIX/lib/libinih.a" ini.o
  cp ini.h "$PREFIX/include/")
cat > "$PREFIX/lib/pkgconfig/inih.pc" <<PC
prefix=$PREFIX
Name: inih
Description: inih
Version: ${INIH_VERSION#r}
Libs: -L\${prefix}/lib -linih
Cflags: -I\${prefix}/include
PC

log "userspace-rcu $URCU_VERSION ($ARCH)"
extract "$CACHE/userspace-rcu-$URCU_VERSION.tar.bz2" "$WORK/src"
(cd "$WORK/src/userspace-rcu-$URCU_VERSION"
  ./configure $host --prefix="$PREFIX" --disable-shared --enable-static > "$WORK/urcu-configure.log" 2>&1
  # the library and its headers; its tests and examples are not needed here
  make -j"$jobs" SUBDIRS="include src" > "$WORK/urcu-make.log" 2>&1
  make install SUBDIRS="include src" > "$WORK/urcu-install.log" 2>&1)

log "util-linux $UTIL_LINUX_VERSION: libuuid and libblkid ($ARCH)"
extract "$CACHE/util-linux-$UTIL_LINUX_VERSION.tar.xz" "$WORK/src"
(cd "$WORK/src/util-linux-$UTIL_LINUX_VERSION"
  ./configure $host --prefix="$PREFIX" --disable-shared --enable-static \
    --disable-all-programs --enable-libuuid --enable-libblkid \
    --without-python --without-systemd --without-udev --without-btrfs --without-cap-ng \
    --without-readline --without-ncursesw --without-ncurses --disable-nls > "$WORK/ul-configure.log" 2>&1
  make -j"$jobs" libuuid.la libblkid.la > "$WORK/ul-make.log" 2>&1
  make install-usrlib_execLTLIBRARIES install-uuidincHEADERS install-pkgconfigDATA \
    > "$WORK/ul-install.log" 2>&1
  mkdir -p "$PREFIX/include/blkid"
  install -m 644 libblkid/src/blkid.h "$PREFIX/include/blkid/")

log "xfsprogs $XFSPROGS_VERSION: mkfs.xfs ($ARCH)"
extract "$CACHE/xfsprogs-$XFSPROGS_VERSION.tar.xz" "$WORK/src"
(cd "$WORK/src/xfsprogs-$XFSPROGS_VERSION"
  # mkfs.xfs alone: no translations, no xfs_scrub or xfs_healer (the tools that need more). Its
  # table generators run on the build host, so they are built with the host's compiler.
  BUILD_CC=gcc BUILD_CFLAGS=-O2 ./configure $host --prefix="$PREFIX" --enable-shared=no --enable-static \
    --enable-gettext=no --enable-scrub=no --enable-healer=no --enable-libicu=no \
    --enable-editline=no --enable-lto=no \
    > "$WORK/xfs-configure.log" 2>&1
  # include/xfs first: `make mkfs` alone does not set it up
  make headers > "$WORK/xfs-headers.log" 2>&1
  make -j"$jobs" mkfs > "$WORK/xfs-make.log" 2>&1)
bin="$WORK/src/xfsprogs-$XFSPROGS_VERSION/mkfs/mkfs.xfs"
[ -x "$bin" ] || { echo "no $bin (see $WORK/xfs-make.log)" >&2; exit 1; }
# the initramfs has no dynamic loader
parts="$(readelf -lW "$bin")" || { echo "readelf cannot read $bin" >&2; exit 1; }
if grep -q INTERP <<< "$parts"; then echo "$bin is not static" >&2; exit 1; fi
llvm-strip --strip-all -o "$OUT/mkfs.xfs-$ARCH" "$bin"
echo "$pins" > "$OUT/mkfs.xfs-$ARCH.pins"
log "wrote $OUT/mkfs.xfs-$ARCH ($(du -h "$OUT/mkfs.xfs-$ARCH" | cut -f1))"
