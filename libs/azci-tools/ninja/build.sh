#!/usr/bin/env bash
# ninja/build.sh: ninja as a WASIX program, run in the unpacked and patched ninja release (row kind "tree").
# Installs ninja/bin/ninja and COPYING into $AZCI_STAGE; the row mounts the tree at /ninja.
# configure.py writes a build.ninja, so a ninja for the host is made first from a copy of the same source (it drives the build, it is not packed).
# Exceptions are off: browse.cc and the subprocess code call fork and posix_spawn, and the sysroot declares fork only then. ppoll is not used.
# ninja starts each command with /bin/sh -c: give the job a shell (the store bash and coreutils).
# Needs: wasixcc on PATH with its pinned toolchain, python3, a host g++.
set -euo pipefail
: "${AZCI_STAGE:?}"
SRC=$PWD
HOST="$(mktemp -d "${TMPDIR:-/tmp}/ninja-host.XXXXXX")"
trap 'rm -rf "${HOST:?}"' EXIT
cp -R "$SRC/." "$HOST/"
(cd "$HOST" && env -u AR -u CC CXX="${CXX_FOR_BUILD:-g++}" python3 -I configure.py --bootstrap) > host.log 2>&1 \
  || { tail -n 20 host.log >&2; echo "ninja: the host ninja was not built" >&2; exit 3; }
export WASIXCC_WASM_EXCEPTIONS=no
export CFLAGS="-ffile-prefix-map=$SRC=."
CXX=wasix++ AR=wasixar python3 -I configure.py --platform=linux --force-pselect > configure.log 2>&1 \
  || { tail -n 20 configure.log >&2; echo "ninja: configure.py failed" >&2; exit 3; }
"$HOST/ninja" -j"${AZCI_JOBS:-2}" ninja > make.log 2>&1 || { grep -m 20 -E 'error|undefined' make.log >&2; echo "ninja: the build failed" >&2; exit 4; }
[ "$(head -c 4 ninja | od -An -tx1 | tr -d ' \n')" = 0061736d ] || { echo "ninja: the program is no wasm file" >&2; exit 4; }
mkdir -p "$AZCI_STAGE/bin"
cp ninja "$AZCI_STAGE/bin/ninja"; chmod 0755 "$AZCI_STAGE/bin/ninja"
cp COPYING "$AZCI_STAGE/COPYING"
echo "ninja/build.sh: ninja in $AZCI_STAGE/bin"
