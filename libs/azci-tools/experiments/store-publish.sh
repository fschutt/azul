#!/usr/bin/env bash
# store-publish.sh <dry-run|migrate|upload|recompress>: the steps of the tool store, on a runner. The default is dry-run.
#   dry-run     what would go into the store: plain size, stored size, encoding and digest of each object, and the totals. Sends nothing, contacts no
#               store; the first and the last line of the output say that nothing is uploaded before the owner's go (question T2).
#   migrate     upload.py --migrate: the tables and columns of this version (needs the secrets AZCI_TURSO_URL and AZCI_TURSO_TOKEN)
#   upload      ingest.sh, the artifacts, then upload.py: sends the tools that passed their smoke test and the artifacts
#   recompress  upload.py --recompress: packs the rows that are stored as they are, as store-encoding.json says
# migrate, upload and recompress write to the store: they refuse to run unless GO="the owner said go (T2)" is set.
#   scripts/remote.sh run <branch> ubuntu-24.04 'ARTIFACT_RUN="<run of artifact-llvm.sh on x86> <the same on Arm>" INGEST_RUNS="<run of ingest.sh wasmer on Arm>" bash libs/azci-tools/experiments/store-publish.sh dry-run' --lineage azci-exp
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
  # ARTIFACT_RUN: runs of artifact-llvm.sh (one per architecture, separated by spaces); INGEST_RUNS: runs of ingest.sh on other machines (the patched Wasmer
  # of the other architecture). Their files are copied next to the ones of this run and the lists are joined.
  mkdir -p azci-out/from-runs azci-out/artifacts azci-out/files
  for id in ${ARTIFACT_RUN:-} ${INGEST_RUNS:-}; do
    gh run download "$id" --repo fschutt/azul -n remote-Linux -D "azci-out/from-runs/$id" >/dev/null 2>&1 || { echo "no files of run $id"; continue; }
    list="$(find "azci-out/from-runs/$id" -name artifacts.json | head -n 1)"
    if [ -n "$list" ]; then
      cp "$(dirname "$list")"/artifacts/* azci-out/artifacts/ 2>/dev/null
      echo "artifacts of run $id: $(ls "$(dirname "$list")"/artifacts 2>/dev/null | wc -l) files"
    fi
    ing="$(find "azci-out/from-runs/$id" -name ingest.json | head -n 1)"
    if [ -n "$ing" ]; then
      cp -n "$(dirname "$ing")"/files/* azci-out/files/ 2>/dev/null
      echo "ingest of run $id: $(ls "$(dirname "$ing")"/files 2>/dev/null | wc -l) files"
    fi
  done
  python3 -I - azci-out <<'PYX'
import json, pathlib, sys
out = pathlib.Path(sys.argv[1])
own = out / "ingest.json"
data = json.loads(own.read_text()) if own.is_file() else {"tools": []}
have = {(t["name"], t["version"], t.get("target")) for t in data["tools"]}
arts, seen = [], set()
for f in sorted((out / "from-runs").glob("*/**/ingest.json")):
    for t in json.loads(f.read_text())["tools"]:
        k = (t["name"], t["version"], t.get("target"))
        if k not in have:
            have.add(k)
            data["tools"].append(t)
            print("from another run: %s %s %s" % k)
for f in sorted((out / "from-runs").glob("*/**/artifacts.json")):
    for a in json.loads(f.read_text())["artifacts"]:
        if a["file"] not in seen:
            seen.add(a["file"])
            arts.append(a)
if data["tools"]:
    own.write_text(json.dumps(data, indent=1))
if arts:
    (out / "artifacts.json").write_text(json.dumps({"artifacts": arts}, indent=1))
    print("artifacts.json: %d artifacts (%s)" % (len(arts), ", ".join(sorted({a["cpu"] for a in arts}))))
PYX
fi
case "$MODE" in
  dry-run) env -u AZCI_TURSO_URL -u AZCI_TURSO_TOKEN python3 libs/azci-tools/upload.py --dry-run azci-out ;;
  migrate) python3 libs/azci-tools/upload.py --migrate ;;
  upload) python3 libs/azci-tools/upload.py azci-out ;;
  recompress) python3 libs/azci-tools/upload.py --recompress azci-out ;;
esac
