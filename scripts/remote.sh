#!/usr/bin/env bash
# remote.sh: run a command on a GitHub-hosted runner (.github/workflows/remote.yml) instead of on this machine.
#
#   scripts/remote.sh run <ref> <runner> '<command>' [--codegen] [--artifacts '<globs>'] [--lineage <name>]   dispatch; prints the run id and URL
#       --codegen generates the bindings first (cargo run -r -p azul-doc codegen all): ANY command that builds azul-dll
#       (cargo test -p azul-dll ..., cargo check -p azul-dll ...) needs it
#       --lineage keeps the build cache of this run under its own name: only runs of the same name restore it, and the cache of others
#       does not replace it. For a build that goes on over several runs. REMOTE_WORKFLOW_REF=<branch> reads the workflow file from a branch
#       (default master) while the input is not on master yet.
#   scripts/remote.sh status <id>                                               queued | in_progress | success | failure
#   scripts/remote.sh wait <id>                                                 poll until the command is done and its files are uploaded; exit 0 when it succeeded
#   scripts/remote.sh log <id> [lines]                                          the end of the log (default 150 lines), also while it runs
#   scripts/remote.sh download <id> <dir>                                       the uploaded log and files
#
# <ref> is a branch (pushed to origin), tag or commit. <runner> is ubuntu-22.04, ubuntu-24.04 (the sanitizers job runs there), macos-15 (3 cores, 7 GB),
# macos-15-intel (4 cores, 14 GB) or windows-2022. The command runs with bash at the repository root, e.g.
#   scripts/remote.sh run ci-wip/hf ubuntu-22.04 'cargo test -p azul-layout --lib running_text'
# A run is free (the repository is public) and does not queue behind your other builds; several can run at
# once. REMOTE_REPO overrides the repository (default fschutt/azul).
#
# Starting a run takes a GitHub-hosted runner, a shared resource with terms of its own. `run` starts one when the caller sets
# REMOTE_ALLOW_GITHUB=1 for that call; with any other setting `run` prints what to do and exits 2. The other verbs (status, wait,
# log, download) read a run that exists under any setting. A job for the owner's own machines is `azci ci run` (see `azci --help`).
#
# Another repository can have a remote.yml of its own. One whose checkout takes no `ref` input (a lint may forbid
# one) is dispatched on the branch itself: set REMOTE_REF_IS_DISPATCH_REF=1, and <ref> must be a branch that holds
# the workflow file. The `ref` and `codegen` inputs are not sent then, and --codegen is refused.
#
# The build cache (the target directory of the last run of the same command) never makes a run use old code. A run that
# starts within a minute of an identical one can restore a cache that is newer than its own checkout. Cargo would take
# the workspace crates as fresh. So the workflow gives every file of the checkout the time of now after the restore, and
# cargo builds the workspace crates again. A command needs no `find ... -exec touch` prefix. Only the registry and the
# git dependencies are really taken from the cache.
set -euo pipefail
REPO="${REMOTE_REPO:-fschutt/azul}"
cmd="${1:-}"; [ $# -gt 0 ] && shift || true

job_id() { gh run view "$1" --repo "$REPO" --json jobs --jq '.jobs[0].databaseId'; }

# run_state <id>: queued | in_progress | ... | <the conclusion of a finished run>. Every agent and coordinator shares ONE token with a
# 5000/h REST quota; scripts/gh_cond.py asks with If-None-Match, and an answer 304 does NOT count against it (the ETag and the body are
# cached in ${TMPDIR:-/tmp}/remote-sh-cache; python on purpose: bash 3.2 splitting a 400 KB answer is quadratic).
HERE="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
run_state() { python3 "$HERE/gh_cond.py" state "repos/$REPO/actions/runs/$1" "run-$(printf '%s' "$REPO" | tr '/' '_')-$1"; }
# command_state <id>: like run_state, but the verdict of the COMMAND, as soon as its log and files are uploaded. The runner needs a minute
# more (the median is 44 s, the longest seen 163 s) to save its build cache; nobody needs to wait for that.
command_state() { python3 "$HERE/gh_cond.py" command "repos/$REPO/actions/runs/$1/jobs" "jobs-$(printf '%s' "$REPO" | tr '/' '_')-$1"; }

case "$cmd" in
  run)
    [ $# -ge 3 ] || { echo "usage: remote.sh run <ref> <runner> '<command>' [--artifacts '<globs>']" >&2; exit 2; }
    ref="$1"; os="$2"; command="$3"; shift 3
    if [ "${REMOTE_ALLOW_GITHUB:-}" != "1" ]; then
      echo "remote.sh run starts a GitHub-hosted runner. Set REMOTE_ALLOW_GITHUB=1 for this call to start one, or run the job on your own machines with: azci ci run" >&2
      exit 2
    fi
    artifacts=""
    codegen="false"
    lineage=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --artifacts) shift; artifacts="${1:-}";;
        --codegen) codegen="true";;
        --lineage) shift; lineage="${1:-}";;
        *) echo "unknown option $1" >&2; exit 2;;
      esac
      shift
    done
    tag="r$(date +%s)$$"
    if [ "${REMOTE_REF_IS_DISPATCH_REF:-}" = "1" ]; then
      [ "$codegen" = "false" ] || { echo "--codegen needs the azul workflow: REMOTE_REF_IS_DISPATCH_REF=1 sends no codegen input" >&2; exit 2; }
      dispatch_ref="$ref"
      args=(-f os="$os" -f command="$command" -f tag="$tag")
    else
      dispatch_ref="${REMOTE_WORKFLOW_REF:-master}"
      args=(-f ref="$ref" -f os="$os" -f command="$command" -f tag="$tag" -f codegen="$codegen")
    fi
    [ -n "$artifacts" ] && args+=(-f artifacts="$artifacts")
    [ -n "$lineage" ] && args+=(-f lineage="$lineage")
    gh workflow run remote.yml --repo "$REPO" --ref "$dispatch_ref" "${args[@]}"
    id=""
    for _ in $(seq 1 30); do
      id="$(python3 "$HERE/gh_cond.py" find-tag "repos/$REPO/actions/workflows/remote.yml/runs?per_page=30" "list-remote-$(printf '%s' "$REPO" | tr '/' '_')" "$tag" 2>/dev/null || true)"
      [ -n "$id" ] && break
      sleep 5
    done
    [ -n "$id" ] || { echo "the run did not appear (tag $tag)" >&2; exit 1; }
    echo "$id"
    echo "https://github.com/$REPO/actions/runs/$id" >&2
    ;;
  status)
    run_state "$1"
    ;;
  wait)
    # Every agent and every coordinator shares ONE token with a 5000/h REST quota: 60 s polls of ~20 runs plus
    # log downloads emptied it (2026-11-26 08:50). That was before the conditional requests: an answer 304 costs
    # nothing, and the jobs of a run change a few times in ten minutes. Poll every REMOTE_POLL_SECONDS (default 60:
    # 180 s added 90 s to the wait on average), and treat a failed or empty API answer (rate limit, network) as
    # "no verdict yet", never as a failed run. The wait ends when the command is done and its files are uploaded.
    fails=0
    while true; do
      if s="$(command_state "$1")" && [ -n "$s" ]; then
        fails=0
        case "$s" in
          success) echo success; exit 0;;
          queued|in_progress|waiting|pending|requested) ;;
          *) echo "$s"; exit 1;;
        esac
      else
        fails=$((fails + 1))
        if [ "$fails" -ge 90 ]; then echo "api-unavailable"; exit 2; fi
      fi
      sleep "${REMOTE_POLL_SECONDS:-60}"
    done
    ;;
  log)
    n="${2:-150}"
    text="$(gh api --allow-escape-sequences "repos/$REPO/actions/jobs/$(job_id "$1")/logs" 2>/dev/null \
      | perl -pe 's/\e\[[0-9;]*[A-Za-z]//g; s/^\S+Z //')"
    # the command's own output (between the markers of remote.yml) when it has begun, else the runner's log so far
    if printf '%s\n' "$text" | grep -q '^=== remote: begins ==='; then
      printf '%s\n' "$text" | awk '/^=== remote: begins ===/ { p = 1 } p { print } /^=== remote: finished/ { exit }' | tail -n "$n"
    else
      printf '%s\n' "$text" | awk '/^Post job cleanup\./ { exit } { print }' | tail -n "$n"
    fi
    ;;
  download)
    [ $# -ge 2 ] || { echo "usage: remote.sh download <id> <dir>" >&2; exit 2; }
    mkdir -p "$2"
    gh run download "$1" --repo "$REPO" --dir "$2"
    ;;
  *)
    sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//' >&2
    exit 2
    ;;
esac
