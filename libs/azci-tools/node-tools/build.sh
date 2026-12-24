#!/usr/bin/env bash
# node-tools/build.sh: npm, npx, corepack and yarn 1, which a runner of GitHub has beside node. They are JavaScript as published on registry.npmjs.org, and
# nothing is compiled. The row mounts bin/ at /usr/local/bin and the rest at /node-tools; npm and npx are
# the ones that lie in the package node: its own command `npm` is pnpm, which knows no `npm ci` and reads no package-lock.json.
# Run in the folder that holds the two archives (they both unpack to package/, so ingest.sh leaves them packed).
set -euo pipefail
: "${AZCI_STAGE:?}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
for p in yarn corepack; do
  mkdir -p "$AZCI_STAGE/lib/$p"; tar -xzf "$p"-[0-9]*.tgz -C "$AZCI_STAGE/lib/$p" --strip-components=1
  [ -s "$AZCI_STAGE/lib/$p/package.json" ] || { echo "node-tools: no $p" >&2; exit 4; }
done
rm -r "$AZCI_STAGE/lib/corepack/shims"
mkdir -p "$AZCI_STAGE/bin"; for f in npm npx corepack yarn yarnpkg; do cp "$HERE/bin/$f" "$AZCI_STAGE/bin/$f"; chmod 0755 "$AZCI_STAGE/bin/$f"; done
echo "node-tools/build.sh: $(ls "$AZCI_STAGE/bin" | tr '\n' ' ')"
