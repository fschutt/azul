#!/usr/bin/env bash
# store-publish.sh <dry-run|migrate|upload|recompress>: the steps of the tool store, on a runner. The default is dry-run.
#   dry-run     what would go into the store: plain size, stored size, encoding and digest of each object, and the totals. Sends nothing, contacts no
#               store; the first and the last line of the output say that nothing is uploaded before the owner's go (question T2).
#   migrate     upload.py --migrate: the tables and columns of this version (needs the secrets AZCI_TURSO_URL and AZCI_TURSO_TOKEN)
#   upload      ingest.sh, the artifacts, then upload.py: sends the tools that passed their smoke test and the artifacts
#   recompress  upload.py --recompress: packs the rows that are stored as they are, as store-encoding.json says
# migrate, upload and recompress write to the store: they refuse to run unless GO="the owner said go (T2)" is set.
#   scripts/remote.sh run <branch> ubuntu-24.04 'ARTIFACT_RUN=<run of artifact-llvm.sh> bash libs/azci-tools/experiments/store-publish.sh dry-run' --lineage azci-exp
# 1. ingest.sh builds or fetches every tool of tools.json that is available (one smoke test each; a tool that fails is not listed). It runs foreign code:
#    it runs without the secrets of the store.
# 2. the artifacts of the run ARTIFACT_RUN (artifact-llvm.sh: azci-out/artifacts/ and artifacts.json) are copied next to them,
# 3. upload.py reads azci-out.
set -uo pipefail
MODE="${1:-dry-run}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO" || exit 1
case "$MODE" in
  dry-run) ;;
  migrate | upload | recompress)
    [ "${GO:-}" = "the owner said go (T2)" ] || { echo "Nothing was done: $MODE writes to the store and needs GO=\"the owner said go (T2)\"."; exit 3; } ;;
  *) echo "usage: store-publish.sh dry-run|migrate|upload|recompress" >&2; exit 2 ;;
esac
echo "checked out: $(git rev-parse HEAD); mode $MODE"
sudo apt-get install -y -qq zstd >/dev/null 2>&1
if [ "$MODE" = dry-run ] || [ "$MODE" = upload ]; then
  env -u AZCI_TURSO_URL -u AZCI_TURSO_TOKEN bash libs/azci-tools/ingest.sh > azci-ingest.log 2>&1
  echo "ingest.sh exit $?"; tail -n 5 azci-ingest.log | cut -c1-200
  if [ -n "${ARTIFACT_RUN:-}" ]; then
    mkdir -p azci-out/from-artifact-run
    gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D azci-out/from-artifact-run >/dev/null 2>&1 || echo "no artifacts of run $ARTIFACT_RUN"
    list="$(find azci-out/from-artifact-run -name artifacts.json | head -n 1)"
    if [ -n "$list" ]; then
      mkdir -p azci-out/artifacts
      cp "$(dirname "$list")"/artifacts/* azci-out/artifacts/ 2>/dev/null
      cp "$list" azci-out/artifacts.json
      echo "artifacts of run $ARTIFACT_RUN: $(ls azci-out/artifacts | wc -l) files"
    fi
  fi
fi
case "$MODE" in
  dry-run) env -u AZCI_TURSO_URL -u AZCI_TURSO_TOKEN python3 libs/azci-tools/upload.py --dry-run azci-out ;;
  migrate) python3 libs/azci-tools/upload.py --migrate ;;
  upload) python3 libs/azci-tools/upload.py azci-out ;;
  recompress) python3 libs/azci-tools/upload.py --recompress azci-out ;;
esac
