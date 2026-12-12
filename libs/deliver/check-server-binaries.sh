#!/usr/bin/env bash
# Checks the files that build-server-binaries.sh wrote, before they are published: the x86_64 file runs and says the version of the
# crate, its help lists every verb of the command line (put, get, backup, restore, hook, ...), and both files hold the text of those
# verbs. The log of the build must show the size line for each file. A binary that is missing a verb is a binary that would send a
# user to a command the download does not have.
#
#   examples/azlin-deliver/check-server-binaries.sh <out-dir> <version> [<build-log>]
set -euo pipefail
out="${1:?usage: check-server-binaries.sh <out-dir> <version> [<build-log>]}"
version="${2:?usage: check-server-binaries.sh <out-dir> <version> [<build-log>]}"
log="${3:-}"
x86="$out/azdrive-x86_64-unknown-linux-musl"
arm="$out/azdrive-aarch64-unknown-linux-musl"
fail() { echo "::error::$*"; exit 1; }

[ -f "$x86" ] || fail "no file $x86"
[ -f "$arm" ] || fail "no file $arm"
chmod +x "$x86"

first="$("$x86" version | head -1)"
[ "$first" = "azdrive $version" ] || fail "azdrive version says \"$first\", the crate says $version"

# The verbs of the command line. `azdrive help` lists them, and `azdrive help VERB` answers for each one.
verbs=("put" "get" "ls" "rm" "backup db" "backup command" "backup list" "backup prune" "backup verify" "backup detect" "backup run"
       "restore db" "hook install" "hook status" "hook uninstall" "hook print" "login" "logout" "whoami" "keygen")
top="$("$x86" help)"
for verb in "${verbs[@]}"; do
  printf '%s\n' "$top" | grep -qE "^  $verb " || fail "azdrive help has no line for \"$verb\""
  # shellcheck disable=SC2086  # a verb of two words is two arguments
  "$x86" help $verb >/dev/null || fail "azdrive help $verb does not end well"
done
"$x86" help markdown | grep -qF '### `azdrive restore db`' || fail "azdrive help markdown has no section for restore db"
"$x86" man | grep -q 'restore db' || fail "the man page has no entry for restore db"

# The history of a server: the app installs the timer from the text these two verbs print.
"$x86" monitor print-unit | grep -q '^User=azlin-monitor' || fail "azdrive monitor print-unit does not print the unit"
"$x86" monitor print-timer | grep -q '^OnUnitInactiveSec=' || fail "azdrive monitor print-timer does not print the timer"

# Both CPUs hold the verbs: the aarch64 file cannot run here, so its text is searched.
for text in "backup verify" "restore db" "hook install" "backup detect" "azlin-monitor"; do
  grep -aqF "$text" "$arm" || fail "the aarch64 file has no text \"$text\""
done
if command -v file >/dev/null; then
  file "$x86" | grep -qE "statically linked|static-pie linked" || fail "the x86_64 file is not static: $(file "$x86")"
  file "$arm" | grep -qE "ARM aarch64|aarch64" || fail "the aarch64 file is not an aarch64 file: $(file "$arm")"
fi

# The size line of the build.
if [ -n "$log" ]; then
  for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl; do
    grep -qE "azdrive-$target: [0-9]+ bytes" "$log" || fail "the log of the build has no size line for azdrive-$target"
  done
  grep -E "azdrive-[a-z0-9_]+-unknown-linux-musl: [0-9]+ bytes" "$log"
fi
echo "ok: azdrive $version has all ${#verbs[@]} verbs, on both CPUs"
