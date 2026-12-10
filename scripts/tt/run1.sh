#!/usr/bin/env bash
# Measurement only (ci-wip/test-timing): the test-binary structure of azul-css + azul-core, the linker, the debug level, nextest.
# Run it with: scripts/remote.sh run ci-wip/test-timing ubuntu-22.04 'bash scripts/tt/run1.sh' --artifacts $'tt-out/*'
set -u
mkdir -p tt-out
T0=$(date +%s)
mark() { echo "TT-MARK $(( $(date +%s) - T0 )) s: $*" | tee -a tt-out/marks.txt; }
{
  echo "== machine"; nproc; free -m | head -2; df -h . | tail -1
  echo "== rust"; rustc -vV
  echo "== ld"; ld --version | head -1; gcc --version | head -1
  echo "== env"; env | grep -E '^(CARGO|RUST)' | sort
} > tt-out/machine.txt 2>&1
cat tt-out/machine.txt

FEATURES=""
CMD="cargo test -p azul-css -p azul-core --lib --tests"
export CARGO_PROFILE_DEV_DEBUG=line-tables-only
export CARGO_PROFILE_TEST_DEBUG=line-tables-only

keep_timing() { # <name>
  cp "$CARGO_TARGET_DIR/cargo-timings/cargo-timing.html" "tt-out/timing-$1.html" 2>/dev/null || echo "no timing file for $1"
}

# A: the test targets as they are (CI's debug level, rustc's default linker)
export CARGO_TARGET_DIR="$PWD/target-a"
mark "A build start"
$CMD --no-run --timings 2>&1 | tee tt-out/a-build.log | tail -5
mark "A build done"; keep_timing a
# which linker: the link command line of one tiny test
cargo rustc -p azul-css --test test_at_rules -- --print link-args 2>&1 | tr ' ' '\n' | grep -E 'fuse-ld|lld|^-B|gcc-ld' | sort -u | head -5 > tt-out/linker.txt
cat tt-out/linker.txt
mark "A noop"; $CMD --no-run 2>&1 | tail -1
mark "A cargo test run"
$CMD --no-fail-fast 2>&1 | tee tt-out/a-run.log | grep -E '^test result|Running|FAILED|failed' | tail -3
mark "A cargo test run done"
mark "A nextest install"
curl -LsSf https://get.nexte.st/latest/linux | tar zxf - -C "${CARGO_HOME:-$HOME/.cargo}/bin" && cargo nextest --version
mark "A nextest run"
cargo nextest run -p azul-css -p azul-core --lib --tests --no-fail-fast 2>&1 | tee tt-out/a-nextest.log | tail -6
mark "A nextest run done"

# B: the same crates with the plain files folded into one binary each
python3 scripts/tt/fold.py css core 2>&1 | tee tt-out/fold.log
mark "B build start"
$CMD --no-run --timings 2>&1 | tee tt-out/b-build.log | tail -5
mark "B build done"; keep_timing b
mark "B cargo test run"
$CMD --no-fail-fast 2>&1 | tee tt-out/b-run.log | grep -E '^test result|FAILED|failed' | tail -3
mark "B cargo test run done"
cargo nextest run -p azul-css -p azul-core --lib --tests --no-fail-fast 2>&1 | tee tt-out/b-nextest.log | tail -6
mark "B nextest run done"
git checkout -- css core && git clean -fdq css core

# C: the linker and the debug level, azul-css alone, a cold target dir each
variant() { # <name> <debug> <rustflags> <wrapper>
  export CARGO_TARGET_DIR="$PWD/target-$1"
  export CARGO_PROFILE_DEV_DEBUG=$2 CARGO_PROFILE_TEST_DEBUG=$2
  mark "C $1 start (debug=$2 flags='$3' wrapper='$4')"
  RUSTFLAGS="$3" $4 cargo test -p azul-css --lib --tests --no-run --timings 2>&1 | tee "tt-out/c-$1.log" | tail -2
  mark "C $1 done"; keep_timing "c-$1"
}
variant d0 0 "" ""
variant d1 line-tables-only "" ""
variant d2 2 "" ""
variant bfd line-tables-only "-Clink-arg=-fuse-ld=bfd" ""
sudo apt-get install -y mold >/dev/null 2>&1; mold --version
variant mold line-tables-only "" "mold -run"
du -sh target-a target-d0 target-d1 target-d2 2>/dev/null | tee tt-out/sizes.txt
mark "all done"
