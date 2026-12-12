#!/usr/bin/env bash
# pnpm of the node package installs two packages from the registry, and node loads them.
. "$AZCI_CASE/../../lib/node.sh"
node_setup
start=$SECONDS
node_run 240 pnpm add left-pad@1.3.0 express@4.21.2 --reporter=append-only >"$AZCI_WORK/pnpm.log" 2>&1
code=$?
echo "pnpm add: exit $code after $((SECONDS - start)) s; $(tail -n 1 "$AZCI_WORK/pnpm.log" | cut -c1-120)"
[ $code -eq 0 ] || { tail -n 15 "$AZCI_WORK/pnpm.log" | cut -c1-200; exit 1; }
printf 'console.log("ok", require("left-pad")("7", 3, "0"), typeof require("express"))\n' >"$AZCI_WORK/proj/use.js"
node_run 60 node use.js
