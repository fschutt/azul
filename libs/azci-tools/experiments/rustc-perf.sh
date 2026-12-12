#!/usr/bin/env bash
# rustc-perf.sh: where do the samples of a wasm rustc go, and where do those of the native rustc go? Same crate, one job, codegen-units 1.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-perf.sh'
# perf record with the cpu-clock timer and perf stat with the hardware counters (this runner shows them): the native rustc 1.98.1 with its symbols, and the store's
# rustc.wasm on V8 (node, --perf-basic-prof names the compiled wasm functions by their number; Wasmer's perfmap file stays empty, it is
# not flushed when the process exits; the module has no name section). wasm-funcs.py then says what the hottest functions are (size, atomics, memory.grow, memory.copy, calls in).
# Only the engine and the store's two programs run. No token reaches them. Nothing is kept.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/store-common.sh"
store_setup perf
CRATE=regex_automata
EXTRA="-C codegen-units=1"
KV=(wasmer="$W" rust="$R" work="$S" tmp="$T/tmp" here="$HERE")
store_commands

echo "=================== perf"
sudo apt-get update -qq >/dev/null 2>&1
sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >/dev/null 2>&1 || sudo apt-get install -y -qq linux-tools-generic >/dev/null 2>&1
PERF="$(command -v perf || true)"
[ -n "$PERF" ] && "$PERF" --version >/dev/null 2>&1 || PERF="$(ls /usr/lib/linux-tools/*/perf 2>/dev/null | tail -n 1)"
echo "perf: ${PERF:-none} $("$PERF" --version 2>&1 | head -n 1)"
[ -n "$PERF" ] || { echo "RESULT | perf | no perf binary"; exit 0; }
sudo sysctl -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 2>&1 | tail -n 2
echo '#![allow(dead_code)]' > "$S/empty.rs"

report() { # data file, label
  echo "--- $2: header"
  "$PERF" report -i "$1" --stdio -n --sort dso 2>/dev/null | grep -E '^# (Samples|Event count)' | head -n 3
  echo "--- $2: by shared object"
  "$PERF" report -i "$1" --stdio --no-children --sort dso -F overhead,dso 2>/dev/null | grep -v -E '^#|^$' | head -n 8
  echo "--- $2: by symbol (percent of samples)"
  "$PERF" report -i "$1" --stdio --no-children --sort sym -F overhead,sym --percent-limit 0.6 2>/dev/null | grep -v -E '^#|^$' | head -n 48 | cut -c1-150
  echo "--- $2: the 30 functions with most self time, with their object (the group)"
  "$PERF" report -i "$1" --stdio --no-children --sort dso,sym -F overhead,dso,sym 2>/dev/null | grep -v -E '^#|^$' > "$T/top-$2.txt" || true
  python3 -I "$HERE/perf-top.py" "$T/top-$2.txt" 30 | cut -c1-190
}

echo "=================== native rustc 1.98.1"
python3 -I - "$T/cmd-nat.json" "$EXTRA" "$T/native-args.txt" <<'PYX'
import json, sys
c = json.load(open(sys.argv[1]))
open(sys.argv[3], "w").write("\0".join(c["args"] + sys.argv[2].split()) + "\0")
PYX
(cd "$S" && xargs -0 -a "$T/native-args.txt" rustup run 1.98.1 env RUSTC_BOOTSTRAP=1 "$PERF" record -F 999 -e cpu-clock -o "$T/native.data" -- rustc 2>&1 | tail -n 2 | cut -c1-200)
report "$T/native.data" "native"

echo "=================== rustc.wasm on V8 (node with --perf-basic-prof names the compiled wasm functions by number)"
MEMLINE="$(python3 -I "$HERE/wasm-sections.py" "$R/bin/rustc.wasm" | grep 'memory import' | head -n 1)"
MIN="$(echo "$MEMLINE" | sed -E 's/.*minimum ([0-9]+) pages.*/\1/')"; MAX="$(echo "$MEMLINE" | sed -E 's/.*maximum ([0-9]+) pages.*/\1/')"
MEMJSON="{\"initial\": ${MIN:-1}, \"maximum\": ${MAX:-65536}, \"shared\": true}"
ulimit -s unlimited 2>/dev/null
python3 -I "$HERE/engine-run.py" node "$T/cmd-wasm.json" 1 dump "${KV[@]}" wasm="$R/bin/rustc.wasm" node_cfg="$T/node-cfg.json" memory="$MEMJSON" extra="$EXTRA" nflags="--perf-basic-prof" dump="$T/argv-node.json"
python3 -I - "$PERF" "$T/argv-node.json" "$T/wasm.data" <<'PYX'
import json, subprocess, sys
perf, argvf, data = sys.argv[1:4]
r = subprocess.run([perf, "record", "-F", "999", "-e", "cpu-clock", "-o", data, "--"] + json.load(open(argvf)), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
print("perf record exit", r.returncode, r.stdout.decode(errors="replace")[-200:].replace("\n", " | "))
PYX
echo "--- the perf map files of this run"
ls -l /tmp/perf-*.map 2>/dev/null | tail -n 3
M="$(ls -S /tmp/perf-*.map 2>/dev/null | head -n 1)"
[ -n "$M" ] && { echo "map: $(wc -l < "$M") lines"; grep -m6 -i wasm "$M" | cut -c1-140; }
report "$T/wasm.data" "rustc.wasm on V8"
"$PERF" report -i "$T/wasm.data" --stdio --no-children --sort sym -F overhead,sym --percent-limit 0.1 2>/dev/null | grep -v -E '^#|^$' > "$T/wasm-sym.txt"
echo "symbols above 0.1 percent: $(wc -l < "$T/wasm-sym.txt")"
echo "=================== the names of the functions (the package @ai-ecoverse/wasi-rustc-names, if the registry has it)"
mkdir -p "$T/dl/names"
(cd "$T/dl/names" && { npm pack @ai-ecoverse/wasi-rustc-names@1.98.1-10 --ignore-scripts 2>&1 || npm pack @ai-ecoverse/wasi-rustc-names --ignore-scripts 2>&1; } | tail -n 3 && tar -xzf ./*.tgz 2>/dev/null; find . -type f | head -n 5; ls -l package/bin 2>/dev/null | head -n 5)
NM="$(find "$T/dl/names" -name 'rustc.wasm.names' -type f | head -n 1)"
if [ -n "$NM" ]; then
  "$PERF" script -i "$T/wasm.data" -F ip,sym 2>/dev/null | sed -E 's/^[[:space:]]*[0-9a-f]+[[:space:]]+//' > "$T/wasm-samples.txt"
  head -c 300 "$NM" | od -c | head -n 3
  echo "samples in the profile: $(wc -l < "$T/wasm-samples.txt")"
  python3 -I "$HERE/perf-names.py" "$NM" "$T/wasm-samples.txt" 45 2>&1 | cut -c1-200
else
  echo "no names file: only numbers"
  grep -i 'wasm-function' "$T/wasm-sym.txt" | head -n 30 | cut -c1-120
fi

echo "=================== hardware counters (a runner VM may not have them)"
perfstat() { # label, then the command
  local label="$1"; shift
  "$PERF" stat -x, -e task-clock,instructions,cycles,branches,branch-misses,cache-misses,L1-icache-load-misses,dTLB-load-misses,iTLB-load-misses -o "$T/stat-$label.txt" -- "$@" > /dev/null 2>&1
  echo "--- $label: $(tr '\n' ' ' < "$T/stat-$label.txt" | cut -c1-700)"
}
mapfile -d '' -t NARGS < "$T/native-args.txt"
(cd "$S" && perfstat native rustup run 1.98.1 env RUSTC_BOOTSTRAP=1 rustc "${NARGS[@]}")
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 dump "${KV[@]}" extra="$EXTRA" dump="$T/argv-wasm-warm.json"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 "warm up the engine cache (normal WASMER_DIR)" "${KV[@]}" extra="$EXTRA"
mapfile -d '' -t WARGS < <(python3 -I -c "import json,sys;sys.stdout.write(chr(0).join(json.load(open(sys.argv[1]))) + chr(0))" "$T/argv-wasm-warm.json")
perfstat wasm "${WARGS[@]}"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-empty.json" 1 dump "${KV[@]}" dump="$T/argv-wasm-empty.json"
mapfile -d '' -t EARGS < <(python3 -I -c "import json,sys;sys.stdout.write(chr(0).join(json.load(open(sys.argv[1]))) + chr(0))" "$T/argv-wasm-empty.json")
perfstat wasm-empty "${EARGS[@]}"
(cd "$S" && perfstat native-empty rustup run 1.98.1 env RUSTC_BOOTSTRAP=1 rustc --crate-type lib --crate-name empty --edition 2021 --emit=metadata --target wasm32-wasip1 --out-dir "$S/emptyout-n" "$S/empty.rs")
python3 -I - "$T" <<'PYX'
import csv, sys
T = sys.argv[1]
def load(name):
    d = {}
    for row in csv.reader(open("%s/stat-%s.txt" % (T, name))):
        if len(row) > 2 and row[0] and not row[0].startswith("#"):
            try: d[row[2].split(":")[0]] = float(row[0])
            except ValueError: pass
    return d
n, w, wn, we = load("native"), load("wasm"), load("native-empty"), load("wasm-empty")
print("RESULT | perf | counter | native | wasm | ratio | native start | wasm start | wasm minus its start / native minus its start")
for k in ["task-clock", "instructions", "cycles", "branches", "branch-misses", "L1-icache-load-misses", "dTLB-load-misses", "iTLB-load-misses"]:
    if k in n and k in w:
        a = w[k] - we.get(k, 0); b = n[k] - wn.get(k, 0)
        print("RESULT | perf | %-22s | %14.0f | %14.0f | %5.2fx | %12.0f | %12.0f | %5.2fx" % (k, n[k], w[k], w[k] / n[k], wn.get(k, 0), we.get(k, 0), a / b if b > 0 else 0))
if "instructions" in n and "cycles" in n:
    print("RESULT | perf | instructions per cycle: native %.2f, wasm %.2f" % (n["instructions"] / n["cycles"], w["instructions"] / w["cycles"]))
PYX

echo "=================== what the hottest functions of rustc.wasm are"
timeout 1800 python3 -I "$HERE/wasm-funcs.py" "$R/bin/rustc.wasm" "$T/wasm-sym.txt" 2>&1 | cut -c1-260 | head -n 120
echo "=================== done"
