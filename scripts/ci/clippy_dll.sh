#!/usr/bin/env bash
# clippy_dll.sh: the lint of azul-dll, with the generated bindings in place.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/clippy_dll.sh' --codegen
#
# Two calls, and the exit code of each is its STEP line:
#   clippy_dll       cargo clippy -p azul-dll --no-deps -- -D warnings   the crate itself: the gate
#   clippy_dll_deps  cargo clippy -p azul-dll -- -D warnings             the same with the crates it depends on
# `--no-deps` is clippy's own switch for "the given crate only". The dependencies are lint targets of their own: the
# clippy job of rust.yml lints azul-core, azul-css and azul-layout.
# A call that fails is run once more without `-D warnings`, as JSON, and every finding is listed, counted by crate, file
# and lint. The text of the findings that are not in generated code (target/codegen) follows. So one run shows all of them
# and not only the first crate that stops the build.
set -uo pipefail

out=target/clippy-dll
mkdir -p "$out"

# the findings of one JSON file: by crate, file and lint; then the text of those outside generated code
list() {
  local json="$1"
  echo "--- findings by crate, file and lint"
  jq -r 'select(.reason == "compiler-message")
    | .package_id as $p
    | .message
    | select(.level == "warning" or .level == "error")
    | ((.spans | map(select(.is_primary)) | .[0].file_name) // "-") as $f
    | [($p | sub("^.*[/#]"; "")),
       (if ($f | test("target/codegen")) then "GENERATED " + ($f | split("/") | .[-1]) else $f end),
       (.code.code // .message)]
    | @tsv' "$json" | sort | uniq -c | sort -rn | head -n 150
  echo "--- findings of azul-dll that are not in generated code"
  jq -r 'select(.reason == "compiler-message")
    | .package_id as $p
    | select($p | test("azul-dll"))
    | .message
    | select(.level == "warning" or .level == "error")
    | ((.spans | map(select(.is_primary)) | .[0].file_name) // "-") as $f
    | select(($f | test("target/codegen")) | not)
    | .rendered // .message' "$json" | head -n 300
  echo "--- findings in generated reexports.rs"
  jq -r 'select(.reason == "compiler-message")
    | .message
    | select(.level == "warning" or .level == "error")
    | select(((.spans | map(select(.is_primary)) | .[0].file_name) // "") | test("reexports.rs"))
    | .rendered' "$json" | head -n 60
}

# one call: its exit code is the STEP line; a failure is listed (RUSTFLAGS may carry `-D warnings`, the list is without)
run() {
  local name="$1"
  shift
  cargo clippy "$@" -- -D warnings >"$out/$name.txt" 2>&1
  local code=$?
  echo "errors: $(grep -c '^error' "$out/$name.txt")  warnings: $(grep -c '^warning' "$out/$name.txt")"
  tail -n 25 "$out/$name.txt"
  echo "=== STEP $name: exit $code"
  if [ "$code" -ne 0 ]; then
    cargo clean -p azul-dll >/dev/null 2>&1
    env -u RUSTFLAGS cargo clippy "$@" --message-format=json >"$out/$name.json" 2>"$out/$name.err"
    echo "=== STEP ${name}_list: exit $?"
    list "$out/$name.json"
  fi
  return "$code"
}

run clippy_dll -p azul-dll --no-deps
gate=$?
run clippy_dll_deps -p azul-dll
exit "$gate"
