#!/usr/bin/env bash
# dll_contracts.sh: the dll's SOURCE-SCANNING contract tests (the files of dll/tests/ that use nothing but std: they read the shells' sources
# and the Java glue and assert what is written there) compiled one by one with plain rustc and run - seconds, no cargo, no engine, no
# bindings. They are the tests that go red when a shell or the shared window code is restructured (a method that the test names by its text
# moves, a call a backend must make is made by another method now), and they hid in the CI's `cd dll && cargo test` until a run of the whole
# target; run this before a push that touches dll/src/desktop/shell2/ or dll/tests/ (it needs only a Rust toolchain).
#
#   bash scripts/ci/dll_contracts.sh [<test file stem> ...]      all of them, or the named ones (backend_feature_parity)
#
# Exit code 0 only when every test file compiled and passed. The test files that use the azul crates (the headless window tests) need the
# engine and stay with `cd dll && cargo test --no-fail-fast` (scripts/ci/a11y_gate.sh dll_default_tests).
set -uo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/dll-contracts.XXXXXX")"
cd "$root/dll" || exit 2
if [ "$#" -gt 0 ]; then
  files=()
  for stem in "$@"; do files+=("tests/$stem.rs"); done
else
  files=($(grep -L 'azul_dll\|azul_core\|azul_layout\|azul_css\|use azul\|azul::' tests/*.rs))
fi
failed=0
ran=0
for f in "${files[@]}"; do
  name="$(basename "$f" .rs)"
  if ! CARGO_MANIFEST_DIR="$PWD" CARGO_PKG_NAME=azul-dll rustc --edition 2021 --test "$f" -o "$work/$name" >"$work/$name.compile" 2>&1; then
    echo "COMPILE ERROR $name: $(grep -m1 '^error' "$work/$name.compile")"
    failed=$((failed + 1))
    continue
  fi
  ran=$((ran + 1))
  if "$work/$name" >"$work/$name.out" 2>&1; then
    echo "ok    $name: $(grep -m1 '^test result' "$work/$name.out" | sed 's/^test result: ok. //; s/;.*//')"
  else
    echo "FAIL  $name:"
    grep -E "^test .*FAILED|panicked|^[A-Za-z].* no longer|^these " "$work/$name.out" | head -n 12
    failed=$((failed + 1))
  fi
done
# the scratch directory holds only this run's binaries and logs
rm -f "$work"/* && rmdir "$work"
echo "dll contracts: $ran compiled and run, $failed failed"
[ "$ran" -gt 0 ] && [ "$failed" -eq 0 ]
