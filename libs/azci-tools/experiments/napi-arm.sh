#!/usr/bin/env bash
# napi-arm.sh: does the patched Wasmer build with N-API (napi-v8) on Linux aarch64, and does its smoke test run node and its workers there?
#   scripts/remote.sh run <branch> ubuntu-22.04-arm 'bash libs/azci-tools/experiments/napi-arm.sh' --lineage azci-ingest-arm
# tools.json builds Wasmer without napi-v8 when uname -sm says Linux aarch64 (the reason was not written down). This script makes a copy of libs/azci-tools
# in which the build line always has napi-v8, and runs `ingest.sh wasmer` from that copy: the build, the nine patches and wasmer-bugs/smoke.sh, which runs
# node and its workers when the Wasmer has N-API. Nothing is changed in the checkout and nothing is uploaded.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-napi-arm"
mkdir -p "$T/repo/libs"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
cp -R "$REPO/libs/azci-tools" "$T/repo/libs/"
python3 -I - "$T/repo/libs/azci-tools/tools.json" <<'PYX'
import json, sys
p = sys.argv[1]
d = json.load(open(p))
old = '$([ "$(uname -sm)" = "Linux aarch64" ] || echo ,napi-v8)'
n = 0
for t in d["tools"]:
    if t["name"] == "wasmer":
        t["build"] = [b.replace(old, ",napi-v8") for b in t["build"]]
        n = sum(",napi-v8" in b and old not in b for b in t["build"])
json.dump(d, open(p, "w"), indent=2)
print("build line with napi-v8 in the copy:", n)
PYX
cd "$T/repo" || exit 1
git init -q . 2>/dev/null
t0=$SECONDS
AZCI_OUT="$T/out" bash libs/azci-tools/ingest.sh wasmer 2>&1 | tail -n 60 | cut -c1-220
echo "RESULT | napi-arm | ingest of wasmer with napi-v8 | exit ${PIPESTATUS[0]} | $((SECONDS - t0)) s"
grep -a -E 'napi|node|worker' "$T/out/ingest.json" 2>/dev/null | head -n 3 | cut -c1-300
ls -l "$T/out/files" 2>/dev/null | awk 'NR>1{print "  " $5 " " $NF}'
