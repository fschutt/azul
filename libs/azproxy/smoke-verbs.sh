#!/usr/bin/env bash
# The verbs of the list, against the sshd of a CI runner: install without --key (the key of ~/.ssh), install --lan, list
# --json, update for one proxy and for all, discover and announce on the runner's own network, and remove (refused while a
# proxy is in a network; then the service is stopped and does not start again, nothing on the server is deleted). Two proxies
# are installed as in smoke-rollout.sh (the first has the old names, the second is an instance). It edits ~/.ssh, adds two
# users and two services, and opens two ports. Runners only. Run it on its own runner.
#   bash libs/azproxy/smoke-verbs.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features)>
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

echo "== update: one proxy, then all of them, and as JSON"
"$azproxy" update one --binary "$server" > "$base/update1.log" 2>&1 || { cat "$base/update1.log"; exit 1; }
cat "$base/update1.log"
has 'unchanged: it was as wanted' "$base/update1.log"
"$azproxy" update --binary "$server" > "$base/update2.log" 2>&1 || { cat "$base/update2.log"; exit 1; }
cat "$base/update2.log"
has 'updated 2 of 2' "$base/update2.log"
"$azproxy" update --json --binary "$server" > "$base/update.json" 2> "$base/update.err" || { cat "$base/update.json" "$base/update.err"; exit 1; }
cat "$base/update.json"
has '"ok": true' "$base/update.json"
test "$(active azproxy.service)" = active
test "$(active azproxy-two.service)" = active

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

echo "== remove: refused while the proxy is in a network, then stopped and kept on the server"
"$azproxy" network create main one two > "$base/network.log" 2>&1
if "$azproxy" remove one --yes > "$base/remove-refused.log" 2>&1; then echo "FAIL: a proxy of a network was removed"; exit 1; fi
cat "$base/remove-refused.log"
has 'azproxy network remove main one' "$base/remove-refused.log"
test "$(active azproxy.service)" = active
"$azproxy" network remove main one two > "$base/network-remove.log" 2>&1
"$azproxy" remove two --yes > "$base/remove2.log" 2>&1 || { cat "$base/remove2.log"; exit 1; }
cat "$base/remove2.log"
has 'azproxy-two.service on' "$base/remove2.log"
has 'is stopped and will not start again' "$base/remove2.log"
test "$(active azproxy-two.service)" != active
test "$(systemctl is-enabled azproxy-two.service 2>/dev/null || true)" != enabled
test "$(active azproxy.service)" = active
sudo test -d /var/lib/azproxy-two
sudo test -f /etc/azproxy/azproxy-two.conf
"$azproxy" remove one --yes --json > "$base/remove1.json" 2>&1 || { cat "$base/remove1.json"; exit 1; }
cat "$base/remove1.json"
has '"stopped": "stopped"' "$base/remove1.json"
test "$(active azproxy.service)" != active
sudo test -x /usr/local/bin/azproxy
"$azproxy" list | tee "$base/list-after.log"
has 'no proxies yet' "$base/list-after.log"
ls "$AZPROXY_HOME/removed-proxies" | tee "$base/removed.log"
has 'one-' "$base/removed.log"
has 'two-' "$base/removed.log"
if "$azproxy" remove one --yes > "$base/remove-again.log" 2>&1; then echo "FAIL: a proxy that was removed was removed again"; exit 1; fi
has 'there is no proxy' "$base/remove-again.log"
echo "ok: install without --key and with --lan, list --json, update, discover and announce, remove"
