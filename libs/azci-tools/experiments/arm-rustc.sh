#!/usr/bin/env bash
# arm-rustc.sh: why does the wasm rustc crash under Wasmer 7.6.0 on aarch64 Linux (Cranelift: SIGSEGV after the compile)?
# Run on the Arm runner (the option ubuntu-22.04-arm of remote.yml; dispatch with gh workflow run):
#   gh workflow run remote.yml --repo fschutt/azul --ref ci-wip/azci-tools -f ref=ci-wip/azci-tools -f os=ubuntu-22.04-arm -f command='bash libs/azci-tools/experiments/arm-rustc.sh' -f tag=<tag> -f codegen=false -f artifacts=$'azci-out/arm/*'
# Steps: (1) the stock Wasmer 7.6.0 aarch64 release runs rustc.wasm under strace and gdb: fault address, pc, the executable mappings;
#        (2) the Wasmer of this repository (all patches of tools.json) is built with ingest.sh, its smoke test runs;
#        (3) the same rustc.wasm runs on it, Cranelift and Singlepass.
# Only the engine and the store tool run. No token reaches them.
set -uo pipefail
T="${RUNNER_TEMP:-$HOME}/azci-arm"
OUT="$PWD/azci-out/arm"
REPO="$PWD"
mkdir -p "$T"/{dl,home,w,stock} "$OUT"
get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
timed() { # timed <label> <command...>: wall time, peak RSS of the children, exit code
  python3 -I -c '
import resource, subprocess, sys, time
t = time.time()
p = subprocess.run(sys.argv[2:], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
print("RESULT | arm rustc | %s | %.2f s wall, %d MB peak RSS, exit %d" % (sys.argv[1], time.time() - t, resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss // 1024, p.returncode))
' "$@"
}
echo "machine: $(uname -m), $(nproc) cpus, $(free -g | awk '/Mem/{print $2" GB"}'), kernel $(uname -r)"
KEEP_TOKEN="${GH_TOKEN:-}"
unset GH_TOKEN GITHUB_TOKEN
get "$T/dl/wasmer.tar.gz" https://github.com/wasmerio/wasmer/releases/download/v7.6.0/wasmer-linux-aarch64.tar.gz && tar -xzf "$T/dl/wasmer.tar.gz" -C "$T/stock"
SW="$T/stock/bin/wasmer"
(cd "$T/dl" && mkdir -p rust && cd rust && npm pack @ai-ecoverse/wasi-rustc@1.98.1-10 --ignore-scripts >/dev/null 2>&1 && tar -xzf ./*.tgz)
R="$T/dl/rust/package"
RW="$R/bin/rustc.wasm"
ls -la "$RW" | awk '{print "  " $NF " " $5}'
"$SW" --version
sudo apt-get install -y -qq gdb strace >/dev/null 2>&1
gdb --version | head -n 1

args() { echo --$1 --stack-size 33554432 --volume "$R:/rust" --env RUSTC_SYSROOT=/rust "$RW" -- --version; }

echo "=================== (1) stock Wasmer 7.6.0 aarch64"
export WASMER_DIR="$T/home/stock"; mkdir -p "$WASMER_DIR"
t0=$SECONDS
"$SW" run $(args cranelift) > "$T/stock-run.log" 2>&1; rc=$?
echo "RESULT | arm rustc | stock Wasmer, Cranelift, cold run | exit $rc after $((SECONDS - t0)) s | $(head -c 200 "$T/stock-run.log" | tr '\n' ' ')"
echo "--- compiled size: the artifact in the cache"
find "$WASMER_DIR/cache" -type f -size +1M -exec ls -l {} \; 2>/dev/null | awk '{printf "  %d MB %s\n", $5/1048576, $NF}' | head -n 3
echo "--- every SIGSEGV of a start with the artifact in the cache (strace)"
strace -f -o "$T/strace.log" -e trace=none -e signal=SIGSEGV,SIGBUS,SIGILL "$SW" run $(args cranelift) > "$T/strace-run.log" 2>&1; echo "exit $?"
grep -c 'SIGSEGV\|SIGBUS\|SIGILL' "$T/strace.log" | sed 's/^/signals: /'
grep 'SIGSEGV\|SIGBUS\|SIGILL\|killed by' "$T/strace.log" | head -n 5 | cut -c1-220
echo "last:"; grep 'SIGSEGV\|SIGBUS\|SIGILL\|killed by' "$T/strace.log" | tail -n 3 | cut -c1-220

cat > "$T/gdbloop.py" <<'PY'
import gdb, re, os
gdb.execute("set pagination off")
gdb.execute("set confirm off")
gdb.execute("handle SIGSEGV stop print")
gdb.execute("handle SIGBUS stop print")
gdb.execute("handle SIGILL stop print")
def maps(pid):
    out = []
    for l in open("/proc/%d/maps" % pid):
        p = l.split()
        a, b = [int(x, 16) for x in p[0].split("-")]
        out.append((a, b, p[1], p[5] if len(p) > 5 else ""))
    return out
gdb.execute("run")
for i in range(12):
    inf = gdb.selected_inferior()
    if inf.pid == 0:
        print("=== the program ended")
        break
    try:
        si = gdb.parse_and_eval("$_siginfo")
        signo = int(si["si_signo"]); code = int(si["si_code"]); addr = int(si["_sifields"]["_sigfault"]["si_addr"])
    except gdb.error as e:
        print("=== stop %d: no siginfo (%s)" % (i, e)); break
    pc = int(gdb.parse_and_eval("$pc")); sp = int(gdb.parse_and_eval("$sp")); lr = int(gdb.parse_and_eval("$x30"))
    ms = maps(inf.pid)
    where = lambda x: [("%x-%x %s %s %d MB" % (a, b, pr, n, (b - a) >> 20)) for a, b, pr, n in ms if a <= x < b]
    print("=== stop %d: signal %d code %d fault address %#x pc %#x lr %#x sp %#x" % (i, signo, code, addr, pc, lr, sp))
    print("    fault address is in:", where(addr) or "no mapping")
    print("    pc is in:", where(pc) or "no mapping")
    print("    lr is in:", where(lr) or "no mapping")
    try:
        print("    instruction:", gdb.execute("x/2i $pc", to_string=True).strip().replace("\n", " | "))
    except gdb.error:
        pass
    exe = [(a, b) for a, b, pr, n in ms if "x" in pr and not n and (b - a) >= (1 << 20)]
    print("    anonymous executable mappings over 1 MB: %d, total %d MB, largest %d MB" % (len(exe), sum(b - a for a, b in exe) >> 20, max([b - a for a, b in exe] or [0]) >> 20))
    big = sorted([(b - a, a, pr, n) for a, b, pr, n in ms if (b - a) >= (64 << 20)], reverse=True)[:6]
    for sz, a, pr, n in big:
        print("    mapping %x %d MB %s %s" % (a, sz >> 20, pr, n))
    try:
        gdb.execute("continue")
    except gdb.error as e:
        print("=== continue failed:", e); break
PY
echo "--- under gdb (the same start)"
GDBLOG="$T/gdb.log"
timeout 1200 gdb -batch -x "$T/gdbloop.py" --args "$SW" run $(args cranelift) > "$GDBLOG" 2>&1
echo "gdb log: $(wc -c < "$GDBLOG") bytes"
grep -E '^=== |^    ' "$GDBLOG" | head -n 60 | cut -c1-260
tail -n 5 "$GDBLOG" | cut -c1-200

echo "=================== (2) the Wasmer of this repository, built on this machine"
t0=$SECONDS
(cd "$REPO" && AZCI_OUT="$T/ingest" GH_TOKEN="$KEEP_TOKEN" bash libs/azci-tools/ingest.sh wasmer > "$T/ingest.log" 2>&1; echo "ingest exit $?"; grep -E 'wasmer smoke|  ok |  FAIL|skip|features' "$T/ingest.log" | head -n 30 | cut -c1-200)
echo "build and smoke: $((SECONDS - t0)) s"
PW="$(find "$T/ingest/files" -type f -name 'wasmer-*' 2>/dev/null | head -n 1)"
echo "patched wasmer: ${PW:-NONE}"
if [ -n "$PW" ]; then chmod +x "$PW"; "$PW" --version; cp "$PW" "$OUT/" 2>/dev/null; fi
tail -n 20 "$T/ingest.log" | cut -c1-200 > "$OUT/ingest-tail.log"

echo "=================== (3) the same rustc.wasm on the patched Wasmer"
if [ -n "$PW" ]; then
  export WASMER_DIR="$T/home/patched"; mkdir -p "$WASMER_DIR"
  for eng in cranelift singlepass; do
    timed "patched Wasmer, $eng, cold run" "$PW" run $(args $eng)
    for i in 1 2 3; do timed "patched Wasmer, $eng, warm run $i" "$PW" run $(args $eng); done
  done
  find "$WASMER_DIR/cache" -type f -size +1M -exec ls -l {} \; 2>/dev/null | awk '{printf "  %d MB %s\n", $5/1048576, $NF}' | head -n 3
fi
head -c 60000 "$GDBLOG" > "$OUT/gdb.log" 2>/dev/null
head -c 20000 "$T/strace.log" > "$OUT/strace.log" 2>/dev/null
echo "=================== done"
