#!/usr/bin/env bash
# store-folder.sh: the tool store as a folder, written from azci-out and read back with azci. For a machine that has no connection to the store.
#   store-publish.sh folder       prepare (ingest.sh, the files of the runs, the join), then this script
#   store-publish.sh make-folder  this script, when azci-out is there
#   scripts/remote.sh run <ref> ubuntu-24.04 'ARTIFACT_RUN="<x86 run> <Arm run>" INGEST_RUNS="<x86 engine run> <Arm engine run>" bash libs/azci-tools/experiments/store-publish.sh folder' --lineage azci --artifacts $'azci-store/index.json\nazci-store/blobs/*\nazci-bin/*'
# The steps:
#   1. azci is built from this checkout (cargo build --release -p azlin-azci --no-default-features). It is the writer (azci tool pack, which upload.py asks for the
#      packed objects) and the reader of the check below: one crate version, as in a store.
#   2. upload.py --folder azci-store azci-out writes azci-store/index.json and azci-store/blobs/sha384-<hex>: the objects of the dry run, packed as
#      store-encoding.json says, the re-key rules of store-rekey.json applied by the join.
#   3. store-folder-check.py reads the folder back with azci and says how long the reader took for each tool.
# The azci that was built is kept as azci-bin/azci-<machine>-linux: the reader and writer of the folder, for a machine that has no azci yet.
# No secret and no store address is used: the script stops when it sees AZCI_TURSO_URL or AZCI_TURSO_TOKEN. Nothing is uploaded anywhere.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
FOLDER="${FOLDER:-azci-store}"
[ -z "${AZCI_TURSO_URL:-}${AZCI_TURSO_TOKEN:-}" ] || { echo "the folder store is made without the secrets of the store: AZCI_TURSO_URL or AZCI_TURSO_TOKEN is set" >&2; exit 3; }
cd "$REPO" || exit 1
[ -f azci-out/ingest.json ] || { echo "azci-out/ingest.json is missing: run the step prepare first" >&2; exit 1; }
START=$SECONDS
echo "=================== 1. azci of this checkout $(git rev-parse HEAD 2>/dev/null)"
cargo build --release -p azlin-azci --no-default-features > azci-build.log 2>&1
echo "azci build: cargo exit $? after $((SECONDS - START)) s"
AZ="$(find "${CARGO_TARGET_DIR:-$REPO/target}" -path '*release/azci' -type f -perm -u+x 2>/dev/null | head -n 1)"
[ -x "${AZ:-}" ] || { grep -a -m5 '^error' azci-build.log | cut -c1-200; echo "RESULT | folder | FAILED | no azci binary" ; exit 1; }
echo "RESULT | azci | $("$AZ" --version 2>&1 | head -n 1) | $(stat -c %s "$AZ") bytes"
mkdir -p azci-bin
cp "$AZ" "azci-bin/azci-$(uname -m)-linux"
echo "RESULT | azci | azci-bin/azci-$(uname -m)-linux, sha256 $(sha256sum "$AZ" | cut -d' ' -f1), a headless build for a machine of this kind and this glibc ($(ldd --version | head -n 1))"
echo "=================== 2. the folder $FOLDER (upload.py --folder, the policy store-encoding.json, the writer $AZ)"
T0=$SECONDS
AZCI_PACK="$AZ" python3 libs/azci-tools/upload.py --folder "$FOLDER" azci-out
rc=$?
echo "upload.py exit $rc after $((SECONDS - T0)) s"
[ "$rc" -eq 0 ] || { echo "RESULT | folder | FAILED | upload.py --folder"; exit 1; }
echo "RESULT | folder | $(ls "$FOLDER/blobs" | wc -l) blobs, $(du -sb "$FOLDER" | cut -f1) bytes in $FOLDER"
echo "=================== 3. the folder read back with azci"
python3 -I libs/azci-tools/experiments/store-folder-check.py "$AZ" "$FOLDER"
rc=$?
echo "RESULT | folder | read back: exit $rc | the whole script $((SECONDS - START)) s"
exit "$rc"
