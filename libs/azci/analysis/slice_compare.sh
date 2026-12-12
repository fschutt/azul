#!/usr/bin/env bash
# Slice 1 of test_lib_e2e, the same step run two ways on one CI runner, one after the other and again:
#   P  plain: bash -e -c of the script of the step, in the checkout, as the runner of GitHub runs it
#   A  `azci job --native`: the same step through the job runner (the files are given with --assume)
# The question: is the 1.6 times of the native run (470.7 s against 288 s on GitHub) the work of azci or the work itself?
#   bash libs/azci/analysis/slice_compare.sh <azci>
# Lines starting with SL. Files in target/out/slice. CI runners only.
set -u
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
FILE=.github/workflows/rust.yml
PROBE=.github/workflows/slice-probe.yml
W="${RUNNER_TEMP:-$HOME}/azci-slice"
OUT=target/out/slice
ART=target/azci-art
mkdir -p "$W/nomaster" "$OUT" "$ART"
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"
echo "SL machine: $(nproc) cpus $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //') $(free -m | awk '/Mem:/ {print $2}') MB"

# the binary, as test_lib_e2e_build makes it
start=$(date +%s.%N)
"$AZCI" job "$FILE" test_lib_e2e_build --native --unknown run --collect "$ART/a" --json-to "$OUT/build.json" > "$OUT/build.txt" 2>&1
echo "SL build exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
grep '^JOB ' "$OUT/build.txt" | cut -c1-300 | sed 's/^/SL /'
ls -l "$ART/a"/* 2>&1 | sed 's/^/SL art: /'
sudo apt-get update -qq || true
sudo apt-get install -y fonts-liberation fonts-dejavu-core > /dev/null 2>&1

# a copy of the workflow whose slice step writes what it sees (environment, limits, cgroup) before it runs
python3 -I - "$FILE" "$PROBE" << 'PY'
import sys
text = open(sys.argv[1]).read()
needle = "          set -o pipefail\n          chmod +x e2e-json-binary-download/e2e-json-binary\n"
assert text.count(needle) == 1
probe = "          set -o pipefail\n          mkdir -p target && { env | grep -viE '^[^=]*(TOKEN|SECRET|PASSWORD|PASSWD|KEY|CREDENTIAL|AUTH)[^=]*=' | sort; ulimit -a; nproc; cat /proc/self/cgroup; cat /proc/loadavg; } > target/slice-probe-azci.txt 2>&1\n          chmod +x e2e-json-binary-download/e2e-json-binary\n"
open(sys.argv[2], "w").write(text.replace(needle, probe))
PY

where() { # the binary where the step wants it
  mkdir -p e2e-summary e2e-json-binary-download
  if [ -d "$ART/a/e2e-json-binary" ]; then cp -f "$ART/a/e2e-json-binary"/* e2e-json-binary-download/; else cp -f "$ART/a/e2e-json-binary" e2e-json-binary-download/; fi
  chmod +x e2e-json-binary-download/e2e-json-binary
}
report() { # label
  echo "SL $1 load: $(cat /proc/loadavg)"
  grep -h "finished in" "e2e-json-$1.txt" 2> /dev/null | tail -n 1 | sed "s/^/SL $1 /"
  tail -n 1 "e2e-summary/$1.txt" 2> /dev/null | sed "s/^/SL $1 summary: /"
  wc -l "e2e-json-$1.txt" 2> /dev/null | sed "s/^/SL $1 output lines: /"
}
plain() { # n
  local label=plain$1 start
  where
  start=$(date +%s.%N)
  AZ_E2E_SHARD=1/6 AZ_E2E_SUMMARY_FILE="e2e-summary/$label.txt" LABEL=$label bash -e -c '
    set -o pipefail
    mkdir -p target && { env | grep -viE "^[^=]*(TOKEN|SECRET|PASSWORD|PASSWD|KEY|CREDENTIAL|AUTH)[^=]*=" | sort; ulimit -a; nproc; cat /proc/self/cgroup; cat /proc/loadavg; } > target/slice-probe-plain.txt 2>&1
    chmod +x e2e-json-binary-download/e2e-json-binary
    e2e-json-binary-download/e2e-json-binary --exact run_all_e2e_scenarios 2>&1 | tee "e2e-json-$LABEL.txt" > /dev/null
  ' > /dev/null 2>&1
  echo "SL $label exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
  report "$label"
}
viaazci() { # n
  local label=azci$1 start
  where
  start=$(date +%s.%N)
  "$AZCI" job "$PROBE" test_lib_e2e --cell 1 --native --unknown run --assume "test_lib_e2e_build=$ART/a" --json-to "$OUT/$label.json" > "$OUT/$label.txt" 2>&1
  echo "SL $label exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
  grep '^JOB ' "$OUT/$label.txt" | cut -c1-300 | sed "s/^/SL $label /"
  grep -E '^  step' "$OUT/$label.txt" | cut -c1-200 | sed "s/^/SL $label /"
  cp -f e2e-json.txt "e2e-json-$label.txt" 2> /dev/null
  cp -f e2e-summary/shard-1.txt "e2e-summary/$label.txt" 2> /dev/null
  report "$label"
}
plain 1
viaazci 1
plain 2
viaazci 2
cp -f target/slice-probe-plain.txt target/slice-probe-azci.txt "$OUT/" 2> /dev/null
diff <(sort "$OUT/slice-probe-plain.txt") <(sort "$OUT/slice-probe-azci.txt") | cut -c1-200 | head -n 60 | sed 's/^/SL envdiff: /'
cp -f e2e-summary/*.txt "$OUT/" 2> /dev/null
