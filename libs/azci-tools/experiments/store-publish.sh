#!/usr/bin/env bash
# store-dry-run.sh: the upload dry run on a runner. What would go into the tool store, with the plain size, the stored size and the encoding of each
# object, and the totals. Nothing is uploaded and no store is contacted (upload.py --dry-run); the first and the last line of its output say so.
#   scripts/remote.sh run <branch> ubuntu-24.04 'ARTIFACT_RUN=<run of artifact-llvm.sh> bash libs/azci-tools/experiments/store-dry-run.sh' --lineage azci-exp
# 1. ingest.sh builds or fetches every tool of tools.json that is available (one smoke test each; the ones that fail are not listed),
# 2. the artifacts of the run ARTIFACT_RUN (artifact-llvm.sh: azci-out/artifacts/ and artifacts.json) are copied next to them,
# 3. upload.py --dry-run reads azci-out.
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
cd "$REPO" || exit 1
echo "checked out: $(git rev-parse HEAD)"
sudo apt-get install -y -qq zstd >/dev/null 2>&1
bash libs/azci-tools/ingest.sh > azci-ingest.log 2>&1; echo "ingest.sh exit $? ($(grep -c '^ok\|: ok' azci-ingest.log) lines ok)"; tail -n 5 azci-ingest.log | cut -c1-200
if [ -n "${ARTIFACT_RUN:-}" ]; then
  mkdir -p azci-out/from-artifact-run
  gh run download "$ARTIFACT_RUN" --repo fschutt/azul -n remote-Linux -D azci-out/from-artifact-run >/dev/null 2>&1 || echo "no artifacts of run $ARTIFACT_RUN"
  list="$(find azci-out/from-artifact-run -name artifacts.json | head -n 1)"
  if [ -n "$list" ]; then
    base="$(dirname "$list")"
    mkdir -p azci-out/artifacts
    cp "$base"/artifacts/* azci-out/artifacts/ 2>/dev/null
    cp "$list" azci-out/artifacts.json
    echo "artifacts of run $ARTIFACT_RUN: $(ls azci-out/artifacts | wc -l) files"
  fi
fi
python3 libs/azci-tools/upload.py --dry-run azci-out
