#!/usr/bin/env bash
# build-release.sh SHA OUT_DIR
#
# Builds the azci of a release for Linux, on a Linux build host of either processor, without root:
#   OUT_DIR/azci-x86_64-linux-x86-64-v2    for every processor since about 2009
#   OUT_DIR/azci-x86_64-linux-x86-64-v3    for those with AVX2
#   OUT_DIR/azci-aarch64-linux
#   OUT_DIR/built.txt                      the commit, the version, the compilers, and the SHA-256 and size of each file
# All are static musl programs with the profile azci-embedded: the command line, the mesh, the measurements and the engine for the guests, without a
# window. azci-tools/install/release.sh makes the manifest from these files, and signs the azci of a Mac, which is built elsewhere, with `restrict`.
#
# The commit is fetched by its full id from https://github.com/fschutt/azul. WORK (default ~/warm/azci-release) keeps the checkout and the
# headers of musl between runs, never what was compiled; JOBS (default 4) is cargo's -j. LEVELS names some of the three files (`v2 v3 arm`).
# Before a release is signed the same commit is built on a second host, and the "file" lines of both built.txt are compared. The user, the home
# folder and WORK may be other ones there: no path of the build host is in the programs. The compilers have to be the same, so built.txt names them.
set -euo pipefail
export LC_ALL=C.UTF-8 GIT_TERMINAL_PROMPT=0

die() { printf 'build-release.sh: %s\n' "$*" >&2; exit 2; }
[ $# -eq 2 ] || die "usage: build-release.sh SHA OUT_DIR"
SHA="$1"
case "$SHA" in *[!0-9a-f]*) die "the commit must be its full id" ;; esac
[ "${#SHA}" = 40 ] || die "the commit must be its full id (40 digits)"
HOST="$(uname -m)"
case "$(uname -s)-$HOST" in Linux-x86_64 | Linux-aarch64) ;; *) die "the build host must be Linux on x86_64 or aarch64" ;; esac
[ ! -e "$2/built.txt" ] || die "$2 holds a build already: give a new folder"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
WORK="${WORK:-$HOME/warm/azci-release}"
JOBS="${JOBS:-4}"
LEVELS="${LEVELS:-v2 v3 arm}"
case "$WORK" in *[[:space:]=]*) die "WORK must have no space and no = in its path" ;; esac
mkdir -p "$WORK"
WORK="$(cd "$WORK" && pwd)"
# a script over ssh has no login shell: the tools of rustup are named here
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
for tool in cargo rustup git cc curl dpkg-deb sha256sum readelf od flock python3 tar xz; do command -v "$tool" > /dev/null || die "$tool is not on this host"; done
FREE="$(df --output=avail -BM "$WORK" | tail -1 | tr -dc 0-9)"
[ "$FREE" -ge 13000 ] || die "$FREE MiB are free; the build needs 13000"
exec 9> "$WORK/lock"
flock -n 9 || die "another build runs in $WORK"

SRC="$WORK/src"
[ -d "$SRC/.git" ] || { git init -q "$SRC"; git -C "$SRC" remote add origin https://github.com/fschutt/azul; }
git -C "$SRC" fetch -q --depth 1 origin "$SHA" < /dev/null || die "the commit $SHA is not on GitHub: push it first"
git -C "$SRC" checkout -q -f --detach "$SHA"
git -C "$SRC" clean -q -ffdx
[ "$(git -C "$SRC" rev-parse HEAD)" = "$SHA" ] || die "the checkout is not $SHA"
cd "$SRC"
# the C compiler and the headers of musl, the same files on every host
. libs/azci-tools/install/pinned-cc.sh
pinned_cc_fetch
for arch in x86_64 aarch64; do
  # libloading asks for libdl: musl has it in its libc and brings an empty one, which is all that the linker takes from this package
  rm -rf "${WORK:?}/libdl-$arch"
  mkdir "$WORK/libdl-$arch"
  cp "$WORK/musl-$arch/usr/lib/$arch-linux-musl/libdl.a" "$WORK/libdl-$arch/"
done
pinned="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
[ -n "$pinned" ] && [ "$(rustc --version | cut -d' ' -f2)" = "$pinned" ] || die "the compiler is $(rustc --version), and rust-toolchain.toml names ${pinned:-none}"

# nothing that another build left goes into the programs: no compiler cache of the host, and new, empty folders for every build
unset RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET CARGO_BUILD_RUSTFLAGS
export RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER='' CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
# C code that says when it was compiled says the time of the commit, on every host and whenever it is built
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct)"
export SOURCE_DATE_EPOCH AZCI_COMMIT="$SHA"
# the engine writes the day of its build into the program without this
export WASMER_REPRODUCIBLE_BUILD=1
# the public release key: without it the program trusts no program record of ours and no list of the cache pool
unset AZCI_RELEASE_PUBLIC_KEY AZPROXY_RELEASE_PUBLIC_KEY
AZCI_RELEASE_PUBLIC_KEY="$(python3 -I scripts/release_keys.py key)" || die "no public release key"
[ -n "$AZCI_RELEASE_PUBLIC_KEY" ] || die "scripts/release_keys.py gave no key for azci"
export AZCI_RELEASE_PUBLIC_KEY AZPROXY_RELEASE_PUBLIC_KEY="$AZCI_RELEASE_PUBLIC_KEY"
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl > /dev/null

TARGETS=''
own_cargo_folder
trap '[ -z "$TARGETS" ] || rm -rf -- "${TARGETS:?}"; rm -rf -- "${CARGO_FILES:?}"' EXIT
machine_of() { od -An -tu2 -j18 -N2 "$1" | tr -d ' '; }

build() { # NAME ARCH LEVEL
  local name="$1" arch="$2" level="$3" flags='' file="$OUT/$1" want=62 parts path upper
  TARGETS="$(mktemp -d "$WORK/target.XXXXXXXX")"
  if [ "$arch" = x86_64 ]; then
    pinned_cc_for "$arch" "-march=$level"
    flags="-C target-cpu=$level "
  else
    pinned_cc_for "$arch"
    want=183
  fi
  # The paths of sources stand in the programs (the place of a panic). The last one that fits counts.
  flags="$flags-L native=$WORK/libdl-$arch --remap-path-prefix=$CARGO_FILES=/cargo --remap-path-prefix=$WORK=/build --remap-path-prefix=$TARGETS=/build/target"
  # the linker of rustc, not that of the host: GNU ld 2.38 and 2.42 put the texts of a program in another order
  flags="$flags -C linker-flavor=ld.lld -C link-self-contained=yes"
  upper="$(printf %s "$arch" | tr '[:lower:]' '[:upper:]')"
  export "CARGO_TARGET_${upper}_UNKNOWN_LINUX_MUSL_LINKER=rust-lld"
  export "CARGO_TARGET_${upper}_UNKNOWN_LINUX_MUSL_RUSTFLAGS=$flags"
  CARGO_TARGET_DIR="$TARGETS" nice -n 19 cargo build --locked --profile azci-embedded -j "$JOBS" --target "$arch-unknown-linux-musl" \
    -p azlin-azci --no-default-features --features metrics-db,mesh,embedded --bin azci < /dev/null
  cp "$TARGETS/$arch-unknown-linux-musl/azci-embedded/azci" "$file"
  rm -rf -- "${TARGETS:?}"
  TARGETS=''
  [ "$(machine_of "$file")" = "$want" ] || die "$name is not a program for $arch"
  # read whole first: a readelf that fails must not count as a program without a loader
  parts="$(readelf -lW "$file")" || die "$name cannot be read"
  case "$parts" in *INTERP*) die "$name is not static" ;; *LOAD*) ;; *) die "$name has no parts to load" ;; esac
  for path in "$CARGO_FILES" "$WORK"; do
    if grep -aqF -- "$path" "$file"; then die "$name names a folder of this host: $path"; fi
  done
  grep -aqF -- "$AZCI_RELEASE_PUBLIC_KEY" "$file" || die "$name does not hold the public release key"
  grep -aqF -- "$SHA" "$file" || die "$name does not name its commit"
  grep -aqF /cargo/git/checkouts/wasmer- "$file" || die "$name has no engine inside"
  # the most that `azci node add` copies to a node
  [ "$(stat -c %s "$file")" -le $((256 << 20)) ] || die "$name is over 256 MiB"
}
for level in $LEVELS; do
  case "$level" in
    v2 | v3) build "azci-x86_64-linux-x86-64-$level" x86_64 "x86-64-$level" ;;
    arm) build azci-aarch64-linux aarch64 '' ;;
    *) die "LEVELS holds v2, v3 and arm, not '$level'" ;;
  esac
done
version="$(sed -n '1,/^\[features\]/s/^version = "\(.*\)"$/\1/p' libs/azci/Cargo.toml)"
# the program for the processor of this host says what it is
own="$OUT/azci-$HOST-linux"
[ "$HOST" != x86_64 ] || own="$own-x86-64-v2"
if [ -f "$own" ]; then
  said="$("$own" --version | head -1)"
  [ "$said" = "azci $version+g${SHA:0:12}" ] || die "the program says '$said', and not version $version of ${SHA:0:12}"
fi
{
  echo "commit $SHA"
  echo "version $version"
  rustc --version
  echo "clang $CC_NAME"
  for file in "$OUT"/azci-*; do echo "file $(basename "$file") $(sha256sum "$file" | cut -d' ' -f1) $(stat -c %s "$file")"; done
} > "$OUT/built.txt.part"
mv "$OUT/built.txt.part" "$OUT/built.txt"
cat "$OUT/built.txt"
