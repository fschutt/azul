#!/usr/bin/env bash
# node/build.sh: the package wasmer/edgejs (node, npm and pnpm) or wasmer/edgejs-quickjs of the Wasmer registry, with two faults of its C library mended in the
# program (mend.py says which) and with npm as npm: in the registry's package that command is pnpm. Nothing is compiled. Everything else is as published.
# Run in the folder that holds the package, which is pinned by its sha256. The engine unpacks it.
set -euo pipefail
: "${AZCI_STAGE:?}" "${WASMER:?}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
set -- *.webc
[ $# = 1 ] && [ -s "$1" ] || { echo "node/build.sh: one package is wanted, here are: $*" >&2; exit 4; }
"$WASMER" package unpack --out-dir unpacked "$1"
for f in modules/edge npm/bin/npm-cli.js npm/bin/npx-cli.js pnpm/edge-pnpm.cjs etc ssl-certs; do [ -e "unpacked/$f" ] || { echo "node/build.sh: the package has no $f" >&2; exit 4; }; done
mkdir -p "$AZCI_STAGE/bin"
python3 -I "$HERE/mend.py" unpacked/modules/edge "$AZCI_STAGE/bin/edge"
"$WASMER" validate "$AZCI_STAGE/bin/edge"
for f in etc npm pnpm ssl-certs; do cp -R "unpacked/$f" "$AZCI_STAGE/$f"; done
echo "node/build.sh: $(ls "$AZCI_STAGE" | tr '\n' ' ')"
