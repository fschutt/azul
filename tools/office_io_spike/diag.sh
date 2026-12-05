#!/usr/bin/env bash
# diag.sh: (1) the samples the scenes open, (2) the place where IronCalc panics on real workbooks, with a backtrace.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash tools/office_io_spike/diag.sh' --artifacts $'office-io-out/*'
set -uo pipefail
ROOT="$PWD"; SPIKE="$ROOT/tools/office_io_spike"; OUT="$ROOT/office-io-out"; WORK="$ROOT/office-io-work"
mkdir -p "$OUT/samples" "$WORK"
export CARGO_TARGET_DIR="$WORK/target"
cd "$SPIKE" || exit 1
echo "=== samples"
cargo build --release --features samples --bin make_samples 2>&1 | tail -5
"$CARGO_TARGET_DIR/release/make_samples" "$OUT/samples"
[ -n "${SAMPLES_ONLY:-}" ] && exit 0
echo "=== ironcalc panics"
cargo build --release --features ironcalc --bin probe 2>&1 | tail -3
cd "$ROOT" || exit 1
bash "$SPIKE/fetch_corpus.sh" "$WORK/corpus" >/dev/null 2>&1
for f in poi__52348.xlsx poi__65016.xlsx poi__DataValidationListTooLong.xlsx poi__60825.xlsx calamine__bool_cell_values.xlsx calamine__whitespace_trim.xlsx; do
  echo "--- $f"
  RUST_BACKTRACE=1 "$CARGO_TARGET_DIR/release/probe" ironcalc_xlsx read "$WORK/corpus/xlsx/$f" 2>&1 | head -25
done
# a debug build has the frames with names
cd "$SPIKE" || exit 1
CARGO_PROFILE_RELEASE_STRIP=false CARGO_PROFILE_RELEASE_DEBUG=1 cargo build --release --features ironcalc --bin probe --target-dir "$WORK/target-dbg" 2>&1 | tail -2
cd "$ROOT" || exit 1
for f in poi__52348.xlsx calamine__bool_cell_values.xlsx poi__60825.xlsx; do
  echo "--- debug build: $f"
  RUST_BACKTRACE=1 "$WORK/target-dbg/release/probe" ironcalc_xlsx read "$WORK/corpus/xlsx/$f" 2>&1 | grep -v '^\s*at /rustc' | head -40
done
