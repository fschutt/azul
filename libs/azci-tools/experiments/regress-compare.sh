#!/usr/bin/env bash
# regress-compare.sh: the regress batch twice on one runner, and the cases whose verdict changed from the first (A) to the second (B).
#   scripts/remote.sh run <branch> ubuntu-24.04 'A_RUN=48986187200 B_RUN=<run of ingest.sh wasmer> bash libs/azci-tools/experiments/regress-compare.sh' --lineage azci-exp
# A_RUN and B_RUN are the runs whose artifact holds the patched engine of each batch. B_OPT=1: the second batch also runs the store rustc and cargo with their
# modules after `wasm-opt -O3` (binaryen, every feature of the module enabled), so the cases that use them show whether they still pass.
# ROLES (default "patched stock"), BUILD_TOOLS (default "awk diff jq git") and CASES are those of regress-run.sh. Output: the verdicts of both batches, then one
# line "CHANGED | case | role | A | B" for each case whose verdict differs (and "same: N" for the rest). Nothing is kept or uploaded.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BASE="${RUNNER_TEMP:-$HOME}"
export ROLES="${ROLES:-patched stock}" BUILD_TOOLS="${BUILD_TOOLS:-awk diff jq git}"
echo "RESULT | machine | $(uname -m) | $(nproc) cpus | $(free -g | awk '/Mem/{print $2" GB"}') | $(lscpu | awk -F: '/Model name/ {gsub(/^ +/,"",$2); print $2; exit}')"
echo "=================== the two engines (size and hashes of the files that the batches use)"
for r in "$A_RUN" "$B_RUN"; do
  ed="$BASE/engine-$r"; mkdir -p "$ed"
  gh run download "$r" --repo fschutt/azul -n remote-Linux -D "$ed" > /dev/null 2>&1
  ef="$(find "$ed" -type f -name 'wasmer-7.6.0-*' | head -n 1)"
  [ -n "$ef" ] && echo "RESULT | engine | run $r | $(stat -c %s "$ef") bytes | sha256 $(sha256sum "$ef" | cut -d' ' -f1) | sha384 $(sha384sum "$ef" | cut -d' ' -f1)" || echo "RESULT | engine | run $r | no file wasmer-7.6.0-* in its artifact"
done
echo "=================== batch A: engine of run $A_RUN"
RUNNER_TEMP="$BASE/batch-a" WASMER_RUN="$A_RUN" bash "$HERE/regress-run.sh" > "$BASE/batch-a.log" 2>&1; echo "batch A exit $?"
grep -a -E '^(VERDICT|INVALID)' "$BASE/batch-a.log" | cut -c1-200
if [ "${B_OPT:-}" = 1 ]; then
  echo "=================== wasm-opt -O3 on the store rustc.wasm and cargo.wasm"
  TB="$BASE/batch-b"; mkdir -p "$TB/azci-regress/tools" "$BASE/opt"
  get() { curl -fsSL --retry 5 --retry-all-errors --retry-delay 5 -A azci-ingest -o "$1" "$2"; }
  BTAG="$(curl -sIL -o /dev/null -w '%{url_effective}' -A azci-ingest https://github.com/WebAssembly/binaryen/releases/latest | sed 's|.*/||')"
  get "$BASE/opt/binaryen.tar.gz" "https://github.com/WebAssembly/binaryen/releases/download/$BTAG/binaryen-$BTAG-x86_64-linux.tar.gz" && mkdir -p "$BASE/opt/binaryen" && tar -xzf "$BASE/opt/binaryen.tar.gz" -C "$BASE/opt/binaryen" --strip-components=1
  WO="$BASE/opt/binaryen/bin/wasm-opt"; echo "binaryen $BTAG: $("$WO" --version)"
  python3 -I - "$HERE/../tools.json" <<'PYX' > "$BASE/opt/archives.txt"
import json, sys
for t in json.load(open(sys.argv[1]))["tools"]:
    if t["name"] in ("rustc", "cargo"):
        print(t["name"], t["archive"]["url"], t["archive"]["sha512"])
PYX
  while read -r n u sha; do
    get "$BASE/opt/$n.tgz" "$u" && [ "$(sha512sum "$BASE/opt/$n.tgz" | cut -d' ' -f1)" = "$sha" ] || { echo "no $n"; continue; }
    mkdir -p "$TB/azci-regress/tools/$n" && tar -xzf "$BASE/opt/$n.tgz" -C "$TB/azci-regress/tools/$n"
    mod="$TB/azci-regress/tools/$n/package/bin/$n.wasm"
    ls -l "$mod" | awk '{print "  before: " $5 " bytes"}'
    t0=$SECONDS
    /usr/bin/time -f "RESULT | wasm-opt | $n | -O3 | %e s wall, %M KB peak" timeout 2400 "$WO" -O3 --all-features "$mod" -o "$mod.opt" 2>&1 | tail -n 2 | cut -c1-200
    [ -s "$mod.opt" ] && mv "$mod.opt" "$mod" && ls -l "$mod" | awk -v n="$n" '{print "RESULT | wasm-opt | " n " | after: " $5 " bytes"}'
  done < "$BASE/opt/archives.txt"
fi
echo "=================== batch B: engine of run $B_RUN${B_OPT:+, wasm-opt modules}"
RUNNER_TEMP="$BASE/batch-b" WASMER_RUN="$B_RUN" bash "$HERE/regress-run.sh" > "$BASE/batch-b.log" 2>&1; echo "batch B exit $?"
grep -a -E '^(VERDICT|INVALID)' "$BASE/batch-b.log" | cut -c1-200
echo "--- the features file in the cache folder (case features-remembered): the line of the case in each batch"
for b in a b; do find "$BASE/batch-$b" -name run.log -exec grep -a -h -E 'features file found|no features file' {} + 2>/dev/null | sed "s/^/batch $b: /" | cut -c1-300; done
for b in a b; do
  [ "$(grep -a -c -E '^VERDICT' "$BASE/batch-$b.log")" -gt 0 ] || { echo "RESULT | regress compare | FAILED: batch $b has no verdict line; its first lines:"; head -n 40 "$BASE/batch-$b.log" | cut -c1-240; exit 1; }
done
echo "=================== the cases whose verdict changed from A to B"
python3 -I - "$BASE/batch-a.log" "$BASE/batch-b.log" <<'PYX'
import re, sys
def verdicts(path):
    out = {}
    for line in open(path, errors="replace"):
        if line.startswith("VERDICT"):
            f = [x.strip() for x in line.split("|")]
            out[(f[1], f[2])] = f[3]
    return out
a, b = verdicts(sys.argv[1]), verdicts(sys.argv[2])
same = 0
for key in sorted(set(a) | set(b)):
    if a.get(key) != b.get(key):
        print("CHANGED | %s | %s | A %s | B %s" % (key[0], key[1], a.get(key, "(not run)"), b.get(key, "(not run)")))
    else:
        same += 1
print("RESULT | regress compare | same: %d of %d (case, role) pairs; A %d verdicts, B %d verdicts" % (same, len(set(a) | set(b)), len(a), len(b)))
PYX
echo "=================== done"
