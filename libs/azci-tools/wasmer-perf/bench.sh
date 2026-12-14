#!/usr/bin/env bash
# bench.sh: WASM against native on ONE runner, same machine, same minute. The host flags are printed first.
#   scripts/remote.sh run <branch> ubuntu-24.04 'STORE_RUN=49031139167 PERF_RUN=<engine-build run> bash libs/azci-tools/wasmer-perf/bench.sh' --lineage wperf-bench --artifacts $'azci-out/wasmer-perf/*'
#   Arm: ubuntu-24.04-arm with STORE_RUN=49030057482 (and REMOTE_WORKFLOW_REF=ci-wip/azci-tools while master's remote.yml lacks that runner).
# STORE_RUN: the run that built the engine of the store (nine patches, Cranelift and Singlepass, stripped). PERF_RUN: a run of engine-build.sh (adds LLVM, symbols, knobs).
# PARTS (default "compute sys startup profile"). ROUNDS (3), REPS (4). BUDGET_MIN (105): sections stop starting work after that.
# Programs: progs/kernels.c, progs/sys.c, progs/hello.c, built with clang and gcc natively (-O2) and with wasixcc (-O2), same flags, -ffp-contract=off.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$HERE/common.sh"
wp_setup bench
: "${STORE_RUN:?STORE_RUN}"
BUDGET_MIN="${BUDGET_MIN:-105}"
PARTS="${PARTS:-compute sys startup profile}"
export ROUNDS="${ROUNDS:-3}" REPS="${REPS:-4}" WP_OUT="$OUTD"
part() { [[ " $PARTS " == *" $1 "* ]]; }
left() { echo $(( BUDGET_MIN * 60 - (SECONDS - START) )); }

wp_tools_branch || { echo "RESULT | bench | blocked | no tools branch"; exit 0; }
echo "=================== engines"
wp_engine "$STORE_RUN" "$T/store" && ENGINE_STORE="$WP_ENGINE_FILE" || { echo "RESULT | bench | blocked | no store engine"; exit 0; }
export ENGINE_STORE
if [ -n "${PERF_RUN:-}" ] && wp_engine "$PERF_RUN" "$T/perfeng"; then export ENGINE_PERF="$WP_ENGINE_FILE"; else echo "RESULT | engine | perf engine missing: LLVM and the knobs are not measured"; fi
# the stock release of Wasmer 7.6.0 (no patch), for the starts
wp_get "$T/dl/wasmer-stock.tar.gz" "$(bash "$TB/libs/azci-tools/pins.sh" wasmer-url)" && mkdir -p "$T/stock" && tar -xzf "$T/dl/wasmer-stock.tar.gz" -C "$T/stock" && export ENGINE_STOCK="$T/stock/bin/wasmer"
[ -x "${ENGINE_STOCK:-/nonexistent}" ] && echo "RESULT | engine | stock release | $("$ENGINE_STOCK" --version) | sha256 $(sha256sum "$ENGINE_STOCK" | cut -c1-16) | compilers: $("$ENGINE_STOCK" compilers 2>&1 | tr '\n' ' ' | cut -c1-100)"
unset GH_TOKEN GITHUB_TOKEN

echo "=================== programs"
sudo apt-get update -qq >/dev/null 2>&1
sudo apt-get install -y -qq clang gcc time strace >/dev/null 2>&1
echo "RESULT | native compilers | $(clang --version | head -n1) | $(gcc --version | head -n1)"
wp_wasixcc || { echo "RESULT | bench | blocked | no wasixcc"; exit 0; }
export WASIXCC_WASM_EXCEPTIONS=no # the default (exceptions on) makes modules that Singlepass cannot run (the tools agent, singlepass-exceptions)
P="$HERE/progs"; B="$T/build"; mkdir -p "$B"
FL="-O2 -ffp-contract=off"
clang $FL "$P/kernels.c" -o "$B/kernels-clang" 2>"$B/e1.txt" || head -n5 "$B/e1.txt"
gcc $FL "$P/kernels.c" -o "$B/kernels-gcc" 2>"$B/e2.txt" || head -n5 "$B/e2.txt"
clang $FL -pthread "$P/sys.c" -o "$B/sys-native" 2>"$B/e3.txt" || head -n5 "$B/e3.txt"
clang -O2 "$P/hello.c" -o "$B/hello-native" 2>>"$B/e3.txt"
wasixcc $FL "$P/kernels.c" -o "$B/kernels.wasm" 2>"$B/e4.txt" || head -n8 "$B/e4.txt"
WSYS=0; SYSFL=""
for f in "-pthread" ""; do
  if wasixcc $FL $f "$P/sys.c" -o "$B/sys.wasm" 2>"$B/e5.txt"; then WSYS=1; SYSFL="$f"; echo "RESULT | build | sys.wasm | flags '$f'"; break; else head -n8 "$B/e5.txt"; fi
done
# perfmap only names a function when the module has a name section: the programs of the profiles are built again with -g (same code, names kept)
wasixcc $FL -g "$P/kernels.c" -o "$B/kernels-names.wasm" 2>"$B/e7.txt" || head -n5 "$B/e7.txt"
wasixcc $FL -g $SYSFL "$P/sys.c" -o "$B/sys-names.wasm" 2>>"$B/e7.txt" || head -n5 "$B/e7.txt"
python3 -I - "$B/kernels.wasm" "$B/kernels-names.wasm" "$B/sys.wasm" "$B/sys-names.wasm" <<'PYN'
import sys
def has_names(p):
    d = open(p, "rb").read()
    i = 8
    while i < len(d):
        sid = d[i]; i += 1
        n = 0; sh = 0
        while True:
            b = d[i]; i += 1; n |= (b & 0x7f) << sh; sh += 7
            if not b & 0x80: break
        if sid == 0:
            k = d[i]
            if d[i+1:i+1+k] == b"name": return True
        i += n
    return False
for p in sys.argv[1:]:
    try: print("RESULT | build | name section | %s | %s" % (p.rsplit("/", 1)[-1], has_names(p)))
    except Exception as e: print("RESULT | build | name section | %s | error %s" % (p, e))
PYN
wasixcc -O2 "$P/hello.c" -o "$B/hello.wasm" 2>"$B/e6.txt" || head -n5 "$B/e6.txt"
wasixcc -O2 "$P/child.c" -o "$B/child.wasm" 2>>"$B/e6.txt"
clang -O2 "$P/child.c" -o "$B/child-native" 2>>"$B/e6.txt"
ls -l "$B" | awk '{print "RESULT | build | " $9 " | " $5 " bytes"}' | grep -v -E 'e[0-9].txt|total'
export KERNELS_NATIVE_CLANG="$B/kernels-clang" KERNELS_NATIVE_GCC="$B/kernels-gcc" KERNELS_WASM="$B/kernels.wasm" KERNELS_WASM_PROF="$B/kernels-names.wasm" SYS_WASM_PROF="$B/sys-names.wasm" SYS_NATIVE="$B/sys-native" SYS_WASM="$B/sys.wasm" HELLO_NATIVE="$B/hello-native" HELLO_WASM="$B/hello.wasm"
export WORK="$T/work" HOMES="$T/homes"; mkdir -p "$WORK" "$HOMES"
cp "$B/child.wasm" "$WORK/child.wasm"; cp "$B/child-native" "$WORK/child-native"
export CHILD_NATIVE="$WORK/child-native"
echo "RESULT | step time | programs built | $((SECONDS - START)) s"

if part compute; then
  echo "=================== (a) compute: native against Cranelift, Singlepass, LLVM"
  BUDGET_S=$(( $(left) - 2400 )) python3 -I "$HERE/bench.py" compute 2>&1 | tee "$OUTD/compute.txt"
  echo "RESULT | step time | compute done | $((SECONDS - START)) s"
fi
if part sys && [ "$WSYS" = 1 ]; then
  echo "=================== (c) system calls and the file system"
  BUDGET_S=$(( $(left) - 1200 )) python3 -I "$HERE/bench.py" sys 2>&1 | tee "$OUTD/sys.txt"
  echo "RESULT | step time | sys done | $((SECONDS - START)) s"
fi
if part startup; then
  echo "=================== (b) startup"
  read -r PU PS < <(python3 -I -c 'import json,sys
for t in json.load(open(sys.argv[1]+"/libs/azci-tools/tools.json"))["tools"]:
    if t["name"]=="python" and t.get("url"): print(t["url"], t["sha256"])' "$TB")
  if [ -n "${PU:-}" ] && wp_get "$T/dl/python.webc" "$PU" && [ "$(sha256sum "$T/dl/python.webc" | cut -d' ' -f1)" = "$PS" ]; then export PYTHON_WEBC="$T/dl/python.webc"; fi
  python3 -I "$HERE/bench.py" startup 2>&1 | tee "$OUTD/startup.txt"
  echo "RESULT | step time | startup done | $((SECONDS - START)) s"
fi
if part profile && [ -f "$HERE/profile.sh" ]; then
  echo "=================== profiles"
  . "$HERE/profile.sh"
fi
echo "RESULT | bench | done | $((SECONDS - START)) s"
