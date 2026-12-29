#!/usr/bin/env bash
# ninja/build.sh: ninja as a WASIX program, run in the unpacked and patched ninja release (row kind "tree").
# Installs ninja/bin/ninja and COPYING into $AZCI_STAGE; the row mounts the tree at /ninja.
# configure.py writes a build.ninja, so a ninja for the host is made first from a copy of the same source (it drives the build, it is not packed).
# Exceptions are off: browse.cc and the subprocess code call fork and posix_spawn, and the sysroot declares fork only then. ppoll is not used.
# ninja starts each command with /bin/sh -c: give the job a shell (the store bash and coreutils).
# Needs: wasixcc on PATH with its pinned toolchain, python3, a host g++.
set -euo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../recipe-common.sh"; recipe ninja
needs wasix++ python3 "${CXX_FOR_BUILD:-g++}"
: "${AZCI_STAGE:?}"
SRC=$PWD
NATIVE="$(mktemp -d "${TMPDIR:-/tmp}/ninja-host.XXXXXX")"
trap 'rm -rf "${NATIVE:?}"' EXIT
cp -R "$SRC/." "$NATIVE/"
cd "$NATIVE"; run host env -u AR -u CC CXX="${CXX_FOR_BUILD:-g++}" python3 -I configure.py --bootstrap; cd "$SRC"
export WASIXCC_WASM_EXCEPTIONS=no CFLAGS="-ffile-prefix-map=$SRC=."
run configure env CXX=wasix++ AR=wasixar python3 -I configure.py --platform=linux --force-pselect
run make "$NATIVE/ninja" -j"$J" ninja
program ninja ninja
cp COPYING "$AZCI_STAGE/COPYING"
