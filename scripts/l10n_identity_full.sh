#!/usr/bin/env bash
# l10n_identity_full.sh [out-folder]
#
# The whole site (`azul-doc deploy`) of the base and of this checkout, compared byte for byte after the markers of
# the words are taken out of the head (scripts/l10n_identity.py). Run `scripts/l10n_identity.sh <base>` first: it
# builds both `azul-doc` binaries and the checkout of the base in the same folder.
#
#   scripts/remote.sh run <head> ubuntu-22.04 'scripts/l10n_identity.sh <base>; scripts/l10n_identity_full.sh' \
#     --artifacts 'l10n-identity/report*.txt' --artifacts 'l10n-identity/deploy-*.log'
#
# The pass of the words runs in full mode in this build: a key that no page uses, a key in a file that is no page and a
# page that is offered and has a text that is no key are errors of the head build. The log of the head says which.
# Like the job "Build Website Skeleton" of the workflow, the build has placeholder binaries and no screenshots of the apps.
set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="${1:-$here/l10n-identity}"
tree="$out/base-tree"
[ -x "$out/azul-doc-head" ] && [ -x "$out/azul-doc-base" ] && [ -d "$tree" ] || { echo "run scripts/l10n_identity.sh first"; exit 2; }

placeholders() { # <checkout>
  local d="$1/doc/target/deploy/release/0.2.0"
  mkdir -p "$d" "$1/doc/target/reftest/reftest_img"
  for f in libazul.so libazul.linux.a azul.cpython.so libazul.dylib libazul.macos.a azul.macos.so azul.dll azul.lib azul.dll.lib azul.pyd; do
    : > "$d/$f"
  done
  echo '[]' > "$1/doc/target/reftest/results.json"
  echo '<html><body>Placeholder</body></html>' > "$1/doc/target/reftest/index.html"
}

deploy() { # <binary> <checkout> <name>
  rm -rf "$2/doc/target/deploy" 2>/dev/null
  placeholders "$2"
  (cd "$2" && "$1" deploy > "$out/deploy-$3.log" 2>&1)
  local code=$?
  echo "deploy $3: exit $code"
  tail -5 "$out/deploy-$3.log"
  rm -rf "$out/full-$3"
  mv "$2/doc/target/deploy" "$out/full-$3" 2>/dev/null
  return $code
}

status=0
deploy "$out/azul-doc-base" "$tree" base-1 || status=1
deploy "$out/azul-doc-base" "$tree" base-2 || status=1
deploy "$out/azul-doc-head" "$here" head || status=1
python3 "$here/scripts/l10n_identity.py" same "$out/full-base-1" "$out/full-base-2" "$out/report-full-determinism.txt" || echo "the base site differs between two builds: see report-full-determinism.txt"
python3 "$here/scripts/l10n_identity.py" compare "$out/full-base-1" "$out/full-head" "$out/report-full.txt" || status=1
exit "$status"
