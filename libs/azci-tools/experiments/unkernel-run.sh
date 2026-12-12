#!/usr/bin/env bash
# unkernel-run.sh: the measurements of unkernel-bench.mjs on one runner (Linux or macOS).
#   scripts/remote.sh run <branch> ubuntu-24.04 'MODES="guest" bash libs/azci-tools/experiments/unkernel-run.sh'
#   scripts/remote.sh run <branch> macos-15     'MODES="host guest" bash libs/azci-tools/experiments/unkernel-run.sh'
# Everything stays on the runner: Node 24 from nodejs.org (checksum checked), the package unkernel from npm (--ignore-scripts),
# the Debian image that the package fetches. The kernel is GPL-2.0: no file of it is copied into a repository.
# MODES   guest (the Debian image of unkernel), docker (debian:trixie on this runner, Linux only), host (the runner itself)
# UK_PHASES, UK_PACKAGES, UK_BUDGET_S, UK_MEM, UK_CPUS_LIST are passed on to the script.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-uk"
mkdir -p "$T/dl" "$T/npm" "$T/node"
MODES="${MODES:-guest}"
UK_VERSION="${UK_VERSION:-0.3.0-261211-8c60aa6}"
BUDGET="${UK_BUDGET_S:-1000}"
with_timeout() { # <seconds> <command...>: no `timeout` on macOS
  local secs="$1"; shift
  "$@" & local pid=$!
  ( sleep "$secs"; kill -9 "$pid" 2>/dev/null ) & local w=$!
  wait "$pid"; local rc=$?
  kill "$w" 2>/dev/null
  return $rc
}
sha() { if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }

echo "runner: $(uname -sm), $(nproc 2>/dev/null || sysctl -n hw.ncpu) cpus, $( (free -m 2>/dev/null | sed -n 2p) || sysctl -n hw.memsize)"
df -h "$T" | tail -n 1

echo "=================== Node 24"
get "$T/dl/index.json" https://nodejs.org/dist/index.json
V="$(python3 -I - "$T/dl/index.json" <<'PY'
import json, sys
for e in json.load(open(sys.argv[1])):
    if e["version"].startswith("v24."):
        print(e["version"]); break
PY
)"
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) P=linux-x64; X=tar.xz;;
  Linux-aarch64) P=linux-arm64; X=tar.xz;;
  Darwin-arm64) P=darwin-arm64; X=tar.gz;;
  Darwin-x86_64) P=darwin-x64; X=tar.gz;;
  *) echo "no Node for this platform"; exit 1;;
esac
F="node-$V-$P.$X"
get "$T/dl/$F" "https://nodejs.org/dist/$V/$F"
get "$T/dl/SHASUMS256.txt" "https://nodejs.org/dist/$V/SHASUMS256.txt"
want="$(grep " $F\$" "$T/dl/SHASUMS256.txt" | cut -d' ' -f1)"
[ -n "$want" ] && [ "$(sha "$T/dl/$F")" = "$want" ] && echo "node $V: sha256 ok ($want)" || { echo "node checksum FAIL"; exit 1; }
tar -xf "$T/dl/$F" -C "$T/node" --strip-components=1
NODE="$T/node/bin/node"
"$NODE" --version
export PATH="$T/node/bin:$PATH"

echo "=================== unkernel from npm"
[ -n "${GH_TOKEN:-}" ] && gh api repos/pithings/unkernel/commits/"${UK_VERSION##*-}" --jq '"commit " + .sha + " " + (.commit.message | split("\n")[0])' 2>&1 | head -n 2
unset GH_TOKEN GITHUB_TOKEN # no token for foreign code
npm install --ignore-scripts --no-audit --no-fund --prefix "$T/npm" "unkernel@$UK_VERSION" 2>&1 | tail -n 3
[ -f "$T/npm/node_modules/unkernel/dist/node.mjs" ] || { echo "unkernel not installed"; exit 1; }
echo "unkernel package: $(node -p "require('$T/npm/node_modules/unkernel/package.json').version") licence: $(node -p "require('$T/npm/node_modules/unkernel/package.json').license")"
du -sm "$T/npm/node_modules/unkernel" | cut -f1 | sed 's/^/package MiB: /'

# the JSPI check: with and without the flag
FLAGS=""
for f in "" "--experimental-wasm-jspi"; do
  r="$("$NODE" $f --input-type=module -e "const m = await import('file://$T/npm/node_modules/unkernel/dist/node.mjs'); console.log(JSON.stringify(await m.checkSupport()))" 2>&1 | tail -n 1 | cut -c1-300)"
  echo "checkSupport with [${f:-no flag}]: $r"
  case "$r" in *'"ok":true'*) FLAGS="$f"; break;; esac
done
export NODE_OPTIONS="$FLAGS"

for mode in $MODES; do
  echo "=================== mode $mode"
  [ "$mode" = docker ] && ! command -v docker >/dev/null && { echo "RESULT | unkernel docker | setup | docker | not available on this runner |"; continue; }
  mkdir -p "$T/run-$mode"
  start=$SECONDS
  UK_DIR="$T/run-$mode" UK_NPM="$T/npm" UK_BUDGET_S="$BUDGET" with_timeout $((BUDGET + 240)) "$NODE" "$HERE/unkernel-bench.mjs" "$mode" > "$T/run-$mode.log" 2>&1
  rc=$?
  grep -E '^RESULT|rror|FAIL' "$T/run-$mode.log" | head -n 400 | cut -c1-500
  echo "mode $mode took $((SECONDS - start)) s, exit $rc, log $(wc -c < "$T/run-$mode.log") bytes"
  df -h "$T" | tail -n 1
done
echo "=================== done"
