#!/usr/bin/env bash
# Measurement only (ci-wip/test-timing): slow tests and the opt-level of dependencies, one invocation for many crates.
# Run it with: scripts/remote.sh run ci-wip/test-timing ubuntu-22.04 'bash scripts/tt/run3.sh' --artifacts $'tt-out/*'
set -u
mkdir -p tt-out
T0=$(date +%s)
mark() { echo "TT-MARK $(( $(date +%s) - T0 )) s: $*" | tee -a tt-out/marks.txt; }
export CARGO_PROFILE_DEV_DEBUG=line-tables-only
export CARGO_PROFILE_TEST_DEBUG=line-tables-only
keep_timing() { cp "$CARGO_TARGET_DIR/cargo-timings/cargo-timing.html" "tt-out/timing-$1.html" 2>/dev/null || echo "no timing file for $1"; }

drop_dir() { du -sh "$1" 2>/dev/null | tee -a tt-out/sizes.txt; rm -rf "$1"; }
sudo apt-get install -y fonts-liberation fonts-dejavu-core >/dev/null 2>&1 || true

# lib_times <name> <crate> <extra cargo args>...: build the lib tests, run the binary with a time per test
lib_times() {
  local name="$1" crate="$2"; shift 2
  local root="$PWD"
  mark "$name build start"
  cargo test -p "$crate" --lib --no-run --timings "$@" 2>&1 | tee "tt-out/$name-build.log" | tail -2
  keep_timing "$name"
  mark "$name build done"
  local exe dir
  exe=$(grep -E "^\s+Executable unittests" "tt-out/$name-build.log" | head -1 | sed -E 's/.*\((.*)\)$/\1/')
  dir=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys;print(next(p["manifest_path"] for p in json.load(sys.stdin)["packages"] if p["name"]==sys.argv[1]))' "$crate" | xargs dirname)
  ( cd "$dir" && RUSTC_BOOTSTRAP=1 timeout 700 "$root/$exe" -Zunstable-options --report-time > "$root/tt-out/$name-times.log" 2>&1 )
  tail -2 "tt-out/$name-times.log"
  mark "$name run done"
}

# 0. split-debuginfo, azul-css alone, a cold target dir each (line-tables-only as in CI)
for sd in off unpacked packed; do
  export CARGO_TARGET_DIR="$PWD/target-sd-$sd"
  export CARGO_PROFILE_DEV_SPLIT_DEBUGINFO=$sd CARGO_PROFILE_TEST_SPLIT_DEBUGINFO=$sd
  mark "split-debuginfo=$sd start"
  cargo test -p azul-css --lib --tests --no-run --timings 2>&1 | tee "tt-out/sd-$sd.log" | tail -2
  keep_timing "sd-$sd"
  mark "split-debuginfo=$sd done"
done
unset CARGO_PROFILE_DEV_SPLIT_DEBUGINFO CARGO_PROFILE_TEST_SPLIT_DEBUGINFO
du -sh target-sd-* | tee tt-out/sizes-sd.txt
for d in target-sd-off target-sd-unpacked target-sd-packed; do rm -rf "$d"; done

# 1. azul-core at opt-level 1 (the baseline, a cold build and the per-test times at opt-level 0, is run 1)
export CARGO_TARGET_DIR="$PWD/target-core-o1"
lib_times core-o1 azul-core --config 'profile.dev.package.azul-core.opt-level=1'
drop_dir target-core-o1

# 2. azul-crypto: the dependencies as they are and at opt-level 3
export CARGO_TARGET_DIR="$PWD/target-crypto-a"
lib_times crypto-a azul-crypto
drop_dir target-crypto-a
export CARGO_TARGET_DIR="$PWD/target-crypto-o3"
lib_times crypto-o3 azul-crypto --config 'profile.dev.package."*".opt-level=3'
drop_dir target-crypto-o3

# 3. the crates of the example-app job that need no libazul: one invocation each, as CI runs them, then one for all
SEQ=(
  "-p azul-pay --features fake-providers" "-p azul-pay-methods" "-p azul-pay-sandbox" "-p azul-search" "-p azul-search-index"
  "-p azul-contacts-core" "-p azul-mail-core" "-p azul-directory" "-p azlin-groupkeys" "-p azul-crypto" "-p azul-storage-sdk"
  "-p azul-appkit-config" "-p azul-workspace-core" "-p azul-localai" "-p azul-workspace-testbeds" "-p azul-password-core"
  "-p azul-routing --features http" "-p azul-fonts-calmet"
)
export CARGO_TARGET_DIR="$PWD/target-seq"
mark "sequential start"
for args in "${SEQ[@]}"; do
  s=$(date +%s)
  cargo test $args --no-run 2>&1 | tail -1 | sed "s|^|[$args] |" | tee -a tt-out/seq.log
done
mark "sequential done"
export CARGO_TARGET_DIR="$PWD/target-uni"
mark "one invocation start"
cargo test --no-run --timings \
  -p azul-pay -p azul-pay-methods -p azul-pay-sandbox -p azul-search -p azul-search-index -p azul-contacts-core -p azul-mail-core \
  -p azul-directory -p azlin-groupkeys -p azul-crypto -p azul-storage-sdk -p azul-appkit-config -p azul-workspace-core -p azul-localai \
  -p azul-workspace-testbeds -p azul-password-core -p azul-routing -p azul-fonts-calmet \
  --features azul-pay/fake-providers,azul-routing/http 2>&1 | tee tt-out/uni-build.log | tail -2
keep_timing uni
mark "one invocation done"
du -sh target-seq target-uni | tee -a tt-out/sizes.txt
for d in target-seq target-uni; do rm -rf "$d"; done

# 4. azcloud-kit, the slowest lib of the azlin job in CI (435 s): dependencies at opt-level 3
export CARGO_TARGET_DIR="$PWD/target-kit-o3"
lib_times kit-o3 azcloud-kit --features encryption,state-db --config 'profile.dev.package."*".opt-level=3'
drop_dir target-kit-o3

# 5. the e2e scenarios on the dev profile (debug assertions on), the engine crates at opt-level 1.
# CI, opt-level 0: one test, 7,533 scenarios, 1431 s run after 137 s of compile (the same files take 131 s in the release azul-doc).
export CARGO_TARGET_DIR="$PWD/target-e2e-o1"
mark "e2e o1 build start"
E2E_CFG=(--config 'profile.dev.package.azul-layout.opt-level=1' --config 'profile.dev.package.azul-core.opt-level=1' --config 'profile.dev.package.azul-css.opt-level=1')
cargo test -p azul-layout --test e2e_json --features e2e-json --no-run --timings "${E2E_CFG[@]}" 2>&1 | tee tt-out/e2e-o1-build.log | tail -2
keep_timing e2e-o1
mark "e2e o1 build done"
timeout 1500 cargo test -p azul-layout --test e2e_json --features e2e-json "${E2E_CFG[@]}" 2>&1 | tee tt-out/e2e-o1-run.log | tail -8
mark "e2e o1 run done"
drop_dir target-e2e-o1
mark "all done"
