#!/usr/bin/env bash
# clippy_dll.sh: the lint of azul-dll, with the generated bindings in place.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/ci/clippy_dll.sh [list|gate|both]' --codegen
#
#   list  every finding, once: `cargo clippy -p azul-dll --no-deps` as JSON, read by clippy_summary.py
#   gate  `cargo clippy -p azul-dll --no-deps -- -D warnings`; its exit code is the line `=== STEP clippy_dll: exit <code>`
#   both  list, then gate (the default)
# `--no-deps` is clippy's own switch for "the given crate only". The dependencies are lint targets of their own: the
# clippy job of rust.yml lints azul-core, azul-css and azul-layout.
set -uo pipefail

out=target/clippy-dll
mkdir -p "$out"
mode="${1:-both}"

if [ "$mode" = list ] || [ "$mode" = both ]; then
  # RUSTFLAGS may carry `-D warnings` on a runner; the list is read without it
  env -u RUSTFLAGS cargo clippy -p azul-dll --no-deps --message-format=json >"$out/all.json" 2>"$out/all.err"
  echo "=== STEP clippy_dll_list: exit $?"
  python3 scripts/ci/clippy_summary.py "$out/all.json" azul-dll
fi

code=0
if [ "$mode" = gate ] || [ "$mode" = both ]; then
  cargo clippy -p azul-dll --no-deps -- -D warnings >"$out/gate.txt" 2>&1
  code=$?
  echo "errors: $(grep -c '^error' "$out/gate.txt")  warnings: $(grep -c '^warning' "$out/gate.txt")"
  tail -n 25 "$out/gate.txt"
  echo "=== STEP clippy_dll: exit $code"
fi
exit "$code"
