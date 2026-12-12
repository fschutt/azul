#!/usr/bin/env bash
# pnpm-hang.sh: why does `pnpm install` hang under the WASIX node (wasmer/edgejs)?
# Small programs for each thing an install does, then the install itself with its log.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/pnpm-hang.sh'
set -uo pipefail
unset GH_TOKEN GITHUB_TOKEN
T="$PWD/azci-out/pnpm"
mkdir -p "$T/wasmer" "$T/proj" "$T/home" "$T/log"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -o "$1" "$2"; }
get "$T/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-amd64.tar.gz
tar -xzf "$T/wasmer.tar.gz" -C "$T/wasmer"
export WASMER_DIR="$T/wasmer" PATH="$T/wasmer/bin:$PATH"
get "$T/node.webc" "$(python3 -c 'import json; print(next(t["url"] for t in json.load(open("libs/azci-tools/tools.json"))["tools"] if t["name"] == "node"))')"
printf '{ "name": "azci-probe", "version": "1.0.0", "private": true }\n' >"$T/proj/package.json"

# w <command of the package> args...; NET=--net opens the network; LIMIT seconds.
w() {
  local cmd="$1"
  shift
  timeout "${LIMIT:-60}" wasmer run --experimental-napi ${NET:-} ${EXTRA:-} "$T/node.webc" --entrypoint "$cmd" \
    --volume "$T/proj:/proj" --volume "$T/home:/home" --env HOME=/home --cwd /proj -- "$@"
}
# try <name> command...: exit code 124 means it hung.
try() {
  local name="$1" log="$T/log/${1//[^a-zA-Z0-9]/-}.log" start=$SECONDS code
  shift
  "$@" >"$log" 2>&1
  code=$?
  echo "RESULT | $name | exit $code | $((SECONDS - start))s | $(grep -v '^\s*$' "$log" | tail -n 1 | cut -c1-160)"
  if [ $code -ne 0 ]; then
    grep -iE 'trampoline|uncaught|RuntimeError|panic|unsupported|not implemented|ENOSYS|ENOTSUP' "$log" | sort | uniq -c | head -n 8 | cut -c1-250
  fi
}
js() { # js <name> <program>
  printf '%s\n' "$2" >"$T/proj/$1.js"
  try "$1" w node "$1.js"
}

js timer 'setTimeout(() => console.log("ok"), 50)'
js promise 'Promise.resolve().then(async () => { await new Promise(r => setImmediate(r)); console.log("ok") })'
js fs-async 'const fs = require("fs").promises; (async () => { await fs.writeFile("f1", "x"); await fs.link("f1", "f2").catch(e => console.log("link", e.code)); console.log("ok", await fs.readFile("f1", "utf8")) })()'
js zlib-async 'const z = require("zlib"); z.gzip("hello", (e, g) => z.gunzip(g, (e2, p) => console.log("ok", String(p))))'
js crypto 'console.log("ok", require("crypto").createHash("sha512").update("x").digest("hex").slice(0, 16))'
js child-process 'const c = require("child_process"); c.execFile("node", ["-e", "console.log(1)"], (e, out) => { console.log(e ? "error " + e.message : "ok " + out.trim()) })'
js worker-eval 'const { Worker } = require("worker_threads"); const w = new Worker("require(\"worker_threads\").parentPort.postMessage(42)", { eval: true }); w.on("message", m => { console.log("ok", m); process.exit(0) }); w.on("error", e => { console.log("worker error:", e.message); process.exit(1) }); w.on("exit", c => console.log("worker exit", c))'
printf 'const { parentPort } = require("worker_threads"); parentPort.on("message", m => parentPort.postMessage(m + 1))\n' >"$T/proj/echo-worker.js"
js worker-roundtrip 'const { Worker } = require("worker_threads"); const w = new Worker(__dirname + "/echo-worker.js"); w.on("message", m => { console.log("ok", m); w.terminate().then(() => process.exit(0)) }); w.on("error", e => { console.log("worker error:", e.message); process.exit(1) }); w.postMessage(41)'
js worker-port 'const { Worker, MessageChannel } = require("worker_threads"); const { port1, port2 } = new MessageChannel(); const w = new Worker("const { workerData } = require(\"worker_threads\"); workerData.port.postMessage(\"through a port\")", { eval: true, workerData: { port: port2 }, transferList: [port2] }); port1.on("message", m => { console.log("ok", m); process.exit(0) }); w.on("error", e => { console.log("worker error:", e.message); process.exit(1) })'
js exception-in-callback 'process.on("uncaughtException", e => { console.log("ok, caught", e.message); process.exit(0) }); setTimeout(() => { throw new Error("thrown in a timer") }, 10)'
NET=--net js https-stream 'require("https").get("https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz", r => { let n = 0; r.on("data", d => n += d.length); r.on("end", () => console.log("ok", r.statusCode, n)) }).on("error", e => { console.log(e.message); process.exit(1) })'
NET=--net js fetch 'fetch("https://registry.npmjs.org/left-pad").then(r => r.json()).then(j => console.log("ok", j.name)).catch(e => { console.log(e.message, e.cause && e.cause.message); process.exit(1) })'

echo "=================== pnpm install, with its log"
LIMIT=30 try "pnpm --version" w pnpm --version
NET=--net LIMIT=150 try "pnpm install, ndjson log" w pnpm add left-pad@1.3.0 --reporter=ndjson --loglevel=debug
echo "--- last lines of the install log"
tail -n 30 "$T/log/pnpm-install--ndjson-log.log" | cut -c1-300
echo "--- what it left behind"
find "$T/proj" "$T/home" -maxdepth 6 -type f | grep -v '\.js$' | head -n 20
echo "=================== the real npm in the same package"
mkdir -p "$T/proj/npm" && printf '{ "name": "azci-probe-npm", "version": "1.0.0", "private": true }\n' >"$T/proj/npm/package.json"
NET=--net LIMIT=200 try "edge-npm-internal install" w edge-npm-internal install --prefix /proj/npm --no-audit --no-fund --loglevel=http left-pad@1.3.0
tail -n 15 "$T/log/edge-npm-internal-install.log" | cut -c1-300
ls "$T/proj/npm/node_modules" 2>/dev/null
