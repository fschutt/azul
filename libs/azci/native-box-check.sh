#!/usr/bin/env bash
# Runs native-box-smoke.sh and native-box-landlock.sh and says red or green. Red is: a try that got out of the box, a script that did not come to its end, and fewer tries than
# there are, because a try that never ran proves nothing.
#
#   libs/azci/native-box-check.sh AZCI NEWFOLDER [BOX]     as native-box-smoke.sh; EATERS=yes also for the jobs that eat the machine
#   libs/azci/native-box-check.sh --read FILE CODE         only reads what the smoke said, and the code that it ended with
set -uo pipefail
HERE=$(dirname "$(realpath "$0")")
# the tries of one run without the eaters: 100 and some, the lines of the hostile job (its second round) with those of the machine
LEAST=100

judge() { # FILE CODE
  local red=0 right wrong
  right=$(grep -c '^ok ' "$1"); wrong=$(grep -c '^WRONG' "$1")
  [ "$2" = 0 ] || { echo "RED: native-box-smoke.sh ended with exit $2"; red=1; }
  [ "$wrong" = 0 ] || { echo "RED: $wrong tries went the wrong way:"; grep '^WRONG' "$1"; red=1; }
  [ "$right" -ge "$LEAST" ] || { echo "RED: $right tries ended as they have to, and there are $LEAST at the least"; red=1; }
  grep -q '^VERDICT ok$' "$1" || { echo "RED: the script did not come to its end"; red=1; }
  [ "$red" = 0 ] && echo "GREEN: $right tries, none got out"
  return "$red"
}

if [ "${1:-}" = --read ]; then judge "${2:?}" "${3:?}"; exit; fi
said=$(mktemp)
bash "$HERE/native-box-smoke.sh" "$@" 2>&1 | tee "$said"
judge "$said" "${PIPESTATUS[0]}"; red=$?
AZCI=${1:?}; NEW=${2:?}; shift 2
bash "$HERE/native-box-landlock.sh" "$AZCI" "$NEW-landlock" "$@" || { echo "RED: native-box-landlock.sh ended with exit $?"; red=1; }
exit "$red"
