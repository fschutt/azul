#!/usr/bin/env bash
# What cargo changes in Cargo.lock for the manifests of this commit: run it on a runner, no hand edit of the lock.
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/size_analysis/lock_diff.sh' --artifacts $'size-out-lock/*'
set -uo pipefail
OUT=size-out-lock
mkdir -p "$OUT"
cargo metadata --format-version 1 > /dev/null 2> "$OUT/metadata.err"
tail -n 5 "$OUT/metadata.err"
git diff -- Cargo.lock > "$OUT/Cargo.lock.diff"
git diff --stat -- Cargo.lock
wc -l "$OUT/Cargo.lock.diff"
cp Cargo.lock "$OUT/Cargo.lock"
