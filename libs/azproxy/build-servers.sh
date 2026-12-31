#!/usr/bin/env bash
# build-servers.sh SHA OUT_DIR
#
# Builds the programs that azproxy and AzWorkspace put on servers, on a Linux build host of either processor, without root:
#   OUT_DIR/azproxy-server-x86_64-linux    azproxy without its ssh part and without a keyring
#   OUT_DIR/azproxy-server-aarch64-linux
#   OUT_DIR/azproxy-runner-x86_64-linux    azrun, the app runner of the same commit, with the engine for server functions
#   OUT_DIR/azproxy-runner-aarch64-linux
#   OUT_DIR/azproxy-root-x86_64-linux      azlin-root, which carries out the signed orders of the owner of a server as root
#   OUT_DIR/azproxy-root-aarch64-linux
#   OUT_DIR/azproxy-licences               the notice for these programs, the engine and the PHP package: what is inside, and each licence
#   OUT_DIR/built.txt                      the commit, the version, the client level, the version of azlin-root, the compilers, and the SHA-256 and size of each file
# All six are static musl programs. release-servers.sh runs this over ssh and makes the manifest from OUT_DIR.
#
# Built with CARGO_PROFILE_RELEASE_PANIC=unwind (exported below, because the workspace root defaults to panic = "abort") so a fault in one
# request unwinds instead of terminating the whole server. Manual cargo builds of azproxy server binaries must set the same variable.
#
# The commit is fetched by its full id from https://github.com/fschutt/azul. The compilers: rustc of rust-toolchain.toml with
# the two musl targets, its own rust-lld, and for the C code the pinned clang and headers of libs/azci-tools/install/pinned-cc.sh.
# WORK (default ~/warm/azproxy-release) keeps the checkout and the headers between runs, never what was compiled; JOBS (default 4) is
# cargo's -j. Before a release is signed the same commit is built on a second host, and the "file" lines of both built.txt compared. They
# are equal also when the user, the home folder and WORK are other ones: no path of the build host is in the programs. The compilers have to
# be the same, so built.txt names them.
set -euo pipefail
export LC_ALL=C.UTF-8 GIT_TERMINAL_PROMPT=0

die() { printf 'build-servers.sh: %s\n' "$*" >&2; exit 2; }
[ $# -eq 2 ] || die "usage: build-servers.sh SHA OUT_DIR"
SHA="$1"
case "$SHA" in *[!0-9a-f]*) die "the commit must be its full id" ;; esac
[ "${#SHA}" = 40 ] || die "the commit must be its full id (40 digits)"
HOST="$(uname -m)"
case "$(uname -s)-$HOST" in Linux-x86_64 | Linux-aarch64) ;; *) die "the build host must be Linux on x86_64 or aarch64" ;; esac
[ ! -e "$2/built.txt" ] || die "$2 holds a build already: give a new folder"
mkdir -p "$2"
OUT="$(cd "$2" && pwd)"
WORK="${WORK:-$HOME/warm/azproxy-release}"
JOBS="${JOBS:-4}"
case "$WORK" in *[[:space:]=]*) die "WORK must have no space and no = in its path" ;; esac
mkdir -p "$WORK"
WORK="$(cd "$WORK" && pwd)"
# a script over ssh has no login shell: the tools of rustup are named here
[ -d "$HOME/.cargo/bin" ] && PATH="$HOME/.cargo/bin:$PATH"
for tool in cargo rustup git cc curl dpkg-deb sha256sum readelf od flock python3 tar xz; do command -v "$tool" > /dev/null || die "$tool is not on this host"; done
FREE="$(df --output=avail -BM "$WORK" | tail -1 | tr -dc 0-9)"
[ "$FREE" -ge 9000 ] || die "$FREE MiB are free; the build needs 9000"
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
pinned="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
[ -n "$pinned" ] && [ "$(rustc --version | cut -d' ' -f2)" = "$pinned" ] || die "the compiler is $(rustc --version), and rust-toolchain.toml names ${pinned:-none}"

# these programs run as root on servers: nothing that another build left goes into them, so no compiler cache of the host (it may be
# shared) and new, empty folders for every build, one for the crates and one for what is compiled
export RUSTC_WRAPPER='' RUSTC_WORKSPACE_WRAPPER='' CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
CARGO_TARGET_DIR="$(mktemp -d "$WORK/target.XXXXXXXX")"
export CARGO_TARGET_DIR
own_cargo_folder
trap 'rm -rf -- "${CARGO_TARGET_DIR:?}" "${CARGO_FILES:?}"' EXIT
# a panic unwinds: it costs one request, and not the program with every site (libs/azrun/src/fault.rs)
export CARGO_PROFILE_RELEASE_PANIC=unwind CARGO_PROFILE_RELEASE_DEBUG=false CARGO_PROFILE_RELEASE_STRIP=symbols
# C code that says when it was compiled (mimalloc does) says the time of the commit, on every host and whenever it is built
SOURCE_DATE_EPOCH="$(git -C "$SRC" log -1 --format=%ct)"
export SOURCE_DATE_EPOCH
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl > /dev/null
pinned_cc_for x86_64
pinned_cc_for aarch64
# The paths of sources stand in the programs (the place of a panic). The last one that fits counts.
paths="--remap-path-prefix=$CARGO_FILES=/cargo --remap-path-prefix=$WORK=/build --remap-path-prefix=$CARGO_TARGET_DIR=/build/target"
# The linker of rustc, not that of the host, which knows only the processor of the host.
for upper in X86_64 AARCH64; do
  export "CARGO_TARGET_${upper}_UNKNOWN_LINUX_MUSL_LINKER=rust-lld"
  export "CARGO_TARGET_${upper}_UNKNOWN_LINUX_MUSL_RUSTFLAGS=-C linker-flavor=ld.lld -C link-self-contained=yes $paths"
done

machine_of() { od -An -tu2 -j18 -N2 "$1" | tr -d ' '; }
for arch in x86_64 aarch64; do
  nice -n 19 cargo build --locked --release -j "$JOBS" --target "$arch-unknown-linux-musl" -p azlin-azproxy --no-default-features --features server --bin azproxy < /dev/null
  nice -n 19 cargo build --locked --release -j "$JOBS" --target "$arch-unknown-linux-musl" -p azlin-azrun --features sandbox --bin azrun < /dev/null
  nice -n 19 cargo build --locked --release -j "$JOBS" --target "$arch-unknown-linux-musl" -p azlin-root --bin azlin-root < /dev/null
  cp "$CARGO_TARGET_DIR/$arch-unknown-linux-musl/release/azproxy" "$OUT/azproxy-server-$arch-linux"
  cp "$CARGO_TARGET_DIR/$arch-unknown-linux-musl/release/azrun" "$OUT/azproxy-runner-$arch-linux"
  cp "$CARGO_TARGET_DIR/$arch-unknown-linux-musl/release/azlin-root" "$OUT/azproxy-root-$arch-linux"
  want=62; [ "$arch" = x86_64 ] || want=183
  for file in "$OUT/azproxy-server-$arch-linux" "$OUT/azproxy-runner-$arch-linux" "$OUT/azproxy-root-$arch-linux"; do
    [ "$(machine_of "$file")" = "$want" ] || die "$file is not a program for $arch"
    # read whole first: a readelf that fails, or that grep does not wait for, must not count as a program without a loader
    parts="$(readelf -lW "$file")" || die "$file cannot be read"
    case "$parts" in *INTERP*) die "$file is not static" ;; *LOAD*) ;; *) die "$file has no parts to load" ;; esac
    if grep -aqF 'this build ends as a whole at a fault in one request' "$file"; then die "$file was built with panic = abort"; fi
    for path in "$CARGO_FILES" "$WORK"; do
      if grep -aqF -- "$path" "$file"; then die "$file names a folder of this host: $path"; fi
    done
  done
  # The engine for server functions is in azrun, and in azrun alone: without it the program says this sentence (libs/azrun/src/cli.rs), and with
  # it the paths of the engine's sources stand in it.
  if grep -aqF 'this azrun was built without the engine' "$OUT/azproxy-runner-$arch-linux"; then die "azrun for $arch has no engine for server functions"; fi
  grep -aqF /cargo/git/checkouts/wasmer- "$OUT/azproxy-runner-$arch-linux" || die "the runner for $arch is not azrun with the engine for server functions"
  if grep -aqF /cargo/git/checkouts/wasmer- "$OUT/azproxy-server-$arch-linux"; then die "the server program for $arch is not azproxy"; fi
done

# the notice: cargo names the crates of the three programs and of the engine, the rest stands in libs/azci-tools/install/licences
read -r engine features < <(grep -v '^#' "$SRC/libs/azci-tools/install/licences/engine-commit")
[ "${#engine}" = 40 ] && [ -n "$features" ] || die "licences/engine-commit names no commit and features"
WASMER="$WORK/wasmer"
[ -d "$WASMER/.git" ] || { git init -q "$WASMER"; git -C "$WASMER" remote add origin https://github.com/fschutt/wasmer; }
git -C "$WASMER" fetch -q --depth 1 origin "$engine" < /dev/null || die "the engine $engine is not on GitHub"
git -C "$WASMER" checkout -q -f --detach "$engine"
git -C "$WASMER" submodule update -q --init --depth 1 lib/napi < /dev/null || die "the engine has no lib/napi"
RUSTUP_TOOLCHAIN="$pinned" python3 "$SRC/libs/azci-tools/install/licences/make.py" engine php "crates:$SRC/Cargo.toml:azlin-azproxy:x86_64-unknown-linux-musl:server" \
  "crates:$SRC/Cargo.toml:azlin-azrun:x86_64-unknown-linux-musl:sandbox" "crates:$SRC/Cargo.toml:azlin-root:x86_64-unknown-linux-musl:" "crates:$WASMER/lib/cli/Cargo.toml:wasmer-cli:x86_64-unknown-linux-gnu:$features" \
  > "$OUT/azproxy-licences" < /dev/null || die "the notice of the licences cannot be made"
version="$("$OUT/azproxy-server-$HOST-linux" version | awk '$1 == "azproxy" { print $2 }')"
case "$("$OUT/azproxy-runner-$HOST-linux" version)" in "azrun "*) ;; *) die "azrun does not run" ;; esac
# without a word it only says its name and its words, and ends with 2
ended=0
said="$("$OUT/azproxy-root-$HOST-linux" 2>&1)" || ended=$?
case "$ended $said" in "2 azlin-root "*) ;; *) die "azlin-root does not run (it ended with $ended)" ;; esac
level="$(sed -n 's/^pub const CLIENT_LEVEL: u32 = \([0-9]*\);$/\1/p' libs/azproxy/src/server_program.rs)"
# servers replace azlin-root by this version, which is not the one of azproxy
root_version="$(sed -n 's/^version = "\(.*\)"$/\1/p' libs/root-program/Cargo.toml)"
[ -n "$version" ] && [ -n "$level" ] && [ -n "$root_version" ] || die "the build says no version, no client level or no version of azlin-root"
{
  echo "commit $SHA"
  echo "version $version"
  echo "client-level $level"
  echo "root-version $root_version"
  rustc --version
  echo "clang $CC_NAME"
  for file in "$OUT"/azproxy-*; do echo "file $(basename "$file") $(sha256sum "$file" | cut -d' ' -f1) $(stat -c %s "$file")"; done
} > "$OUT/built.txt.part"
mv "$OUT/built.txt.part" "$OUT/built.txt"
cat "$OUT/built.txt"
