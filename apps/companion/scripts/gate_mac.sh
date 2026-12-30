#!/usr/bin/env bash
# The companion's gate on a macOS runner (scripts/remote.sh run <sha> macos-15 'bash apps/companion/scripts/gate_mac.sh' --codegen
# --artifacts 'target/azul-lib/*'): libazul built with the shipped feature set, the two programs built (the phone's own app and the
# simulator, release), then the app and the link crate checked and tested, the transport tests over the real iroh engine and the wiring
# example run. A step that fails does not stop the others: what failed is said at the end and the exit status is not zero.
# target/azul-lib/ is uploaded: the library, the three generated files a local build needs (the two .rs files, and inputs.json, by which
# dll/build.rs sees that they were made from the api.json of the checkout) and the two programs. Set AZ_LINK_PATH and AZ_CODEGEN_DIR to that
# folder for a build, and DYLD_LIBRARY_PATH to run the programs. The steps below build with the same folder, so a missing file fails here.
set -uo pipefail
failed=""
step() {
  local name="$1"
  shift
  echo "=== step: $name"
  if "$@"; then echo "=== ok: $name"; else echo "=== FAILED: $name"; failed="$failed [$name]"; fi
}
cargo build -r -p azul-dll --features build-dll || { echo "=== FAILED: libazul"; exit 1; }
mkdir -p target/azul-lib
cp target/release/libazul.dylib target/azul-lib/
cp target/codegen/dll_api_external.rs target/codegen/reexports.rs target/codegen/inputs.json target/azul-lib/
export AZ_LINK_PATH="$PWD/target/azul-lib"
export AZ_CODEGEN_DIR="$PWD/target/azul-lib"
export DYLD_LIBRARY_PATH="$PWD/target/azul-lib"
step "build the programs" cargo build -r -p azlin-companion --bin AzCompanion --bin companion_sim
cp target/release/AzCompanion target/release/companion_sim target/azul-lib/ 2>/dev/null || true
step "check the app" cargo check -p azlin-companion --all-targets
# clippy over the two crates: only what it says about their own files counts (the engine's crates are the CI clippy job's business)
clippy_own() {
  local out code
  out="$(mktemp)"
  cargo clippy "$@" > "$out" 2>&1
  code=$?
  grep -E -B3 -A10 -e '--> examples/azul-(companion|review-link)/' "$out" | head -300
  if grep -q -E -e '--> examples/azul-(companion|review-link)/' "$out"; then return 1; fi
  if [ "$code" -ne 0 ]; then tail -40 "$out"; fi
  return "$code"
}
step "clippy (app)" clippy_own -p azlin-companion --all-targets
step "clippy (link crate with the engine adapter)" clippy_own -p azlin-review-link --all-targets --features link-dynamic
step "app tests" cargo test -p azlin-companion --lib
step "link tests" cargo test -p azlin-review-link --lib
step "transport tests (real iroh engine)" cargo test -p azlin-review-link --lib --features link-dynamic
step "wiring example" cargo run -p azlin-review-link --example host_wiring
if [ -n "$failed" ]; then
  echo "=== gate failed:$failed"
  exit 1
fi
echo "=== gate ok"
