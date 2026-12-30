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
#                         the totals, and the same list as a file with the full digest and the size of every object. Writes azci-out/dry-run-meta.json (the run id,
#                         the commit, the inputs). Sends nothing, contacts no store, runs without the secrets; the first and the last line say that nothing is
#                         uploaded before the owner's go (question T2). The workflow keeps azci-out of a dry run as an artifact for 7 days: the upload takes it.
#                         It also prints store-status.py: every row as NEW, REPLACED or UNCHANGED against store-held.json (the rows the store holds after the last upload), every tool
#                         that failed (with the older row the store keeps), and the rows of the store that this list does not name.
#   fetch-dry-run <id>    job `ingest` of the mode upload, NO secrets. The first step, and it runs before the owner is asked to approve the job `write`. It checks the
#                         dry run <id>: the workflow `tools store`, event workflow_dispatch, branch master, conclusion success, an artifact azci-out that has not expired.
#                         It downloads azci-out of that run (it never runs ingest.sh and never builds), checks that azci-out/dry-run-meta.json is the one of that run
#                         and that the files that decide what is written and how it is packed (upload.py, store-encoding.json, tools.json, store-exclusions.json,
#                         store-rekey.json, store-join.py) are the same files as in the dry run (master may have moved, these files may not have), and compares every
#                         object with azci-out/dry-run-list.json (upload.py --check-list). Any difference stops the job with a message.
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
GH_REPO="${AZCI_REPO:-fschutt/azul}"

# The files that decide which bytes are written and how they are packed. The dry run records their blob ids, and an upload on another commit
# of master is allowed only when every one of them is the same file (master moves every day; these files move rarely).
DECIDING="libs/azci-tools/upload.py libs/azci-tools/store-encoding.json libs/azci-tools/tools.json libs/azci-tools/store-exclusions.json libs/azci-tools/store-rekey.json libs/azci-tools/experiments/store-join.py"

# blob_ids: "<path> <blob id>" for every deciding file; `-` for a file that does not exist
blob_ids() {
  local f
  for f in $DECIDING; do
    if [ -f "$f" ]; then echo "$f $(git hash-object "$f")"; else echo "$f -"; fi
  done
}

# write_meta: azci-out/dry-run-meta.json says which run made the list, so that an upload can tell a dry run from another run that has an azci-out
write_meta() {
  blob_ids | python3 -I -c '
import json, os, subprocess, sys, time
head = subprocess.run(["git", "rev-parse", "HEAD"], capture_output=True, text=True)
sha = head.stdout.strip() if head.returncode == 0 else ""
inputs = dict(line.split() for line in sys.stdin.read().splitlines())
meta = {"mode": "dry-run", "run_id": os.environ.get("GITHUB_RUN_ID", "local"), "sha": sha, "ref": os.environ.get("GITHUB_REF_NAME", ""),
        "created": time.strftime("%Y-%m-%d %H:%M:%S UTC", time.gmtime()), "artifact_run": os.environ.get("ARTIFACT_RUN", ""), "ingest_runs": os.environ.get("INGEST_RUNS", ""),
        "inputs": inputs}
open(sys.argv[1], "w").write(json.dumps(meta, indent=1, sort_keys=True) + "\n")
' azci-out/dry-run-meta.json
}

# store_status: for every object of the list NEW, REPLACED or UNCHANGED against the record of the store (store-held.json), and every tool that failed. It only
# reads two files and prints; if it fails the dry run still stands, and the log says that the status is missing.
store_status() {
  python3 -I libs/azci-tools/experiments/store-status.py azci-out || echo "store-status.py failed: the list above is complete, the status of its rows is missing"
}

# dry_run_hint: the line that tells the owner what to give to the mode upload
dry_run_hint() {
  echo "This dry run is run ${GITHUB_RUN_ID:-local}. To upload exactly this list, the owner gives that number as the input dry_run of the mode upload. The files of the dry run are kept 7 days."
}

check_ids() {
  local id
  for id in "$@"; do
    case "$id" in
      # each digit by itself: a range has the digits of other scripts too in some languages of the shell
      '' | *[!0123456789]*) echo "not a run id: $id" >&2; return 2 ;;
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
    # A row with get "fork" (a program from a pinned commit of our fork, for example wild) has no build path in ingest.sh yet: it is not listed here, so
    # that it does not end as ok:false and a missing file in the regress run. The row stays in tools.json as the record of what was built and tested.
    NAMES="$(python3 -I -c 'import json,sys
print(" ".join(t["name"] for t in json.load(open(sys.argv[1]))["tools"] if t["get"] not in ("no", "fork") and t["name"] != "wasmer"))' libs/azci-tools/tools.json)"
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
    write_meta
    python3 -I libs/azci-tools/experiments/store-join.py azci-out --show
    store_status
    dry_run_hint
    ;;
  make-folder)
    exec bash "$HERE/store-folder.sh"
    ;;
  list)
    [ -z "${AZCI_TURSO_URL:-}${AZCI_TURSO_TOKEN:-}" ] || { echo "the list runs without the secrets of the store" >&2; exit 3; }
    cd "$REPO" || exit 1
    python3 libs/azci-tools/upload.py --dry-run --list azci-out/dry-run-list.json azci-out
    write_meta
    python3 -I libs/azci-tools/experiments/store-join.py azci-out --show
    store_status
    dry_run_hint
    ;;
  fetch-dry-run)
    [ -z "${AZCI_TURSO_URL:-}${AZCI_TURSO_TOKEN:-}" ] || { echo "fetch-dry-run runs without the secrets of the store" >&2; exit 3; }
    ID="${2:-}"
    [ -n "$ID" ] || { echo "An upload needs the run id of the dry run whose list the owner read (the input dry_run). Nothing was uploaded." >&2; exit 2; }
    check_ids "$ID" || exit 2
    cd "$REPO" || exit 1
    if [ -e azci-out ]; then echo "azci-out exists already: an upload takes the files of the dry run and nothing else" >&2; exit 1; fi
    json="$(gh run view "$ID" --repo "$GH_REPO" --json conclusion,headBranch,headSha,workflowName,event 2>&1)" || { echo "run $ID: gh run view failed: $json" >&2; exit 1; }
    echo "dry run $ID: $json"
    printf '%s' "$json" | python3 -I -c '
import json, sys
run = json.load(sys.stdin)
for key, want in (("workflowName", "tools store"), ("event", "workflow_dispatch"), ("headBranch", "master"), ("conclusion", "success")):
    if run.get(key) != want:
        sys.exit("Run %s is not a dry run that can be used: its %s is %r, it must be %r. Nothing was uploaded." % (sys.argv[1], key, run.get(key), want))
' "$ID" || exit 1
    art="$(gh api "repos/$GH_REPO/actions/runs/$ID/artifacts" --jq '.artifacts[] | select(.name == "azci-out") | [.expired, .expires_at] | @tsv' 2>&1)" || { echo "run $ID: the list of its artifacts failed: $art" >&2; exit 1; }
    [ -n "$art" ] || { echo "Run $ID has no artifact azci-out: it is not a dry run of this workflow, or its files were kept 7 days and are gone. Run the dry run again and give its run id as dry_run. Nothing was uploaded." >&2; exit 1; }
    case "$art" in
      true*) echo "The files of run $ID expired on $(printf '%s' "$art" | cut -f2). A dry run keeps them 7 days. Run the dry run again, read its list and give its run id as dry_run. Nothing was uploaded." >&2; exit 1 ;;
    esac
    gh run download "$ID" --repo "$GH_REPO" -n azci-out -D azci-fetch > azci-fetch.log 2>&1 || { tail -n 3 azci-fetch.log >&2; echo "The files of run $ID cannot be downloaded. Nothing was uploaded." >&2; exit 1; }
    found="$(find azci-fetch -name ingest.json | head -n 1)"
    [ -n "$found" ] || { echo "Run $ID: its artifact azci-out holds no ingest.json. Nothing was uploaded." >&2; exit 1; }
    mv "$(dirname "$found")" azci-out
    [ -f azci-out/dry-run-list.json ] && [ -f azci-out/dry-run-meta.json ] || { echo "Run $ID: its artifact has no dry-run-list.json and dry-run-meta.json: it is not made by this workflow. Nothing was uploaded." >&2; exit 1; }
    python3 -I -c '
import json, sys
meta = json.load(open(sys.argv[1]))
if meta.get("mode") != "dry-run" or str(meta.get("run_id")) != sys.argv[2]:
    sys.exit("The files in the artifact of run %s are those of run %s (mode %s). Nothing was uploaded." % (sys.argv[2], meta.get("run_id"), meta.get("mode")))
print("dry run %s: commit %s, ref %s, %s" % (sys.argv[2], meta.get("sha"), meta.get("ref"), meta.get("created")))
' azci-out/dry-run-meta.json "$ID" || exit 1
    # master moves every day, so the commit may differ. The files that decide which bytes are written and how they are packed must be the same files.
    blob_ids | python3 -I -c '
import json, sys
now = dict(line.split() for line in sys.stdin.read().splitlines())
was = json.load(open(sys.argv[1])).get("inputs") or {}
changed = sorted(f for f in now if was.get(f) != now[f])
if not was:
    sys.exit("Dry run %s recorded none of the files that decide what is written, so this run cannot tell whether it has them. Run the dry run again, read its list and give its run id. Nothing was uploaded." % sys.argv[2])
if changed:
    sys.exit("This run does not have the files of dry run %s: %s. The list that the owner read was made with other files. Run the dry run again, read its list and give its run id. Nothing was uploaded."
             % (sys.argv[2], ", ".join(changed)))
print("the files that decide what is written are those of the dry run: " + ", ".join(sorted(now)))
' azci-out/dry-run-meta.json "$ID" || exit 1
    python3 libs/azci-tools/upload.py --check-list azci-out/dry-run-list.json azci-out || exit 1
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
    echo "usage: store-publish.sh check-ids <id>... | check-runs <id>... | prepare | list | fetch-dry-run <id> | dry-run | make-folder | folder | write migrate|upload|recompress" >&2
    exit 2
    ;;
esac
