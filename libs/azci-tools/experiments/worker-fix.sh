#!/usr/bin/env bash
# worker-fix.sh: builds the patched Wasmer of tools.json (its smoke test starts a Worker),
# then uses that build for more worker cases and for `pnpm install`.
#   scripts/remote.sh run <branch> ubuntu-22.04 'bash libs/azci-tools/experiments/worker-fix.sh' \
#       --artifacts $'azci-out/ingest.json\nazci-out/files/wasmer-*'
set -uo pipefail
REPO="$PWD"
bash libs/azci-tools/ingest.sh wasmer || exit 1
unset GH_TOKEN GITHUB_TOKEN
W="$(ls "$REPO"/azci-out/files/wasmer-7.6.0-*)"
T="$REPO/azci-out/worker-fix"
mkdir -p "$T/home" "$T/proj" "$T/cache"
export WASMER_DIR="$T/home"
curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$T/node.webc" \
  "$(python3 -c 'import json; print(next(t["url"] for t in json.load(open("libs/azci-tools/tools.json"))["tools"] if t["name"] == "node"))')"

run() { # run <seconds> <entrypoint> <arguments>...
  local limit="$1" entry="$2"
  shift 2
  timeout -s KILL "$limit" "$W" run --experimental-napi --net "$T/node.webc" --entrypoint "$entry" \
    --volume "$T/proj:/proj" --volume "$T/cache:/cache" --env HOME=/cache --cwd /proj -- "$@"
}
try() { # try <name> <program>
  printf '%s\n' "$2" >"$T/proj/$1.js"
  run 60 node "$1.js" >"$T/$1.log" 2>&1
  local code=$?
  echo "RESULT | $1 | exit $code (137 = hung) | $(grep -v '^\s*$' "$T/$1.log" | tail -n 2 | tr '\n' ' ' | cut -c1-200)"
}
W42='const { Worker, MessageChannel } = require("worker_threads");'

echo "=================== workers"
try message "$W42"' new Worker("require(\"worker_threads\").parentPort.postMessage(42)", { eval: true }).on("message", m => { console.log("ok", m); process.exit(0) })'
try exit-code "$W42"' new Worker("process.exit(7)", { eval: true }).on("exit", c => console.log("ok, exit", c))'
try both-ways "$W42"' const w = new Worker("const { parentPort: p } = require(\"worker_threads\"); p.on(\"message\", m => { p.postMessage(m + 1); p.close() })", { eval: true }); w.on("message", m => console.log("ok", m)); w.postMessage(41)'
try port "$W42"' const { port1, port2 } = new MessageChannel(); new Worker("const { workerData } = require(\"worker_threads\"); workerData.port.postMessage(\"through a port\")", { eval: true, workerData: { port: port2 }, transferList: [port2] }); port1.on("message", m => { console.log("ok", m); process.exit(0) })'
try four "$W42"' let n = 0, sum = 0; for (let i = 1; i <= 4; i++) new Worker("const { parentPort: p, workerData: d } = require(\"worker_threads\"); p.postMessage(d * 10)", { eval: true, workerData: i }).on("message", m => { sum += m }).on("exit", () => { if (++n === 4) console.log("ok", sum) })'
try one-after-another "$W42"' const one = i => new Promise(r => new Worker("1", { eval: true }).on("exit", r)); (async () => { for (let i = 0; i < 8; i++) await one(i); console.log("ok 8") })()'
try nested "$W42"' new Worker("const { Worker, parentPort: p } = require(\"worker_threads\"); new Worker(\"require(\\\"worker_threads\\\").parentPort.postMessage(5)\", { eval: true }).on(\"message\", m => p.postMessage(m))", { eval: true }).on("message", m => { console.log("ok", m); process.exit(0) })'
try error "$W42"' new Worker("throw new Error(\"boom\")", { eval: true }).on("error", e => console.log("ok, caught", e.message))'
try terminate-idle "$W42"' const w = new Worker("setInterval(() => {}, 100)", { eval: true }); w.on("online", () => setTimeout(() => w.terminate().then(c => console.log("ok, terminated", c)), 200))'
try parallel "$W42"' let ticks = 0; setInterval(() => ticks++, 100); new Worker("const end = Date.now() + 3000; while (Date.now() < end) {}", { eval: true }).on("exit", () => { console.log(ticks >= 10 ? "ok, the parent kept running" : "the parent stood still", ticks); process.exit(0) })'
try terminate-busy "$W42"' const w = new Worker("for (;;) {}", { eval: true }); w.on("online", () => setTimeout(() => w.terminate().then(c => console.log("ok, terminated", c)), 200))'

echo "=================== pnpm"
printf '{ "name": "azci-probe", "version": "1.0.0", "private": true }\n' >"$T/proj/package.json"
start=$SECONDS
run 180 pnpm add left-pad@1.3.0 express@4.21.2 --reporter=append-only >"$T/pnpm.log" 2>&1
echo "RESULT | pnpm add left-pad express | exit $? | $((SECONDS - start))s"
tail -n 12 "$T/pnpm.log" | cut -c1-200
printf 'console.log("ok", require("left-pad")("7", 3, "0"), typeof require("express"))\n' >"$T/proj/use.js"
run 60 node use.js >"$T/use.log" 2>&1
echo "RESULT | require what was installed | exit $? | $(tail -n 1 "$T/use.log" | cut -c1-200)"
