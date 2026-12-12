#!/usr/bin/env bash
# engine-warm.sh: where do the seconds of a warm `rustc --version` and `cargo --version` go?
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=48919418008 bash libs/azci-tools/experiments/engine-warm.sh' --artifacts $'azci-out/engine/warmsplit-*'
# A small embedder (warmsplit, built inside the Wasmer 7.6.0 workspace) times every step of a call: the load of the compiled
# artifact (mapped file or read), the environment, the link and instantiate, the program, the exit. The same calls are also timed
# through the CLI, with strace for the time line of the files it opens.
# Only the engine and the store tools run. Nothing of the tools is installed. No token reaches them.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
T="${RUNNER_TEMP:-$HOME}/azci-warm"
OUT="$PWD/azci-out/engine"
mkdir -p "$T"/{dl,tools/rust,tools/cargo,bin,wd,art} "$OUT"
ARCH="$(uname -m)"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
echo "runner: $ARCH, $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}')"

echo "=================== the engine (patched build of the run, for the CLI numbers)"
if [ "$ARCH" = x86_64 ] && [ -n "${WASMER_RUN:-}" ] && gh run download "$WASMER_RUN" --repo fschutt/azul -n remote-Linux -D "$T/patched" >/dev/null 2>&1; then
  W="$(find "$T/patched" -type f -name 'wasmer-7.6.0-*' | head -n 1)"; chmod +x "$W"
else
  case "$ARCH" in x86_64) A=amd64;; aarch64) A=aarch64;; *) A="$ARCH";; esac
  mkdir -p "$T/stock"
  get "$T/dl/wasmer.tar.gz" "https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-$A.tar.gz" && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/stock"
  W="$T/stock/bin/wasmer"
fi
export WASMER_DIR="$T/wd/default"; mkdir -p "$WASMER_DIR"
"$W" --version
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN # the token is not for the tools

echo "=================== the store tools (rustc 1.98.1, cargo 0.99.0)"
(cd "$T/tools/rust" && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
(cd "$T/tools/cargo" && npm pack @ai-ecoverse/wasi-cargo@0.99.0-6 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
RW="$T/tools/rust/package/bin/rustc.wasm"; CW="$T/tools/cargo/package/bin/cargo.wasm"
ls -la "$RW" "$CW" | awk '{print "  " $NF " " $5}'
RSYS="$T/tools/rust/package"

echo "=================== the embedder: Wasmer 7.6.0 workspace plus lib/warmsplit"
WS="$T/wasmer"
if [ ! -d "$WS/lib" ]; then
  git clone -q --depth 1 --branch v7.6.0 https://github.com/wasmerio/wasmer "$WS" 2>&1 | tail -n 2
  (cd "$WS" && [ -f .gitmodules ] && git submodule update --init --depth 1 2>&1 | tail -n 2)
fi
mkdir -p "$WS/lib/warmsplit/src"
cp "$HERE/warmsplit/Cargo.toml" "$WS/lib/warmsplit/Cargo.toml"
cp "$HERE/warmsplit/main.rs" "$WS/lib/warmsplit/src/main.rs"
if ! grep -q '"lib/warmsplit"' "$WS/Cargo.toml"; then
  python3 -I - "$WS/Cargo.toml" <<'PY'
import re, sys
p = sys.argv[1]
s = open(p).read()
s2, n = re.subn(r'(?m)^(\s*)"lib/wasix",\s*$', lambda m: m.group(0) + '\n' + m.group(1) + '"lib/warmsplit",', s, count=1)
assert n == 1, "no lib/wasix member line"
open(p, "w").write(s2)
PY
fi
t0=$SECONDS
(cd "$WS" && GH_TOKEN="$KEEP_TOKEN" cargo build --release -p warmsplit 2>&1 | grep -E '^(error|warning: unused)|Finished|could not' | head -n 20)
echo "build of warmsplit: $((SECONDS - t0)) s"
WSP="$WS/target/release/warmsplit"
[ -x "$WSP" ] || { echo "RESULT | warm split | embedder | FAIL | warmsplit did not build"; exit 1; }

split() { # <tool> <wasm> <sysroot or -> : the embedder run, capped
  local tool="$1" wasm="$2" sys="$3" log="$OUT/warmsplit-$1-$ARCH-${GITHUB_RUN_ID:-local}.log"
  echo "=================== warmsplit $tool"
  timeout 1500 "$WSP" "$tool" "$wasm" "$T/art/$tool.wasmu" "$sys" 5 2>&1 | head -c 60000 > "$log"
  grep -E '^(INFO|SECTION|CALL|FAIL|NOTE)|PHASE \| (A|read|compile|serialize)|B call #[34]' "$log" | cut -c1-200
}
split rustc "$RW" "$RSYS"
split cargo "$CW" -

echo "=================== the CLI, warm (cache in $WASMER_DIR), with the time line of the files it opens"
cli() { # <label> <wasm> <args...>
  local label="$1" wasm="$2"; shift 2
  "$W" run "$wasm" "$@" >/dev/null 2>&1 # fills the module cache
  for i in 1 2 3; do
    /usr/bin/time -f "RESULT | CLI warm $label | run $i | wall %e s | user %U s | sys %S s | maxrss %M KB | minor faults %R" "$W" run "$wasm" "$@" 2>&1 >/dev/null | tail -n 1
  done
}
cli rustc "$RW" --stack-size 33554432 --volume "$RSYS:/rust" --env RUSTC_SYSROOT=/rust -- --version
cli cargo "$CW" -- --version
echo "--- hash of the wasm file, as the CLI computes it for its cache key"
for f in "$RW" "$CW"; do /usr/bin/time -f "RESULT | hash of $(basename "$f") | sha256sum | %e s" sha256sum "$f" 2>&1 >/dev/null | tail -n 1; done
if command -v strace >/dev/null 2>&1 || sudo apt-get install -y -qq strace >/dev/null 2>&1; then
  S="$OUT/warmsplit-cli-strace-$ARCH-${GITHUB_RUN_ID:-local}.txt"
  strace -f -ttt -e trace=openat,execve,exit_group -o "$T/strace.raw" "$W" run "$RW" --stack-size 33554432 --volume "$RSYS:/rust" --env RUSTC_SYSROOT=/rust -- --version >/dev/null 2>&1
  python3 -I - "$T/strace.raw" "$S" <<'PY'
import re, sys
rows = []
for line in open(sys.argv[1], errors="replace"):
    m = re.match(r"(?:\[pid\s+\d+\]\s+|\d+\s+)?([0-9.]+) (openat|execve|exit_group)\((.*)", line)
    if m:
        rows.append((float(m.group(1)), m.group(2), m.group(3)[:150]))
t0 = rows[0][0] if rows else 0
keep = [r for r in rows if r[1] != "openat" or any(k in r[2] for k in (".wasm", ".wasmu", "/rust", "wasmer", "cache", "ENOENT") ) or r is rows[-1]]
with open(sys.argv[2], "w") as f:
    for t, k, a in keep[:400]:
        f.write("%8.1f ms  %s  %s\n" % ((t - t0) * 1000, k, a))
print("RESULT | CLI strace | %d events, last at %.0f ms | file %s" % (len(rows), ((rows[-1][0] - t0) * 1000) if rows else 0, sys.argv[2]))
PY
  grep -E '\.wasm|wasmu|exit_group' "$S" | cut -c1-200 | head -n 24
else
  echo "no strace"
fi

echo "=================== the table, as JSON and markdown"
python3 -I - "$OUT" "${GITHUB_RUN_ID:-local}" "$ARCH" <<'PY'
import glob, json, re, sys
out, rid, arch = sys.argv[1:4]
res = {"run": rid, "arch": arch, "tools": {}}
md = ["# warm split, run %s, %s" % (rid, arch), ""]
for tool in ("rustc", "cargo"):
    log = "%s/warmsplit-%s-%s-%s.log" % (out, tool, arch, rid)
    try:
        lines = open(log, errors="replace").read().splitlines()
    except OSError:
        continue
    rows = []
    for l in lines:
        m = re.match(r"PHASE \| (.*) \| wall ([0-9.]+) ms \| user ([0-9.]+) ms \| sys ([0-9.]+) ms \| minflt (-?\d+)", l)
        if m:
            rows.append(dict(label=m.group(1), wall_ms=float(m.group(2)), user_ms=float(m.group(3)), sys_ms=float(m.group(4)), minflt=int(m.group(5))))
    calls = [dict(label=m.group(1), total_ms=float(m.group(2))) for m in (re.match(r"CALL \| (.*) \| total ([0-9.]+) ms", l) for l in lines) if m]
    res["tools"][tool] = dict(phases=rows, calls=calls, info=[l for l in lines if l.startswith("INFO")])
    md += ["## " + tool, "", "| step | wall ms | user ms | sys ms | minor faults |", "|---|---|---|---|---|"]
    md += ["| %s | %.1f | %.1f | %.1f | %d |" % (r["label"], r["wall_ms"], r["user_ms"], r["sys_ms"], r["minflt"]) for r in rows]
    md += ["", "| call | total ms |", "|---|---|"] + ["| %s | %.1f |" % (c["label"], c["total_ms"]) for c in calls] + [""]
json.dump(res, open("%s/warmsplit-%s-%s.json" % (out, arch, rid), "w"), indent=1)
open("%s/warmsplit-%s-%s.md" % (out, arch, rid), "w").write("\n".join(md))
print("\n".join(md)[:6000])
PY
echo "=================== done"
