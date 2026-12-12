#!/usr/bin/env bash
# grit-check.sh: how far is grit from building for WASIX? Applies our patches and the port
# (grit-patches/port/port.py), runs `cargo check` and sorts the errors, so that one run shows
# what is left. It writes azci-out/grit/wasix-port.patch: the port as a diff, to keep.
#   scripts/remote.sh run <branch> ubuntu-24.04 'bash libs/azci-tools/experiments/grit-check.sh' \
#       --artifacts $'azci-out/grit/*.patch\nazci-out/grit/*.log'
# GRIT_REPO, GRIT_REV, GRIT_PACKAGE and GRIT_BIN pick the version as in grit-wasix.sh.
set -uo pipefail
REPO="$PWD"
GRIT_REPO="${GRIT_REPO:-https://github.com/gitbutlerapp/grit}"
GRIT_REV="${GRIT_REV:-119389db}"
GRIT_PACKAGE="${GRIT_PACKAGE:-grit-git}"
GRIT_BIN="${GRIT_BIN:-grit-git}"
OUT="$REPO/azci-out/grit"
S="${RUNNER_TEMP:-$HOME}/azci-grit-check"
mkdir -p "$OUT" "$S"
. "$REPO/libs/azci-tools/experiments/wasix-rust.sh"
export WASMER_RUN=""
wx_setup "$S" >/dev/null 2>&1 || exit 1
export CARGO_BUILD_JOBS=4 CARGO_TARGET_DIR="$REPO/target/grit-check"

git clone -q --filter=blob:none "$GRIT_REPO" "$S/src" && git -C "$S/src" checkout -q "$GRIT_REV" || exit 1
for p in "$REPO/libs/azci-tools/grit-patches/${GRIT_REV:0:8}"/*.patch; do
  [ -e "$p" ] || continue
  GIT_CEILING_DIRECTORIES="$S" git -C "$S/src" apply "$p" && echo "applied $(basename "$p")"
done
git -C "$S/src" add -A # what the patches did is the base of the port
python3 "$REPO/libs/azci-tools/grit-patches/port/port.py" "$S/src"
git -C "$S/src" add -N grit-lib/src/wasix_compat.rs
GIT_CEILING_DIRECTORIES="" git -C "$S/src" diff >"$OUT/wasix-port.patch" # only the port, to apply after the patches
echo "the port: $(grep -c '^[-+][^-+]' "$OUT/wasix-port.patch") changed lines in $(grep -c '^diff --git' "$OUT/wasix-port.patch") files"

WX_VERB=check wx_plain "$S/src" --keep-going -p "$GRIT_PACKAGE" --bin "$GRIT_BIN" --no-default-features >"$OUT/check.log" 2>&1
echo "cargo check: exit $?"
echo "--- errors by kind"
grep -E '^error(\[E[0-9]+\])?:' "$OUT/check.log" | sed -E 's/`[^`]*`/`_`/g' | sort | uniq -c | sort -rn | head -n 30
echo "--- the first errors in full"
grep -E '^error' -A9 "$OUT/check.log" | grep -v '^--$' | head -n 140 | cut -c1-200
echo "--- files with errors"
grep -hE '^ +--> ' "$OUT/check.log" | sed -E 's/^ +--> //; s/:[0-9]+:[0-9]+$//' | sort | uniq -c | sort -rn | head -n 25
