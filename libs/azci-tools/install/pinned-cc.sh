# pinned-cc.sh: the C compiler and the C headers of a release build. libs/azci/build-release.sh and libs/azproxy/build-servers.sh read it with
# `.` from the commit that they build. Both are pinned files, so two hosts with different systems make the same bytes: Debian with clang 19 and
# Ubuntu with clang 18 both use the clang inside zig, and the clang of the host is not asked.
#
# Before: WORK (a folder that stays between runs), HOST (uname -m) and the function die.
#   own_cargo_folder            sets CARGO_FILES to a new, empty folder of cargo
#   pinned_cc_fetch             brings the headers and the compiler into WORK and checks their SHA-256; sets CLANG and CC_NAME
#   pinned_cc_for ARCH FLAG...  the compiler for ARCH (x86_64 or aarch64) with musl, for the C code in Rust crates: sets CC_... and AR_...

# the package musl-dev of Ubuntu, one folder for each processor
pinned_cc_headers() { # ARCH URL SHA256
  local file="$WORK/deb/musl-dev-$1.deb"
  if [ ! -f "$file" ] || ! echo "$3  $file" | sha256sum -c --quiet - 2> /dev/null; then
    curl -fsSL --retry 3 --connect-timeout 20 --max-time 600 -o "$file.part" "$2"
    echo "$3  $file.part" | sha256sum -c --quiet - || die "$2 is not the pinned package"
    mv "$file.part" "$file"
  fi
  rm -rf "${WORK:?}/musl-$1"
  dpkg-deb -x "$file" "$WORK/musl-$1"
  [ -f "$WORK/musl-$1/usr/include/$1-linux-musl/stdio.h" ] || die "no musl headers in $file"
}

pinned_cc_fetch() {
  local zig=0.17.1 sum archive
  mkdir -p "$WORK/deb"
  pinned_cc_headers x86_64 http://archive.ubuntu.com/ubuntu/pool/universe/m/musl/musl-dev_1.2.4-2_amd64.deb 4b451ecb6a0f8469883058cf22a807f3bd9cc16d115cc08b7efc35fe8eb44db2
  pinned_cc_headers aarch64 http://ports.ubuntu.com/ubuntu-ports/pool/universe/m/musl/musl-dev_1.2.4-2_arm64.deb 56e4fa8e6fcd2825ca9e262e8807d2038d4a0e91274bd51fce1653b219f5ae92
  case "$HOST" in
    x86_64) sum=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a ;;
    aarch64) sum=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795 ;;
    *) die "no zig is pinned for a build host with $HOST" ;;
  esac
  archive="$WORK/deb/zig-$HOST-linux-$zig.tar.xz"
  if ! echo "$sum  $archive" | sha256sum -c --quiet - 2> /dev/null; then
    curl -fsSL --retry 3 --connect-timeout 20 --max-time 1200 -o "$archive.part" "https://ziglang.org/download/$zig/zig-$HOST-linux-$zig.tar.xz"
    echo "$sum  $archive.part" | sha256sum -c --quiet - || die "the zig of ziglang.org is not the pinned file"
    mv "$archive.part" "$archive"
  fi
  rm -rf "${WORK:?}/zig"
  mkdir "$WORK/zig"
  tar -xJf "$archive" -C "$WORK/zig" --strip-components=1
  CLANG="$WORK/zig/zig"
  CC_NAME="$("$CLANG" clang -dumpversion) of zig $zig"
  printf '#!/bin/sh\nexec %s ar "$@"\n' "$CLANG" > "$WORK/ar"
  chmod 0755 "$WORK/ar"
}

# A folder of cargo for this build alone, beside WORK. In ~/.cargo the sources of all crates lie unpacked, and cargo compares a crate with
# Cargo.lock when it downloads it, not when it compiles it: a build script of another project of this user could have changed a file there.
# It costs one download of the crates for each release. The caller removes "$CARGO_FILES" at its end.
own_cargo_folder() {
  CARGO_FILES="$(mktemp -d "$(dirname "$WORK")/cargo-of-this-build.XXXXXXXX")" || die "no new folder for the crates"
  export CARGO_HOME="$CARGO_FILES"
}

pinned_cc_for() { # ARCH FLAG...
  local arch="$1" wrapper="$WORK/cc-$1"
  shift
  # the atomics of the C code are made inline: the helper functions for them are in no library of a static program
  [ "$arch" = x86_64 ] || set -- "$@" -mno-outline-atomics
  # the paths of this host stay out of the program: a message says /cargo/registry/... and not /home/NAME/.cargo/registry/...
  printf '#!/bin/sh\nexec %s clang --target=%s-linux-musl -nostdinc -isystem %s/zig/lib/include -isystem %s %s -ffile-prefix-map=%s=/cargo -ffile-prefix-map=%s=/build "$@"\n' \
    "$CLANG" "$arch" "$WORK" "$WORK/musl-$arch/usr/include/$arch-linux-musl" "$*" "$CARGO_FILES" "$WORK" > "$wrapper"
  chmod 0755 "$wrapper"
  export "CC_${arch}_unknown_linux_musl=$wrapper" "AR_${arch}_unknown_linux_musl=$WORK/ar"
}
