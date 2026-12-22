#!/usr/bin/env bash
# The nightly run of our own machines: the counted tests of storage and sync (scripts/ci/counted_tests.txt) and the whole sync catalogue
# (scripts/sync_catalogue.py). GitHub's runners are not used, so this is where they run without anybody starting them.
#
#   scripts/ci/nightly.sh WORK [REF]     fetch REF (master) into WORK/src and run its own copy of this script
#
# In a crontab, with a copy of this file outside of WORK:
#   30 1 * * *  bash /home/USER/nightly.sh /home/USER/warm/nightly >> /home/USER/nightly.txt 2>&1
#
# WORK is a folder of this script alone. A WORK/src that it did not make itself is never touched: the run is red.
# WORK/out/DAY-COMMIT has the logs and results.txt; its last line, and the one of WORK/last.txt, is `VERDICT ok SHA ...` or `VERDICT red ...`.
# From its start to its end a run says `VERDICT red, started DAY and not finished` there, so a night that hung is not taken for the one before.
# A part that could not run is red: nothing is left out in silence. Needs Rust as rust-toolchain says, git, python3 and 45 GB of free disk
# (NIGHTLY_FREE_GB). AZUL_DOC may name a finished azul-doc program for the generated bindings; without it one is built. LIBAZUL_SH may name a
# program that prints the folder of a finished libazul with the test hooks for a source folder; without it one is built. JOBS: cargo -j.
# CASES: how many cases of the catalogue run side by side (4: each is an AzDrive of its own, and a crowded host makes cases too slow).
set -uo pipefail

if [ "${1:-}" != --run ]; then
  WORK=${1:?usage: nightly.sh WORK [REF]}; REF=${2:-master}
  [ ! -e "$WORK" ] || [ -e "$WORK/nightly-made-this" ] || { echo "nightly: $WORK is there and is not a folder of this script; nothing was touched"; exit 1; }
  mkdir -p "$WORK/out" && : > "$WORK/nightly-made-this" || exit 1
  # beside the folder: the clean-up of our hosts leaves a slot alone whose lock is held
  exec 9> "${WORK%/}.lock"
  flock -n 9 || { echo "nightly: a run is still going in $WORK"; exit 1; }
  echo "VERDICT red, started $(date -u +%FT%TZ) and not finished" > "$WORK/last.txt" || exit 1
  if [ ! -d "$WORK/src/.git" ]; then
    git clone -q --filter=blob:none --no-checkout https://github.com/fschutt/azul "$WORK/src" 9>&- || { echo "VERDICT red clone" | tee "$WORK/last.txt"; exit 1; }
  fi
  if ! { git -C "$WORK/src" fetch -q --depth 1 origin "$REF" && git -C "$WORK/src" checkout -q -f --detach FETCH_HEAD; } 9>&-; then
    echo "VERDICT red checkout of $REF" | tee "$WORK/last.txt"; exit 1
  fi
  # the script of the commit runs, not this copy of it
  bash "$WORK/src/scripts/ci/nightly.sh" --run "$WORK" 9>&-
  exit $?
fi

WORK=${2:?}; SRC=$WORK/src; cd "$SRC" || exit 1
SHA=$(git rev-parse HEAD) || exit 1
OUT=$WORK/out/$(date -u +%Y%m%d-%H%M)-${SHA:0:10}; mkdir -p "$OUT" "$WORK/link" || exit 1
BAD=0
result() { # NAME CODE TEXT
  local word=ok; [ "$2" = 0 ] || { word=RED; BAD=1; }
  echo "RESULT | $1 | $word | $3" | tee -a "$OUT/results.txt"
}
finish() {
  local word=ok; [ "$BAD" = 0 ] || word=red
  echo "VERDICT $word $SHA $OUT" | tee -a "$OUT/results.txt" | tee "$WORK/last.txt"
  exit "$BAD"
}
echo "nightly $SHA $(date -u +%FT%TZ)" | tee "$OUT/results.txt"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export CARGO_TARGET_DIR=$WORK/target AZ_CODEGEN_DIR=$WORK/codegen AZ_LINK_PATH=$WORK/link CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_TERM_COLOR=never LC_ALL=C.UTF-8
J=${JOBS:-4}; NEED=${NIGHTLY_FREE_GB:-45}
FREE=$(df --output=avail -BG "$WORK" | tail -1 | tr -dc 0-9)
[ "${FREE:-0}" -ge "$NEED" ] || { result disk 1 "$FREE GB free, $NEED are needed"; finish; }

# the library, with the test hooks: without them the catalogue would use the keychain of the user
if [ -n "${AZUL_DOC:-}" ]; then nice -n 19 "$AZUL_DOC" codegen all --out "$AZ_CODEGEN_DIR"; else nice -n 19 cargo run --locked -r -j "$J" -p azul-doc -- codegen all --out "$AZ_CODEGEN_DIR"; fi > "$OUT/codegen.txt" 2>&1 < /dev/null
result codegen $? "$OUT/codegen.txt"
# a library of the night before must not stand in for one that does not build
[ ! -f "$WORK/link/libazul.so" ] || mv -f "$WORK/link/libazul.so" "$WORK/link/libazul.before"
if [ -n "${LIBAZUL_SH:-}" ]; then
  FOUND=$(bash "$LIBAZUL_SH" "$SRC" 2> "$OUT/libazul.txt" < /dev/null); code=$?
else
  FOUND=$CARGO_TARGET_DIR/e2e-dll
  nice -n 19 cargo build --locked -j "$J" --profile e2e-dll -p azul-dll --features build-dll,test-hooks > "$OUT/libazul.txt" 2>&1 < /dev/null; code=$?
fi
[ $code != 0 ] || { cp "$FOUND/libazul.so" "$WORK/link/libazul.so"; code=$?; }
result libazul $code "$OUT/libazul.txt"

nice -n 19 python3 scripts/ci/counted_tests.py --jobs "$J" --out "$OUT/counted" > "$OUT/counted.txt" 2>&1 < /dev/null
result "storage and sync tests" $? "$(tail -n 1 "$OUT/counted.txt")"
cat "$OUT/counted.txt"

if [ -f scripts/sync_catalogue.py ]; then
  nice -n 19 python3 scripts/sync_catalogue.py --check --lib "$WORK/link" --build-jobs "$J" --jobs "${CASES:-4}" --out "$OUT/catalogue" > "$OUT/catalogue.txt" 2>&1 < /dev/null
  result "sync catalogue" $? "$(tail -n 1 "$OUT/catalogue.txt")"
  # the listed cases that are not green any more, or that nobody has any more
  grep -E '^(LOST|GONE) ' "$OUT/catalogue.txt" | tee -a "$OUT/results.txt"
else
  result "sync catalogue" 1 "NOT RUN: this commit has no scripts/sync_catalogue.py"
fi
finish
