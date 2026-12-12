#!/usr/bin/env bash
# cache_measure.sh [package ...]: what the compile cache of the wrapper does on a real build, on a runner.
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash libs/azci/analysis/cache_measure.sh azul-layout' --artifacts 'target/out/*'
#
# One build of the packages (default azul-core, dev profile, with its dependencies from the registry), each in a fresh target
# folder at its own path:
#   plain    no wrapper: what cargo takes alone
#   cold     the wrapper with an empty cache: every library crate is a miss (the cost of the key and the store)
#   hit      the wrapper with the cache of `cold`, another target path: library crates come from the cache
#   verify   the same, with AZCI_CACHE_VERIFY=1: each hit is compiled once more and compared with what is kept
#   cold2    the wrapper with another empty cache, another target path: do two compiles with the wrapper give the same rlib files?
#   second   a plain build in another folder: do two plain compiles give the same rlib files?
#   hitco2   the cache of `cold`, a second checkout at another path (git archive of the commit), another target path
#   verifyco2 the same with AZCI_CACHE_VERIFY=1
#   again    a plain build at the target path of `plain` after `cargo clean` (two plain compiles at one path)
#   hitsame  the cache of `cold` at the target path of `cold` after `cargo clean`
# Prints CACHE lines: seconds, hits, misses, verify-ok, verify-bad, cache size, and how many rlib files of two builds are
# equal byte for byte.
set -u
PKGS=("$@")
[ ${#PKGS[@]} -eq 0 ] && PKGS=(azul-core)
ARGS=()
for p in "${PKGS[@]}"; do ARGS+=(-p "$p"); done
OUT="$PWD/target/cache-measure"
W="${RUNNER_TEMP:-$HOME}/azci-cachem"
mkdir -p "$OUT" "$W"

cargo build --profile e2e-dll -p azlin-azci --no-default-features 2>&1 | tail -2
AZCI="$PWD/target/e2e-dll/azci"
[ -x "$AZCI" ] || { echo "no $AZCI"; exit 1; }
CACHE="$W/cache"
[ -e "$CACHE" ] && { echo "CACHE refuses: $CACHE exists"; exit 1; }
mkdir -p "$CACHE"
HERE="$PWD"

now() { date +%s.%N; }
span() { awk -v a="$1" -v b="$2" 'BEGIN { printf "%.1f", b - a }'; }
count() { local n; n=$(grep -c "	$1	" "$CACHE/events.log" 2>/dev/null); echo "${n:-0}"; }

# build <name> <target dir> <wrapper: yes|no> [VAR=value ...]: in the folder the script was started in, or in $IN
build() {
  local name=$1 target=$2 wrap=$3; shift 3
  local before_hit before_miss before_ok before_bad t0 t1 code
  before_hit=$(count hit); before_miss=$(count miss); before_ok=$(count verify-ok); before_bad=$(count verify-bad)
  t0=$(now)
  if [ "$wrap" = yes ]; then
    (cd "${IN:-$HERE}" && env CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$target" RUSTC_WRAPPER="$AZCI" AZCI_RUSTC_CACHE=1 AZCI_CACHE_DIR="${USE_CACHE:-$CACHE}" "$@" \
      cargo build --profile dev "${ARGS[@]}" > "$OUT/$name.log" 2>&1)
  else
    (cd "${IN:-$HERE}" && env CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$target" cargo build --profile dev "${ARGS[@]}" > "$OUT/$name.log" 2>&1)
  fi
  code=$?
  t1=$(now)
  echo "CACHE $name exit=$code seconds=$(span "$t0" "$t1") hits=$(( $(count hit) - before_hit )) misses=$(( $(count miss) - before_miss )) verify_ok=$(( $(count verify-ok) - before_ok )) verify_bad=$(( $(count verify-bad) - before_bad )) cache_mb=$(du -sm "$CACHE" | cut -f1) rlibs=$(find "$target" -name '*.rlib' | wc -l)"
}

# compare <folder a> <folder b> <name>: the rlib files of a that are in b with the same path below the folder, equal byte for byte
# or not; the names of those that differ go to rlib-differ-<name>.txt
compare() {
  local a=$1 b=$2 list="$OUT/rlib-differ-$3.txt" same=0 differ=0 missing=0 f rel
  : > "$list"
  while IFS= read -r f; do
    rel=${f#"$a"/}
    if [ ! -f "$b/$rel" ]; then missing=$((missing + 1))
    elif cmp -s "$f" "$b/$rel"; then same=$((same + 1))
    else differ=$((differ + 1)); echo "$rel" >> "$list"
    fi
  done < <(find "$a" -name '*.rlib')
  echo "rlib_equal=$same rlib_differ=$differ rlib_missing=$missing"
}

# fetch the registry once, so no build pays for the download
cargo fetch --locked 2>&1 | tail -1
build plain "$W/t-plain" no
build cold "$W/t-cold" yes
build hit "$W/t-hit" yes
build verify "$W/t-verify" yes AZCI_CACHE_VERIFY=1
mkdir -p "$W/cache2"
USE_CACHE="$W/cache2" build cold2 "$W/t-cold2" yes
build second "$W/t-second" no

echo "CACHE determinism_plain $(compare "$W/t-plain" "$W/t-second" plain-second) (two plain compiles at two target paths)"
echo "CACHE determinism_wrapper $(compare "$W/t-cold" "$W/t-cold2" cold-cold2) (two compiles with the wrapper at two target paths)"
echo "CACHE hit_files $(compare "$W/t-cold" "$W/t-hit" cold-hit) (cold against hit at another target path)"
echo "CACHE verify_files $(compare "$W/t-cold" "$W/t-verify" cold-verify) (cold against verify at another target path)"
find "$W/t-plain" -name '*.rlib' | head -3 | sed 's/^/CACHE example /'
grep -c "	skip	" "$CACHE/events.log" | sed 's/^/CACHE skips /'
cut -f2,5 "$CACHE/events.log" | grep "^skip" | cut -c1-80 | sort | uniq -c | sort -rn | head -8 | sed 's/^/CACHE skipwhy /'

# a second checkout at another path
CO2="$W/checkout2"
mkdir -p "$CO2"
git -C "$HERE" archive HEAD | tar -x -C "$CO2"
IN="$CO2" build hitco2 "$W/t-co2" yes
echo "CACHE checkout2_files $(compare "$W/t-cold" "$W/t-co2" cold-co2) (cold against the hit in a second checkout at $CO2)"
IN="$CO2" build verifyco2 "$W/t-co2v" yes AZCI_CACHE_VERIFY=1
echo "CACHE checkout2_verify_files $(compare "$W/t-cold" "$W/t-co2v" cold-co2v) (cold against verify in the second checkout)"
"$AZCI" cache stats --dir "$CACHE" 2>&1 | sed 's/^/CACHE stats /'
grep -h "^warning: .*AzCI\|^AzCI:" "$OUT"/*.log | sort | uniq -c | sort -rn | head -5 | sed 's/^/CACHE note /'
cp "$CACHE/events.log" "$OUT/events.log" 2>/dev/null

# the same target path twice, as a CI runner has it: keep a copy of the files of the plain build, clean, build again
cp -a "$W/t-plain" "$W/t-plain-copy"
(cd "$HERE" && CARGO_TARGET_DIR="$W/t-plain" cargo clean 2>&1 | tail -1)
build again "$W/t-plain" no
echo "CACHE determinism_same_path $(compare "$W/t-plain-copy" "$W/t-plain" same-path) (two plain compiles at one target path)"
# a build with the cache at the path of the cold build
cp -a "$W/t-cold" "$W/t-cold-copy"
(cd "$HERE" && CARGO_TARGET_DIR="$W/t-cold" cargo clean 2>&1 | tail -1)
build hitsame "$W/t-cold" yes
echo "CACHE hitsame_files $(compare "$W/t-cold-copy" "$W/t-cold" cold-hitsame) (cold against the hit at the same path)"
"$AZCI" cache stats --dir "$CACHE" 2>&1 | sed 's/^/CACHE stats2 /'
cp "$CACHE/events.log" "$OUT/events.log" 2>/dev/null
