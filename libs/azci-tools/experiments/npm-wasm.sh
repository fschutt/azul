#!/usr/bin/env bash
# npm-wasm.sh: does npm work under the WASIX node (wasmer/edgejs, the "node" of tools.json)?
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/npm-wasm.sh'
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
T="$PWD/azci-out/npm"
mkdir -p "$T/wasmer" "$T/proj" "$T/home" "$T/log"
curl -fsSL --retry 5 --retry-all-errors -o "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"
url="$(python3 -c 'import json; print(next(t["url"] for t in json.load(open("libs/azci-tools/tools.json"))["tools"] if t["name"] == "node"))')"
curl -fsSL --retry 5 --retry-all-errors -o "$T/node.webc" "$url"

# w <command of the package> args...; NET=--net opens the network.
w() {
  local cmd="$1"
  shift
  timeout 600 wasmer run --experimental-napi ${NET:-} "$T/node.webc" --entrypoint "$cmd" \
    --volume "$T/proj:/proj" --volume "$T/home:/home" --env HOME=/home --cwd /proj -- "$@"
}
rung() {
  local name="$1" expect="$2" start=$SECONDS log="$T/log/$RANDOM.log" code
  shift 2
  "$@" >"$log" 2>&1
  code=$?
  if [ $code -eq 0 ] && grep -qF -- "$expect" "$log"; then
    echo "RESULT | $name | ok | $((SECONDS - start))s | $(tail -n 1 "$log" | cut -c1-80)" | tee -a "$T/summary.txt"
  else
    echo "RESULT | $name | FAIL | $((SECONDS - start))s | exit $code: $(grep -m1 -iE 'err|panic|unsupported|not (found|supported|implemented)' "$log" | cut -c1-200)" | tee -a "$T/summary.txt"
    echo "--- last lines of $name"
    tail -n 25 "$log" | cut -c1-300
    echo "---"
    return 1
  fi
}

printf '{ "name": "azci-probe", "version": "1.0.0", "private": true, "scripts": { "hi": "node -e \\"console.log(6*7)\\"" } }\n' >"$T/proj/package.json"
rung "node -e" "ok 42" w node -e 'console.log("ok", 6 * 7)'
rung "npm --version" "." w npm --version
NET=--net rung "node: https request" "200" w node -e 'require("https").get("https://registry.npmjs.org/left-pad", r => { console.log(r.statusCode); r.resume() }).on("error", e => { console.log(e.message); process.exit(1) })'
# "npm" in this package is pnpm: it refuses npm-only flags such as --no-audit.
NET=--net rung "npm install left-pad" "left-pad" w npm install left-pad@1.3.0
rung "require the package" "007" w node -e 'console.log(require("left-pad")("7", 3, "0"))'
rung "npm run (starts a shell)" "42" w npm run hi
rung "pnpm --version" "." w pnpm --version
NET=--net rung "edge-npm-internal --version (the real npm?)" "." w edge-npm-internal --version

echo "=================== summary"
cat "$T/summary.txt"
