#!/usr/bin/env bash
#
# scripts/workspace_test_coverage.sh — no workspace member may join untested.
#
# WHY
# ---
# `cargo test -p a -p b -p c` names its packages. Add a member to `[workspace]
# members` — or a path dependency of one, which cargo makes a member implicitly,
# and that is how the four `webrender*` crates got in — and nothing anywhere
# notices that its tests run in no job. On 2026-08-20 that was 115 real tests
# running nowhere: azul-paint 3, azul-writer 16, webrender 96. (webrender also
# needed an unused `mozangle` dev-dependency removed before its tests could be
# built at all: it is an ANGLE C++ build, referenced from no Rust source here.)
#
# This script makes membership a decision: every member must appear in exactly
# one of the three lists in scripts/workspace_test_members.txt — `tested:` (some
# CI job runs its tests), `no-tests:` (it genuinely has none, and the script
# VERIFIES that claim by counting `#[test]` in its sources) or `kept-back:` (an app
# that people do not get from us: it has to compile, and its tests may be in no job).
# The claim `tested:` is verified too: a command
# that scripts/ci/own_ci.py runs has to name the package (four crates with 411 tests stood there until
# 2026-12-23, and no command had them). `kept-back:` counts only for an app that stands
# under `kept_back` in apps/offered.toml, so that no app that we ship loses its tests this way.
# A new member in no list fails the build. scripts/ci/test_workspace_test_coverage.py breaks each rule once.
#
# USAGE: scripts/workspace_test_coverage.sh
#
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"
LIST="scripts/workspace_test_members.txt"

members="$(cargo metadata --no-deps --format-version 1 \
  | python3 -c 'import json,sys; [print(p["name"], p["manifest_path"]) for p in json.load(sys.stdin)["packages"]]' \
  | sort)"

tested="$(sed -n 's/^tested:[[:space:]]*\([^[:space:]#]*\).*/\1/p' "$LIST" | sort -u)"
notests="$(sed -n 's/^no-tests:[[:space:]]*\([^[:space:]#]*\).*/\1/p' "$LIST" | sort -u)"
keptback="$(sed -n 's/^kept-back:[[:space:]]*\([^[:space:]#]*\).*/\1/p' "$LIST" | sort -u)"

# The folders of the apps under `kept_back` in apps/offered.toml. Read without a TOML library: the Python of the job that runs
# this script has none. scripts/offered.py, a gate of its own, holds the file to the app.toml files.
not_offered="$(python3 - <<'PY'
import pathlib, re, sys
text = re.sub(r"#.*", "", pathlib.Path("apps/offered.toml").read_text(encoding="utf-8"))
kept = re.search(r"^kept_back\s*=\s*\[(.*?)\]", text, re.M | re.S)
if kept is None:
    sys.exit("workspace-test-coverage: apps/offered.toml has no list `kept_back`: this script cannot judge")
kept = set(re.findall(r'"([^"]+)"', kept[1]))
for app in sorted(pathlib.Path("apps").glob("*/app.toml")):
    package = re.search(r'^package\s*=\s*"([^"]+)"', app.read_text(encoding="utf-8"), re.M)
    if package and package[1] in kept:
        print(app.parent.name)
PY
)"

named="$(PYTHONPATH=scripts/ci python3 -c 'import own_ci; print(*sorted({name for unit in own_ci.units() for name in unit.packages}), sep="\n")')"
[ "$(wc -l <<< "$named")" -ge 100 ] || { echo "workspace-test-coverage: own_ci.py names fewer than 100 packages: this script cannot judge" >&2; exit 1; }

fail=0

while read -r name manifest; do
  [ -z "$name" ] && continue
  in_tested=0; in_notests=0; in_keptback=0
  if grep -qx -- "$name" <<< "$tested";  then in_tested=1;  fi
  if grep -qx -- "$name" <<< "$notests"; then in_notests=1; fi
  if grep -qx -- "$name" <<< "$keptback"; then in_keptback=1; fi

  if [ $((in_tested + in_notests + in_keptback)) -gt 1 ]; then
    echo "workspace-test-coverage: '$name' is in MORE THAN ONE list in $LIST" >&2
    fail=1
    continue
  fi

  if [ $((in_tested + in_notests + in_keptback)) -eq 0 ]; then
    echo "workspace-test-coverage: NEW UNTESTED MEMBER — '$name' ($manifest)" >&2
    echo "  It is in no CI test job and in no list of $LIST." >&2
    fail=1
    continue
  fi

  if [ "$in_tested" -eq 1 ] && ! grep -qx -- "$name" <<< "$named"; then
    echo "workspace-test-coverage: '$name' is listed 'tested:' and no command names it" >&2
    echo "  Give it one in .github/workflows/rust.yml or scripts/ci/counted_tests.txt (scripts/ci/own_ci.py list)." >&2
    fail=1
  fi

  if [ "$in_keptback" -eq 1 ]; then
    folder="$(basename "$(dirname "$manifest")")"
    if [[ "$manifest" != */apps/"$folder"/Cargo.toml ]] || ! grep -qx -- "$folder" <<< "$not_offered"; then
      echo "workspace-test-coverage: '$name' is listed 'kept-back:' and is no app under kept_back in apps/offered.toml" >&2
      echo "  What people get from us is tested: move it to 'tested:' and give it a command." >&2
      fail=1
    fi
  fi

  if [ "$in_notests" -eq 1 ]; then
    dir="$(dirname "$manifest")"
    n="$(grep -rl --include='*.rs' -e '#\[test\]' -e '#\[tokio::test\]' "$dir" 2>/dev/null | wc -l | tr -d ' ' || true)"
    if [ "$n" -ne 0 ]; then
      echo "workspace-test-coverage: '$name' is listed 'no-tests:' but $n file(s) under" >&2
      echo "  $dir contain #[test]. Move it to 'tested:' and add it to a CI job." >&2
      fail=1
    fi
  fi
done <<< "$members"

# The reverse direction: a list entry for a package that no longer exists is
# rot, and would hide the next real gap behind a stale name.
for name in $tested $notests $keptback; do
  if ! grep -qE "^$name " <<< "$members"; then
    echo "workspace-test-coverage: '$name' is listed in $LIST but is not a workspace member" >&2
    fail=1
  fi
done

if [ "$fail" -ne 0 ]; then
  cat >&2 <<EOF

workspace-test-coverage: FAIL.

Every workspace member must be accounted for in $LIST:
  tested:    <name>   # <which CI job runs it> — the script looks for its command
  no-tests:  <name>   # <why it has none> — the script verifies the claim
  kept-back: <name>   # <what its tests are> — only an app under kept_back in apps/offered.toml
EOF
  exit 1
fi

echo "workspace-test-coverage: OK — all $(wc -l <<< "$members" | tr -d ' ') workspace members accounted for."
