#!/usr/bin/env bash
# The shipping recipe of the lean iOS library as CI runs it: the shared library with the rlib, then the static library alone.
#   scripts/remote.sh run <ref> macos-15 'bash scripts/size_analysis/run_ios_split.sh' --codegen
set -uo pipefail
TARGET=aarch64-apple-ios
FEATURES="std,logging,link-static,a11y"
rustup target add "$TARGET"
start=$(date +%s)
cargo rustc --profile prod-release --target "$TARGET" -p azul-dll --no-default-features --features "$FEATURES" --lib --crate-type cdylib --crate-type rlib 2>&1 | tail -n 2
echo "[shared] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l target/$TARGET/prod-release/libazul.* 2>&1
start=$(date +%s)
cargo rustc --profile prod-release --target "$TARGET" -p azul-dll --no-default-features --features "$FEATURES" --lib --crate-type staticlib 2>&1 | tail -n 2
echo "[static] exit ${PIPESTATUS[0]} after $(( $(date +%s) - start )) s"
ls -l target/$TARGET/prod-release/libazul.* 2>&1
cp target/$TARGET/prod-release/libazul.a /tmp/libazul.a.shipped && bash scripts/strip_staticlib.sh /tmp/libazul.a.shipped 2>&1 | tail -n 1 && strip -S -x /tmp/libazul.a.shipped
ls -l /tmp/libazul.a.shipped
echo "=== END ==="
