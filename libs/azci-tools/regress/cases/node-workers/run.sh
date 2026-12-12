#!/usr/bin/env bash
# Eleven programs that use worker threads of the node package. Each prints "ok ..." when it works.
. "$AZCI_CASE/../../lib/node.sh"
node_setup
try() { # try <name> <program>
  printf '%s\n' "$2" >"$AZCI_WORK/proj/$1.js"
  node_run 60 node "$1.js" >"$AZCI_WORK/$1.log" 2>&1
  local code=$? last
  last="$(grep -v '^\s*$' "$AZCI_WORK/$1.log" | tail -n 1 | cut -c1-120)"
  if [ $code -eq 0 ] && [[ "$last" == ok* ]]; then echo "CASE $1 ok: $last"; else echo "CASE $1 FAILED (exit $code, 137 = hung): $last"; fi
}
W42='const { Worker, MessageChannel } = require("worker_threads");'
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
exit 0
