#!/usr/bin/env bash
# koffi.sh DIR: puts koffi 2.16.3, the package through which azul.js calls libazul in Node, into DIR/node_modules. A test job calls it, because
# `npm install koffi` alone takes what the registry sends today and runs its install script. koffi needs no other package.
set -euo pipefail
dir=$1
[ ! -d "$dir/node_modules/koffi" ] || exit 0
work="$(mktemp -d "${TMPDIR:-/tmp}/koffi.XXXXXX")"
trap 'rm -rf "${work:?}"' EXIT
curl -fsSL --retry 3 --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$work/koffi.tgz" https://registry.npmjs.org/koffi/-/koffi-2.16.3.tgz
python3 -I - "$work/koffi.tgz" <<'PY'
import base64, hashlib, sys
got = base64.b64encode(hashlib.sha512(open(sys.argv[1], "rb").read()).digest()).decode()
if got != "E9y1AsgYGlaxMhcZzHr8y96QF2U5XzA12GGVAfbWqIubTwPNMXQarfBzePNXHe0xtIEtNd6ifAv3GAKYGUeBAQ==":
    sys.exit(f"koffi.sh: the registry sent another koffi 2.16.3 than the one this script names (sha512 {got})")
PY
cd "$dir"
npm install --no-audit --no-fund --no-save --offline "$work/koffi.tgz" >/dev/null
