#!/usr/bin/env bash
# Which crates the compile cache will not keep because their files hold a path of this machine, which place it is, in which
# file, and the bytes around it. A cold build of the packages named (default azul-layout), the wrapper on, an empty cache.
#   bash libs/azci/analysis/place_probe.sh [package ...]   (after a build of AzCI at target/e2e-dll/azci)
set -u
PKGS=("$@")
[ ${#PKGS[@]} -eq 0 ] && PKGS=(azul-layout)
ARGS=()
for p in "${PKGS[@]}"; do ARGS+=(-p "$p"); done
W="${RUNNER_TEMP:-$HOME}/azci-place"
AZCI="$PWD/target/e2e-dll/azci"
mkdir -p "$W/cache"
env CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$W/target" RUSTC_WRAPPER="$AZCI" AZCI_RUSTC_CACHE=1 AZCI_CACHE_DIR="$W/cache" \
  cargo build --profile dev "${ARGS[@]}" > "$W/build.log" 2>&1
echo "PLACE build exit=$? checkout=$PWD target=$W/target cargo_home=${CARGO_HOME:-$HOME/.cargo}"
grep -c "	skip	" "$W/cache/events.log" | sed 's/^/PLACE skips /'
grep "hold a path" "$W/cache/events.log" | cut -f3,5 | sed 's/^/PLACE /'
