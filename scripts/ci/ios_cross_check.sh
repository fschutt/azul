#!/usr/bin/env bash
# ios_cross_check.sh: type-check the iOS-only code of azul-dll on a machine WITHOUT Xcode (an ubuntu runner, 1.5 minutes warm).
#
#   scripts/ci/ios_cross_check.sh [features]        default: std,logging,link-static,a11y,map-tiles,pdf
#   AZ_IOS_CHECK_TARGET=aarch64-apple-ios scripts/ci/ios_cross_check.sh      (the device target; default aarch64-apple-ios-sim)
#   AZ_IOS_CHECK_TARGET=aarch64-apple-darwin scripts/ci/ios_cross_check.sh   (the macOS shell and the Apple code both share)
#
# The shell (dll/src/desktop/shell2/ios), the UIKit and AVFoundation parts of dll/src/desktop/extra and everything else behind
# `#[cfg(target_os = "ios")]` compile under `cargo check` without an Apple SDK, because `check` compiles no C and links nothing:
# only the build scripts of the dependencies call a C compiler (cc-rs), and their archives are needed by a link alone. Those
# compilers are replaced by /bin/true. On a Mac the real ones are used and nothing is replaced.
#
# What it finds: type, borrow, cfg and unsafe-lint errors in the iOS code, the failures that cost a macOS runner 15 minutes to reach.
# What it does NOT find: a link error (ld, an unresolved framework symbol), a crash at run time, a symbol newer than the deployment
# target (scripts/ci/ios_symbol_gate.py reads the binary for that), what the Simulator shows.
#
# Needs the generated bindings first: `cargo run -r -p azul-doc codegen all`
# (scripts/remote.sh run <ref> ubuntu-22.04 'scripts/ci/ios_cross_check.sh' --codegen does both).
# The QA variant of the shipped lib adds `debug-server,e2e-scripting,test-hooks` to the features.
set -uo pipefail

target="${AZ_IOS_CHECK_TARGET:-aarch64-apple-ios-sim}"
features="${1:-std,logging,link-static,a11y,map-tiles,pdf}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
. "$here/sdk_install.sh"
cd "$(dirname "$0")/../.."

# (it was `rustup target add ... >/dev/null 2>&1 || true`: a target that did not arrive showed up as a link error much later)
az_rustup_target_add "$target" || { echo "rustup target $target could not be installed (the lines of the tries are above)"; exit 3; }

if [ "$(uname -s)" != "Darwin" ]; then
  # cc-rs reads CC_<target with underscores>, CXX_ and AR_ first
  key="${target//-/_}"
  export "CC_${key}=/bin/true" "CXX_${key}=/bin/true" "AR_${key}=/bin/true"
fi

log="$(mktemp)"
cargo check -p azul-dll --target "$target" --no-default-features --features "$features" >"$log" 2>&1
status=$?

# the errors first, then proof that the iOS files were part of the build (the dependency info of the crate lists every source
# file it compiled: a feature set without the desktop module would leave shell2/ios out and say so)
grep -n "^error" -A14 "$log" | head -300
echo "ios_cross_check: target=$target features=$features"
# the shell of the target: the proof that the Apple files of that target were part of the build
case "$target" in
  *-apple-darwin) shell="shell2/macos/mod.rs" ;;
  *) shell="shell2/ios/mod.rs" ;;
esac
if grep -l "$shell" "${CARGO_TARGET_DIR:-target}/$target/debug/deps/"*.d >/dev/null 2>&1; then
  echo "ios_cross_check: $shell was compiled"
else
  echo "ios_cross_check: $shell was NOT part of this build (needs link-static or the desktop module)"
  [ "$status" -eq 0 ] && status=3
fi
tail -3 "$log"
echo "ios_cross_check: exit status $status"
exit "$status"
