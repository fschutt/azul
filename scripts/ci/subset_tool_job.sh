#!/usr/bin/env bash
# subset_tool_job.sh: the subset tooling of the subset DLL plan (briefs/subset_dlls_build_2026-12-10.md, P1 and P2) on one Ubuntu runner,
# every step with its REAL exit code. No library is built: this is azul-doc only.
#
#   scripts/remote.sh run <full sha> ubuntu-22.04 'bash scripts/ci/subset_tool_job.sh' --artifacts $'subset-out/*.txt\nsubset-out/**/*'
#
# Steps (SUBSET_ONLY names them, comma separated; none named = all of them):
#   tests     the tests of the subset tool (the filter, `codegen --subset`, the lists of api.json): those with `subset` in their name,
#             or every test of azul-doc with SUBSET_FULL=1
#   cli       `azul-doc subset list | check --all | print sync ...`
#   codegen   `azul-doc codegen --subset sync --out subset-out/codegen`, then the C header through the C compiler
# A step that fails does not stop the ones after it; the last lines are one `STEP <name> <exit>` each, and the exit code of the script is 0
# only when every step that ran passed.
set -uo pipefail
names=()
codes=()
only="${SUBSET_ONLY:-}"
out=subset-out
mkdir -p "$out"

run() {
  local name="$1"
  shift
  case ",$only," in
    ",,") ;;
    *",$name,"*) ;;
    *) return 0 ;;
  esac
  echo "=== STEP $name: $*"
  local t0=$SECONDS
  "$@"
  local code=$?
  names+=("$name")
  codes+=("$code")
  echo "=== STEP $name: exit $code ($((SECONDS - t0)) s)"
}

tests() {
  # The tests of the subset tool only (minutes). SUBSET_FULL=1 runs the whole azul-doc suite (about 45 minutes): once, before a landing.
  local filter=subset
  [ "${SUBSET_FULL:-}" = 1 ] && filter=
  cargo test -p azul-doc --bins --no-fail-fast ${filter:+"$filter"} 2>&1 | tee "$out/tests.txt"
  return "${PIPESTATUS[0]}"
}
run tests tests

cli() {
  local rc=0
  doc=(cargo run -q -p azul-doc --)
  "${doc[@]}" subset list 2>&1 | tee "$out/list.txt"
  [ "${PIPESTATUS[0]}" -eq 0 ] || rc=1
  "${doc[@]}" subset check --all 2>&1 | tee "$out/check.txt"
  [ "${PIPESTATUS[0]}" -eq 0 ] || rc=1
  "${doc[@]}" subset print sync 2>&1 | tee "$out/print.txt"
  [ "${PIPESTATUS[0]}" -eq 0 ] || rc=1
  "${doc[@]}" subset print sync --types > "$out/types.txt" 2>&1 || rc=1
  "${doc[@]}" subset print sync --functions > "$out/functions.txt" 2>&1 || rc=1
  "${doc[@]}" subset print sync --json > "$out/sync.json" 2>&1 || rc=1
  wc -l "$out/types.txt" "$out/functions.txt"
  # a name that is not a subset must fail
  if "${doc[@]}" subset check nonesuch > "$out/check-nonesuch.txt" 2>&1; then
    echo "subset check nonesuch should have failed"
    rc=1
  fi
  return "$rc"
}
run cli cli

codegen() {
  local rc=0
  cargo run -q -p azul-doc -- codegen --subset sync --out "$out/codegen" 2>&1 | tee "$out/codegen.txt"
  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1
  ls -l "$out/codegen/subsets/sync" | tee "$out/codegen-files.txt"
  printf '#include "azlin_sync.h"\nint main(void) { return 0; }\n' > "$out/codegen/subsets/sync/use_it.c"
  cc -fsyntax-only -std=c11 -I "$out/codegen/subsets/sync" "$out/codegen/subsets/sync/use_it.c" || rc=1
  # the Rust files must at least parse (they are compiled in the thin crate of the subset, a later step)
  if command -v rustfmt > /dev/null; then
    for f in dll_api_internal.rs dll_api_external.rs azlin_sync.rs python_api.rs; do
      if rustfmt --edition 2021 --emit stdout "$out/codegen/subsets/sync/$f" > /dev/null 2> "$out/rustfmt-$f.txt"; then
        echo "rustfmt parses $f"
      else
        echo "rustfmt does not parse $f"
        head -20 "$out/rustfmt-$f.txt"
        rc=1
      fi
    done
  fi
  return "$rc"
}
run codegen codegen

echo
overall=0
for i in "${!names[@]}"; do
  echo "STEP ${names[$i]} ${codes[$i]}"
  [ "${codes[$i]}" -eq 0 ] || overall=1
done
exit "$overall"
