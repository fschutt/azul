#!/usr/bin/env bash
# rustc-wasmer-profile.sh: the wasm rustc of the store under Wasmer (Cranelift), regex_automata, one job, codegen-units 1, warm engine cache.
#   scripts/remote.sh run <branch> ubuntu-24.04 'WASMER_RUN=<run> bash libs/azci-tools/experiments/rustc-wasmer-profile.sh'
# PARTS=profile,knobs (empty: both).
#   profile  perf stat (instructions, cycles) of three runs, and perf record: how much of it sits in generated code and how much in the engine, in its libcalls
#            (memory.copy, memory.fill, atomics, table operations, wasmer_vm_*) and elsewhere.
#   knobs    the Cranelift settings that Wasmer 7.6.0 does not expose, one at a time: our build of Wasmer reads AZCI_CRANELIFT_SET="key=value,key=value" and sets
#            them after its own. Each setting has its own cache folder (the artifact depends on it); run 1 compiles rustc.wasm (cold), the next ones are warm.
# The Wasmer of this script is v7.6.0 with the patches of tools.json, linked with its symbols, plus that one environment variable. Nothing is kept or uploaded.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
. "$HERE/store-common.sh"
store_setup wprof
CRATE=regex_automata
EXTRA="-C codegen-units=1"
part() { [ -z "${PARTS:-}" ] || [[ ",$PARTS," == *",$1,"* ]]; }

echo "=================== Wasmer v7.6.0 with our patches, symbols kept, AZCI_CRANELIFT_SET"
. "$HERE/wasmer-local-build.sh"
WS="$T/wasmer-src"
wasmer_local_build "$WS" cranelift
[ -n "$WX" ] || { echo "RESULT | wasmer-profile | no wasmer binary"; exit 0; }
echo "$("$WX" --version); symbols: $(nm "$WX" 2>/dev/null | wc -l)"
echo "cranelift in the lock: $(grep -A1 -E '^name = "cranelift-codegen"' "$WS/Cargo.lock" | tail -n 1)"

echo "=================== perf and the compiler command"
sudo apt-get update -qq >/dev/null 2>&1
sudo apt-get install -y -qq "linux-tools-$(uname -r)" linux-tools-common >/dev/null 2>&1 || sudo apt-get install -y -qq linux-tools-generic >/dev/null 2>&1
PERF="$(command -v perf || true)"
[ -n "$PERF" ] && "$PERF" --version >/dev/null 2>&1 || PERF="$(ls /usr/lib/linux-tools/*/perf 2>/dev/null | tail -n 1)"
echo "perf: ${PERF:-none} $("$PERF" --version 2>&1 | head -n 1)"
[ -n "$PERF" ] || { echo "RESULT | wasmer-profile | no perf binary"; exit 0; }
sudo sysctl -w kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0 2>&1 | tail -n 2
store_commands
KV=(wasmer="$WX" rust="$R" work="$S" tmp="$T/tmp" here="$HERE")
ulimit -s unlimited 2>/dev/null

stat_run() { # stat_run <label> <argv json>: perf stat of one run, one RESULT line
  local label="$1" f="$2"
  mapfile -d '' -t A < <(python3 -I -c "import json,sys;sys.stdout.write(chr(0).join(json.load(open(sys.argv[1]))) + chr(0))" "$f")
  "$PERF" stat -x, -e task-clock,instructions,cycles -o "$T/stat-$label.txt" -- "${A[@]}" > /dev/null 2>&1
  python3 -I - "$T/stat-$label.txt" "$label" <<'PYX'
import csv, sys
d = {}
for row in csv.reader(open(sys.argv[1])):
    if len(row) > 2 and row[0] and not row[0].startswith("#"):
        try: d[row[2].split(":")[0]] = float(row[0])
        except ValueError: pass
ins, cyc, tc = d.get("instructions", 0), d.get("cycles", 0), d.get("task-clock", 0)
print("RESULT | perf stat | %-28s | instructions %.3f G | cycles %.3f G | IPC %.2f | task-clock %.0f ms" % (sys.argv[2], ins / 1e9, cyc / 1e9, ins / cyc if cyc else 0, tc))
PYX
}

if part profile; then
echo "=================== (a) where the instructions go: generated code or the engine"
export WASMER_CACHE_DIR="$T/cache-base"; mkdir -p "$WASMER_CACHE_DIR"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 2 "warm up, base" "${KV[@]}" extra="$EXTRA"
python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 dump "${KV[@]}" extra="$EXTRA" dump="$T/argv-base.json"
for i in 1 2 3; do stat_run "base run $i" "$T/argv-base.json"; done
EV=cycles; "$PERF" record -F 999 -e cycles -o "$T/probe.data" -- true >/dev/null 2>&1 || EV=cpu-clock
echo "perf record event: $EV"
python3 -I - "$PERF" "$T/argv-base.json" "$T/base.data" "$EV" <<'PYX'
import json, subprocess, sys
perf, argvf, data, ev = sys.argv[1:5]
r = subprocess.run([perf, "record", "-F", "999", "-e", ev, "-o", data, "--"] + json.load(open(argvf)), stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
print("perf record exit", r.returncode, r.stdout.decode(errors="replace")[-200:].replace("\n", " | "))
PYX
echo "--- header"; "$PERF" report -i "$T/base.data" --stdio -n --sort dso 2>/dev/null | grep -E '^# (Samples|Event count)' | head -n 3
echo "--- by shared object"
"$PERF" report -i "$T/base.data" --stdio --no-children --sort dso -F overhead,dso 2>/dev/null | grep -v -E '^#|^$' | head -n 12
"$PERF" report -i "$T/base.data" --stdio --no-children --sort dso,sym -F overhead,dso,sym 2>/dev/null | grep -v -E '^#|^$' > "$T/base-top.txt"
echo "symbols in the report: $(wc -l < "$T/base-top.txt")"
python3 -I "$HERE/perf-wasmer-groups.py" "$T/base-top.txt" 25 | cut -c1-200
echo "--- the 40 symbols with most self time"
sort -t% -k1 -rn "$T/base-top.txt" | head -n 40 | cut -c1-170
unset WASMER_CACHE_DIR
fi

if part knobs; then
echo "=================== (b) Cranelift settings, one at a time (AZCI_CRANELIFT_SET)"
[ -f "$T/argv-base.json" ] || python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 1 dump "${KV[@]}" extra="$EXTRA" dump="$T/argv-base.json"
for spec in "base:" "size:opt_level=speed_and_size" "none:opt_level=none" "noprobestack:enable_probestack=false" "singlepass-regalloc:regalloc_algorithm=single_pass" \
            "noalias:enable_alias_analysis=false" "nospectre:enable_heap_access_spectre_mitigation=false,enable_table_access_spectre_mitigation=false"; do
  name="${spec%%:*}"; val="${spec#*:}"
  export WASMER_CACHE_DIR="$T/cache-$name"; mkdir -p "$WASMER_CACHE_DIR"
  export AZCI_CRANELIFT_SET="$val"
  python3 -I "$HERE/engine-run.py" wasmer "$T/cmd-wasm.json" 4 "knob $name [$val]" "${KV[@]}" extra="$EXTRA" | tee "$T/knob-$name.txt" | cut -c1-260
  if grep -q 'exit 0' "$T/knob-$name.txt"; then
    export WASMER_CACHE_DIR="$T/cache-$name" AZCI_CRANELIFT_SET="$val"
    stat_run "knob $name" "$T/argv-base.json"
  fi
  unset AZCI_CRANELIFT_SET WASMER_CACHE_DIR
done
echo "--- summary (median of the warm runs 2 to 4)"
python3 -I - "$T" <<'PYX'
import glob, re, statistics, sys
T = sys.argv[1]
for f in sorted(glob.glob(T + "/knob-*.txt")):
    runs = [l for l in open(f) if l.startswith("RESULT")]
    name = f.split("/knob-")[1][:-4]
    if not runs: continue
    def num(l, k): return float(re.search(k + r" ([0-9.]+)", l).group(1))
    cold = runs[0]
    warm = runs[1:]
    if warm and all(" exit 0" in l for l in runs):
        print("RESULT | knobs | %-22s | cold %.2f s | warm wall median %.2f s, user median %.2f s | peak %d MB" % (name, num(cold, "wall"), statistics.median(num(l, "wall") for l in warm), statistics.median(num(l, "user") for l in warm), int(re.search(r"peak (\d+) MB", warm[0]).group(1))))
    else:
        print("RESULT | knobs | %-22s | FAILED: %s" % (name, runs[0].strip()[-200:]))
PYX
fi
echo "=================== done"
