#!/usr/bin/env bash
# readdir-compare.sh: wasmer-bugs/readdir-big.c on the stock Wasmer 7.6.0 and on ours (the readdir
# cache patch), with the same timeout. Prints one RESULT line each.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run of ingest.sh wasmer> bash libs/azci-tools/experiments/readdir-compare.sh'
set -uo pipefail
REPO="$PWD"
S="${RUNNER_TEMP:-$HOME}/azci-readdir"
mkdir -p "$S/dl" "$S/bin" "$S/stock" "$S/work"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }

get "$S/stock.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$S/stock.tar.gz" -C "$S/stock"
STOCK="$S/stock/bin/wasmer"
gh run download "${WASMER_RUN:?set WASMER_RUN}" --repo fschutt/azul -n remote-Linux -D "$S/patched" >/dev/null 2>&1
OURS="$(find "$S/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"
chmod +x "$OURS"
"$STOCK" --version
"$OURS" --version

export GITHUB_TOKEN="${GH_TOKEN:-}"
get "$S/wasixcc.tar.gz" https://github.com/wasix-org/wasixcc/releases/download/v0.4.7/wasixcc-x86_64-unknown-linux-gnu.tar.gz
echo "d39db81b6b76d9567e0f61955f390b8586d932ab683816989e23305f27099c2f  $S/wasixcc.tar.gz" | sha256sum -c - || exit 1
tar -xzf "$S/wasixcc.tar.gz" -C "$S/dl"
ENVTOOL="$(find "$S/dl" -type f -name wasixccenv | head -n 1)"
"$ENVTOOL" install-executables "$S/bin" >/dev/null
"$S/bin/wasixccenv" download-all >"$S/setup.log" 2>&1 || { tail -n 5 "$S/setup.log"; exit 1; }
"$S/bin/wasixcc" "$REPO/libs/azci-tools/wasmer-bugs/readdir-big.c" -o "$S/work/readdir-big.wasm" || exit 1

for who in stock ours; do
  W="$STOCK"; [ "$who" = ours ] && W="$OURS"
  mkdir -p "$S/work/$who"
  start=$(date +%s)
  out="$(timeout 240 "$W" run "$S/work/readdir-big.wasm" --volume "$S/work/$who:/app" 2>&1)"
  code=$?
  echo "RESULT | $who wasmer | exit $code after $(( $(date +%s) - start )) s | $(tail -n 1 <<<"$out" | cut -c1-150)"
done
