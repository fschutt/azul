#!/usr/bin/env bash
# build-release.sh OUT_DIR
#
# Builds the command line of azproxy for the desktop of this computer (macOS, Windows under Git Bash, a Linux desktop) with
# the feature `desktop`: `install` and the owner's keys in the system keyring (service io.azlin.azproxy, the entry that
# AzWorkspace and AzDrive read), azul linked into the program. The keyring is asked when a command needs a key, never at start.
# Writes OUT_DIR/azproxy-<platform>[.exe], the file that make-manifest.sh takes as PLATFORM[@LEVEL]=FILE. An x86_64 program
# is built for the level x86-64-v2 and named azproxy-<platform>-x86-64-v2.
# The programs for a server are a release of their own: release-servers.sh.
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
# A Windows computer serves no site itself: the program there is without the feature `server`.
features=(--features desktop)
[ -z "$exe" ] || features=(--no-default-features --features desktop)
# a panic unwinds, as in the programs for servers: it costs one request (libs/azrun/src/fault.rs)
build=(cargo build)
linker=()
if [ -n "$exe" ]; then
  # Windows takes the libraries of the import list from its own folder, and not from beside the program, where a web page can have saved one
  build=(cargo rustc)
  linker=(-- -C link-arg=/DEPENDENTLOADFLAG:0x800)
fi
CARGO_PROFILE_RELEASE_PANIC=unwind RUSTFLAGS="$flags" "${build[@]}" --locked --release -p azlin-azproxy --bin azproxy "${features[@]}" ${linker[@]+"${linker[@]}"}
cp "target/release/azproxy$exe" "$out/$name$exe"
[ -z "$exe" ] || python3 -I scripts/ci/windows_imports.py --flag-counts "$out/$name$exe"

sha() {
  if command -v sha256sum > /dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi
}
for file in "$out/$name$exe"; do
  echo "$file $(sha "$file")"
done
