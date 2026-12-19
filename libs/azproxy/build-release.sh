#!/usr/bin/env bash
# build-release.sh OUT_DIR
#
# Builds the command line of azproxy for the desktop of this computer (macOS, Windows under Git Bash, a Linux desktop) with
# the feature `desktop`: `install` and the owner's keys in the system keyring (service io.azlin.azproxy, the entry that
# AzWorkspace and AzDrive read), azul linked into the program. The keyring is asked when a command needs a key, never at start.
# Writes OUT_DIR/azproxy-<platform>[.exe], the file that make-manifest.sh takes as PLATFORM[@LEVEL]=FILE. An x86_64 program
# is built for the level x86-64-v2 and named azproxy-<platform>-x86-64-v2.
# Then the two programs for a server, static musl builds that keep their keys in files: OUT_DIR/azproxy-server-x86_64-linux and
# OUT_DIR/azproxy-server-aarch64-linux, for make-manifest.sh as server-x86_64-linux=FILE and server-aarch64-linux=FILE. `azproxy
# install` fetches them from the signed manifest when none is beside the program. The aarch64 one is linked with
# CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER (default aarch64-linux-gnu-gcc).
# AZPROXY_RELEASE_PUBLIC_KEY (the public release key, hex) is built into the desktop program: it checks the manifest with it.
set -euo pipefail

if [ $# -ne 1 ] || [ "$1" = "-h" ] || [ "$1" = "--help" ]; then
  sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
  exit 2
fi
if [ -z "${AZPROXY_RELEASE_PUBLIC_KEY:-}" ]; then
  echo "build-release.sh: set AZPROXY_RELEASE_PUBLIC_KEY to the public release key (hex): the program checks the manifest of the server programs with it" >&2
  exit 2
fi
mkdir -p "$1"
out="$(cd "$1" && pwd)"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"

case "$(uname -s)" in
  Darwin) os=macos; exe= ;;
  Linux) os=linux; exe= ;;
  MINGW* | MSYS* | CYGWIN*) os=windows; exe=.exe ;;
  *) echo "build-release.sh: $(uname -s) is no desktop this script builds for (macOS, Windows, Linux)" >&2; exit 2 ;;
esac
case "$(uname -m)" in
  x86_64 | amd64) arch=x86_64 ;;
  arm64 | aarch64) arch=aarch64 ;;
  *) echo "build-release.sh: the processor $(uname -m) is neither x86_64 nor aarch64" >&2; exit 2 ;;
esac

name="azproxy-$arch-$os"
flags="${RUSTFLAGS:-}"
if [ "$arch" = x86_64 ]; then
  name="$name-x86-64-v2"
  flags="$flags -C target-cpu=x86-64-v2"
fi

cd "$root"
# azul linked statically needs its generated code.
cargo run --locked --release -p azul-doc -- codegen all
RUSTFLAGS="$flags" cargo build --locked --release -p azlin-azproxy --features desktop
cp "target/release/azproxy$exe" "$out/$name$exe"

# The programs for a server: no ssh part, no keyring, no symbols.
export CARGO_PROFILE_RELEASE_DEBUG=false
export CARGO_PROFILE_RELEASE_STRIP=symbols
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="${CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER:-aarch64-linux-gnu-gcc}"
# mimalloc (the allocator of the server program) is C: each musl target needs a C compiler for musl.
export CC_x86_64_unknown_linux_musl="${CC_x86_64_unknown_linux_musl:-musl-gcc}"
export CC_aarch64_unknown_linux_musl="${CC_aarch64_unknown_linux_musl:-aarch64-linux-musl-gcc}"
for server in x86_64 aarch64; do
  RUSTFLAGS= cargo build --locked --release --target "$server-unknown-linux-musl" -p azlin-azproxy --no-default-features
  cp "target/$server-unknown-linux-musl/release/azproxy" "$out/azproxy-server-$server-linux"
done

sha() {
  if command -v sha256sum > /dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
for file in "$out/$name$exe" "$out/azproxy-server-x86_64-linux" "$out/azproxy-server-aarch64-linux"; do
  echo "$file $(sha "$file")"
done
