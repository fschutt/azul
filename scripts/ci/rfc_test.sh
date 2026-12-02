#!/usr/bin/env bash
# rfc_test.sh <rust-fontconfig ref>: the tests of rust-fontconfig at a ref, and a type check for the targets that read files in other ways
# (Windows: positioned reads through `seek_read`; wasm: no clock; Android and iOS: the platforms of the scan).
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash scripts/ci/rfc_test.sh feat/scan-stats'
#   Several refs in one job, the build of the dependencies kept between them (RFC_TARGET: a target directory of its own):
#   scripts/remote.sh run <sha> ubuntu-22.04 'export RFC_TARGET=$RUNNER_TEMP/rfc-target; for r in pr/a-scan-stats pr/b-sparse-reads; do bash scripts/ci/rfc_test.sh $r; done'
set +e
ref="${1:?a rust-fontconfig ref}"
dir="${RUNNER_TEMP:-/tmp}/rfc-test"
rm -rf "$dir"
git clone -q --branch "$ref" https://github.com/fschutt/rust-fontconfig "$dir" || { echo "cannot clone $ref"; exit 3; }
cd "$dir" || exit 3
export CARGO_TARGET_DIR="${RFC_TARGET:-$dir/target}"
echo "=== rust-fontconfig at $(git rev-parse --short HEAD) ($ref)"
status=0
echo "##### cargo test (cache, async-registry, parsing)"
cargo test --features "cache async-registry parsing" 2>&1 | grep -E "^test .*(FAILED|failed)|test result|^error|panicked|warning: unused" | head -60
[ "${PIPESTATUS[0]}" = 0 ] || status=1
echo "##### cargo test, default features"
cargo test 2>&1 | grep -E "^test .*(FAILED|failed)|test result|^error|panicked" | head -30
[ "${PIPESTATUS[0]}" = 0 ] || status=1
for target in x86_64-pc-windows-gnu wasm32-unknown-unknown aarch64-linux-android aarch64-apple-ios; do
  rustup target add "$target" > /dev/null 2>&1
  echo "##### cargo check --target $target"
  features="async-registry cache"
  [ "$target" = wasm32-unknown-unknown ] && features="parsing"
  cargo check --target "$target" --features "$features" 2>&1 | grep -E "^error|^warning: unused|Finished|could not compile" | head -12
  [ "${PIPESTATUS[0]}" = 0 ] || status=1
done
echo "=== exit $status"
exit "$status"
