#!/usr/bin/env bash
# Whether the steps of a native job are under Landlock, and what azci does on a machine whose kernel has none or does not lay the rules: no step runs.
# The kernel is not changed: native-box-layers.py answers in its place.
#
#   libs/azci/native-box-landlock.sh AZCI NEWFOLDER [BOX]     as native-box-smoke.sh
set -uo pipefail
HERE=$(dirname "$(realpath "$0")")
AZCI=$(realpath "${1:?usage: native-box-landlock.sh AZCI NEWFOLDER [BOX]}"); W=${2:?}; BOX=${3:-}
APPROVE=${APPROVE:-$(dirname "$AZCI")/approve_test_repository}; [ -x "$APPROVE" ] || APPROVE=$(dirname "$AZCI")/examples/approve_test_repository
[ -x "$APPROVE" ] || { echo "approve_test_repository is missing"; exit 2; }
[ ! -e "$W" ] || { echo "$W is there already"; exit 2; }
mkdir -p "$W/repo/.github/workflows" "$W/home" "$W/persons-cache"; W=$(realpath "$W"); chmod 700 "$W/home"
if [ -n "$BOX" ]; then mkdir -p "$BOX"; ln -s "$(realpath "$BOX")" "$W/home/box"; fi
cd "$W/repo" || exit 2
export AZCI_HOME=$W/home AZCI_CACHE_DIR=$W/persons-cache AZCI_NATIVE_MOST="cpus=1 memory=768" XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/run/user/$(id -u)}
echo '{ "version": 1, "network": { "groups": { "all": ["archive.ubuntu.com", "security.ubuntu.com", "static.crates.io"] }, "jobs": { "layers.yml": { "under": ["all"], "runs": ["all"] } } }, "native": { "cpus": 1, "memory": 1, "disk": 10, "minutes": 60 } }' > azci.json
cp "$HERE/native-box-layers.py" layers.py
cat > .github/workflows/layers.yml <<'Y'
on: workflow_dispatch
jobs:
  under: { runs-on: ubuntu-24.04, steps: [{ uses: actions/checkout@v4 }, { run: python3 layers.py inside }] }
  runs: { runs-on: ubuntu-24.04, steps: [{ uses: actions/checkout@v4 }, { run: echo "a step of the job $((40 + 2)) ran" }] }
Y
git init -q -b master; git config user.name t; git config user.email t@localhost; git remote add origin https://github.com/alice/shop
git add -A; git commit -qm one; git update-ref refs/remotes/origin/master HEAD
"$APPROVE" > "$W/approve.txt" || exit 2
bad=0 number=0
says() { if [ "$1" = yes ]; then echo "ok     $2"; else echo "WRONG  $2"; bad=1; tail -5 "$LOG"; fi; }
job() { # JOB [WORDS BEFORE AZCI]
  local name=$1 code before; shift; number=$((number + 1)); LOG=$W/$number.txt; before=$(printed)
  "$@" "$AZCI" job .github/workflows/layers.yml "$name" --native --at "$(git rev-parse HEAD)" > "$LOG" 2>&1; code=$?
  RAN=$([ "$(printed)" = $((before + 1)) ] && echo yes)
  # what a job says stands in its own log
  cat "$(ls -t "$W"/home/jobs/*/log | head -1)" >> "$LOG"
  return "$code"
}
# how many jobs have printed the line of the step so far
printed() { cat "$W"/home/jobs/*/log 2> /dev/null | grep -c "a step of the job 42 ran"; }
no() { [ -z "$1" ] && echo yes; }
if job under env; then says yes "each step is under Landlock"; else says no "each step is under Landlock"; fi
job runs env; says "$RAN" "an ordinary step runs"
for how in broken absent; do
  job runs python3 layers.py "$how"; says "$(no "$RAN")" "no step runs when Landlock is $how"
  says "$(grep -q Landlock "$LOG" && echo yes)" "azci says that it is Landlock"
done
job runs env AZCI_NATIVE_WITHOUT=landlock python3 layers.py absent; says "$RAN" "a step runs without Landlock when the owner of the machine says so"
says "$(grep -q "the box has no Landlock" "$LOG" && echo yes)" "the job says that its box has none"
job runs env AZCI_NATIVE_WITHOUT=landlock python3 layers.py broken; says "$(no "$RAN")" "rules that are not laid stop the job whatever the owner says"
[ "$bad" = 0 ] && echo "LANDLOCK ok" || echo "LANDLOCK WRONG"
exit "$bad"
