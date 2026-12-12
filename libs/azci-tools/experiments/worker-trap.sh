#!/usr/bin/env bash
# worker-trap.sh: in the V8 variant of the WASIX node, a native callback traps with "out of
# bounds memory access" while a worker starts (the same MessagePort works in the main
# thread; a bigger stack does not help). The trap is at the same two places every time; this
# says what the code there is. The module has no names, and its DWARF covers other code.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/worker-trap.sh'
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
T="$PWD/azci-out/trap"
mkdir -p "$T/wasmer" "$T/proj" "$T/home"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"
get "$T/node.webc" "$(python3 -c 'import json; print(next(t["url"] for t in json.load(open("libs/azci-tools/tools.json"))["tools"] if t["name"] == "node"))')"

try() { # try <name> <program> [node arguments before the file]
  local name="$1" code
  printf '%s\n' "$2" >"$T/proj/$name.js"
  shift 2
  EDGE_ENV="--env EDGE_DEBUG_EXCEPTIONS=1"
  timeout -s KILL 40 wasmer run --experimental-napi "$T/node.webc" --entrypoint node $EDGE_ENV \
    --volume "$T/proj:/proj" --cwd /proj -- "$@" "$name.js" >"$T/$name.log" 2>&1
  code=$?
  echo "RESULT | $name | exit $code | $(grep -E '^ok|TypeError|RuntimeError' "$T/$name.log" | head -n 2 | tr '\n' ' ' | cut -c1-200)"
  grep -E '^    at <unnamed>' "$T/$name.log" | head -n 8 | tr '\n' ' ' | sed 's/    at <unnamed> //g'
  echo
}

wasmer package unpack "$T/node.webc" -o "$T/pkg" >/dev/null 2>&1 || wasmer package unpack --out-dir "$T/pkg" "$T/node.webc" >/dev/null 2>&1
W="$T/pkg/modules/edge"
ls -l "$W" || exit 1
cargo install wasm-tools --version 1.262.0 --locked >"$T/wasm-tools.log" 2>&1 || { tail -n 20 "$T/wasm-tools.log"; exit 1; }
wasm-tools print --print-offsets "$W" >"$T/module.wat" || exit 1
ls -l "$T/module.wat"
python3 libs/azci-tools/experiments/worker-trap-wat.py "$T/module.wat" 2468:13acbd 2401:12bb23 2401:12bb9a
