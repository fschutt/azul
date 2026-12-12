#!/usr/bin/env bash
# pnpm-worker.sh: pnpm-hang.sh shows that `pnpm install` hangs because a worker thread
# never starts ("Failed to execute builtin 'internal/main/worker_thread'", then silence).
# This asks the WASIX node for the exception behind it, and runs the same worker on the
# package's other variant (QuickJS inside the module instead of V8 behind Wasmer's N-API).
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/pnpm-worker.sh'
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
T="$PWD/azci-out/worker"
mkdir -p "$T/wasmer" "$T/proj" "$T/home"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"
get "$T/node.webc" "$(python3 -c 'import json; print(next(t["url"] for t in json.load(open("libs/azci-tools/tools.json"))["tools"] if t["name"] == "node"))')"

w() { # w <node arguments>; EXTRA holds more wasmer flags, PKG picks another package
  timeout -s KILL "${LIMIT:-40}" wasmer run --experimental-napi ${EXTRA:-} "${PKG:-$T/node.webc}" --entrypoint node \
    --volume "$T/proj:/proj" --volume "$T/home:/home" --env HOME=/home --cwd /proj -- "$@"
}
# show <title> command...: the first 60 lines of its output, and how it ended
show() {
  echo "=================== $1"
  shift
  "$@" >"$T/out.log" 2>&1
  local code=$?
  head -n 60 "$T/out.log" | cut -c1-300
  echo "--- exit $code (137 = hung), $(wc -l <"$T/out.log") lines"
}

cat >"$T/proj/worker.js" <<'JS'
const { Worker } = require("worker_threads");
const w = new Worker('require("worker_threads").parentPort.postMessage(42)', { eval: true });
w.on("online", () => console.log("online"));
w.on("message", (m) => { console.log("ok", m); process.exit(0); });
w.on("error", (e) => { console.log("worker error:", e.stack); process.exit(1); });
w.on("exit", (c) => { console.log("worker exit", c); process.exit(2); });
JS

printf '{ "name": "azci-probe", "version": "1.0.0", "private": true }\n' >"$T/proj/package.json"

show "as it is" w worker.js
EXTRA="--env EDGE_DEBUG_EXCEPTIONS=1" show "EDGE_DEBUG_EXCEPTIONS=1" w worker.js
EXTRA="--env NODE_DEBUG=worker --env EDGE_DEBUG_EXCEPTIONS=1" show "NODE_DEBUG=worker" w worker.js
show "--trace-uncaught --trace-exit" w --trace-uncaught --trace-exit worker.js
echo "=================== what the host side complains about"
RUST_LOG='warn,wasmer_napi=debug' w worker.js 2>&1 |
  grep -iE 'error|panic|unimplemented|unsupported|not implemented|fail|trap' | cut -c1-300 | sort | uniq -c | head -n 30

echo "=================== the QuickJS variant, wasmer/edgejs-quickjs 0.2.5"
if wasmer package download "wasmer/edgejs-quickjs@0.2.5" -o "$T/quickjs.webc" >"$T/download.log" 2>&1; then
  PKG="$T/quickjs.webc" show "QuickJS: the same worker" w worker.js
  PKG="$T/quickjs.webc" EXTRA="--net" LIMIT=150 show "QuickJS: pnpm add left-pad" \
    timeout -s KILL 150 wasmer run --net "$T/quickjs.webc" --entrypoint pnpm --volume "$T/proj:/proj" --volume "$T/home:/home" \
    --env HOME=/home --cwd /proj -- add left-pad@1.3.0 --reporter=append-only
  ls "$T/proj/node_modules" 2>/dev/null
else
  echo "download failed"; tail -n 5 "$T/download.log"
fi
