#!/usr/bin/env bash
# remote_switch_test.sh: runs scripts/remote.sh against a stand-in for gh and python3 and checks that `run` starts a runner only
# when REMOTE_ALLOW_GITHUB=1 is set, and that the other verbs read a run under any setting.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
SRC="$(cd "$HERE/.." && pwd)"
# One fixed folder inside the build output, reused by every run. Its files are overwritten.
WORK="$SRC/target/remote-switch-test"
mkdir -p "$WORK/bin"
: > "$WORK/calls.log"

cat > "$WORK/bin/gh" <<'STUB'
#!/usr/bin/env bash
echo "gh $*" >> "$CALLS"
STUB
cat > "$WORK/bin/python3" <<'STUB'
#!/usr/bin/env bash
echo "python3 $*" >> "$CALLS"
case "$2" in
  find-tag) echo 4242;;
  state|command) echo success;;
esac
STUB
chmod +x "$WORK/bin/gh" "$WORK/bin/python3"

failures=0
check() { # check <description> <command...>
  local what="$1"; shift
  if "$@"; then echo "ok   $what"; else echo "FAIL $what"; failures=$((failures + 1)); fi
}
remote() { env -u REMOTE_ALLOW_GITHUB PATH="$WORK/bin:$PATH" CALLS="$WORK/calls.log" "$@"; }

: > "$WORK/calls.log"
set +e
remote bash "$SRC/scripts/remote.sh" run master ubuntu-22.04 'true' 2> "$WORK/stderr.txt"
code=$?
set -e
check "run with the switch unset exits 2" test "$code" = 2
check "run with the switch unset names the switch and the own-machine verb" grep -q "REMOTE_ALLOW_GITHUB=1.*azci ci run" "$WORK/stderr.txt"
check "run with the switch unset leaves the call list of gh empty" test ! -s "$WORK/calls.log"

: > "$WORK/calls.log"
set +e
remote env REMOTE_ALLOW_GITHUB=0 bash "$SRC/scripts/remote.sh" run master ubuntu-22.04 'true' 2> /dev/null
code=$?
set -e
check "run with the switch at 0 exits 2" test "$code" = 2
check "run with the switch at 0 leaves the call list of gh empty" test ! -s "$WORK/calls.log"

: > "$WORK/calls.log"
out="$(remote env REMOTE_ALLOW_GITHUB=1 bash "$SRC/scripts/remote.sh" run master ubuntu-22.04 'true' 2> /dev/null)"
check "run with the switch prints the run id" test "$out" = 4242
check "run with the switch dispatches the workflow once" test "$(grep -c '^gh workflow run remote.yml' "$WORK/calls.log")" = 1

: > "$WORK/calls.log"
out="$(remote bash "$SRC/scripts/remote.sh" status 4242 2> /dev/null)"
check "status reads a run with the switch unset" test "$out" = success
check "status leaves the dispatch count at 0" test "$(grep -c '^gh workflow run' "$WORK/calls.log" || true)" = 0

[ "$failures" = 0 ] || { echo "$failures check(s) failed"; exit 1; }
echo "all checks passed"
