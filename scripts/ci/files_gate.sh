#!/usr/bin/env bash
# files_gate.sh: the gate of the files / sharing / open-with work on one Ubuntu runner (or the box), every step with
# its REAL exit code.
#
#   scripts/remote.sh run <full sha or ci-wip ref> ubuntu-22.04 'FILES_ONLY=<step>,<step> bash scripts/ci/files_gate.sh' [--codegen] \
#     --artifacts 'api.json
# api.diff'
#
# Steps (FILES_ONLY names them; none named = all of them):
#   tests      the unit tests of the work by name, in azul-core and azul-layout, with the CI's feature list
#   clippy     the CI's clippy job of the three crates, as it runs (-D warnings): the default features, then the feature set the tests compile
#   autofix    api.json through azul-doc: `autofix add` for the new functions, patches until there are none, normalize; the
#              result is api.json (upload it) and api.diff (what it changed); then a SECOND round that must change nothing
#   doc_check  azul-doc check (the double-drop invariant, the guide links) and azul-doc check layout
#   dll_check  codegen of the bindings from the api.json as it stands, cargo check of azul-dll, the srcgate tests
#   jni_check  every framework call of the Android Rust code exists in the SDK's android.jar with that descriptor (javap -s)
#   selftest_check  AzSelfTest against the bindings of this api.json: cargo check (its lib, binary and tests)
#   selftest_tests  the host tests of AzSelfTest, linked against the real library (a debug build of azul-dll)
#   selftest_clippy  clippy -D warnings of AzSelfTest alone (--no-deps)
#   storage    SafDrive (libs/storage/src/saf.rs): its unit tests and the drive census, the CI's clippy line of the storage crates,
#              the adapter over azul's Documents against the bindings
#   contracts  the dll/tests source contracts of the work (they read the Java and Rust sources as text; cargo builds the crate first)
#   python     scripts/test_documents_manifest.py (the filters and the plist generated from the app declarations) and the demo manifest checks
#   preflight  the CI's preflight jobs that need no build: release contracts, public tree, panic surface, the shells' greps, the wasm clock,
#              the workspace's test coverage, the documented paths (docproof)
#   layout_features  azul-layout in every feature set (scripts/check_layout_features.sh) and azul-css / azul-core without std (no_std_check)
#   workspace  the CI's workspace test command of css, core, layout and webrender in full (the gate before a push)
#   doc_tests  the CI's azul-doc tests (release, `--bins`: the e2e ops' classification, the guide link lint, the module map)
#   dll_default_tests  the CI's `cd dll && cargo test` (default features)
# The Android / iOS compile checks (scripts/ci/android_check.sh, scripts/ci/ios_cross_check.sh) are their own runs.
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the
# script is 0 only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${FILES_ONLY:-}"

run() {
  local name="$1"
  shift
  case ",$only," in
    ",,") ;;
    *",$name,"*) ;;
    *) return 0 ;;
  esac
  echo "=== STEP $name: $* ==="
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code ==="
}

features="azul-core/serde-json,azul-core/url,azul-layout/json,azul-layout/e2e-server,azul-layout/updater"

tests() {
  local code=0
  # the tests of this work by name: the module names carry them
  cargo test -p azul-css -p azul-core -p azul-layout --lib --features "$features" --no-fail-fast -- \
    dialogs_mobile share_ open_files open_intent open_inbox documents_ request_registry places_store mime_ files_ops 2>&1 | tee files-tests.txt
  code=${PIPESTATUS[0]}
  # where the share, open-with and documents types go in api.json (the tests of the module map of azul-doc)
  cargo test -p azul-doc --bins -- module_map 2>&1 | tee -a files-tests.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run tests tests

workspace() {
  sudo apt-get update -qq || true
  sudo apt-get install -y fonts-liberation fonts-dejavu-core || true
  AZ_REQUIRE_TEST_FONTS=1 cargo test -p azul-css -p azul-core -p azul-layout -p webrender --lib --tests \
    --features "$features" --no-fail-fast 2>&1 | tee workspace-tests.txt
  local code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh workspace-tests.txt || code=1
  return "$code"
}
run workspace workspace

doc_tests() {
  local code
  # as the CI's "Run azul-doc tests" does: release (the tests generate every binding), the bindings first (the examples lint and the
  # bug-class tests read target/codegen), and the zero-test guard
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo test -r -p azul-doc --bins --no-fail-fast 2>&1 | tee doc-tests.txt
  code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh --strict doc-tests.txt || code=1
  return "$code"
}
run doc_tests doc_tests

# the CI's "Run DLL tests": every test of the dll with its default features
dll_default_tests() {
  local code
  cargo run -r -p azul-doc -- codegen all || return 1
  (cd dll && cargo test 2>&1) | tee dll-default-tests.txt
  code=${PIPESTATUS[0]}
  ./scripts/zero_test_guard.sh dll-default-tests.txt || code=1
  return "$code"
}
run dll_default_tests dll_default_tests

clippy() {
  # The CI's clippy job as it runs (.github/workflows/rust.yml, job clippy): the default features, then the feature set the tests
  # compile, every lint of the three crates an error, the test targets included. Master is green for both: a finding is on a line
  # this work wrote.
  local code=0
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets -- -D warnings 2>&1 | tee clippy.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  cargo clippy -p azul-core -p azul-css -p azul-layout --all-targets --features "$features" -- -D warnings 2>&1 | tee clippy-features.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run clippy clippy

# api.json: `autofix add` stages the functions (a plain `autofix` syncs TYPES only), the patches are applied until the scan finds
# none, and the tree is normalized. The functions are the ones the work added to the API.
api_functions=(
  ShareItem.file
  ShareItem.text
  ShareItem.url
  ShareItem.with_mime
  ShareItem.with_name
  ShareRequest.new
  ShareRequest.file
  ShareRequest.files
  ShareRequest.text
  ShareRequest.url
  ShareRequest.with_item
  ShareRequest.with_title
  ShareRequest.with_anchor
  ShareRequest.with_open_with
  CallbackInfo.share
  CallbackInfo.can_share
  # set_open_handler is not here: its api.json entry takes the callback as `CallbackType`, as set_lifecycle_handler's does (edited by hand)
  CallbackInfo.get_open_request
  CallbackInfo.documents
  FileDialog.open_folder
  FolderPickResult.downcast
  FileDialog.export_bytes
  ExportResult.downcast
  DocumentError.describe
  Documents.places
  Documents.forget
  Documents.stat
  Documents.children
  Documents.read
  Documents.write
  Documents.create_file
  Documents.create_dir
  Documents.rename
  Documents.remove
  Documents.all_files_access
  Documents.request_all_files_access
  Documents.backend_name
  Documents.origin
  Documents.write_back
)
autofix_round() {
  # a critical FFI error does not stop the round: the patches were written anyway ("fix the errors before proceeding with
  # codegen"), so they are applied, the error is printed in full and the exit code of the LAST round carries it
  local out code=0
  out=$(cargo run -r -p azul-doc -- autofix 2>&1) || code=$?
  echo "$out" | grep -E "Types to add|Type modifications|Path fixes|Generated|^  [+~] " | head -40
  if [ "$code" -ne 0 ]; then
    echo "$out" | grep -A 40 "critical FFI safety errors" | head -80
    echo "$out" | tail -8
  fi
  if grep -q "Generated 0 patches" <<< "$out"; then
    return "$code"
  fi
  cargo run -r -p azul-doc -- autofix explain >/dev/null 2>&1
  cargo run -r -p azul-doc -- patch safe target/autofix/patches || return 1
  cargo run -r -p azul-doc -- patch target/autofix/patches || return 1
  return 0
}
autofix() {
  # all the functions in one run; if that fails (one spec the index cannot place), one by one, so the types and the rest still land
  if [ "${#api_functions[@]}" -gt 0 ]; then
    if ! cargo run -r -p azul-doc -- autofix add "${api_functions[@]}"; then
      echo "autofix add of the whole list failed: one function at a time"
      local f
      for f in "${api_functions[@]}"; do
        cargo run -r -p azul-doc -- autofix add "$f" || echo "ADD FAILED: $f"
      done
    fi
    cargo run -r -p azul-doc -- autofix apply || return 1
  fi
  local i
  for i in 1 2 3 4 5 6; do
    autofix_round || return 1
  done
  cargo run -r -p azul-doc -- normalize || return 1
  git diff api.json > api.diff
  echo "api.json: $(git diff --stat api.json | tail -1)"
  cp api.json api.round1.json
  # round 2 on the result: nothing may change
  autofix_round || return 1
  cargo run -r -p azul-doc -- normalize || return 1
  if ! cmp -s api.json api.round1.json; then
    echo "autofix round 2 changed api.json"
    diff api.round1.json api.json | head -40
    return 1
  fi
  echo "autofix round 2 changed nothing"
  return 0
}
run autofix autofix

doc_check() {
  local code=0
  # the examples lint reads target/codegen: the bindings of THIS api.json, not the cache's older ones
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo run -r -p azul-doc -- check || code=1
  cargo run -r -p azul-doc -- check layout || code=1
  return "$code"
}
run doc_check doc_check

dll_check() {
  local code=0
  # the bindings of the api.json as it stands NOW (after the autofix step): azul-dll does not build without them
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo check -p azul-dll || code=1
  cargo test -p azlin-srcgate --no-fail-fast || code=1
  return "$code"
}
run dll_check dll_check

jni_check() {
  # every framework call the Android Rust code makes exists in the SDK with that descriptor (a typo compiles and fails on a phone)
  export ANDROID_HOME="${ANDROID_HOME:-/usr/local/lib/android/sdk}"
  yes | "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" --licenses >/dev/null 2>&1 || true
  # through the helper: it keeps sdkmanager's output, retries, and checks the folder (a download that failed under `>/dev/null` once looked like a pass: run 46914040374)
  . "$(dirname "${BASH_SOURCE[0]}")/sdk_install.sh"
  az_sdk_install "$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager" "platforms;android-34" || return 1
  python3 -I scripts/ci/test_jni_signature_check.py || return 1
  python3 scripts/ci/jni_signature_check.py "$ANDROID_HOME/platforms/android-34/android.jar" \
    dll/src/desktop/extra/share/android.rs dll/src/desktop/extra/open_files/android.rs \
    dll/src/desktop/extra/documents/android.rs dll/src/desktop/extra/file_picker/android.rs
}
run jni_check jni_check

selftest_check() {
  # the self-test app (its files.* rows) against the bindings generated from THIS api.json: does its code compile
  cargo run -r -p azul-doc -- codegen all || return 1
  # `cargo check` links nothing: azul-dll's build script only wants to find a file named like the library, and not in target/debug
  # (it refuses to build the app's link into the folder that holds the library: that would overwrite it)
  local stub
  stub="$(mktemp -d)"
  : > "$stub/libazul.so"
  AZ_LINK_PATH="$stub/libazul.so" cargo check -p azlin-selftest --lib --bins --tests
}
run selftest_check selftest_check

selftest_clippy() {
  # the app's own lints, the dependencies not linted (the apps' rule: clippy -D warnings with --no-deps)
  cargo run -r -p azul-doc -- codegen all || return 1
  local stub
  stub="$(mktemp -d)"
  : > "$stub/libazul.so"
  AZ_LINK_PATH="$stub/libazul.so" cargo clippy -p azlin-selftest --all-targets --no-deps -- -D warnings 2>&1 | tee selftest-clippy.txt
  return "${PIPESTATUS[0]}"
}
run selftest_clippy selftest_clippy

selftest_tests() {
  # the same app's host tests (the bytes its rows write, the lines its handler logs), which link the real library
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo build -p azul-dll --features build-dll || return 1
  local cabi code=0
  cabi="$(mktemp -d)"
  cp target/debug/libazul.so "$cabi/"
  export AZ_LINK_PATH="$cabi"
  export LD_LIBRARY_PATH="$cabi:${LD_LIBRARY_PATH:-}"
  cargo test -p azlin-selftest --lib --no-fail-fast 2>&1 | tee selftest-tests.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run selftest_tests selftest_tests

storage() {
  # SafDrive (a Drive over a granted tree of documents) and its adapter over azul's Documents: the unit tests against a tree in memory,
  # the classification of every shipped Drive (drive_coverage), the CI's third clippy invocation (rustc's warnings are errors in the
  # storage crates, the panic family denied where bytes of others are read), the adapter against the bindings of this api.json
  local code=0
  cargo test -p azlin-storage --lib --no-fail-fast -- saf drive_coverage 2>&1 | tee storage-tests.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  cargo clippy -p azlin-storage -p azlin-compress -p azlin-preflate -p azlin-cloud-kit \
    --features azlin-storage/encryption,azlin-cloud-kit/encryption,azlin-cloud-kit/state-db \
    --all-targets -- -A clippy::all -D warnings 2>&1 | tee storage-clippy.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  cargo run -r -p azul-doc -- codegen all || return 1
  local stub
  stub="$(mktemp -d)"
  : > "$stub/libazul.so"
  AZ_LINK_PATH="$stub/libazul.so" cargo clippy -p azlin-storage --features azul --all-targets --no-deps -- -A clippy::all -D warnings 2>&1 | tee storage-azul-clippy.txt
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run storage storage

contracts() {
  cargo run -r -p azul-doc -- codegen all || return 1
  cargo test -p azul-dll --features build-dll --no-fail-fast \
    --test file_picker_tells_the_truth_contract \
    --test android_share_open_contract \
    --test android_documents_contract \
    --test mobile_assets_contract \
    --test android_picker_contract \
    --test file_picker_export_contract \
    --test android_extras_java_glue_contract \
    --test ios_share_open_contract \
    --test ios_documents_contract \
    --test android_jni_symbols_match_the_java_glue \
    --test android_manifest_contract \
    --test platform_backends_contract \
    --test platform_backends_are_there_on_the_first_tick
}
run contracts contracts

python() {
  local code=0
  python3 -c 'import tomllib' 2>/dev/null || python3 -m pip install --quiet --user tomli==2.2.1 || code=1
  python3 scripts/test_demo_apps.py || code=1
  if [ -f scripts/test_documents_manifest.py ]; then
    python3 scripts/test_documents_manifest.py || code=1
  fi
  python3 scripts/demo_apps.py check || code=1
  # the pure parts of the two emulator / Simulator proofs (the bytes the self-test rows write, the lines the apps log)
  python3 -B -I scripts/ci/test_files_proofs.py || code=1
  return "$code"
}
run python python

preflight() {
  # The CI's preflight jobs that need no build (.github/workflows/rust.yml: content_state_lint, documentation_paths, check_crates):
  # the release contracts, the public tree, the panic surface, the shells' greps, the wasm clock, the workspace's test coverage and
  # the documented paths (docproof, pinned, over the full history)
  local code=0
  python3 -B scripts/preflight_contracts.py || code=1
  python3 -B scripts/test_preflight_contracts.py || code=1
  python3 -B scripts/check_public_tree.py --self-test && python3 -B scripts/check_public_tree.py || code=1
  python3 -B scripts/panic_surface.py || code=1
  ./scripts/workspace_test_coverage.sh || code=1
  bash scripts/check_wasm_instant.sh --self-test && STRICT_WASM_CFG=1 bash scripts/check_wasm_instant.sh || code=1
  local hits
  hits=$(grep -rnE 'set_node_type|image_cache|dirty_text_nodes|cpu_image_callback_results|previous_window_state\s*=[^=]' dll/src/desktop/shell2 --include='*.rs' \
    | grep -v '/common/' | grep -vE '^[^:]*:[0-9]+:\s*//' || true)
  [ -z "$hits" ] || { echo "a backend touches content state or the event-diff baseline:"; echo "$hits"; code=1; }
  hits=$(grep -rnE '\.recv\(\)' dll/src/desktop/shell2 --include='*.rs' | grep -v '/common/' | grep -vE '^[^:]*:[0-9]+:\s*//' \
    | grep -vE 'while let Ok\([^)]*\) = [A-Za-z_][A-Za-z0-9_.]*\.recv\(\)' || true)
  [ -z "$hits" ] || { echo "an unbounded .recv() in a backend:"; echo "$hits"; code=1; }
  # docproof reads the history to tell a deleted path from one that never existed: the checkout is made whole first
  if [ "$(git rev-parse --is-shallow-repository)" = "true" ]; then
    git fetch -q --unshallow origin 2>/dev/null || git fetch -q --depth=100000 origin || true
  fi
  local proof
  proof="$(mktemp -d)"
  git clone -q https://github.com/melbinjp/docproof.git "$proof" && git -C "$proof" checkout -q 8b135f6ca2ce18cd2ea5298fc48111e4b7e21e9e || code=1
  PYTHONPATH="$proof/src" python3 -B -m docproof.cli . 2>&1 | tail -12 || code=1
  [ "${PIPESTATUS[0]}" -eq 0 ] || code=1
  return "$code"
}
run preflight preflight

layout_features() {
  # azul-layout in every feature set a consumer turns on (CI: layout_feature_check), and azul-css / azul-core without std for a target
  # with no std at all (CI: no_std_check)
  local code=0
  bash scripts/check_layout_features.sh || code=1
  rustup target add aarch64-unknown-none || code=1
  cargo check -p azul-css --no-default-features --target aarch64-unknown-none || code=1
  cargo check -p azul-core --no-default-features --target aarch64-unknown-none || code=1
  return "$code"
}
run layout_features layout_features

echo
bad=0
if [ "${#names[@]}" -eq 0 ]; then
  echo "no step ran: FILES_ONLY=$only names none"
  exit 1
fi
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || bad=1
done
exit "$bad"
