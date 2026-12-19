#!/usr/bin/env bash
# build-release.sh OUT_DIR
#
# Builds the command line of azproxy for the desktop of this computer (macOS, Windows under Git Bash, a Linux desktop) with
# the feature `desktop`: `install` and the owner's keys in the system keyring (service io.azlin.azproxy, the entry that
# AzWorkspace and AzDrive read), azul linked into the program. The keyring is asked when a command needs a key, never at start.
# Writes OUT_DIR/azproxy-<platform>[.exe], the file that make-manifest.sh takes as PLATFORM[@LEVEL]=FILE. An x86_64 program
# is built for the level x86-64-v2 and named azproxy-<platform>-x86-64-v2.
# The program of a server keeps its keys in files: libs/deliver/build-server-binaries.sh builds it (musl, no keyring).
set -euo pipefail

if [ $# -ne 1 ] || [ "$1" = "-h" ] || [ "$1" = "--help" ]; then
  sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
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
if command -v sha256sum > /dev/null; then
  sum="$(sha256sum "$out/$name$exe" | cut -d' ' -f1)"
else
  sum="$(shasum -a 256 "$out/$name$exe" | cut -d' ' -f1)"
fi
echo "$out/$name$exe $sum"
