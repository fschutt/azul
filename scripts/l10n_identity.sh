#!/usr/bin/env bash
# l10n_identity.sh <base-commit> [out-folder]
#
# The English of the site stays the English of the site, byte for byte. Run it on a runner (it builds
# azul-doc twice):
#
#   scripts/remote.sh run <head> ubuntu-22.04 'scripts/l10n_identity.sh <base>' --artifacts 'l10n-identity/report*.txt'
#
# It builds azul-doc of the base commit and of this checkout, writes the root pages of the site with each
# (`azul-doc marketing`), writes the base twice to see that the build is deterministic, takes the markers out of
# the head (scripts/l10n_identity.py) and compares the two byte for byte. The report names every file that
# differs and the growth of the pages the markers cause. Exit 1 when one differs or the base is not
# deterministic. The root pages are covered here; the whole site (azul-doc deploy) is compared once before the
# release with tools/site_build_cmd.sh.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
base="${1:?usage: l10n_identity.sh <base-commit> [out-folder]}"
out="${2:-$here/l10n-identity}"
mkdir -p "$out"

python3 "$here/scripts/l10n_identity.py" selftest

head_sha="$(git -C "$here" rev-parse HEAD)"
# the runner's checkout is shallow: the base is fetched by name
git -C "$here" cat-file -e "$base^{commit}" 2>/dev/null || git -C "$here" fetch --depth 1 origin "$base"
base_sha="$(git -C "$here" rev-parse "$base^{commit}")"
echo "base $base_sha"
echo "head $head_sha"

tree="$out/base-tree"
if [ ! -d "$tree" ]; then
  git -C "$here" worktree add --detach "$tree" "$base_sha"
fi

# one target folder for both: the crates of the registry are built once
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
build() {
  rm -f "$CARGO_TARGET_DIR/release/azul-doc"
  (cd "$1" && cargo build -r -p azul-doc)
  cp "$CARGO_TARGET_DIR/release/azul-doc" "$2"
}
# Both builds write target/release/azul-doc, and cargo does not write the file again for a build that is already fresh. So the file
# is removed before each build, and the two binaries are compared at the end: they must not be the same.
build "$here" "$out/azul-doc-head"
build "$tree" "$out/azul-doc-base"
if cmp -s "$out/azul-doc-head" "$out/azul-doc-base"; then
  echo "the binary of the head and of the base are the same file: the build of one of them did not run"
  exit 2
fi

# `marketing` reads the files of the checkout it is given, and writes into a folder
site() { # <binary> <checkout> <site-folder>
  mkdir -p "$3"
  "$1" marketing --checkout "$2" --site "$3" > "$3.log" 2>&1 || { tail -30 "$3.log"; echo "marketing failed: $1"; return 1; }
}
site "$out/azul-doc-base" "$tree" "$out/site-base-1"
site "$out/azul-doc-base" "$tree" "$out/site-base-2"
site "$out/azul-doc-head" "$here" "$out/site-head"

status=0
python3 "$here/scripts/l10n_identity.py" same "$out/site-base-1" "$out/site-base-2" "$out/report-determinism.txt" || status=1
if [ "$status" -ne 0 ]; then
  echo "the base is not deterministic: the files named above differ between two runs of the same binary"
fi
python3 "$here/scripts/l10n_identity.py" compare "$out/site-base-1" "$out/site-head" "$out/report.txt" || status=1
exit "$status"
