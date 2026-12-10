#!/usr/bin/env bash
# clippy_dll.sh: the lint of azul-dll: `cargo clippy -p azul-dll -- -D warnings`, with the generated bindings in place.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/clippy_dll.sh' --codegen
#
# The last line is `=== STEP clippy_dll: exit <code>`, and the code is the one of the cargo call.
# When the call fails, a second pass lists every finding once more, counted by crate, file and lint, and prints the text of
# the findings that are not in generated code (target/codegen), so one run shows all of them and not only the first crate
# that stops the build.
set -uo pipefail

out=target/clippy-dll
mkdir -p "$out"

cargo clippy -p azul-dll -- -D warnings >"$out/gate.txt" 2>&1
code=$?
echo "errors: $(grep -c '^error' "$out/gate.txt")  warnings: $(grep -c '^warning' "$out/gate.txt")"
tail -n 40 "$out/gate.txt"
echo "=== STEP clippy_dll: exit $code"

if [ "$code" -ne 0 ]; then
  # the same lint again without `-D warnings`, as JSON, so that the whole tree of crates is read
  cargo clean -p azul-dll >/dev/null 2>&1
  cargo clippy -p azul-dll --message-format=json >"$out/all.json" 2>"$out/all.err"
  echo "=== STEP clippy_dll_all: exit $?"
  echo "--- findings by crate, file and lint"
  jq -r 'select(.reason == "compiler-message")
    | .package_id as $p
    | .message
    | select(.level == "warning" or .level == "error")
    | ((.spans | map(select(.is_primary)) | .[0].file_name) // "-") as $f
    | [($p | sub("^.*[/#]"; "")),
       (if ($f | test("target/codegen")) then "GENERATED " + ($f | split("/") | .[-1]) else $f end),
       (.code.code // .message)]
    | @tsv' "$out/all.json" | sort | uniq -c | sort -rn | head -n 120
  echo "--- findings that are not in generated code"
  jq -r 'select(.reason == "compiler-message")
    | .package_id as $p
    | .message
    | select(.level == "warning" or .level == "error")
    | ((.spans | map(select(.is_primary)) | .[0].file_name) // "-") as $f
    | select(($f | test("target/codegen")) | not)
    | ($p | sub("^.*[/#]"; "")) + "\n" + (.rendered // .message)' "$out/all.json" | head -n 400
  echo "--- findings in generated reexports.rs"
  jq -r 'select(.reason == "compiler-message")
    | .message
    | select(.level == "warning" or .level == "error")
    | select(((.spans | map(select(.is_primary)) | .[0].file_name) // "") | test("reexports.rs"))
    | .rendered' "$out/all.json" | head -n 60
fi
exit "$code"
