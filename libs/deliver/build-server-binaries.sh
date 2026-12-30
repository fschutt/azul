#!/usr/bin/env bash
# build-server-binaries.sh SHA OUT_DIR
#
# Builds azdrive, the one program that AzWorkspace puts on a mail server (`azdrive deliver` and `azdrive sync`), on a Linux x86_64 build
# host without root:
#   OUT_DIR/azdrive-x86_64-unknown-linux-musl
#   OUT_DIR/azdrive-aarch64-unknown-linux-musl
#   OUT_DIR/built.txt      the commit, the version, the compilers, and the SHA-256 and size of each file
# Both are static programs, stripped. The programs of azproxy are not made here: libs/azproxy/build-servers.sh makes them.
#
# The commit is fetched by its full id from https://github.com/fschutt/azul. WORK (default ~/warm/azdrive-release) keeps the checkout, the C
# compiler and the headers of musl between runs, never what was compiled; JOBS (default 4) is cargo's -j.
# Before a release the same commit is built on a second host, and server_binaries.py compares the two built.txt and writes server-binaries.json.
# The user, the home folder and WORK may be other ones there: no path of the build host is in the programs.
#
# The C compiler, the headers and the linker are those of libs/azci/build-release.sh: change them in both.
set -euo pipefail
export LC_ALL=C.UTF-8 GIT_TERMINAL_PROMPT=0

die() { printf 'build-server-binaries.sh: %s\n' "$*" >&2; exit 2; }
[ $# -eq 2 ] || die "usage: build-server-binaries.sh SHA OUT_DIR"
SHA="$1"
case "$SHA" in *[!0-9a-f]*) die "the commit must be its full id" ;; esac
[ "${#SHA}" = 40 ] || die "the commit must be its full id (40 digits)"
[ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || die "the build host must be Linux on x86_64"
[ ! -e "$2/built.txt" ] || die "$2 holds a build already: give a new folder"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
WORK="${WORK:-$HOME/warm/azdrive-release}"
JOBS="${JOBS:-4}"
case "$WORK" in *[[:space:]=]*) die "WORK must have no space and no = in its path" ;; esac
mkdir -p "$WORK/deb"
WORK="$(cd "$WORK" && pwd)"
# a script over ssh has no login shell: the tools of rustup are named here
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
for tool in cargo rustup git cc curl dpkg-deb sha256sum readelf od flock tar xz; do command -v "$tool" > /dev/null || die "$tool is not on this host"; done
FREE="$(df --output=avail -BM "$WORK" | tail -1 | tr -dc 0-9)"
[ "$FREE" -ge 6000 ] || die "$FREE MiB are free; the build needs 6000"
exec 9> "$WORK/lock"
flock -n 9 || die "another build runs in $WORK"

# FILE SHA256 URL: a pinned file, kept in WORK
fetch() {
  if ! echo "$2  $1" | sha256sum -c --quiet - 2> /dev/null; then
    curl -fsSL --retry 3 --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$1.part" "$3"
    echo "$2  $1.part" | sha256sum -c --quiet - || die "$3 is not the pinned file"
    mv "$1.part" "$1"
  fi
}
# the C headers of musl, one folder for each processor
headers() { # ARCH SHA256 URL
  fetch "$WORK/deb/musl-dev-$1.deb" "$2" "$3"
  rm -rf "${WORK:?}/musl-$1"
  dpkg-deb -x "$WORK/deb/musl-dev-$1.deb" "$WORK/musl-$1"
}
headers x86_64 4b451ecb6a0f8469883058cf22a807f3bd9cc16d115cc08b7efc35fe8eb44db2 http://archive.ubuntu.com/ubuntu/pool/universe/m/musl/musl-dev_1.2.4-2_amd64.deb
headers aarch64 56e4fa8e6fcd2825ca9e262e8807d2038d4a0e91274bd51fce1653b219f5ae92 http://ports.ubuntu.com/ubuntu-ports/pool/universe/m/musl/musl-dev_1.2.4-2_arm64.deb
# the compiler of the C code (zstd, blake3): the clang inside zig, one pinned file, so that a host with another clang makes the same bytes
ZIG=0.17.1
fetch "$WORK/deb/zig-x86_64-linux-$ZIG.tar.xz" 3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a "https://ziglang.org/download/$ZIG/zig-x86_64-linux-$ZIG.tar.xz"
rm -rf "${WORK:?}/zig"
mkdir "$WORK/zig"
tar -xJf "$WORK/deb/zig-x86_64-linux-$ZIG.tar.xz" -C "$WORK/zig" --strip-components=1
CLANG="$WORK/zig/zig"
printf '#!/bin/sh\nexec %s ar "$@"\n' "$CLANG" > "$WORK/ar"
chmod 0755 "$WORK/ar"

SRC="$WORK/src"
[ -d "$SRC/.git" ] || { git init -q "$SRC"; git -C "$SRC" remote add origin https://github.com/fschutt/azul; }
git -C "$SRC" fetch -q --depth 1 origin "$SHA" < /dev/null || die "the commit $SHA is not on GitHub: push it first"
git -C "$SRC" checkout -q -f --detach "$SHA"
git -C "$SRC" clean -q -ffdx
[ "$(git -C "$SRC" rev-parse HEAD)" = "$SHA" ] || die "the checkout is not $SHA"
cd "$SRC"
pinned="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
[ -n "$pinned" ] && [ "$(rustc --version | cut -d' ' -f2)" = "$pinned" ] || die "the compiler is $(rustc --version), and rust-toolchain.toml names ${pinned:-none}"
version="$(sed -n '1,/^\[dependencies\]/s/^version = "\(.*\)"$/\1/p' apps/drive-cli/Cargo.toml)"
[ -n "$version" ] || die "apps/drive-cli/Cargo.toml names no version"

# the programs read the mail of a server: nothing that another build left goes into them, so no compiler cache of the host and new,
# empty folders for every build, one for the crates and one for what is compiled
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET CARGO_BUILD_RUSTFLAGS
export RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER='' CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
export CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=symbols
# C code that says when it was compiled says the time of the commit
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"
export SOURCE_DATE_EPOCH
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl > /dev/null
CARGO_TARGET_DIR="$(mktemp -d "$WORK/target.XXXXXXXX")"
export CARGO_TARGET_DIR
. libs/azci-tools/install/pinned-cc.sh
own_cargo_folder
trap 'rm -rf -- "${CARGO_TARGET_DIR:?}" "${CARGO_FILES:?}"' EXIT

for arch in x86_64 aarch64; do
  target="$arch-unknown-linux-musl" file="$OUT/azdrive-$arch-unknown-linux-musl"
  include="$WORK/musl-$arch/usr/include/$arch-linux-musl" more='' want=62
  [ -f "$include/stdio.h" ] || die "no musl headers in $include"
  # the atomics of the C code are made inline: the helper functions for them are in no library of a static program
  [ "$arch" = x86_64 ] || { more=-mno-outline-atomics; want=183; }
  wrapper="$WORK/cc-$arch"
  printf '#!/bin/sh\nexec %s clang --target=%s-linux-musl -nostdinc -isystem %s/zig/lib/include -isystem %s %s -ffile-prefix-map=%s=/cargo -ffile-prefix-map=%s=/build "$@"\n' \
    "$CLANG" "$arch" "$WORK" "$include" "$more" "$CARGO_FILES" "$WORK" > "$wrapper"
  chmod 0755 "$wrapper"
  export "CC_${arch}_unknown_linux_musl=$wrapper" "AR_${arch}_unknown_linux_musl=$WORK/ar"
  upper="$(printf %s "$arch" | tr '[:lower:]' '[:upper:]')"
  # the linker of rustc, not that of the host. The paths of sources stand in the programs (the place of a panic); the last one that fits counts
  export "CARGO_TARGET_${upper}_UNKNOWN_LINUX_MUSL_LINKER=rust-lld"
  export "CARGO_TARGET_${upper}_UNKNOWN_LINUX_MUSL_RUSTFLAGS=-C linker-flavor=ld.lld -C link-self-contained=yes --remap-path-prefix=$CARGO_FILES=/cargo --remap-path-prefix=$WORK=/build --remap-path-prefix=$CARGO_TARGET_DIR=/build/target"
  nice -n 19 cargo build --locked --release -j "$JOBS" --target "$target" -p azlin-drive-cli --bin azdrive < /dev/null
  cp "$CARGO_TARGET_DIR/$target/release/azdrive" "$file"
  [ "$(od -An -tu2 -j18 -N2 "$file" | tr -d ' ')" = "$want" ] || die "$file is not a program for $arch"
  # read whole first: a readelf that fails must not count as a program without a loader
  parts="$(readelf -lW "$file")" || die "$file cannot be read"
  case "$parts" in *INTERP*) die "$file is not static" ;; *LOAD*) ;; *) die "$file has no parts to load" ;; esac
  for path in "$CARGO_FILES" "$WORK"; do
    if grep -aqF -- "$path" "$file"; then die "$file names a folder of this host: $path"; fi
  done
done
said="$("$OUT/azdrive-x86_64-unknown-linux-musl" version)"
[ "${said%%$'\n'*}" = "azdrive $version" ] || die "the program says '${said%%$'\n'*}', and not version $version"
{
  echo "commit $SHA"
  echo "version $version"
  rustc --version
  echo "clang $("$CLANG" clang -dumpversion) of zig $ZIG"
  for file in "$OUT"/azdrive-*; do echo "file $(basename "$file") $(sha256sum "$file" | cut -d' ' -f1) $(stat -c %s "$file")"; done
} > "$OUT/built.txt.part"
mv "$OUT/built.txt.part" "$OUT/built.txt"
cat "$OUT/built.txt"
