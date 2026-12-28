#!/usr/bin/env bash
# The verbs of the list, against the sshd of a CI runner: install without --key (the key of ~/.ssh), install --lan, list
# --json, install again over a server that is there, discover and announce on the runner's own network, and remove (refused while a
# proxy is in a network; then the service is stopped and does not start again, nothing on the server is deleted). Two proxies
# are installed as in smoke-rollout.sh (the first has the old names, the second is an instance). It edits ~/.ssh, adds two
# users and two services, and opens two ports. Runners only. Run it on its own runner.
#   bash libs/azproxy/smoke-verbs.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features --features server)>
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
base="$PWD/target/azproxy-verbs-smoke-$$"
export AZPROXY_HOME="$base/home"
port1=18080
port2=18081
mkdir -p "$base" ~/.ssh
# The key of the person: azproxy takes id_ed25519 of ~/.ssh when --key is not given.
if [ ! -f ~/.ssh/id_ed25519 ]; then ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519; fi
cat ~/.ssh/id_ed25519.pub >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
fingerprint="$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
login="$(id -un)@127.0.0.1"

has() { # text, file
  grep -qF -- "$1" "$2" || { echo "FAIL: \"$1\" is not in $2:"; cat "$2"; return 1; }
}
hasnt() { # text, file
  if grep -qF -- "$1" "$2"; then echo "FAIL: \"$1\" is in $2:"; cat "$2"; return 1; fi
}
active() { # service
  systemctl is-active "$1" 2>/dev/null || true
}

echo "== install without --key, and the list"
"$azproxy" install --ssh "$login" --name one --port "$port1" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" > "$base/install1.log" 2>&1 || { cat "$base/install1.log"; exit 1; }
cat "$base/install1.log"
has 'is installed on' "$base/install1.log"
"$azproxy" install --ssh "$login" --name two --instance two --port "$port2" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" > "$base/install2.log" 2>&1 || { cat "$base/install2.log"; exit 1; }
cat "$base/install2.log"
"$azproxy" list | tee "$base/list.log"
has 'one ' "$base/list.log"
has 'two ' "$base/list.log"
"$azproxy" list --json | tee "$base/list.json"
has '"name": "one"' "$base/list.json"
has '"instance": "two"' "$base/list.json"
test "$(active azproxy.service)" = active
test "$(active azproxy-two.service)" = active

echo "== install --lan: a name or address of this network is taken, a public address is refused"
"$azproxy" install --ssh "$login" --name one --port "$port1" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" --lan > "$base/lan.log" 2>&1 || { cat "$base/lan.log"; exit 1; }
cat "$base/lan.log"
has 'an address of a local network' "$base/lan.log"
has 'unchanged: it was as wanted' "$base/lan.log"
if "$azproxy" install --ssh "root@8.8.8.8" --lan --binary "$server" > "$base/public.log" 2>&1; then echo "FAIL: --lan took a public address"; exit 1; fi
cat "$base/public.log"
has 'not an address of a local network' "$base/public.log"

echo "== install --server: the login, the port, the host key and the key come from the list that AzWorkspace writes"
mkdir -p "$AZPROXY_HOME/servers"
printf 'azproxy-server 1\nwritten-by smoke-verbs.sh\nlogin %s\nssh-port 22\nhost-key %s\nkey file %s\n' "$login" "$fingerprint" "$HOME/.ssh/id_ed25519" > "$AZPROXY_HOME/servers/runner"
"$azproxy" install --server runner --name one --port "$port1" --bind 127.0.0.1 --binary "$server" > "$base/server.log" 2>&1 || { cat "$base/server.log"; exit 1; }
cat "$base/server.log"
has 'unchanged: it was as wanted' "$base/server.log"
if "$azproxy" install --server runner --ssh "$login" --binary "$server" > "$base/both.log" 2>&1; then echo "FAIL: --server and --ssh were both taken"; exit 1; fi
has 'not both' "$base/both.log"
if "$azproxy" install --server nope --binary "$server" > "$base/nope.log" 2>&1; then echo "FAIL: a server that is not in the list was taken"; exit 1; fi
has 'no server "nope"' "$base/nope.log"
test ! -e "$AZPROXY_HOME/lock" || { echo "FAIL: the lock of the folder was not put back"; exit 1; }

echo "== install again over a server that is there: it stays as it was wanted"
"$azproxy" install --ssh "$login" --name one --binary "$server" > "$base/again.log" 2>&1 || { cat "$base/again.log"; exit 1; }
cat "$base/again.log"
has 'unchanged: it was as wanted' "$base/again.log"
test "$(active azproxy.service)" = active
test "$(active azproxy-two.service)" = active

echo "== status: one line for each server, one sentence, and what to type next"
"$azproxy" status > "$base/status.log" 2>&1 || { cat "$base/status.log"; exit 1; }
cat "$base/status.log"
has '2 servers, 0 sites' "$base/status.log"
has 'no site yet' "$base/status.log"
has 'All 2 servers are ok.' "$base/status.log"
test "$(tail -n 1 "$base/status.log")" = "Next: azproxy deploy FOLDER --site HOST"
"$azproxy" status --json > "$base/status.json" 2>/dev/null || { cat "$base/status.json"; exit 1; }
python3 - "$base/status.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert [p["name"] for p in d["proxies"]] == ["one", "two"], d
assert all(p["reachable"] and p["address"] == "127.0.0.1" for p in d["proxies"]), d
assert d["sites"] == [] and d["network"] is None and d["next"].startswith("Next: "), d
PY
"$azproxy" status --long one > "$base/status-long.log" 2>&1 || { cat "$base/status-long.log"; exit 1; }
has 'listens on' "$base/status-long.log"
"$azproxy" site list > "$base/site-list0.log" 2>&1 || { cat "$base/site-list0.log"; exit 1; }
has 'no site on the servers that answered' "$base/site-list0.log"
"$azproxy" ls > "$base/ls.log" 2> "$base/ls.err"
has 'another word for list' "$base/ls.err"

echo "== discover and announce on this network"
"$azproxy" announce --name runner-box --ssh-port 22 --port "$port1" --seconds 25 > "$base/announce.log" 2>&1 &
announcer=$!
sleep 2
"$azproxy" discover --seconds 4 > "$base/discover.log" 2>&1 || true
cat "$base/discover.log"
has 'runner-box' "$base/discover.log"
has 'ssh 22' "$base/discover.log"
"$azproxy" discover --seconds 4 --json > "$base/discover.json" 2>/dev/null
has '"name": "runner-box"' "$base/discover.json"
# a second announcer on the same computer is refused with a sentence
if "$azproxy" announce --name other --seconds 2 > "$base/announce2.log" 2>&1; then echo "FAIL: a second announcer was started"; exit 1; fi
cat "$base/announce2.log"
has 'is in use' "$base/announce2.log"
wait "$announcer" || true
cat "$base/announce.log"
has 'answered' "$base/announce.log"

echo "== remove: refused while the proxy is in a network, then taken away with nothing left but what is kept"
"$azproxy" network create main one two > "$base/network.log" 2>&1
if "$azproxy" remove one --yes > "$base/remove-refused.log" 2>&1; then echo "FAIL: a proxy of a network was removed"; exit 1; fi
cat "$base/remove-refused.log"
has 'azproxy network remove main one' "$base/remove-refused.log"
test "$(active azproxy.service)" = active
"$azproxy" network remove main one two > "$base/network-remove.log" 2>&1
"$azproxy" remove two --yes > "$base/remove2.log" 2>&1 || { cat "$base/remove2.log"; exit 1; }
cat "$base/remove2.log"
has 'the service azproxy-two.service' "$base/remove2.log"
has 'the program /usr/local/bin/azproxy stays: another azproxy of this server uses it' "$base/remove2.log"
for left in /var/lib/azproxy-two /etc/azproxy/azproxy-two.conf /etc/systemd/system/azproxy-two.service; do
  if sudo test -e "$left"; then echo "FAIL: $left is still there after remove"; exit 1; fi
done
test "$(active azproxy.service)" = active
test "$(active azproxy.service)" = active
"$azproxy" remove one --yes --json > "$base/remove1.json" 2> "$base/remove1.log" || { cat "$base/remove1.log" "$base/remove1.json"; exit 1; }
cat "$base/remove1.log" "$base/remove1.json"
has '"state": "gone"' "$base/remove1.json"
for left in /var/lib/azproxy /var/lib/azrun /etc/azproxy /etc/systemd/system/azproxy.service /etc/systemd/system/azrun.service /usr/local/bin/azproxy /usr/local/bin/azrun /usr/local/lib/azrun; do
  if sudo test -e "$left"; then echo "FAIL: $left is still there after remove"; exit 1; fi
done
for user in azproxy azrun azproxy-two; do
  if id "$user" >/dev/null 2>&1; then echo "FAIL: the user $user is still there after remove"; exit 1; fi
done
"$azproxy" list | tee "$base/list-after.log"
has 'no proxies yet' "$base/list-after.log"
ls "$AZPROXY_HOME/removed-proxies" | tee "$base/removed.log"
has 'one-' "$base/removed.log"
has 'two-' "$base/removed.log"
"$azproxy" remove one --yes > "$base/remove-again.log" 2>&1 || { cat "$base/remove-again.log"; exit 1; }
has 'has nothing of azproxy' "$base/remove-again.log"
echo "ok: install without --key, with --lan and with --server, list --json, status (short, json and long), discover and announce, and remove"
