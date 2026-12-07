#!/usr/bin/env bash
# Two cold builds of the Python extension in a row on one runner: the tree under test, then the base.
# The same machine builds both, so the two sets of numbers compare.
#
#   scripts/remote.sh run <ref> ubuntu-22.04 'bash scripts/compile_time/pyext_pair.sh <base-ref>' \
#       --artifacts 'pair-out/**'
#
# <base-ref> is a commit or branch of origin. PAIR_SKIP_BASE=1 builds the tree under test only. For each tree the script
#   1. generates the bindings (cargo run -r -p azul-doc codegen all),
#   2. counts what the generator wrote (scripts/compile_time/pyapi_stats.py),
#   3. builds the extension cold with scripts/compile_time/measure.sh (time, peak memory, size of the .so),
#   4. imports the .so and counts its classes and members (scripts/compile_time/pyapi_surface.py).
# The tree under test then runs tests/python. Results land in pair-out/<tree>/.
set -uo pipefail

base_ref="${1:?base ref}"
here="$(cd "$(dirname "$0")/../.." && pwd)"
out="$here/pair-out"
mkdir -p "$out"

# The extension build needs more than the 16 GB of a runner: CI gives it 12 GB of swap (rust.yml, build_pyext),
# and without it rustc is killed and the runner goes away. The swap is host-wide, so both builds use it.
if command -v sudo >/dev/null && [ ! -e /mnt/azul-swap ]; then
  sudo fallocate -l 12G /mnt/azul-swap && sudo chmod 600 /mnt/azul-swap && sudo mkswap /mnt/azul-swap >/dev/null \
    && sudo swapon /mnt/azul-swap
  free -m
fi

# One target directory for the generator, so the second tree reuses the compiled dependencies.
export DOC_TARGET="$HOME/doc-target"

measure_tree() {
  local name="$1" root="$2"
  mkdir -p "$out/$name"
  echo "=== $name: generate the bindings ($(git -C "$root" rev-parse --short HEAD))"
  ( cd "$root" && CARGO_TARGET_DIR="$DOC_TARGET" cargo run -r -p azul-doc -- codegen all ) > "$out/$name/codegen.log" 2>&1 \
    || { tail -n 30 "$out/$name/codegen.log"; echo "codegen failed for $name"; return 1; }
  # the tools of the tree under test measure both trees: the base may not have them
  python3 "$here/scripts/compile_time/pyapi_stats.py" "$root/target/codegen/python_api.rs" > "$out/$name/pyapi-stats.txt" 2>&1
  cat "$out/$name/pyapi-stats.txt" | head -n 40
  echo "=== $name: build the extension"
  ( cd "$root" && bash scripts/compile_time/measure.sh pyext "$name" ) > "$out/$name/measure.log" 2>&1
  tail -n 25 "$out/$name/measure.log"
  cp "$root/ct-out/$name/summary.txt" "$root/ct-out/$name/machine.txt" "$root/ct-out/$name/report.txt" "$out/$name/" 2>/dev/null || true
  cp "$root/ct-out/$name/time-v.txt" "$out/$name/" 2>/dev/null || true
  # the most swap the build used, next to the memory measure.sh already reports
  awk '{for(i=1;i<=NF;i++) if($i=="swap" && $(i+1)+0>m) m=$(i+1)+0} END{print "peak swap used: " m " MB"}' \
    "$root/ct-out/$name/resources.txt" 2>/dev/null | tee -a "$out/$name/summary.txt"
  local so="$HOME/ct-work/$name/target/pyext/libazul.so"
  if [ -f "$so" ]; then
    ls -l "$so" | tee "$out/$name/so-size.txt"
    cp "$so" "$out/$name/azul.so"
    # the extension is a test artifact now: its size is what counts, the file itself is not uploaded
    python3 "$here/scripts/compile_time/pyapi_surface.py" "$out/$name/azul.so" > "$out/$name/pyapi-surface.txt" 2>&1 || true
    cat "$out/$name/pyapi-surface.txt"
  else
    echo "no extension was built for $name"
  fi
  # a cold target of this size is not kept
  rm -rf "$HOME/ct-work/$name/target"
}

# the tree under test first, the base second: both cold, same runner
measure_tree new "$here" || true
if [ -f "$out/new/azul.so" ] && [ -d "$here/tests/python" ]; then
  echo "=== tests/python against the new extension"
  ( cd "$here" && mkdir -p "$out/py" && cp "$out/new/azul.so" "$out/py/azul.so" \
    && PYTHONPATH="$out/py" AZ_BACKEND=headless python3 -m unittest discover -s tests/python -v ) > "$out/new/python-tests.txt" 2>&1
  echo "python tests exit $?" | tee -a "$out/new/python-tests.txt"
  tail -n 40 "$out/new/python-tests.txt"
fi

if [ -n "${PAIR_SKIP_BASE:-}" ]; then rm -f "$out"/*/azul.so "$out"/py/azul.so; echo "=== done (base skipped)"; exit 0; fi
git -C "$here" fetch --depth=1 origin "$base_ref" >/dev/null 2>&1 || git -C "$here" fetch origin "$base_ref" >/dev/null 2>&1
base_dir="$HOME/base-tree"
git -C "$here" worktree add --detach "$base_dir" FETCH_HEAD >/dev/null 2>&1 || { echo "cannot check out $base_ref"; exit 0; }
measure_tree base "$base_dir" || true

# the .so files are big: the artifact keeps the numbers only
rm -f "$out"/*/azul.so "$out"/py/azul.so
echo "=== done"
exit 0
