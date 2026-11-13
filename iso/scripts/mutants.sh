#!/usr/bin/env bash
# mutants.sh - the mutation runner. Two kinds of mutant, one entry:
#
# PATCH mutants (ARCH31-1, arch29/ARCH29.md 9.10.3; the evidence of every MAJOR or BLOCKER closure): `iso/mutants/<row id>.patch`
# turns the fix's guard OFF; its killers must go RED with the patch and GREEN without it. Replayed by mutants.py (this
# script forwards every option below to it; `python3 iso/scripts/mutants.py --help` has the header format, the exit codes
# and the RESULT lines):
#
#   iso/scripts/mutants.sh --patch FILE     replay one patch (the Mac: inside ONE `cg` lock hold, one patch at a time)
#   iso/scripts/mutants.sh --range A..B     replay every patch added or changed in A..B (Linux CI)
#   iso/scripts/mutants.sh --all            replay every patch of iso/mutants (Linux CI)
#   iso/scripts/mutants.sh --ci SPEC        the workflow's call: SPEC is `all` or `A..B`; the apply check of EVERY patch first
#   iso/scripts/mutants.sh --patches        list the patches with their rows and killers
#   iso/scripts/mutants.sh --recover        undo the patch an interrupted replay (SIGKILL, reboot) left in the tree, from its journal
#   ... --dry-run                           the apply check against HEAD only: no build, the tree is not touched
#
# REGISTRY mutants (ARCH28 RF16, AR3-4): for every guard in azlin-proto's MUTANTS registry (empty today: the patch kind
# replaced `mutant!()` lines in product code), turn the guard off (AZLIN_MUTANT=<id>) and run its killers; each killer also
# runs WITHOUT the variable as the control and must pass. A killer that passes with the guard off is a SURVIVOR.
#
#   iso/scripts/mutants.sh                   every registry mutant, every killer
#   iso/scripts/mutants.sh --only ID         one mutant
#   iso/scripts/mutants.sh --list            print the rows (id <TAB> kind <TAB> spec) and exit
#   iso/scripts/mutants.sh --dry-run         print what would run, run nothing
#   iso/scripts/mutants.sh --from FILE       read the rows from FILE (the --list format) instead of the registry
#
# A registry row is a killer: kind `test` (spec `crate::module::path::test_name`, crate azinit, azctl, azlin_proto or
# azlin_token), `gate` (spec: the name of a test of azlin-proto), or `chaos` (spec: a scenario of `azctl test chaos`;
# it needs the dev stack, so this script lists it as NOT RUN and the coordinator runs it).
# The registry mode builds each package's test binary once with the feature on; the image is built WITHOUT it
# (`ar3_4_no_shipped_build_has_mutants`). The last lines are the RESULT block. Exit status 1 when a mutant survived or a
# control failed. The job count is cargo's own `CARGO_BUILD_JOBS` (the build lock `cg` sets 1), else 3.
set -uo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ISO="$(cd "$HERE/.." && pwd)"

# the patch kind lives in mutants.py: any of its modes forwards the whole command line (the registry mode has no --patch,
# --range, --all, --ci or --patches)
for a in "$@"; do
  case "$a" in
    --patch|--patch=*|--range|--range=*|--all|--ci|--ci=*|--patches|--recover) exec python3 "$HERE/mutants.py" "$@" ;;
  esac
done

export AZ_KEYRING="${AZ_KEYRING:-memory}" AZLIN_KEYCHAIN="${AZLIN_KEYCHAIN:-file}" AZLIN_KEYCHAIN_PASSPHRASE="${AZLIN_KEYCHAIN_PASSPHRASE:-test}" CARGO_INCREMENTAL=0
CARGO=(nice -n 10 cargo)
JOBS=(-j "${CARGO_BUILD_JOBS:-3}")

only="" list=0 dry=0 from=""
while [ $# -gt 0 ]; do
  case "$1" in
    --only) only="${2:?--only ID}"; shift ;;
    --list) list=1 ;;
    --dry-run) dry=1 ;;
    --from) from="${2:?--from FILE}"; shift ;;
    -h|--help) awk 'NR > 1 && /^#/ { print substr($0, 3) } NR > 1 && !/^#/ { exit }' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

rows() {
  if [ -n "$from" ]; then
    grep -v '^[[:space:]]*#' "$from" | grep -v '^[[:space:]]*$'
  else
    (cd "$ISO" && AZLIN_MUTANTS_LIST=1 "${CARGO[@]}" test -q -p azlin-proto --lib "${JOBS[@]}" -- \
        --exact mutants::tests::list_the_registry_for_the_runner --nocapture 2>/dev/null) \
      | awk -F'\t' '$1 == "MUTANT" { print $2 "\t" $3 "\t" $4 }'
  fi
}

# the package and the feature flags that turn the mutants on in its test build; the module path of a test inside it
package_args() {
  case "$1" in
    azinit) echo "-p azinit --features dev" ;;
    azctl) echo "-p azctl --features dev" ;;
    azlin_proto) echo "-p azlin-proto --features mutants" ;;
    azlin_token) echo "-p azlin-token --features azlin-proto/mutants" ;;
    *) return 1 ;;
  esac
}

all="$(rows)"
if [ "$list" = 1 ]; then
  printf '%s\n' "$all"
  exit 0
fi

survivors=() controls=() killed=() notrun=()
built=()
n=0
while IFS=$'\t' read -r id kind spec; do
  [ -n "${id:-}" ] || continue
  if [ -n "$only" ] && [ "$only" != "$id" ]; then continue; fi
  n=$((n + 1))
  case "$kind" in
    chaos)
      notrun+=("$id: chaos scenario $spec (needs the dev stack: azctl test chaos --scenario $spec, AZLIN_MUTANT=$id in the nodes' environment)")
      continue ;;
    test) crate="${spec%%::*}"; filter="${spec#*::}" ;;
    gate) crate="azlin_proto"; filter="$spec" ;;
    *) echo "unknown kind '$kind' for $id" >&2; exit 2 ;;
  esac
  if ! args="$(package_args "$crate")"; then
    echo "$id: no package for crate '$crate' (azinit, azctl, azlin_proto, azlin_token)" >&2
    exit 2
  fi
  if [ "$dry" = 1 ]; then
    echo "would run: ($args) $filter  control, then AZLIN_MUTANT=$id"
    continue
  fi
  case " ${built[*]:-} " in
    *" $args "*) ;;
    *) (cd "$ISO" && "${CARGO[@]}" test $args --lib "${JOBS[@]}" --no-run) || { echo "build failed: $args" >&2; exit 2; }
       built+=("$args") ;;
  esac
  # the control: the killer passes with the guard in place
  if ! (cd "$ISO" && env -u AZLIN_MUTANT "${CARGO[@]}" test -q $args --lib "${JOBS[@]}" -- --exact "$filter" >/dev/null 2>&1); then
    controls+=("$id: $filter fails WITHOUT the mutant (a red test cannot kill anything)")
    continue
  fi
  # the mutant: the killer must fail with the guard off
  if (cd "$ISO" && AZLIN_MUTANT="$id" "${CARGO[@]}" test -q $args --lib "${JOBS[@]}" -- --exact "$filter" >/dev/null 2>&1); then
    survivors+=("$id: $filter still passes with the guard off")
  else
    killed+=("$id: $filter")
  fi
done <<< "$all"

printf '\n== RESULT (mutants.sh)\n'
printf 'rows: %s\n' "$n"
printf 'killed: %s\n' "${#killed[@]}"
for k in "${killed[@]:-}"; do [ -n "$k" ] && printf '  killed   %s\n' "$k"; done
printf 'SURVIVORS: %s\n' "${#survivors[@]}"
for s in "${survivors[@]:-}"; do [ -n "$s" ] && printf '  SURVIVED %s\n' "$s"; done
printf 'control failures: %s\n' "${#controls[@]}"
for c in "${controls[@]:-}"; do [ -n "$c" ] && printf '  CONTROL  %s\n' "$c"; done
printf 'NOT RUN: %s\n' "${#notrun[@]}"
for r in "${notrun[@]:-}"; do [ -n "$r" ] && printf '  not run  %s\n' "$r"; done
[ "$dry" = 1 ] && printf '(dry run: nothing was built or run)\n'
[ "${#survivors[@]}" -eq 0 ] && [ "${#controls[@]}" -eq 0 ]
