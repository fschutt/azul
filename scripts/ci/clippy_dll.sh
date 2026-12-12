#!/usr/bin/env bash
# clippy_dll.sh: the lint of azul-dll, with the generated bindings in place.
#
#   bash scripts/ci/clippy_dll.sh [gate|list|style] [external]
#
#   gate      (default) `cargo clippy -p azul-dll --no-deps`, default features. Exit 1 if there is a finding in the generated
#             files (target/codegen) or in the build scripts. The hand-written code of azul-dll is not judged: its
#             findings are listed and left alone. The result is the line `=== STEP clippy_dll: exit <code>`.
#   list      the same run; every finding, once, sorted by kind, file and lint (clippy_summary.py)
#   style     as list, with the style groups the generated modules allow forced back on (`--force-warn clippy::pedantic
#             clippy::nursery`): the lints that the allow in dll/src/lib.rs hides, with their counts
#   external  as the second word: the feature set of the external bindings (`cabi_external`, what `link-dynamic` builds)
#             instead of the default features, e.g. `gate external`
#
# The generated files need `azul-doc codegen all` first (scripts/remote.sh run <ref> <runner> '<command>' --codegen).
# `--no-deps` is clippy's own switch for "the given crate only". The dependencies are lint targets of their own: the
# clippy job of rust.yml lints azul-core, azul-css and azul-layout.
# RUSTFLAGS may carry `-D warnings` on a runner; the run is read without it, so the findings are counted and not stopped at.
set -uo pipefail

out=target/clippy-dll
mkdir -p "$out"
mode="${1:-gate}"
set_name="${2:-default}"

features=()
style=()
case "$mode" in
  gate | list) ;;
  style) style=(-- --force-warn clippy::pedantic --force-warn clippy::nursery) ;;
  *) echo "usage: clippy_dll.sh [gate|list|style] [external]" >&2; exit 2 ;;
esac
case "$set_name" in
  default) ;;
  external) features=(--no-default-features --features cabi_external,rust_api) ;;
  *) echo "usage: clippy_dll.sh [gate|list|style] [external]" >&2; exit 2 ;;
esac
name="$mode-$set_name"

env -u RUSTFLAGS cargo clippy -p azul-dll --no-deps ${features[@]+"${features[@]}"} --message-format=json ${style[@]+"${style[@]}"} >"$out/$name.json" 2>"$out/$name.err"
cargo_exit=$?
echo "=== STEP clippy_dll_cargo: exit $cargo_exit"
if [ "$cargo_exit" -ne 0 ]; then
  # deny-level lints of the hand-written code end cargo with 101; the first lines say whether it is only that
  grep -E '^(error|warning: unused)' "$out/$name.err" | sort | uniq -c | sort -rn | head -n 12
fi

if [ "$mode" = gate ]; then
  python3 scripts/ci/clippy_summary.py "$out/$name.json" azul-dll --gate --cargo-exit "$cargo_exit"
  code=$?
  echo "=== STEP clippy_dll: exit $code"
  exit "$code"
fi

python3 scripts/ci/clippy_summary.py "$out/$name.json" azul-dll
exit 0
