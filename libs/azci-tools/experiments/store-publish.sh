#!/usr/bin/env bash
# store-publish.sh <mode>: the steps of the tool store. The steps that run foreign code and the steps that hold the secrets are different processes of
# different jobs (.github/workflows/tools-store.yml): the script of one never does the work of the other.
#
#   check-ids <id>...     a run id is digits and nothing else; prints "ok" or "not a run id: ..." (status 2). No network.
#   check-runs <id>...    check-ids, then `gh run view` for every id: conclusion success (the test puts a fake `gh` in front of the path)
#   prepare               job `ingest`, NO secrets (it refuses to start when it sees them): checks the run ids and the runs they name
#                         (`gh run view`: conclusion success, the commit and the workflow are printed), runs ingest.sh (foreign code) for every tool but the
#                         patched Wasmer, copies the files of the runs ARTIFACT_RUN (artifact-llvm.sh, one run per architecture, separated by spaces) and
#                         INGEST_RUNS (the runs that built the patched Wasmer, one per architecture: the built_in_run of "engines" in tools.json), and joins
#                         the lists into azci-out. The engine is NOT built in this job: a new build is not the same file (the build date is in it), and the
#                         store must hold the bytes that the regress suite has run. A pinned engine that no run of INGEST_RUNS brings stops the job.
#   list                  upload.py --dry-run --list azci-out/dry-run-list.json azci-out: what would go into the store, plain size, stored size, encoding, digest,
#                         the totals, and the same list as a file with the full digest and the size of every object. Sends nothing, contacts no store, runs without
#                         the secrets; the first and the last line say that nothing is uploaded before the owner's go (question T2).
#   dry-run               prepare, then list (what the job `ingest` does for the mode dry-run)
#   make-folder           store-folder.sh: builds azci, writes azci-store (index.json and blobs/) with upload.py --folder as store-encoding.json says, and reads it
#                         back with azci. No secrets, no store: for a machine that cannot reach the store. Needs azci-out.
#   folder                prepare, then make-folder (what the job `ingest` does for the mode folder)
#   write migrate|upload|recompress
#                         job `write`, the ONLY step with the secrets AZCI_TURSO_URL and AZCI_TURSO_TOKEN. It compares GO with "the owner said go (T2)" first,
#                         then runs upload.py (--migrate, --list azci-out/dry-run-list.json azci-out, --recompress). An upload compares every digest and size with the
#                         list before the first byte goes. It does not run ingest.sh, no build, no foreign code, no `gh`.
#   scripts/remote.sh run <branch> ubuntu-24.04 'ARTIFACT_RUN="<run of artifact-llvm.sh on x86> <the same on Arm>" INGEST_RUNS="<built_in_run x86> <built_in_run Arm>" bash libs/azci-tools/experiments/store-publish.sh dry-run' --lineage azci-exp
# A run id is typed by hand and used in a path: `set -f` stops the expansion of globs in the words below, and every id must be digits.
set -uo pipefail
set -f
MODE="${1:-}"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../.." && pwd)"
GO_TEXT="the owner said go (T2)"

check_ids() {
  local id
  for id in "$@"; do
    case "$id" in
      '' | *[!0-9]*) echo "not a run id: $id" >&2; return 2 ;;
    esac
  done
  return 0
}

# check_runs <id>...: every run is a success; the log names the commit and the workflow that every file comes from
check_runs() {
  local id json
  for id in "$@"; do
    json="$(gh run view "$id" --repo fschutt/azul --json conclusion,headSha,workflowName,event 2>&1)" || { echo "run $id: gh run view failed: $json" >&2; return 1; }
    echo "run $id: $json"
    printf '%s' "$json" | python3 -I -c 'import json,sys; sys.exit(0 if json.load(sys.stdin).get("conclusion") == "success" else 1)' \
      || { echo "run $id did not end with conclusion success: its files are not used" >&2; return 1; }
  done
}

case "$MODE" in
  check-ids)
    shift
    check_ids "$@" && echo ok
    exit $?
    ;;
  check-runs)
    shift
    check_ids "$@" || exit 2
    check_runs "$@"
    exit $?
    ;;
  prepare | dry-run | folder)
    [ -z "${AZCI_TURSO_URL:-}${AZCI_TURSO_TOKEN:-}" ] || { echo "prepare runs foreign code and must not see the secrets of the store: AZCI_TURSO_URL or AZCI_TURSO_TOKEN is set" >&2; exit 3; }
    cd "$REPO" || exit 1
    IDS="${ARTIFACT_RUN:-} ${INGEST_RUNS:-}"
    # shellcheck disable=SC2086 # word splitting on purpose, globbing is off
    check_ids $IDS || exit 2
    echo "checked out: $(git rev-parse HEAD 2>/dev/null); mode $MODE"
    # shellcheck disable=SC2086
    check_runs $IDS || exit 1
    sudo apt-get install -y -qq zstd >/dev/null 2>&1
    # Every tool but the patched Wasmer. The engines come from the runs that built and tested them (INGEST_RUNS); store-join.py stops when one is missing.
    NAMES="$(python3 -I -c 'import json,sys
print(" ".join(t["name"] for t in json.load(open(sys.argv[1]))["tools"] if t["get"] != "no" and t["name"] != "wasmer"))' libs/azci-tools/tools.json)"
    echo "ingest.sh for: $NAMES"
    # shellcheck disable=SC2086 # word splitting on purpose, globbing is off
    env -u AZCI_TURSO_URL -u AZCI_TURSO_TOKEN bash libs/azci-tools/ingest.sh $NAMES > azci-ingest.log 2>&1
    echo "ingest.sh exit $?"; tail -n 5 azci-ingest.log | cut -c1-200
    grep -a -B14 '"ok": false' azci-ingest.log | cut -c1-300 | head -n 60   # a tool that failed: the lines before its record say why
    mkdir -p azci-out/from-runs azci-out/artifacts azci-out/files
    # shellcheck disable=SC2086
    for id in $IDS; do
      gh run download "$id" --repo fschutt/azul -n remote-Linux -D "azci-out/from-runs/$id" >/dev/null 2>&1 || { echo "no files of run $id"; continue; }
      list="$(find "azci-out/from-runs/$id" -name artifacts.json | head -n 1)"
      if [ -n "$list" ]; then
        # `cp -R dir/.` and not dir/*: the glob is off (set -f)
        cp -R "$(dirname "$list")/artifacts/." azci-out/artifacts/ 2>/dev/null
        echo "artifacts of run $id: $(ls "$(dirname "$list")"/artifacts 2>/dev/null | wc -l) files"
      fi
      ing="$(find "azci-out/from-runs/$id" -name ingest.json | head -n 1)"
      if [ -n "$ing" ]; then
        cp -R -n "$(dirname "$ing")/files/." azci-out/files/ 2>/dev/null
        echo "ingest of run $id: $(ls "$(dirname "$ing")"/files 2>/dev/null | wc -l) files"
      fi
    done
    python3 -I libs/azci-tools/experiments/store-join.py azci-out --exclusions libs/azci-tools/store-exclusions.json --rekey libs/azci-tools/store-rekey.json || exit 1
    [ "$MODE" = folder ] && exec bash "$HERE/store-folder.sh"
    [ "$MODE" = dry-run ] || exit 0
    env -u AZCI_TURSO_URL -u AZCI_TURSO_TOKEN python3 libs/azci-tools/upload.py --dry-run --list azci-out/dry-run-list.json azci-out
    python3 -I libs/azci-tools/experiments/store-join.py azci-out --show
    ;;
  make-folder)
    exec bash "$HERE/store-folder.sh"
    ;;
  list)
    [ -z "${AZCI_TURSO_URL:-}${AZCI_TURSO_TOKEN:-}" ] || { echo "the list runs without the secrets of the store" >&2; exit 3; }
    cd "$REPO" || exit 1
    python3 libs/azci-tools/upload.py --dry-run --list azci-out/dry-run-list.json azci-out
    python3 -I libs/azci-tools/experiments/store-join.py azci-out --show
    ;;
  write)
    OP="${2:-}"
    # the exact text, before anything else; the job `ingest` has checked it already, and this is the check in front of the network
    [ "${GO:-}" = "$GO_TEXT" ] || { echo "Nothing was done: $OP writes to the store and needs go to be exactly: $GO_TEXT"; exit 3; }
    case "$OP" in migrate | upload | recompress) ;; *) echo "usage: store-publish.sh write migrate|upload|recompress" >&2; exit 2 ;; esac
    [ -n "${AZCI_TURSO_URL:-}" ] && [ -n "${AZCI_TURSO_TOKEN:-}" ] || { echo "Nothing was done: the secrets of the store are not both set" >&2; exit 3; }
    cd "$REPO" || exit 1
    echo "checked out: $(git rev-parse HEAD 2>/dev/null); write $OP"
    case "$OP" in
      migrate) python3 libs/azci-tools/upload.py --migrate ;;
      upload)
        [ -f azci-out/ingest.json ] || { echo "azci-out/ingest.json is missing: the job ingest did not hand it over" >&2; exit 1; }
        [ -f azci-out/dry-run-list.json ] || { echo "azci-out/dry-run-list.json is missing: the job ingest did not hand over the list of the dry run" >&2; exit 1; }
        python3 libs/azci-tools/upload.py --list azci-out/dry-run-list.json azci-out ;;
      recompress) python3 libs/azci-tools/upload.py --recompress azci-out ;;
    esac
    ;;
  *)
    echo "usage: store-publish.sh check-ids <id>... | check-runs <id>... | prepare | list | dry-run | make-folder | folder | write migrate|upload|recompress" >&2
    exit 2
    ;;
esac
