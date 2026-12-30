#!/usr/bin/env bash
# A network of two proxies on one server, against the sshd of a CI runner: the first proxy has the names azproxy has always
# used, the second is an instance (`install --instance two`). Three sites, each on both proxies: two follow a public link
# (through the simulator), one is deployed by `azproxy deploy`. It edits ~/.ssh, adds two users and two services, and opens four ports.
# Runners only. It leaves the old smoke (smoke.sh) alone: run it on its own runner, not after it.
#   bash libs/azproxy/smoke-network.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features --features server)> <link_sim example>
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
link_sim="$(cd "$(dirname "$3")" && pwd)/$(basename "$3")"
base="$PWD/target/azproxy-network-smoke-$$"
export AZPROXY_HOME="$base/home"
port1=18080
port2=18081
link_a=18090
link_b=18091
mkdir -p "$base/a/docs" "$base/b" "$base/c" "$base/linka" "$base/linkb" ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
fingerprint="$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
login="$(id -un)@127.0.0.1"

site_file() { # folder, host: the azproxy.json that names the host of the folder
  printf '{ "format": 3, "site": { "name": "%s", "hosts": ["%s"], "kind": "static" } }\n' "$2" "$2" > "$1/azproxy.json"
}
site_file "$base/a" a.test
site_file "$base/b" b.test
site_file "$base/c" c.test

has() { # text, file
  grep -qF -- "$1" "$2" || { echo "FAIL: \"$1\" is not in $2:"; cat "$2"; return 1; }
}
hasnt() { # text, file
  if grep -qF -- "$1" "$2"; then echo "FAIL: \"$1\" is in $2:"; cat "$2"; return 1; fi
}
body_of() { # port, host
  curl -fs -H "Host: $2" "http://127.0.0.1:$1/" || true
}
# both proxies answer `want` for the host. Until then each of them answers `old` (a body that is none of the two is a failure).
# Prints how long each proxy took: a measurement, not an assertion.
wait_both() { # host, old, want, seconds
  local host="$1" old="$2" want="$3" seconds="$4" t1="" t2="" start now got1 got2
  start="$(date +%s)"
  while :; do
    now="$(date +%s)"
    got1="$(body_of "$port1" "$host")"
    got2="$(body_of "$port2" "$host")"
    for got in "$got1" "$got2"; do
      if [ "$got" != "$old" ] && [ "$got" != "$want" ] && [ -n "$got" ]; then echo "FAIL: $host answered \"$got\" while it moved from \"$old\" to \"$want\""; return 1; fi
    done
    if [ -z "$t1" ] && [ "$got1" = "$want" ]; then t1=$((now - start)); fi
    if [ -z "$t2" ] && [ "$got2" = "$want" ]; then t2=$((now - start)); fi
    if [ -n "$t1" ] && [ -n "$t2" ]; then break; fi
    if [ $((now - start)) -ge "$seconds" ]; then
      echo "FAIL: $host did not answer \"$want\" on both proxies in $seconds seconds (first: \"$got1\", second: \"$got2\")"
      "$azproxy" status --long --network main || true
      return 1
    fi
    sleep 1
  done
  echo "SKEW $host: the first proxy answered \"$want\" after $t1 s, the second after $t2 s"
}
# A proxy looks at the folders of its sites once a second. A proxy that has one site answers every host with that site, so
# a host that was just made must be in the table before it is asked for.
settle() {
  sleep 3
}
# a proxy that is not asked to change answers what it answered
same_on_both() { # host, body
  local got1 got2
  got1="$(body_of "$port1" "$1")"
  got2="$(body_of "$port2" "$1")"
  [ "$got1" = "$2" ] && [ "$got2" = "$2" ] || { echo "FAIL: $1 answers \"$got1\" and \"$got2\", expected \"$2\" on both"; return 1; }
}
pk_of() { # package log
  local found
  found="$(sed -n 's/^a link to this page ends with \(#pk=[0-9a-f]*\)$/\1/p' "$1")"
  test -n "$found" || { echo "FAIL: package printed no key for the link"; return 1; }
  echo "$found"
}

echo "== two proxies on one server: the first has the old names, the second is an instance with names of its own"
"$azproxy" install --ssh "$login" --key "$base/key" --name one --network main --port "$port1" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install1.log"
has '(changed)' "$base/install1.log"
hasnt 'instance' "$base/install1.log"
first_pid="$(systemctl show -p MainPID --value azproxy.service)"
test "$first_pid" -gt 0 || { echo "FAIL: azproxy.service has no main process"; exit 1; }
"$azproxy" install --ssh "$login" --key "$base/key" --name two --instance two --network main --port "$port2" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install2.log"
has ', instance two (changed)' "$base/install2.log"
has '[4/4] checking that azproxy-two.service is active and answers' "$base/install2.log"
test "$(systemctl show -p MainPID --value azproxy.service)" = "$first_pid" || { echo "FAIL: installing the instance restarted the first proxy"; exit 1; }
for unit in azproxy.service azproxy-two.service; do
  test "$(systemctl is-active "$unit")" = active || { echo "FAIL: $unit is not active"; exit 1; }
done
test "$(systemctl show -p User --value azproxy.service)" = azproxy || { echo "FAIL: the first service does not run as azproxy"; exit 1; }
test "$(systemctl show -p User --value azproxy-two.service)" = azproxy-two || { echo "FAIL: the instance does not run as azproxy-two"; exit 1; }
id azproxy > /dev/null && id azproxy-two > /dev/null
sudo test -f /var/lib/azproxy/bridge.key && sudo test -f /var/lib/azproxy-two/bridge.key || { echo "FAIL: a proxy has no key in its own folder"; exit 1; }
sudo test -f /etc/azproxy/azproxy.conf && sudo test -f /etc/azproxy/azproxy-two.conf || { echo "FAIL: a proxy has no settings file of its own"; exit 1; }
sudo grep -qx "port $port2" /etc/azproxy/azproxy-two.conf || { echo "FAIL: the instance does not listen on its own port"; exit 1; }
sudo grep -qx 'root /var/lib/azproxy-two' /etc/azproxy/azproxy-two.conf || { echo "FAIL: the settings of the instance name the folder of the first proxy"; exit 1; }
sudo grep -q -- '--config /etc/azproxy/azproxy-two.conf --root /var/lib/azproxy-two' /etc/systemd/system/azproxy-two.service || { echo "FAIL: the unit of the instance does not name its own settings and folder"; exit 1; }
sudo grep -q -- '--config /etc/azproxy/azproxy.conf --root /var/lib/azproxy$' /etc/systemd/system/azproxy.service || { echo "FAIL: the unit of the first proxy is not the old one"; exit 1; }
if sudo -n -u azproxy-two ls /var/lib/azproxy > /dev/null 2>&1; then echo "FAIL: the instance can read the folder of the first proxy"; exit 1; fi
if sudo -n -u azproxy ls /var/lib/azproxy-two > /dev/null 2>&1; then echo "FAIL: the first proxy can read the folder of the instance"; exit 1; fi
one_key="$(sed -n 's/^bridge-public //p' "$AZPROXY_HOME/proxies/one")"
two_key="$(sed -n 's/^bridge-public //p' "$AZPROXY_HOME/proxies/two")"
test -n "$one_key" && test -n "$two_key" && [ "$one_key" != "$two_key" ] || { echo "FAIL: the two proxies have one key"; exit 1; }
test "$(tail -n 1 "$AZPROXY_HOME/proxies/two")" = 'instance two' || { echo "FAIL: the record of the instance does not end with its name"; exit 1; }
hasnt 'instance' "$AZPROXY_HOME/proxies/one"
"$azproxy" list | tee "$base/list.log"
has 'one ' "$base/list.log"
has 'two ' "$base/list.log"

echo "== a name that is no instance is refused before anything reaches the server"
for bad in 'Two' 'x;reboot' '../etc' 'a--b' 'abcdefghijklmnopqrstuvwxy' '-a' 'a b'; do
  if "$azproxy" install --ssh "$login" --key "$base/key" --name bad --instance "$bad" --port 18099 --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" > "$base/bad.log" 2>&1; then echo "FAIL: the instance name \"$bad\" was taken"; exit 1; fi
  has 'lower case letters, digits and dashes' "$base/bad.log"
done
if id azproxy-Two > /dev/null 2>&1 || id azproxy-a > /dev/null 2>&1; then echo "FAIL: a user was made for a refused name"; exit 1; fi
test -z "$(sudo find /var/lib /etc/azproxy /etc/systemd/system -maxdepth 1 -name 'azproxy-*' ! -name 'azproxy-two*' 2>/dev/null)" || { echo "FAIL: a refused name left something on the server"; exit 1; }
test ! -e "$AZPROXY_HOME/proxies/bad" || { echo "FAIL: a refused name left a record"; exit 1; }
if "$azproxy" install --ssh "$login" --key "$base/key" --name three --instance three --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" > "$base/bad2.log" 2>&1; then echo "FAIL: an instance without a port was installed"; exit 1; fi
has '--port N' "$base/bad2.log"

echo "== install the instance again: nothing changes and the first proxy is not touched"
"$azproxy" install --ssh "$login" --key "$base/key" --name two --instance two --port "$port2" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install3.log"
has 'unchanged: it was as wanted' "$base/install3.log"
test "$(systemctl show -p MainPID --value azproxy.service)" = "$first_pid" || { echo "FAIL: the first proxy was restarted"; exit 1; }
if "$azproxy" install --ssh "$login" --key "$base/key" --name one --instance two --port "$port2" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" > "$base/taken.log" 2>&1; then echo "FAIL: the record of the first proxy was taken by an instance"; exit 1; fi
has 'the first proxy' "$base/taken.log"
test "$(sed -n 's/^bridge-public //p' "$AZPROXY_HOME/proxies/one")" = "$one_key" || { echo "FAIL: the record of the first proxy changed"; exit 1; }

echo "== a network of the two"
has 'network main: two joined, the network has 2 servers' "$base/install2.log"
"$azproxy" network 2>&1 | tee "$base/network.log"
has 'main: 2 servers' "$base/network.log"
has 'Next: azproxy deploy FOLDER --network main' "$base/network.log"
test "$(cat "$AZPROXY_HOME/networks/main")" = "$(printf 'azproxy-network 1\nepoch 0\nmember one\nmember two')" || { echo "FAIL: the network file is not what was said"; cat "$AZPROXY_HOME/networks/main"; exit 1; }
if "$azproxy" network create main > "$base/again.log" 2>&1; then echo "FAIL: a network was made twice"; exit 1; fi
has 'is there already' "$base/again.log"
"$azproxy" network create spare 2>&1 | tee "$base/spare.log"
has 'network spare: made, it has no server yet' "$base/spare.log"
"$azproxy" network delete spare 2>&1 | tee "$base/spare-gone.log"
has 'network spare: deleted' "$base/spare-gone.log"
if "$azproxy" network delete main > "$base/delete-main.log" 2>&1; then echo "FAIL: a network with servers was deleted"; exit 1; fi
has 'the network main is not empty: one, two' "$base/delete-main.log"
for proxy in one two; do
  "$azproxy" set poll-seconds=5 --proxy "$proxy" 2>&1 | tee "$base/set-$proxy.log"
  has 'the proxy was restarted and reads the new settings' "$base/set-$proxy.log"
done
sudo grep -qx 'poll-seconds 5' /var/lib/azproxy/control/limits.txt || { echo "FAIL: the first proxy did not take the setting"; exit 1; }
sudo grep -qx 'poll-seconds 5' /var/lib/azproxy-two/control/limits.txt || { echo "FAIL: the instance did not take the setting"; exit 1; }
"$azproxy" status --long --network main 2>&1 | tee "$base/status0.log"
has '== one ==' "$base/status0.log"
has '== two ==' "$base/status0.log"
has 'network main: 2 of 2 proxies answered' "$base/status0.log"

echo "== site a.test: one public link, both proxies follow it"
printf '<h1>a one</h1>' > "$base/a/index.html"
printf 'docs a' > "$base/a/docs/index.html"
"$azproxy" package "$base/a" "$base/linka/a.sdt" --version 1 2>&1 | tee "$base/package-a1.log"
has "Next: azproxy preview $base/linka/a.sdt" "$base/package-a1.log"
pk_a="$(pk_of "$base/package-a1.log")"
"$link_sim" --file "$base/linka/a.sdt" --id abcdefghijkl --port "$link_a" > "$base/link-a.log" 2>&1 &
sim_a=$!
"$link_sim" --file "$base/linkb/b.sdt" --id bcdefghijklm --port "$link_b" > "$base/link-b.log" 2>&1 &
sim_b=$!
trap 'kill "$sim_a" "$sim_b" 2>/dev/null || true' EXIT
for _ in $(seq 1 40); do curl -s -o /dev/null "http://127.0.0.1:$link_a/l/abcdefghijkl" && break; sleep 0.5; done
"$azproxy" follow "http://127.0.0.1:$link_a/l/abcdefghijkl$pk_a" --network main --site a.test 2>&1 | tee "$base/follow-a.log"
has 'network main: 2 of 2 proxies followed the link' "$base/follow-a.log"
wait_both a.test '' '<h1>a one</h1>' 120
[ "$(curl -s -H 'Host: a.test' "http://127.0.0.1:$port1/docs/")" = 'docs a' ] && [ "$(curl -s -H 'Host: a.test' "http://127.0.0.1:$port2/docs/")" = 'docs a' ] || { echo "FAIL: a file of a folder is not the same on both proxies"; exit 1; }
echo "== a new version of a.test reaches both proxies, each by its own look at the same link"
printf '<h1>a two</h1>' > "$base/a/index.html"
"$azproxy" package "$base/a" "$base/linka/a.sdt" --version 2 2>&1 | tee "$base/package-a2.log"
wait_both a.test '<h1>a one</h1>' '<h1>a two</h1>' 90
"$azproxy" status --long --network main --site a.test 2>&1 | tee "$base/status-a.log"
test "$(grep -c 'serving, version 2' "$base/status-a.log")" = 2 || { echo "FAIL: not both proxies say version 2"; cat "$base/status-a.log"; exit 1; }

echo "== site b.test: another public link, the same two proxies"
printf '<h1>b one</h1>' > "$base/b/index.html"
"$azproxy" package "$base/b" "$base/linkb/b.sdt" --version 1 2>&1 | tee "$base/package-b1.log"
pk_b="$(pk_of "$base/package-b1.log")"
for _ in $(seq 1 40); do curl -s -o /dev/null "http://127.0.0.1:$link_b/l/bcdefghijklm" && break; sleep 0.5; done
"$azproxy" follow "http://127.0.0.1:$link_b/l/bcdefghijklm$pk_b" --network main --site b.test 2>&1 | tee "$base/follow-b.log"
has 'network main: 2 of 2 proxies followed the link' "$base/follow-b.log"
settle
wait_both b.test '' '<h1>b one</h1>' 120
same_on_both a.test '<h1>a two</h1>'

echo "== site c.test: deployed to every proxy of the network (packaged once)"
printf '<h1>c one</h1>' > "$base/c/index.html"
"$azproxy" deploy "$base/c" --network main --site c.test --version 1 2>&1 | tee "$base/deploy-c1.log"
has 'network main: 2 of 2 proxies took the file' "$base/deploy-c1.log"
settle
wait_both c.test '' '<h1>c one</h1>' 60
# a deploy puts the site in the mode staged after its first version; this script wants every new file live at once
"$azproxy" site mode c.test auto --network main 2>&1 | tee "$base/c-auto.log"
has 'two: applied page seq' "$base/c-auto.log"
same_on_both a.test '<h1>a two</h1>'
same_on_both b.test '<h1>b one</h1>'
"$azproxy" status --long --network main 2>&1 | tee "$base/status1.log"
test "$(grep -c 'sites         3' "$base/status1.log")" = 2 || { echo "FAIL: not both proxies serve three sites"; cat "$base/status1.log"; exit 1; }
for host in a.test b.test c.test; do
  test "$(grep -c "site          $host" "$base/status1.log")" = 2 || { echo "FAIL: $host is not on both proxies"; exit 1; }
done
sudo test -d /var/lib/azproxy/now/sites/c.test && sudo test -d /var/lib/azproxy-two/now/sites/c.test || { echo "FAIL: a site has no folder on a proxy"; exit 1; }

echo "== a deploy with a proxy that cannot be reached: the others take the file, the exit status says it"
cp "$AZPROXY_HOME/proxies/two" "$AZPROXY_HOME/proxies/ghost"
"$azproxy" keygen --root "$base/ghost-root" > "$base/ghost-keys"
ghost_key="$(sed -n 's/^BRIDGE_PUBLIC=//p' "$base/ghost-keys")"
ghost_link="$(sed -n 's/^LINK_ID=//p' "$base/ghost-keys")"
test "${#ghost_link}" = 96 || { echo "FAIL: the ghost has no key for links"; exit 1; }
test "${#ghost_key}" = 3330 || { echo "FAIL: the key of the ghost is not the 3,330 digits of a key of suite 3"; exit 1; }
sed -i "s/^ssh-port .*/ssh-port 2/; s/^bridge-public .*/bridge-public $ghost_key/; s/^link .*/link $ghost_link/; /^instance /d" "$AZPROXY_HOME/proxies/ghost"
before="$(cat "$AZPROXY_HOME/networks/main")"
if "$azproxy" network move ghost main > "$base/move-ghost.log" 2>&1; then echo "FAIL: a server that does not answer was put into a network"; cat "$base/move-ghost.log"; exit 1; fi
cat "$base/move-ghost.log"
test "$(cat "$AZPROXY_HOME/networks/main")" = "$before" || { echo "FAIL: a refused move changed the network"; cat "$AZPROXY_HOME/networks/main"; exit 1; }
# a member that went off later: it answered when it was put in
printf 'azproxy-network 1\nepoch 0\nmember ghost\nmember one\nmember two\n' > "$AZPROXY_HOME/networks/main"
printf '<h1>c two</h1>' > "$base/c/index.html"
if "$azproxy" deploy "$base/c" --network main --site c.test --version 2 > "$base/deploy-c2.log" 2>&1; then echo "FAIL: a deploy with an unreachable proxy exited 0"; cat "$base/deploy-c2.log"; exit 1; fi
cat "$base/deploy-c2.log"
has 'network main: 2 of 3 proxies took the file; not reached, nothing was sent: ghost' "$base/deploy-c2.log"
has 'azproxy: ghost: ' "$base/deploy-c2.log"
wait_both c.test '<h1>c one</h1>' '<h1>c two</h1>' 30
"$azproxy" network remove ghost 2>&1 | tee "$base/remove-ghost.log"
has 'network main: ghost is out of it, 2 servers' "$base/remove-ghost.log"

echo "== after a proxy is taken out, both members take the next file"
printf '<h1>c three</h1>' > "$base/c/index.html"
"$azproxy" deploy "$base/c" --network main --site c.test --version 3 2>&1 | tee "$base/deploy-c3.log"
has 'network main: 2 of 2 proxies took the file' "$base/deploy-c3.log"
wait_both c.test '<h1>c two</h1>' '<h1>c three</h1>' 30

echo "== a proxy that is taken out gets no further file, and keeps what it has"
"$azproxy" network remove two 2>&1 | tee "$base/remove-two.log"
has 'network main: two is out of it, 1 server' "$base/remove-two.log"
has 'From the network before:' "$base/remove-two.log"
for host in a.test b.test c.test; do has "two: visitors of $host get the copy from the network before" "$base/remove-two.log"; done
has 'azproxy site remove HOST --from-before --proxy two' "$base/remove-two.log"
printf '<h1>c four</h1>' > "$base/c/index.html"
"$azproxy" deploy "$base/c" --network main --site c.test --version 4 2>&1 | tee "$base/deploy-c4.log"
has 'network main: 1 of 1 proxies took the file' "$base/deploy-c4.log"
for _ in $(seq 1 30); do [ "$(body_of "$port1" c.test)" = '<h1>c four</h1>' ] && break; sleep 1; done
[ "$(body_of "$port1" c.test)" = '<h1>c four</h1>' ] || { echo "FAIL: the proxy that is in the network did not take the file"; exit 1; }
[ "$(body_of "$port2" c.test)" = '<h1>c three</h1>' ] || { echo "FAIL: the proxy that was taken out lost the page it had"; exit 1; }
[ "$(body_of "$port2" a.test)" = '<h1>a two</h1>' ] || { echo "FAIL: the proxy that was taken out lost another site"; exit 1; }

echo "== the old smoke still stands: the first proxy answers for the old names"
test "$(systemctl is-active azproxy.service)" = active
"$azproxy" status --long --proxy one | tee "$base/status-one.log"
has 'sites         3' "$base/status-one.log"
"$azproxy" status --long --proxy two | tee "$base/status-two.log"
has 'sites         0' "$base/status-two.log"
has 'from before   a.test, b.test, c.test' "$base/status-two.log"
has "listens on    127.0.0.1:$port2 (plain HTTP" "$base/status-two.log"
has 'folder        /var/lib/azproxy-two' "$base/status-two.log"
has "listens on    127.0.0.1:$port1 (plain HTTP" "$base/status-one.log"
has 'folder        /var/lib/azproxy' "$base/status-one.log"
hasnt 'azproxy-two' "$base/status-one.log"
echo "ok: two proxies on one server (the first and an instance), a network of both, three sites on both (two by a public link, one by deploy), a deploy that went on after an unreachable proxy, and a proxy taken out that got no further file, on $login"
