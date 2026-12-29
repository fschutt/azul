#!/usr/bin/env bash
# `node add` and `--node` against the sshd of a CI runner (it edits ~/.ssh: runners only).
# bash libs/azci/node-smoke.sh <AzCI> <static binary to install on the node>
# The node takes the program with the record that the release key signed. AZCI_TEST_RELEASE_KEY names the folder of the test
# key of this run (`bash libs/azci/release-record.sh key DIR`), and <AzCI> was built with AZCI_RELEASE_PUBLIC_KEY="$(cat DIR/release.pub)".
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
test -f "${AZCI_TEST_RELEASE_KEY:-}/release.secret" || { echo "AZCI_TEST_RELEASE_KEY names the folder of a test release key: bash libs/azci/release-record.sh key DIR"; exit 1; }
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
here="$(cd "$(dirname "$0")" && pwd)"
binary="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
base="$PWD/target/azci-node-smoke-$$"
export AZCI_HOME="$base/home"
# the master is not asked: an empty folder store stands in for it
mkdir -p "$base/nomaster"
# a copy of the program gets the record of the test key; the nodes take the copy
cp "$binary" "$base/azci-node"
bash "$here/release-record.sh" sign --key "$AZCI_TEST_RELEASE_KEY" "$base/azci-node"
binary="$base/azci-node"
echo '{"format":1,"tools":[],"tables":{}}' > "$base/nomaster/index.json"
export AZCI_MASTER_URL="$base/nomaster"
mkdir -p "$base/checkout/sub dir" ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
# what a person reads on the machine before the first contact
hostkey=$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}')

# a tool store of our own, with the Wasmer this machine got
"$azci" setup
bash "$here/make-test-tools.sh" "$base/toolstore" "$(find "$AZCI_HOME" -type f -name wasmer | head -n 1)"

echo "== node add, node ls: the node gets its Wasmer from this machine"
AZCI_TOOLS="$base/toolstore" "$azci" node add "$(id -un)@127.0.0.1" --key "$base/key" --host-key "$hostkey" --name here \
  --binary "$binary" 2>&1 | tee "$base/add.log"
grep -F 'warning: wasmer 7.6.0 is patched (test.patch): only a test' "$base/add.log"
grep -F 'sending Wasmer 7.6.0 to here' "$base/add.log"
"$azci" node ls

cd "$base/checkout"
git init -q .
echo "tracked file" > "sub dir/in put.txt"
echo "not tracked" > secret.txt
git add "sub dir"

echo "== run, wait, log, files, get on the node"
job=$("$azci" run --node here -- "cat 'sub dir/in put.txt'; ls; echo \"it's done\" > out.txt")
"$azci" wait --node here "$job"
"$azci" log --node here "$job" | tee "$base/log.txt"
grep -q 'tracked file' "$base/log.txt"
if grep -q secret.txt "$base/log.txt"; then echo "an untracked file was sent"; exit 1; fi
"$azci" files --node here "$job"
"$azci" get --node here "$job" out.txt "$base/got.txt"
grep -q "it's done" "$base/got.txt"

echo "== a secret reaches a job on the node over ssh"
# needs an AzCI built with --features test-hooks: the keyring is a file here
export AZ_KEYRING=file AZ_KEYRING_FILE="$base/keyring.json" AZ_BACKEND=headless
printf 'node-value-2718' | "$azci" secret set NODE_TOKEN
printf 'node-value-for-here' | "$azci" secret set NODE_TOKEN --runner here
job=$("$azci" run --node here --secret NODE_TOKEN -- 'printf %s "$NODE_TOKEN" > seen.txt; echo "it is $NODE_TOKEN"')
"$azci" wait --node here "$job"
"$azci" log --node here "$job" > "$base/log.txt"
grep -F 'it is ***' "$base/log.txt"
"$azci" get --node here "$job" seen.txt "$base/seen.txt"
test "$(cat "$base/seen.txt")" = node-value-for-here
"$azci" secret delete NODE_TOKEN --runner here --yes
"$azci" secret delete NODE_TOKEN --yes

echo "== a tool goes to the node from this machine"
job=$(AZCI_TOOLS="$base/toolstore" "$azci" run --node here --tool mygrep -- 'echo found 44 | mygrep found')
"$azci" wait --node here "$job" || { "$azci" log --node here "$job"; exit 1; }
"$azci" log --node here "$job" | grep 'found 44'

echo "== a tool gets the variables it reads from the attached secret store"
printf 'smoke-token-1414' | "$azci" secret set SMOKE_TOKEN
printf 'smoke-other-1732' | "$azci" secret set SMOKE_OTHER
show='echo "token is [$SMOKE_TOKEN] other is [$SMOKE_OTHER]"; test -z "$SMOKE_TOKEN" || printf %s "$SMOKE_TOKEN" > token.txt'
job=$(AZCI_TOOLS="$base/toolstore" "$azci" run --node here --store local --tool mygrep -- "$show" 2> "$base/said.log")
cat "$base/said.log"
grep -F 'secrets: this run gets SMOKE_TOKEN (read by mygrep)' "$base/said.log"
if grep -F -e smoke-token-1414 -e SMOKE_OTHER "$base/said.log"; then echo "FAIL: too much was said"; exit 1; fi
"$azci" wait --node here "$job"
# only what the tool reads, and blanked in the log
"$azci" log --node here "$job" | grep -F 'token is [***] other is []'
"$azci" get --node here "$job" token.txt "$base/token.txt"
test "$(cat "$base/token.txt")" = smoke-token-1414
# without --store no tool gets a secret by itself
job=$(AZCI_TOOLS="$base/toolstore" "$azci" run --node here --tool mygrep -- "$show")
"$azci" wait --node here "$job"
"$azci" log --node here "$job" | grep -F 'token is [] other is []'
"$azci" secret delete SMOKE_TOKEN --yes
"$azci" secret delete SMOKE_OTHER --yes

echo "== cancel, status on the node"
job=$("$azci" run --node here -- 'sleep 600')
sleep 2
"$azci" status --node here "$job"
"$azci" cancel --node here "$job"
grep -q cancelled <<< "$("$azci" status --node here "$job")"
"$azci" status --node here
echo "NODE SMOKE OK"
