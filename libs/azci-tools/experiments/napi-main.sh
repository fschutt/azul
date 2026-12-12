#!/usr/bin/env bash
# napi-main.sh: does the node smoke (workers, a busy worker, pnpm install) pass on Wasmer 7.6.0 with lib/napi taken from the main branch of
# wasmerio/napi, without our two napi patches (napi-thread-env-ids, napi-busy-thread)? Compared with the 7.6.0 build that has the patches.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run of ingest.sh wasmer> bash libs/azci-tools/experiments/napi-main.sh'
# Build 1 changes only the `=7.5.0` pins of the napi manifests to `=7.6.0`. If cargo then stops because of the version of the napi package or of
# virtual-fs, build 2 also sets those two versions to what the 7.6.0 tree asks for (and says so). The build is not --locked: the lock file must change.
# Only the engine, the node package and the npm registry (pnpm install) are used. Nothing is kept. Output is capped before it is written.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
BUGS="$HERE/../wasmer-bugs"
T="${RUNNER_TEMP:-$HOME}/azci-napimain"
mkdir -p "$T"/{dl,base,w,bin}
KEEP_TOKEN="${GH_TOKEN:-}"
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}')"

echo "=================== the 7.6.0 build with our patches (run ${WASMER_RUN:?set WASMER_RUN})"
GH_TOKEN="$KEEP_TOKEN" gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/base" >/dev/null 2>&1
BASE="$(find "$T/base" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$BASE"
cp "$BASE" "$T/bin/wasmer-patched"
echo "patched: $("$T/bin/wasmer-patched" --version)"
unset GH_TOKEN GITHUB_TOKEN

echo "=================== wasmer v7.6.0 (the pinned commit) with the patches that are not about napi"
git clone -q --depth 1 --recurse-submodules --shallow-submodules --branch v7.6.0 https://github.com/wasmerio/wasmer.git "$T/src" 2>&1 | tail -n 2
(cd "$T/src" && git checkout -q --force 5684dea91d0d2d70d13ba667b77dcb2ff5ea123c && echo "wasmer at $(git rev-parse --short=10 HEAD), napi submodule at $(git -C lib/napi rev-parse --short=10 HEAD 2>/dev/null)")
for p in spawn-open-fd host-hard-link arm64-far-call readdir-cache features-remembered exit-wakes-waiters; do
  (cd "$T/src" && GIT_CEILING_DIRECTORIES="$T" git apply "$BUGS/$p.patch") && echo "  applied $p" || { echo "  DOES NOT APPLY: $p"; exit 1; }
done
echo "=================== lib/napi replaced by the main branch of wasmerio/napi"
git clone -q --depth 1 https://github.com/wasmerio/napi.git "$T/napi-main" 2>&1 | tail -n 2
echo "napi main at $(git -C "$T/napi-main" rev-parse --short=10 HEAD): $(git -C "$T/napi-main" log -1 --format=%s | cut -c1-100)"
mv "$T/src/lib/napi" "$T/napi-pin"
mkdir -p "$T/src/lib/napi"
tar --exclude=.git -cf - -C "$T/napi-main" . | tar -xf - -C "$T/src/lib/napi"
echo "the pins of the napi manifests:"
grep -rn --include=Cargo.toml -E '=7\.5\.0' "$T/src/lib/napi" | sed "s|$T/src/||" | cut -c1-160
python3 -I - "$T/src/lib/napi" <<'PY'
import pathlib, sys
n = 0
for p in pathlib.Path(sys.argv[1]).rglob("Cargo.toml"):
    s = p.read_text()
    if "=7.5.0" in s:
        p.write_text(s.replace("=7.5.0", "=7.6.0")); n += 1
print("pins changed from =7.5.0 to =7.6.0 in %d manifest(s)" % n)
PY
cd "$T/src"
build() { # build <label>
  local t0=$SECONDS
  cargo build --release --manifest-path lib/cli/Cargo.toml --features cranelift,singlepass,napi-v8 --bin wasmer > "$T/build-$1.log" 2>&1
  local code=$?
  echo "build $1: cargo exit $code after $((SECONDS - t0)) s"
  if [ $code -ne 0 ]; then grep -a -m1 -n -E '^error' "$T/build-$1.log" | cut -c1-200; grep -a -m1 -A12 -E '^error' "$T/build-$1.log" | cut -c1-220; fi
  return $code
}
if build 1; then
  cp "$T/src/target/release/wasmer" "$T/bin/wasmer-napimain"; BUILT=1
else
  echo "--- build 1 failed; build 2 also sets the version of the napi package and the pin of virtual-fs to what the 7.6.0 tree asks for"
  WANT="$(grep -E '^wasmer-napi *=' lib/cli/Cargo.toml | sed -E 's/.*version *= *"=?([0-9.]+)".*/\1/')"
  VFS="$(awk -F'"' '/^version *=/ {print $2; exit}' lib/virtual-fs/Cargo.toml)"
  echo "lib/cli asks for wasmer-napi $WANT; virtual-fs of the tree is $VFS"
  python3 -I - lib/napi/Cargo.toml "$WANT" "$VFS" <<'PY'
import re, sys
p, want, vfs = sys.argv[1:4]
s = open(p).read()
s = re.sub(r'(?m)^(version = )"[0-9.]+"', r'\1"%s"' % want, s, count=1)
s = re.sub(r'(virtual-fs = \{ version = )"=[0-9.]+"', r'\1"=%s"' % vfs, s)
open(p, "w").write(s)
PY
  git diff --stat -- lib/napi 2>/dev/null | tail -n 1
  grep -n -E '^version|^virtual-fs' lib/napi/Cargo.toml | cut -c1-120
  if build 2; then cp "$T/src/target/release/wasmer" "$T/bin/wasmer-napimain"; BUILT=2; else BUILT=0; fi
fi
echo "napi main build: ${BUILT:-0} (0 = did not build)"
[ -x "$T/bin/wasmer-napimain" ] && echo "napimain: $("$T/bin/wasmer-napimain" --version)"
cd "$REPO"

echo "=================== the node package and the cases"
curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$T/node.webc" \
  "$(python3 -I -c 'import json, sys; print(next(t["url"] for t in json.load(open(sys.argv[1]))["tools"] if t["name"] == "node"))' "$BUGS/../tools.json")"
cp "$BUGS/napi-worker.js" "$BUGS/napi-busy-worker.js" "$T/w/"

cases() { # cases <label> <wasmer>
  local label="$1" W="$2"
  local P="$T/proj-$label" H="$T/home-$label" C="$T/cache-$label"
  mkdir -p "$P" "$H" "$C"
  cp "$BUGS/napi-worker.js" "$BUGS/napi-busy-worker.js" "$P/"
  export WASMER_DIR="$H"
  run() { # run <seconds> <entrypoint> <arguments>...
    local limit="$1" entry="$2"
    shift 2
    timeout -s KILL "$limit" "$W" run --experimental-napi --net "$T/node.webc" --entrypoint "$entry" \
      --volume "$P:/proj" --volume "$C:/cache" --env HOME=/cache --cwd /proj -- "$@"
  }
  try() { # try <name> <program>
    printf '%s\n' "$2" >"$P/$1.js"
    run 60 node "$1.js" >"$P/$1.log" 2>&1
    local code=$?
    echo "RESULT | $label | $1 | exit $code (137 = hung) | $(grep -v '^\s*$' "$P/$1.log" | tail -n 2 | tr '\n' ' ' | cut -c1-160)"
  }
  echo "--- $label: $("$W" --version)"
  run 100 node -e 'console.log(6 * 7)' >"$P/six.log" 2>&1; echo "RESULT | $label | node -e 6*7 | exit $? | $(tail -n 1 "$P/six.log" | cut -c1-100)"
  run 180 node napi-worker.js >"$P/nw.log" 2>&1; echo "RESULT | $label | napi-worker.js (expects: worker 42) | exit $? | $(tail -n 1 "$P/nw.log" | cut -c1-100)"
  run 180 node napi-busy-worker.js >"$P/nb.log" 2>&1; echo "RESULT | $label | napi-busy-worker.js (expects: worker terminated) | exit $? | $(tail -n 1 "$P/nb.log" | cut -c1-100)"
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
  printf '{ "name": "azci-probe", "version": "1.0.0", "private": true }\n' >"$P/package.json"
  local start=$SECONDS
  run 240 pnpm add left-pad@1.3.0 express@4.21.2 --reporter=append-only >"$P/pnpm.log" 2>&1
  echo "RESULT | $label | pnpm add left-pad express | exit $? | $((SECONDS - start)) s | $(tail -n 1 "$P/pnpm.log" | cut -c1-100)"
  printf 'console.log("ok", require("left-pad")("7", 3, "0"), typeof require("express"))\n' >"$P/use.js"
  run 60 node use.js >"$P/use.log" 2>&1
  echo "RESULT | $label | require what was installed | exit $? | $(tail -n 1 "$P/use.log" | cut -c1-100)"
}

cases patched "$T/bin/wasmer-patched"
[ -x "$T/bin/wasmer-napimain" ] && cases napimain "$T/bin/wasmer-napimain"
echo "=================== done"
