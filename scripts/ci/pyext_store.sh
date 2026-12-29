#!/usr/bin/env bash
# pyext_store.sh: a finished Python extension is taken from the artifacts of an earlier run when every input of the build is the same.
#
#   pyext_store.sh find   hash the inputs, look for an artifact of that name in the earlier runs, unpack it into dist-pyext.
#                         Writes skip=true|false, hash=<32 hex> and store_name=<artifact name> to $GITHUB_OUTPUT.
#   pyext_store.sh pack   copy dist-pyext and the hash of its inputs into dist-pyext-store (the artifact to upload).
#
# Environment: STORE_OS (the matrix os), STORE_RUNNER (the runner that builds), STORE_TARGET (the Rust target or empty), GH_TOKEN,
# GITHUB_REPOSITORY, GITHUB_REF_NAME, GITHUB_OUTPUT. `pack` also reads STORE_HASH.
#
# `find` never fails the job. Any error, an empty answer, a module that is too small or an artifact with another hash
# means skip=false, and the job builds as it did before this script existed.
#
# The hash covers: the runner, the target, the compiler, the build step of build_pyext in rust.yml, this script, the lock file, the
# toolchain pin, the root Cargo.toml and .cargo/config.toml, every tracked file of every crate that azul-dll depends on by path
# (found with `cargo metadata`), and the generated Rust files that dll/build.rs reads. It does not cover the whole generated
# tree: that tree can carry the stamp of api.json, which changes with every release commit.
#
# Only an artifact of a run on master, or on the ref of this run, is taken. The workflow has no pull_request trigger; the rule keeps
# the work of a side branch out of a release.
set -uo pipefail

cmd="${1:-find}"
out="${GITHUB_OUTPUT:-/dev/stdout}"
WF=".github/workflows/rust.yml"
GENERATED="python_api.rs dll_api_internal.rs dll_api_external.rs reexports.rs"
MIN_FILES=1000
MIN_BYTES=1000000

emit() { printf '%s=%s\n' "$1" "$2" >> "$out"; }
if command -v sha256sum >/dev/null 2>&1; then SHA="sha256sum"; else SHA="shasum -a 256"; fi
sha() { $SHA "$@"; }
py() { if command -v python3 >/dev/null 2>&1; then python3 "$@"; elif command -v python >/dev/null 2>&1; then python "$@"; else return 127; fi; }

NAME=""
NAME_EMITTED=0
build() { emit skip false; if [ -n "$NAME" ] && [ "$NAME_EMITTED" = 0 ]; then emit store_name "$NAME"; fi; exit 0; }

case "$cmd" in
  pack)
    [ -n "${STORE_HASH:-}" ] || { echo "no hash: nothing to pack"; exit 0; }
    rm -rf dist-pyext-store && mkdir -p dist-pyext-store || exit 0
    cp -R dist-pyext/. dist-pyext-store/ || exit 0
    printf '%s\n' "$STORE_HASH" > dist-pyext-store/INPUTS
    [ -f inputs-pyext.txt ] && cp inputs-pyext.txt dist-pyext-store/INPUTS.list
    ls -la dist-pyext-store
    exit 0
    ;;
  find) ;;
  *) echo "usage: $0 find|pack" >&2; exit 2 ;;
esac

tmp="$(mktemp -d)" || build
trap 'rm -rf "$tmp"' EXIT

# 1. The crates that azul-dll depends on by path.
cargo metadata --no-deps --format-version 1 > "$tmp/meta.json" || { echo "cargo metadata failed: build"; build; }
py - "$tmp/meta.json" > "$tmp/dirs" <<'PY' || { echo "no closure of path dependencies: build"; build; }
import json, os, sys

meta = json.load(open(sys.argv[1]))
packages = {p["name"]: p for p in meta["packages"]}
root = os.getcwd()
seen, todo = set(), ["azul-dll"]
while todo:
    name = todo.pop()
    if name in seen or name not in packages:
        continue
    seen.add(name)
    for dep in packages[name]["dependencies"]:
        if dep.get("path"):
            todo.append(dep["name"])
if "azul-dll" not in seen:
    sys.exit(1)
for name in sorted(seen):
    rel = os.path.relpath(os.path.dirname(packages[name]["manifest_path"]), root)
    print(rel.replace(os.sep, "/"))
PY
[ "$(wc -l < "$tmp/dirs")" -ge 5 ] || { echo "the closure is too small: build"; build; }
echo "path dependencies of azul-dll: $(tr '\n' ' ' < "$tmp/dirs")"

# 2. The hash.
{
  echo "schema 1"
  echo "os ${STORE_OS:-} runner ${STORE_RUNNER:-} target ${STORE_TARGET:-}"
  rustc -Vv
  echo "incremental ${CARGO_INCREMENTAL:-}"
  env | grep '^CARGO_PROFILE_' | LC_ALL=C sort
  # The build step of build_pyext, from its name to the name of the next step.
  sed -n '/^      - name: Build Python extension$/,/^      - name: Stage the Python extension$/p' "$WF"
  for f in "$0" Cargo.lock rust-toolchain.toml Cargo.toml .cargo/config.toml; do
    if [ -f "$f" ]; then sha "$f"; else echo "absent $f"; fi
  done
  while IFS= read -r d; do
    git ls-files -z -- "$d" | xargs -0 $SHA || echo "FAILED $d"
  done < "$tmp/dirs"
  for g in $GENERATED; do
    if [ -f "target/codegen/$g" ]; then sha "target/codegen/$g"; else echo "absent target/codegen/$g"; fi
  done
} > "$tmp/inputs.txt" 2>"$tmp/inputs.err" || { echo "the inputs could not be listed: build"; cat "$tmp/inputs.err"; build; }
if grep -q '^FAILED ' "$tmp/inputs.txt"; then echo "a crate could not be hashed: build"; build; fi
n_files="$(grep -c '^[0-9a-f]\{64\}  ' "$tmp/inputs.txt")"
[ "$n_files" -ge "$MIN_FILES" ] || { echo "only $n_files files were hashed (at least $MIN_FILES expected): build"; build; }
if ! grep -q '^[0-9a-f]\{64\}  target/codegen/python_api.rs$' "$tmp/inputs.txt"; then echo "the generated python_api.rs is missing: build"; build; fi
if ! grep -q 'Build Python extension' "$tmp/inputs.txt"; then echo "the build step was not found in $WF: build"; build; fi
H="$(sha "$tmp/inputs.txt" | cut -c1-32)"
NAME="azul-pyext-store-${STORE_OS:-x}-${H}"
emit hash "$H"
emit store_name "$NAME"
NAME_EMITTED=1
echo "inputs: $n_files files, hash $H, artifact $NAME"
cp "$tmp/inputs.txt" inputs-pyext.txt 2>/dev/null || true

# 3. The lookup in the earlier runs.
repo="${GITHUB_REPOSITORY:-}"
ref="${GITHUB_REF_NAME:-}"
[ -n "$repo" ] || { echo "no repository: build"; build; }
# Whoever forks this repository and opens a pull request gets runs here too, with a workflow file of his own and a branch that he may call `master`. What such a
# run puts into the store is his. So the branch has to be one of this repository, and the run one of rust.yml that a push started.
found="$(gh api "repos/${repo}/actions/artifacts?name=${NAME}&per_page=20" \
  --jq "[.artifacts[] | select(.expired == false) | select(.workflow_run.repository_id != null and .workflow_run.head_repository_id == .workflow_run.repository_id) | select(.workflow_run.head_branch == \"master\" or .workflow_run.head_branch == \"${ref}\")][0] | select(. != null) | \"\(.id) \(.workflow_run.id) \(.digest)\"")" \
  || { echo "the artifact list could not be read: build"; build; }
read -r id run digest <<< "$found" || true  # drop: read says 1 for an empty line, and the next line looks at that
[ -n "$id" ] && [ -n "$run" ] || { echo "no module of these inputs in the store: build"; build; }
made="$(gh api "repos/${repo}/actions/runs/${run}" --jq '[.path, .event, (.head_repository.id == .repository.id)] | map(tostring) | join(" ")')" \
  || { echo "the run of the module could not be read: build"; build; }
case "$made" in
  ".github/workflows/rust.yml push true" | ".github/workflows/rust.yml workflow_dispatch true" | ".github/workflows/rust.yml schedule true") ;;
  *) echo "the module comes from another workflow or another repository ($made): build"; build ;;
esac
echo "found artifact $id of run $run"
gh api "repos/${repo}/actions/artifacts/${id}/zip" > "$tmp/store.zip" || { echo "the download failed: build"; build; }
[ "$digest" = "sha256:$(sha "$tmp/store.zip" | cut -c1-64)" ] || { echo "the archive is not the one that the run uploaded ($digest): build"; build; }
mkdir -p "$tmp/unz"
py -m zipfile -e "$tmp/store.zip" "$tmp/unz" || { echo "the archive could not be read: build"; build; }
[ "$(cat "$tmp/unz/INPUTS" 2>/dev/null)" = "$H" ] || { echo "the artifact names other inputs: build"; build; }
module=""
for m in azul.so azul.pyd; do [ -f "$tmp/unz/$m" ] && module="$m"; done
[ -n "$module" ] || { echo "the artifact holds no module: build"; build; }
size="$(wc -c < "$tmp/unz/$module" | tr -d ' ')"
[ "$size" -ge "$MIN_BYTES" ] || { echo "the module is $size bytes: build"; build; }
rm -rf dist-pyext && mkdir -p dist-pyext || build
cp "$tmp/unz/$module" "dist-pyext/$module" || build
echo "taken from the store: $module, $size bytes, inputs $H"
emit skip true
exit 0
