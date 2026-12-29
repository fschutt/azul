#!/usr/bin/env bash
# Checks the files that build-server-binaries.sh wrote, before they are published: the x86_64 file runs and says the version of the
# crate, its help lists every verb of the command line (put, get, backup, restore, hook, ...), and both files hold the text of those
# verbs. A binary that is missing a verb is a binary that would send a user to a command the download does not have.
#
#   libs/deliver/check-server-binaries.sh <out-dir> <version>
set -euo pipefail
out="${1:?usage: check-server-binaries.sh <out-dir> <version>}"
version="${2:?usage: check-server-binaries.sh <out-dir> <version>}"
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
  grep -qE "^  $verb " <<< "$top" || fail "azdrive help has no line for \"$verb\""
  # shellcheck disable=SC2086  # a verb of two words is two arguments
  "$x86" help $verb >/dev/null || fail "azdrive help $verb does not end well"
done
grep -qF '### `azdrive restore db`' <<< "$("$x86" help markdown)" || fail "azdrive help markdown has no section for restore db"
grep -q 'restore db' <<< "$("$x86" man)" || fail "the man page has no entry for restore db"

# The history of a server: the app installs the timer from the text these two verbs print.
grep -q '^User=azlin-monitor' <<< "$("$x86" monitor print-unit)" || fail "azdrive monitor print-unit does not print the unit"
grep -q '^OnUnitInactiveSec=' <<< "$("$x86" monitor print-timer)" || fail "azdrive monitor print-timer does not print the timer"

# Both CPUs hold the verbs: the aarch64 file cannot run here, so its text is searched. KEY_REACH is what AzWorkspace asks for before it leaves an
# upload key on a server: a program that does not say it is refused as too old.
for text in "backup verify" "restore db" "hook install" "backup detect" "azlin-monitor" "KEY_REACH=drop"; do
  for file in "$x86" "$arm"; do grep -aqF "$text" "$file" || fail "$file has no text \"$text\""; done
done
if command -v file >/dev/null; then
  grep -qE "statically linked|static-pie linked" <<< "$(file "$x86")" || fail "the x86_64 file is not static: $(file "$x86")"
  grep -qE "ARM aarch64|aarch64" <<< "$(file "$arm")" || fail "the aarch64 file is not an aarch64 file: $(file "$arm")"
fi

echo "ok: azdrive $version has all ${#verbs[@]} verbs, on both CPUs"
