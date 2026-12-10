#!/usr/bin/env bash
# subset_size_probe.sh: P0 of the subset DLL plan (briefs/subset_dlls_build_2026-12-10.md, report section 3.4). The size of the libazul
# that has no window code (feature `engine`, with the C ABI exported) with and without the storage engine, read from the symbol table
# of an unstripped build. Four builds of azul-dll in the profile of the shipped library (prod-release), one target directory:
#
#   base        engine + cabi_export
#   storage     base + storage                    (what a standalone `sync` library would hold, plus the engine's own part)
#   net         base + http + iroh
#   net-storage base + http + iroh + storage     (the closest slim build that exists today)
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/subset_size_probe.sh' --codegen \
#       --artifacts $'subset-out/*.json\nsubset-out/*.txt'
#
# A build that fails does not stop the ones after it. The last lines are one `STEP <name> <exit>` each, then one `SIZE` line per
# library. The exit code is 0 only when every step passed. The per-crate rows are in subset-out/crates-<name>.json (read them with
# scripts/ci/subset_size_diff.py).
set -uo pipefail
out=subset-out
mkdir -p "$out"
names=()
codes=()
step() {
  local name="$1"
  shift
  echo "=== STEP $name: $*"
  local t0=$SECONDS
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code ($((SECONDS - t0)) s)"
  return 0
}

build() {
  local features="$1"
  CARGO_PROFILE_PROD_RELEASE_STRIP=none cargo build --profile prod-release -p azul-dll --no-default-features --features "$features"
}

measure() {
  local name="$1"
  local lib=target/prod-release/libazul.so
  [ -f "$lib" ] || { echo "no $lib"; return 1; }
  cp "$lib" "$out/libazul-$name-unstripped.so" || return 1
  strip -s -o "$out/libazul-$name.so" "$out/libazul-$name-unstripped.so" || return 1
  echo "SIZE $name stripped $(stat -c %s "$out/libazul-$name.so") unstripped $(stat -c %s "$out/libazul-$name-unstripped.so")"
  size "$out/libazul-$name.so" | tee "$out/size-$name.txt"
  size -A "$out/libazul-$name.so" | sort -k2 -n -r | head -12 | tee -a "$out/size-$name.txt"
  python3 scripts/libazul_size_by_crate.py "$out/libazul-$name-unstripped.so" --top 45 --json "$out/crates-$name.json" | tee "$out/crates-$name.txt"
  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1
  echo "exports: $(nm -D --defined-only "$out/libazul-$name.so" | grep -c ' T Az')"
}

echo "host: $(nproc) cores, $(free -g | awk '/Mem:/ {print $2}') GB"
df -h . | tail -1

diff_pair() {
  python3 scripts/ci/subset_size_diff.py "$out/crates-$1.json" "$out/crates-$2.json" | tee "$out/diff-$1-$2.txt"
  return "${PIPESTATUS[0]}"
}

variant() {
  local name="$1" features="$2"
  step "build-$name" build "$features"
  step "measure-$name" measure "$name"
  df -h . | tail -1
}

variant base "engine,cabi_export"
variant storage "engine,cabi_export,storage"
variant net "engine,cabi_export,http,iroh"
variant net-storage "engine,cabi_export,http,iroh,storage"

for pair in "base storage" "net net-storage" "base net"; do
  set -- $pair
  if [ -f "$out/crates-$1.json" ] && [ -f "$out/crates-$2.json" ]; then
    step "diff-$1-$2" diff_pair "$1" "$2"
  fi
done

echo
overall=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || overall=1
done
for f in "$out"/libazul-*.so; do
  case "$f" in *-unstripped.so) continue ;; esac
  echo "SIZE $(basename "$f") $(stat -c %s "$f")"
done
exit "$overall"
