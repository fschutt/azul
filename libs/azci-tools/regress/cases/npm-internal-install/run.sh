#!/usr/bin/env bash
# edge-npm-internal, the real npm 11.8.0 of the node package, installs a package from the registry.
. "$AZCI_CASE/../../lib/node.sh"
node_setup
mkdir -p "$AZCI_WORK/proj/npm"
printf '{ "name": "azci-probe-npm", "version": "1.0.0", "private": true }\n' >"$AZCI_WORK/proj/npm/package.json"
node_run 240 edge-npm-internal --version
node_run 240 edge-npm-internal install --prefix /proj/npm --no-audit --no-fund left-pad@1.3.0
echo "exit $?"
ls "$AZCI_WORK/proj/npm/node_modules" 2>/dev/null | sed 's/^/installed: /'
