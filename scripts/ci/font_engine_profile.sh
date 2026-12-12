#!/usr/bin/env bash
# font_engine_profile.sh [apps]: where the font work of an app's first layout goes, on a Linux machine.
#
# Builds libazul and the apps (default AzDrive,AzWidgets) at the job's own commit, starts each one under a virtual display with
# AZ_STARTUP=1 AZ_PROFILE=cpu, and prints the median over the starts of the spans of the first layout that have to do with
# fonts (font_requirements, font_chain_resolve, font_load_missing, shaping), what the check and the load of the manifest cost
# (the `fonts:cache` mark), and what the first layout waited for. Two kinds of start: MISS (a cache directory of its own for
# every start) and HIT (the cache filled by a start that stayed up).
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/font_engine_profile.sh' --codegen --artifacts 'out/engine-*.txt'
#   HEAVY=1 scripts/...: the same on a machine with the Noto, FreeFont, DejaVu and Liberation fonts (about 1900 files)
#   box.py run <sha> 'bash scripts/ci/font_engine_profile.sh' --codegen --artifacts 'out/engine-*'
#   RFC_REF=pr/f-macos-font-assets scripts/...: the same with the rust-fontconfig of that branch, tag or commit instead of the
#   released one (this job's checkout only: a [patch.crates-io] entry beside the workspace's own, never committed): what an app gains
#   from the font scan work before the release that carries it. Run it after a plain one, the files of each into their own prefix.
set +e
apps="$(echo "${1:-AzDrive,AzWidgets}" | tr ',' ' ')"
runs="${AB_RUNS:-5}"
mkdir -p out "${RUNNER_TEMP:-/tmp}/cabi"
cabi="${RUNNER_TEMP:-/tmp}/cabi"
# HEAVY=1: the fonts of a desktop (thousands of faces) instead of the runner's few hundred
if [ "${HEAVY:-}" = 1 ] && sudo -n true 2>/dev/null; then
  sudo apt-get install -y -qq fonts-noto-core fonts-noto-extra fonts-noto-cjk fonts-noto-color-emoji fonts-noto-ui-core \
    fonts-freefont-ttf fonts-dejavu-core fonts-liberation > /dev/null 2>&1
fi
# RFC_REF: the rust-fontconfig of a branch of its repository in place of the crates.io release, for this build only
if [ -n "${RFC_REF:-}" ]; then
  rev="$(git ls-remote https://github.com/fschutt/rust-fontconfig "$RFC_REF" "refs/heads/$RFC_REF" | head -1 | cut -c1-40)"
  [ -n "$rev" ] || rev="$RFC_REF"
  sed -i "s|^azul-layout = { path = \"layout\" }\$|&\nrust-fontconfig = { git = \"https://github.com/fschutt/rust-fontconfig\", rev = \"$rev\" }|" Cargo.toml
  grep -q "^rust-fontconfig = { git" Cargo.toml || { echo "the [patch.crates-io] entry was not added"; exit 3; }
  cargo update -p rust-fontconfig 2>&1 | tail -3
  echo "=== rust-fontconfig patched to $RFC_REF ($rev)"
fi
echo "=== machine: $(uname -a), cores $(nproc), $(grep -m1 'model name' /proc/cpuinfo)"
echo "=== font files: $(find /usr/share/fonts /usr/local/share/fonts ~/.fonts ~/.local/share/fonts -type f 2>/dev/null | wc -l)"
echo "=== commit $(git rev-parse --short HEAD), apps: $apps"

cargo build --release -p azul-dll --features build-dll > out/engine-build-lib.log 2>&1 \
  || { tail -30 out/engine-build-lib.log; echo "the library did not build"; exit 3; }
cp target/release/libazul.so "$cabi/"
for app in $apps; do
  AZ_LINK_PATH="$cabi" cargo build --release -p "$(python3 scripts/demo_apps.py cargo-package "$app")" > "out/engine-build-$app.log" 2>&1 \
    || { tail -30 "out/engine-build-$app.log"; echo "$app did not build"; exit 3; }
done

command -v xvfb-run >/dev/null 2>&1 || { sudo -n true 2>/dev/null && sudo apt-get install -y -qq xvfb xauth libegl1 libgl1 libgl1-mesa-dri libxkbcommon-x11-0 >/dev/null 2>&1; }
command -v xvfb-run >/dev/null 2>&1 || { echo "no xvfb-run on this machine"; exit 3; }

run_start() {   # run_start <app> <cache dir> <output file>
  local app="$1" cache="$2" outfile="$3"
  LD_LIBRARY_PATH="$cabi" XDG_CACHE_HOME="$cache" AZ_STARTUP=1 AZ_PROFILE=cpu AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER=1 \
    timeout 120 xvfb-run -a -s "-screen 0 1280x800x24" "$PWD/target/release/$app" > "$outfile" 2>&1
}

# the cache is filled by a start that stays until the manifest is written (a start that does not wait for the scan ends first)
fill_cache() {   # fill_cache <app> <cache dir>
  local app="$1" cache="$2"
  ( LD_LIBRARY_PATH="$cabi" XDG_CACHE_HOME="$cache" xvfb-run -a -s "-screen 0 1280x800x24" "$PWD/target/release/$app" > /dev/null 2>&1 & )
  for _ in $(seq 1 150); do [ -n "$(find "$cache" -name manifest.key 2>/dev/null | head -1)" ] && break; sleep 0.3; done
  pkill -f "$PWD/target/release/$app" 2>/dev/null
  sleep 1
  echo "cache filled for $app: $(find "$cache" -name 'manifest.*' | wc -l) files"
}

for app in $apps; do
  for i in $(seq 1 "$runs"); do
    run_start "$app" "$(mktemp -d)" "out/engine-$app-miss-$i.txt"
  done
  cache="$(mktemp -d)"
  fill_cache "$app" "$cache"
  for i in $(seq 1 $((runs + 1))); do
    run_start "$app" "$cache" "out/engine-$app-hit-$i.txt"
  done
  rm -f "out/engine-$app-hit-1.txt"   # the first start after the fill is a warm-up
done
python3 scripts/ci/font_engine_table.py out | tee out/engine-table.txt
