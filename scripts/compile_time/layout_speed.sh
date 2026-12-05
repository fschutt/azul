#!/usr/bin/env bash
# Run time of the layout pipeline in two builds, run side by side on one machine.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 \
#     "CT_CONFIG_B='profile.prod-release.codegen-units=4' bash scripts/compile_time/layout_speed.sh" \
#     --artifacts 'ct-out/**'
#
# CT_PROFILE picks the profile (default prod-release). Build A is that profile as Cargo.toml has it.
# Build B adds the cargo --config lines of CT_CONFIG_B (one per line).
# The program is layout/benches/fast_dom_bench.rs: parse, cascade, layout and CPU render of a page of
# 50,000 nodes, five frames with warm fonts. A and B run in turns, CT_RUNS times each (default 6).
# Two runners of one label differ by up to 50 percent (the CPU model varies); two builds on one runner differ by less than 1 percent.
set -uo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"; cd "$root"
out="$root/ct-out/layout-speed"; mkdir -p "$out"
work="${CT_WORK:-$HOME/ct-work}/layout-speed"; mkdir -p "$work"
runs="${CT_RUNS:-6}"
profile="${CT_PROFILE:-prod-release}"

sudo apt-get update -qq || true
sudo apt-get install -y fonts-liberation fonts-dejavu-core fonts-noto-core libv4l-dev >/dev/null 2>&1 || true

configs_b=()
if [ -n "${CT_CONFIG_B:-}" ]; then
  while IFS= read -r line; do [ -n "$line" ] && configs_b+=(--config "$line"); done <<< "$CT_CONFIG_B"
fi

build() { # name configs...
  local name="$1"; shift
  local start; start=$(date +%s)
  CARGO_TARGET_DIR="$work/$name" cargo bench --no-run --profile "$profile" -p azul-layout --bench fast_dom_bench "$@" 2>&1 | tail -n 3
  echo "build $name: $(( $(date +%s) - start )) s" | tee -a "$out/summary.txt"
}
build A
build B ${configs_b[@]+"${configs_b[@]}"}

exe() { ls -t "$work/$1/$profile"/deps/fast_dom_bench-* | grep -v '\.d$' | head -n 1; }
A="$(exe A)"; B="$(exe B)"
ls -l "$A" "$B" | tee -a "$out/summary.txt"

for i in $(seq 1 "$runs"); do
  for v in A B; do
    bin="$A"; [ "$v" = B ] && bin="$B"
    # the bench reads ../doc/xhtml1/chapter-8.xht or doc/xhtml1/chapter-8.xht
    "$bin" > "$out/run-$v-$i.txt" 2>&1
    echo "$v $i $(grep 'TOTAL per-frame' "$out/run-$v-$i.txt") | $(grep 'layout + DL' "$out/run-$v-$i.txt") | $(grep 'CPU render' "$out/run-$v-$i.txt")" | tee -a "$out/summary.txt"
  done
done
python3 - "$out" <<'PY'
import glob, re, statistics, sys
out = sys.argv[1]
for v in "AB":
    xs = {"TOTAL per-frame": [], "layout + DL": [], "CPU render": [], "parse + cascade": []}
    for f in sorted(glob.glob(f"{out}/run-{v}-*.txt")):
        t = open(f).read()
        for k in xs:
            m = re.search(re.escape(k) + r":\s+([0-9.]+)ms", t)
            if m:
                xs[k].append(float(m.group(1)))
    print(v, {k: (round(statistics.median(x), 1), round(min(x), 1), round(max(x), 1)) for k, x in xs.items() if x}, "(median, min, max) ms over", len(xs["TOTAL per-frame"]), "runs")
PY
