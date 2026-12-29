#!/usr/bin/env bash
# Tools of the tool store inside a job, on Linux and macOS: a package, a single program, a
# patched tool, the variables a tool reads from the attached secret store, and Wasmer itself
# from the store.
#   bash libs/azci-tools-smoke.sh <AzCI built with --features test-hooks>
# The keyring is a file and HOME a folder under target/, so neither the system keyring nor
# ~/.azlin is touched. The master is an empty folder: nothing is fetched from the internet
# but Wasmer from the tool store (once, with AZCI_MASTER_URL unset for that one command) and the package of grep.
set -euo pipefail
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
here="$(cd "$(dirname "$0")" && pwd)"
base="$PWD/target/azci-tools-$$"
mkdir -p "$base/user" "$base/checkout" "$base/nomaster" "$base/empty"
export HOME="$base/user" AZCI_HOME="$base/home"
export AZ_KEYRING=file AZ_KEYRING_FILE="$base/keyring.json" AZ_BACKEND=headless
echo '{"format":1,"tools":[],"tables":{}}' > "$base/nomaster/index.json"
echo '{"format":1,"tools":[],"tables":{}}' > "$base/empty/index.json"
export AZCI_MASTER_URL="$base/nomaster"
cd "$base/checkout"
git init -q .
echo "tracked file" > input.txt
git add input.txt

echo "== Wasmer: from the tool store, the only source"
env -u AZCI_MASTER_URL "$azci" setup 2> "$base/setup.log"
cat "$base/setup.log"
grep -q 'tools: no Wasmer here yet' "$base/setup.log"
if grep -qi 'github' "$base/setup.log"; then echo "the setup named github"; exit 1; fi
wasmer="$AZCI_HOME/wasmer/7.6.0/bin/wasmer"
test -x "$wasmer"

echo "== a tool of the tool store inside a job"
bash "$here/make-test-tools.sh" "$base/toolstore" "$wasmer"
export AZCI_TOOLS="$base/toolstore"
job=$("$azci" run --tool grep -- 'echo found 42 | grep found')
"$azci" wait "$job" || { "$azci" log "$job"; exit 1; }
grep -q 'found 42' <<< "$("$azci" log "$job")"
# a single .wasm file, and a patched one: that is said before it runs
job=$("$azci" run --tool mygrep -- 'echo found 43 | mygrep found' 2> "$base/warn.log")
cat "$base/warn.log"
grep -q 'warning: mygrep 3.12.0 is patched (a.patch): only to show the warning' "$base/warn.log"
"$azci" wait "$job" || { "$azci" log "$job"; exit 1; }
grep -q 'found 43' <<< "$("$azci" log "$job")"
if "$azci" run --tool nothing -- true; then echo "a tool that is not there was taken"; exit 1; fi

echo "== cargo and rustc get a HOME and a big stack from their defaults"
# the tool called cargo here is grep: only the name matters for the settings
job=$("$azci" run --tool cargo -- 'echo "home is $HOME"; echo found 45 | grep found')
"$azci" wait "$job" || { "$azci" log "$job"; exit 1; }
"$azci" log "$job" | grep -F 'home is /tmp'
"$azci" log "$job" | grep -F 'found 45'

echo "== /tmp in the guest is the guest's own memory, never the host's /tmp"
# AzCI mounts only the work folder (--volume <work>:/work). If a file written to /tmp in a
# job were on the host afterwards, HOME=/tmp would put state in the host's /tmp.
marker="azci-guest-only-$$-$RANDOM"
# one name to a line: Wasmer's ls prints columns when it writes to a file
job=$("$azci" run -- "echo x > /tmp/$marker; for f in /tmp/*; do echo \"\$f\"; done > seen-in-tmp.txt")
"$azci" wait "$job" || { "$azci" log "$job"; exit 1; }
"$azci" get "$job" seen-in-tmp.txt "$base/seen-in-tmp.txt"
cat "$base/seen-in-tmp.txt"
grep -qx "/tmp/$marker" "$base/seen-in-tmp.txt" || { echo "FAIL: the guest did not write to its /tmp"; exit 1; }
if [ -e "/tmp/$marker" ]; then echo "FAIL: the guest wrote to the host's /tmp"; exit 1; fi
# and the host's /tmp is not what the guest sees
host_entry="$(ls /tmp | head -n 1)"
if [ -n "$host_entry" ] && grep -qxF -- "/tmp/$host_entry" "$base/seen-in-tmp.txt"; then
  echo "FAIL: the guest sees the host's /tmp ($host_entry)"; exit 1
fi

echo "== a tool gets the variables it reads from the attached secret store"
printf 'smoke-token-1414' | "$azci" secret set SMOKE_TOKEN
printf 'smoke-other-1732' | "$azci" secret set SMOKE_OTHER
show='echo "token is [$SMOKE_TOKEN] other is [$SMOKE_OTHER]"; test -z "$SMOKE_TOKEN" || printf %s "$SMOKE_TOKEN" > token.txt'
job=$("$azci" run --store local --tool mygrep -- "$show" 2> "$base/said.log")
cat "$base/said.log"
grep -F 'secrets: this run gets SMOKE_TOKEN (read by mygrep)' "$base/said.log"
if grep -F -e smoke-token-1414 -e smoke-other-1732 -e SMOKE_OTHER "$base/said.log"; then
  echo "FAIL: too much was said"; exit 1
fi
"$azci" wait "$job"
# only what the tool reads, and blanked in the log
"$azci" log "$job" | grep -F 'token is [***] other is []'
"$azci" get "$job" token.txt "$base/token.txt"
test "$(cat "$base/token.txt")" = smoke-token-1414
# a tool that reads none gets none, and without --store no tool gets a secret by itself
job=$("$azci" run --store local --tool grep -- "$show" 2> "$base/none.log")
"$azci" wait "$job"
"$azci" log "$job" | grep -F 'token is [] other is []'
grep -F 'secrets: this run gets none' "$base/none.log"
job=$("$azci" run --tool mygrep -- "$show")
"$azci" wait "$job"
"$azci" log "$job" | grep -F 'token is [] other is []'
"$azci" secret delete SMOKE_TOKEN --yes
"$azci" secret delete SMOKE_OTHER --yes

echo "== Wasmer itself comes from the tool store"
AZCI_HOME="$base/fresh" "$azci" setup 2> "$base/fresh.log"
cat "$base/fresh.log"
grep -q 'warning: wasmer 7.6.0 is patched (test.patch): only a test' "$base/fresh.log"
test -x "$base/fresh/wasmer/7.6.0/bin/wasmer"
job=$(AZCI_HOME="$base/fresh" "$azci" run -- 'echo ran with the Wasmer of the store')
AZCI_HOME="$base/fresh" "$azci" wait "$job"
# a store of one's own without it is an error: nothing else is asked
if AZCI_HOME="$base/none" AZCI_TOOLS="$base/empty" "$azci" setup 2> "$base/nostore.log"; then
  echo "took a Wasmer from somewhere else"; exit 1
fi
cat "$base/nostore.log"
grep -q 'the tool store has no Wasmer 7.6.0 for' "$base/nostore.log"
if grep -q github.com "$base/nostore.log"; then echo "asked beyond the user's store"; exit 1; fi
echo "TOOLS OK"
