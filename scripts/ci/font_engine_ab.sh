#!/usr/bin/env bash
# font_engine_ab.sh [apps]: three builds of libazul, started one after the other in turns, the profile of each start side by side.
#
# What an app gains from one change, measured so that the runner's drift (the starts of one job get slower one after another: the
# system style discovery took 38 ms in the first start and 125 ms in the fifth) cancels: every round starts each variant once,
# the order of the variants turns round by round (A B C, C B A, A B C ...), MISS (a cache directory of its own) and HIT (the cache
# the variant's own library filled) for each app.
#
#   A  the tree with the walk over the ranges of a face in the lookup of faces for characters a chain cannot draw (faces_covering
#      of text3/cache/font_chains.rs as it was before the binary search)
#   B  the tree as it is
#   C  the tree as it is, with the rust-fontconfig of $RFC_REF (default pr/f-macos-font-assets: the six pull requests of the font
#      scan work) in place of the crates.io release, by a [patch.crates-io] entry in this job's checkout (never committed)
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/font_engine_ab.sh' --codegen --artifacts 'out/ab-*'
#   HEAVY=0: the runner's own few fonts (default 1: the Noto, FreeFont, DejaVu and Liberation fonts, about 1900 files)
#   AB_ROUNDS=6, RFC_REF=<branch>, AB_VARIANTS="A B C" (a subset, in that spelling)
set +e
apps="$(echo "${1:-AzDrive,AzWidgets}" | tr ',' ' ')"
rounds="${AB_ROUNDS:-6}"
variants="${AB_VARIANTS:-A B C}"
rfc_ref="${RFC_REF:-pr/f-macos-font-assets}"
base="${RUNNER_TEMP:-/tmp}/ab"
mkdir -p out "$base"

if [ "${HEAVY:-1}" = 1 ] && sudo -n true 2>/dev/null; then
  sudo apt-get install -y -qq fonts-noto-core fonts-noto-extra fonts-noto-cjk fonts-noto-color-emoji fonts-noto-ui-core \
    fonts-freefont-ttf fonts-dejavu-core fonts-liberation > /dev/null 2>&1
fi
echo "=== machine: $(uname -a), cores $(nproc), $(grep -m1 'model name' /proc/cpuinfo)"
echo "=== font files: $(find /usr/share/fonts /usr/local/share/fonts ~/.fonts ~/.local/share/fonts -type f 2>/dev/null | wc -l)"
echo "=== commit $(git rev-parse --short HEAD), apps: $apps, variants: $variants, rounds: $rounds"

chains=layout/src/text3/cache/font_chains.rs

build_lib() {   # build_lib <label>: libazul.so of the tree as it is, into $base/<label>
  cargo build --release -p azul-dll --features build-dll > "out/ab-build-lib-$1.log" 2>&1 \
    || { tail -30 "out/ab-build-lib-$1.log"; echo "the library $1 did not build"; exit 3; }
  mkdir -p "$base/$1"
  cp target/release/libazul.so "$base/$1/"
  echo "=== built $1: $(ls -la "$base/$1/libazul.so" | awk '{print $5}') bytes"
}

for v in $variants; do
  case "$v" in
    A)
      python3 -c '
import sys
path = sys.argv[1]
text = open(path, encoding="utf-8").read()
old = "rust_fontconfig::fallback::covers(&fm.unicode_ranges, cp)"
new = "fm.unicode_ranges.iter().any(|r| cp >= r.start && cp <= r.end)"
assert text.count(old) == 1, "the binary search is not in " + path
open(path, "w", encoding="utf-8").write(text.replace(old, new))
' "$chains" || { echo "variant A was not made"; exit 3; }
      build_lib A
      git checkout -- "$chains"
      ;;
    B)
      build_lib B
      ;;
    C)
      rev="$(git ls-remote https://github.com/fschutt/rust-fontconfig "$rfc_ref" "refs/heads/$rfc_ref" | head -1 | cut -c1-40)"
      [ -n "$rev" ] || rev="$rfc_ref"
      sed -i "s|^azul-layout = { path = \"layout\" }\$|&\nrust-fontconfig = { git = \"https://github.com/fschutt/rust-fontconfig\", rev = \"$rev\" }|" Cargo.toml
      grep -q "^rust-fontconfig = { git" Cargo.toml || { echo "the [patch.crates-io] entry was not added"; exit 3; }
      cargo update -p rust-fontconfig 2>&1 | tail -3
      echo "=== C: rust-fontconfig of $rfc_ref ($rev)"
      build_lib C
      ;;
  esac
done

first="$(echo "$variants" | awk '{print $1}')"
for app in $apps; do
  AZ_LINK_PATH="$base/$first" cargo build --release -p "$(python3 scripts/demo_apps.py cargo-package "$app")" > "out/ab-build-$app.log" 2>&1 \
    || { tail -30 "out/ab-build-$app.log"; echo "$app did not build"; exit 3; }
done

command -v xvfb-run >/dev/null 2>&1 || { sudo -n true 2>/dev/null && sudo apt-get install -y -qq xvfb xauth libegl1 libgl1 libgl1-mesa-dri libxkbcommon-x11-0 >/dev/null 2>&1; }
command -v xvfb-run >/dev/null 2>&1 || { echo "no xvfb-run on this machine"; exit 3; }

run_start() {   # run_start <variant> <app> <cache dir> <output file>
  LD_LIBRARY_PATH="$base/$1" XDG_CACHE_HOME="$3" AZ_STARTUP=1 AZ_PROFILE=cpu AZ_EXIT_SUCCESS_AFTER_FRAME_RENDER=1 \
    timeout 120 xvfb-run -a -s "-screen 0 1280x800x24" "$PWD/target/release/$2" > "$4" 2>&1
}

# the cache is filled by a start that stays until the manifest is written (a start that does not wait for the scan ends first)
fill_cache() {   # fill_cache <variant> <app> <cache dir>
  ( LD_LIBRARY_PATH="$base/$1" XDG_CACHE_HOME="$3" xvfb-run -a -s "-screen 0 1280x800x24" "$PWD/target/release/$2" > /dev/null 2>&1 & )
  for _ in $(seq 1 150); do [ -n "$(find "$3" -name manifest.key 2>/dev/null | head -1)" ] && break; sleep 0.3; done
  pkill -f "$PWD/target/release/$2" 2>/dev/null
  sleep 1
  echo "cache filled for $1 / $2: $(find "$3" -name 'manifest.*' | wc -l) files, $(find "$3" -name 'manifest.bin' -exec stat -c %s {} + 2>/dev/null) bytes"
}

for v in $variants; do
  mkdir -p "out/ab-$v"
  for app in $apps; do
    mkdir -p "$base/cache-$v-$app"
    fill_cache "$v" "$app" "$base/cache-$v-$app"
    # a warm-up start of each, not kept
    run_start "$v" "$app" "$base/cache-$v-$app" /dev/null
  done
done

for r in $(seq 1 "$rounds"); do
  if [ $((r % 2)) = 1 ]; then order="$variants"; else order="$(echo "$variants" | tr ' ' '\n' | tac | tr '\n' ' ')"; fi
  echo "=== round $r: $order"
  for v in $order; do
    for app in $apps; do
      run_start "$v" "$app" "$(mktemp -d)" "out/ab-$v/engine-$app-miss-$r.txt"
      run_start "$v" "$app" "$base/cache-$v-$app" "out/ab-$v/engine-$app-hit-$r.txt"
    done
  done
done

python3 scripts/ci/font_engine_ab_table.py out $variants | tee out/ab-table.txt
