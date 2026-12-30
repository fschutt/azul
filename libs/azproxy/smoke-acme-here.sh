#!/usr/bin/env bash
# A certificate over ACME against Pebble (the test authority of the ACME working group) as an ordinary user on one Linux computer: no
# root, no sshd, no service, ports of the loopback above 1024. One proxy of its own state folder (`azproxy serve`) and the commands with
# --root. What it shows, each in one step: HTTPS with a self-signed pair before there is a certificate; the certificate over HTTP taken
# without a restart; a renewal that nobody asks for; one certificate for a host and a wildcard over DNS, renewed by the proxy itself, on
# every site it names; `azproxy acme off`; the read tools of `azproxy mcp` against this proxy. Then two servers of a network, each an sshd of
# this user with a home folder of its own, and the commands of the owner's computer over ssh (the proof over DNS, because port 80 needs root),
# with certificates of 90 days: a file that was made by hand is replaced at once, a computer that never saw the host keeps its names, the same
# command twice orders once, a new name is ordered now, and a try that failed is a status that is not 0 with the reason as the last line.
# The certificates of the first authority are good for two minutes, so the proxy finds each of them due after 80 seconds (a third of the
# lifetime before the end): that is how a renewal is seen here without waiting 60 days. A real authority is never asked: Pebble and its DNS are checked against their
# SHA-256 and run here, and only a program built with the feature acme-test-roots trusts their root.
#   bash libs/azproxy/smoke-acme.sh --here <azproxy built with --features acme-test-roots>
# It works in ./target/azproxy-acme-here-<pid> and leaves its logs there when it is not green. PEBBLE_DIR names a folder that keeps the
# two archives between runs.
set -euo pipefail
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
base="$PWD/target/azproxy-acme-here-$$"
keep="${PEBBLE_DIR:-$base}"
export AZPROXY_HOME="$base/home"
root="$base/state"
host=www.smoke.test
apex=smoke.test
shop=shop.smoke.test
port="${SMOKE_PORT:-26500}"
plain=$port https=$((port + 1)) redirect=$((port + 2)) ca=$((port + 3)) ca_admin=$((port + 4)) dns=$((port + 5)) dns_admin=$((port + 6)) tls_unused=$((port + 7)) long_ca=$((port + 8)) long_admin=$((port + 9))
directory="https://localhost:$ca/dir"
mkdir -p "$base/pebble" "$base/challtestsrv" "$AZPROXY_HOME/acme" "$keep"
pids=()
bad=0
steps=0

step() { steps=$((steps + 1)); echo "== step $steps: $*"; }
fail() { echo "FAIL: $*"; bad=$((bad + 1)); }
trusts_the_test() { # the folder of a server: the root of the test authority goes into the folder of the network that the server is in
  mkdir -p "$1/now/acme"
  chmod 700 "$1/now/acme"
  install -m 0600 "$base/root.pem" "$1/now/acme/test-roots.pem"
}
die() { fail "$*"; exit 1; }
finish() {
  local rc=$? pid
  trap - EXIT
  for pid in "${pids[@]:-}"; do [ -n "$pid" ] && kill "$pid" 2> /dev/null || true; done
  if [ "$rc" != 0 ] || [ "$bad" != 0 ]; then
    for name in serve pebble challtestsrv pebble-long serve-one serve-two; do echo "---- the last 40 lines of $name.log"; tail -n 40 "$base/$name.log" 2> /dev/null || true; done
    echo "ACME-HERE-RED: $bad finding(s), exit $rc, step $steps; the logs are in $base"
    exit 1
  fi
  rm -rf "$base"
  echo "ACME-HERE-OK ($steps steps)"
}
trap finish EXIT
has() { grep -qF -- "$1" "$2" || { fail "\"$1\" is not in $2:"; cat "$2"; }; }
hasnt() { if grep -qF -- "$1" "$2"; then fail "\"$1\" is in $2:"; cat "$2"; fi; }
run() { # log, command...
  local log="$1"
  shift
  "$@" > "$log" 2>&1 || fail "$* exited with $?"
  cat "$log"
}
leaf() { openssl s_client -connect "127.0.0.1:$https" -servername "$1" < /dev/null 2> /dev/null | openssl x509 2> /dev/null; } # the certificate for a name
print_of() { openssl x509 -noout -fingerprint -sha256 2> /dev/null; }
served() { leaf "$1" | print_of || true; }
served_after() { # name, not_this, seconds: the fingerprint once it is another one
  local got="" _
  for _ in $(seq 1 "$3"); do
    got="$(served "$1")"
    if [ -n "$got" ] && [ "$got" != "$2" ]; then echo "$got"; return 0; fi
    sleep 1
  done
  return 1
}
wait_for() { # seconds, command...
  local _ most="$1"
  shift
  for _ in $(seq 1 "$most"); do "$@" > /dev/null 2>&1 && return 0; sleep 1; done
  return 1
}

step "Pebble and its DNS, from the release v2.10.3, checked against the SHA-256 of the files"
for name in pebble pebble-challtestsrv; do
  [ -f "$keep/$name.tar.gz" ] || curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$keep/$name.tar.gz" "https://github.com/letsencrypt/pebble/releases/download/v2.10.3/$name-linux-amd64.tar.gz"
done
printf '%s  %s\n' 7e33cf3e426b67e9e647c44e8cc91683caa8ab331f7a99e5e27fcee291c4c7e2 "$keep/pebble.tar.gz" 00b2c5ef525cd8ad56cda898a7cac6169a10b0fd3f2a7456fe0cec92e7b36cb6 "$keep/pebble-challtestsrv.tar.gz" | sha256sum -c -
tar -xzf "$keep/pebble.tar.gz" -C "$base/pebble"
tar -xzf "$keep/pebble-challtestsrv.tar.gz" -C "$base/challtestsrv"
pebble="$(find "$base/pebble" -type f -name pebble | head -n 1)"
challtestsrv="$(find "$base/challtestsrv" -type f -name pebble-challtestsrv | head -n 1)"
[ -n "$pebble" ] && [ -n "$challtestsrv" ] || die "the archives do not hold pebble and pebble-challtestsrv"
chmod +x "$pebble" "$challtestsrv"

step "the authority: a root of our own for its address, certificates of two minutes, port $redirect as the port 80 it asks"
ec=(-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes)
openssl req -x509 "${ec[@]}" -keyout "$base/root.key" -out "$base/root.pem" -days 2 -subj "/CN=azproxy smoke test root" -addext "keyUsage=critical,keyCertSign,cRLSign" 2> /dev/null
openssl req "${ec[@]}" -keyout "$base/pebble.key" -out "$base/pebble.csr" -subj "/CN=localhost" 2> /dev/null
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' > "$base/pebble.ext"
openssl x509 -req -in "$base/pebble.csr" -CA "$base/root.pem" -CAkey "$base/root.key" -CAcreateserial -out "$base/pebble.pem" -days 2 -extfile "$base/pebble.ext" 2> /dev/null
cat > "$base/pebble.json" << EOF
{ "pebble": { "listenAddress": "127.0.0.1:$ca", "managementListenAddress": "127.0.0.1:$ca_admin", "certificate": "$base/pebble.pem", "privateKey": "$base/pebble.key",
  "httpPort": $redirect, "tlsPort": $tls_unused, "ocspResponderURL": "", "externalAccountBindingRequired": false, "retryAfter": { "authz": 1, "order": 1 }, "keyAlgorithm": "ecdsa",
  "profiles": { "default": { "description": "two minutes", "validityPeriod": 120 } } } }
EOF
cp "$base/root.pem" "$AZPROXY_HOME/acme/test-roots.pem"
"$challtestsrv" -http01 "" -https01 "" -tlsalpn01 "" -doh "" -dnsserver "127.0.0.1:$dns" -management "127.0.0.1:$dns_admin" -defaultIPv4 127.0.0.1 -defaultIPv6 "" > "$base/challtestsrv.log" 2>&1 &
pids+=($!)
PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=0 PEBBLE_AUTHZREUSE=0 "$pebble" -config "$base/pebble.json" -dnsserver "127.0.0.1:$dns" > "$base/pebble.log" 2>&1 &
pids+=($!)
wait_for 60 curl -fsS --cacert "$base/root.pem" "$directory" || die "Pebble does not answer"
curl -fsS --cacert "$base/root.pem" "https://localhost:$ca_admin/roots/0" > "$base/issuer.pem"

step "a proxy of this user with two sites, and no certificate: HTTPS answers with a self-signed pair for each name"
"$azproxy" keygen --root "$root" > /dev/null
trusts_the_test "$root"
"$azproxy" control-key > "$base/control.pub"
"$azproxy" trust "$base/control.pub" --root "$root" > /dev/null
for name in "$host" "$shop"; do
  mkdir -p "$base/$name"
  "$azproxy" template init static "$base/$name/site" > /dev/null
  sed -i "s/site\.example\.org/$name/" "$base/$name/site/azproxy.json"
  "$azproxy" deploy "$base/$name/site" --root "$root" --site "$name" > "$base/deploy-$name.log" 2>&1 || { cat "$base/deploy-$name.log"; die "$name was not deployed"; }
done
printf 'azproxy-config 1\nroot %s\nbind 127.0.0.1\nport %s\npoll 5\nhttps-bind 127.0.0.1\nhttps-port %s\nredirect-port %s\n' "$root" "$plain" "$https" "$redirect" > "$base/azproxy.conf"
"$azproxy" serve --config "$base/azproxy.conf" > "$base/serve.log" 2>&1 &
proxy=$!
pids+=("$proxy")
wait_for 30 curl -s -o /dev/null "http://127.0.0.1:$plain/" || die "the proxy does not answer"
for name in "$host" "$shop"; do
  leaf "$name" > "$base/self-$name.pem"
  grep -q 'does match' <<< "$(openssl x509 -in "$base/self-$name.pem" -noout -checkhost "$name")" || fail "the self-signed pair is not for $name"
  [ "$(openssl x509 -in "$base/self-$name.pem" -noout -subject | cut -d= -f2-)" = "$(openssl x509 -in "$base/self-$name.pem" -noout -issuer | cut -d= -f2-)" ] || fail "$name: the pair is not self-signed"
  openssl verify -x509_strict -purpose sslserver -CAfile "$base/self-$name.pem" "$base/self-$name.pem" || fail "$name: openssl does not take the pair as it is"
  got="$(curl -s -o /dev/null -w '%{http_code}' --cacert "$base/self-$name.pem" --resolve "$name:$https:127.0.0.1" "https://$name:$https/")"
  [ "$got" = 200 ] || fail "$name answered $got over HTTPS with its self-signed pair"
done
run "$base/status-self.log" "$azproxy" status --config "$base/azproxy.conf"
has 'certificate   self-signed' "$base/status-self.log"

step "the certificate over HTTP takes the place of the self-signed pair, in the same process"
self="$(print_of < "$base/self-$host.pem")"
run "$base/cert-http.log" "$azproxy" cert "$host" --acme --root "$root" --accept-terms --acme-directory "$directory"
hasnt 'PRIVATE KEY' "$base/cert-http.log"
first="$(served_after "$host" "$self" 60)" || die "no certificate of the authority after a minute"
kill -0 "$proxy" || die "the proxy ended"
grep -q Pebble <<< "$(leaf "$host" | openssl x509 -noout -issuer)" || fail "the certificate is not from Pebble"
got="$(curl -s -o /dev/null -w '%{http_code}' --cacert "$base/issuer.pem" --resolve "$host:$https:127.0.0.1" "https://$host:$https/")"
[ "$got" = 200 ] || fail "$host answered $got to a visitor who trusts the authority"
[ "$(served "$shop")" = "$(print_of < "$base/self-$shop.pem")" ] || fail "$shop lost its self-signed pair"
run "$base/status-acme.log" "$azproxy" status --config "$base/azproxy.conf" --site "$host"
has 'certificate   serving' "$base/status-acme.log"

step "a renewal that nobody asks for"
sleep 25
[ "$(served "$host")" = "$first" ] || fail "the certificate was renewed long before it was due"
second="$(served_after "$host" "$first" 100)" || fail "the certificate was not renewed"

step "one certificate for a host and a wildcard: refused over HTTP, issued over DNS by the proxy itself, and on every site that it names"
if "$azproxy" cert "$host" --acme --root "$root" --accept-terms --acme-directory "$directory" --name "*.$apex" > "$base/wild-http.log" 2>&1; then fail "a wildcard was taken for the proof over HTTP"; fi
has '--dns-01' "$base/wild-http.log"
echo "$dns_admin" > "$base/dns-admin"
cat > "$base/hook.sh" << 'EOF'
#!/bin/sh
here="$(dirname "$0")"
echo "$1 $2 $TOKEN" >> "$here/hook.log"
dns="http://127.0.0.1:$(cat "$here/dns-admin")"
case "$1" in
  present) curl -fsS -X POST -d "{\"host\":\"_acme-challenge.$2.\",\"value\":\"$3\"}" "$dns/set-txt" ;;
  cleanup) curl -fsS -X POST -d "{\"host\":\"_acme-challenge.$2.\"}" "$dns/clear-txt" ;;
esac
EOF
chmod 700 "$base/hook.sh"
TOKEN=hook-secret-1 run "$base/cert-dns.log" "$azproxy" cert "$host" --acme --root "$root" --accept-terms --acme-directory "$directory" --name "$apex" --name "*.$apex" --dns-hook "$base/hook.sh" --dns-hook-env TOKEN --dns-wait 0 --renew
hasnt hook-secret "$base/cert-dns.log"
self="$(print_of < "$base/self-$shop.pem")"
shop1="$(served_after "$shop" "$self" 60)" || die "$shop did not get the certificate that names it"
leaf "$shop" | openssl x509 -noout -ext subjectAltName > "$base/names.txt"
has "DNS:*.$apex" "$base/names.txt"
has "DNS:$apex" "$base/names.txt"
got="$(curl -s -o /dev/null -w '%{http_code}' --cacert "$base/issuer.pem" --resolve "$shop:$https:127.0.0.1" "https://$shop:$https/")"
[ "$got" = 200 ] || fail "$shop answered $got under the wildcard"
[ "$(stat -c %a "$root/now/sites/$host/acme-dns.txt")" = 600 ] || fail "what writes the DNS record can be read by others"
count="$(grep -c '^present ' "$base/hook.log")"
[ "$count" -ge 2 ] || fail "the hook was called $count times for two names"
grep -q "^present $apex hook-secret-1\$" "$base/hook.log" || { fail "the hook did not get its words and its variable"; cat "$base/hook.log"; }

step "the renewal over DNS, by the proxy itself, on both sites"
shop2="$(served_after "$shop" "$shop1" 120)" || fail "the wildcard was not renewed"
[ "$(grep -c '^present ' "$base/hook.log")" -gt "$count" ] || fail "the renewal did not go over DNS"
[ "$(grep -c '^present ' "$base/hook.log")" -ge 4 ] || fail "too few records for a renewal"
hasnt hook-secret "$base/serve.log"
run "$base/status-shop.log" "$azproxy" status --config "$base/azproxy.conf" --site "$shop"
has "It is the certificate of $host" "$base/status-shop.log"

step "acme off: the renewals end, the certificate in place serves on"
run "$base/off.log" "$azproxy" acme off "$host" --root "$root"
has "$host is off ACME; certificate serving until" "$base/off.log"
sleep 12 # a pass that was on its way may still put its certificate in place
last="$(served "$host")"
[ ! -e "$root/now/sites/$host/acme.txt" ] && [ ! -e "$root/now/sites/$host/acme-dns.txt" ] || fail "acme off left what renews the certificate"
sleep 95 # longer than the time after which the certificate would have been renewed
[ -n "$last" ] && [ "$(served "$host")" = "$last" ] || fail "the certificate changed after acme off"
kill -0 "$proxy" || die "the proxy ended"

step "an MCP client lists the tools and calls the ones that read, against this proxy"
{
  echo '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"smoke","version":"1"}}}'
  echo '{"jsonrpc":"2.0","method":"notifications/initialized"}'
  echo '{"jsonrpc":"2.0","id":2,"method":"tools/list"}'
  echo '{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"azproxy_sites","arguments":{}}}'
  echo '{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"azproxy_status","arguments":{}}}'
  echo "{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"tools/call\",\"params\":{\"name\":\"azproxy_versions\",\"arguments\":{\"site\":\"$shop\"}}}"
  echo "{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"tools/call\",\"params\":{\"name\":\"azproxy_rollback\",\"arguments\":{\"site\":\"$shop\"}}}"
} | "$azproxy" mcp --root "$root" > "$base/mcp.out" 2> "$base/mcp.err" || fail "azproxy mcp exited with $?"
python3 -I - "$base/mcp.out" "$host" "$shop" << 'EOF' || fail "the answers of azproxy mcp are not as they should be"
import json, sys
answers = {a["id"]: a["result"] for a in map(json.loads, open(sys.argv[1]))}
host, shop = sys.argv[2:4]
text = {n: answers[n]["content"][0]["text"] for n in (3, 4, 5, 6)}
assert sorted(answers) == [1, 2, 3, 4, 5, 6] and answers[1]["serverInfo"]["name"] == "azproxy"
assert len(answers[2]["tools"]) == 6
assert not any(answers[n]["isError"] for n in text), text
assert host in text[3] and shop in text[3] and shop in text[5], text
assert text[6].startswith("Nothing was changed."), text[6]
print(text[3])
EOF
[ ! -s "$base/mcp.err" ] || { fail "azproxy mcp wrote to its error output"; cat "$base/mcp.err"; }

step "two servers of a network over ssh, an authority whose certificates are good for 90 days, and a hand-made file on one of them"
kill "$proxy"
command -v /usr/sbin/sshd > /dev/null || die "this computer has no /usr/sbin/sshd"
sed -e "s/127.0.0.1:$ca\"/127.0.0.1:$long_ca\"/; s/127.0.0.1:$ca_admin\"/127.0.0.1:$long_admin\"/; s/\"validityPeriod\": 120/\"validityPeriod\": 7776000/" "$base/pebble.json" > "$base/pebble-long.json"
PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=0 PEBBLE_AUTHZREUSE=0 "$pebble" -config "$base/pebble-long.json" -dnsserver "127.0.0.1:$dns" > "$base/pebble-long.log" 2>&1 &
pids+=($!)
long="https://localhost:$long_ca/dir"
wait_for 60 curl -fsS --cacert "$base/root.pem" "$long" || die "the second Pebble does not answer"
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
ssh-keygen -q -t ed25519 -N '' -f "$base/host_key"
export AZPROXY_HOME="$base/owner" # a computer that has seen none of these servers
mkdir -p "$AZPROXY_HOME/proxies" "$AZPROXY_HOME/acme"
chmod 700 "$AZPROXY_HOME" "$AZPROXY_HOME/proxies"
cp "$base/root.pem" "$AZPROXY_HOME/acme/test-roots.pem"
number=10
declare -A https_of
for node in one two; do
  home="$base/$node"
  state="$home/.local/share/azproxy"
  mkdir -p "$home/.local/bin" "$home/.config/azproxy"
  cp "$azproxy" "$home/.local/bin/azproxy"
  ssh_port=$((port + number)) plain_port=$((port + number + 1)) https_of[$node]=$((port + number + 2)) redirect_port=$((port + number + 3))
  number=$((number + 4))
  "$azproxy" keygen --root "$state" > "$base/keygen-$node.txt"
  printf 'azproxy-config 1\nroot %s\nbind 127.0.0.1\nport %s\npoll 5\nhttps-bind 127.0.0.1\nhttps-port %s\nredirect-port %s\n' "$state" "$plain_port" "${https_of[$node]}" "$redirect_port" > "$home/.config/azproxy/azproxy.conf"
  printf 'azproxy-record 1\nlogin %s@127.0.0.1\nssh-port %s\nkey %s\nbind 127.0.0.1\nport %s\nbridge-public %s\nversion azproxy_0.3.0\nlink %s\nmode user\n' "$(id -un)" "$ssh_port" "$base/key" "$plain_port" "$(sed -n 's/^BRIDGE_PUBLIC=//p' "$base/keygen-$node.txt")" "$(sed -n 's/^LINK_ID=//p' "$base/keygen-$node.txt")" > "$AZPROXY_HOME/proxies/$node"
  chmod 600 "$AZPROXY_HOME/proxies/$node"
  printf 'Port %s\nListenAddress 127.0.0.1\nHostKey %s\nAuthorizedKeysFile %s\nPidFile none\nUsePAM no\nStrictModes no\nPasswordAuthentication no\nForceCommand env HOME=%s sh -s\n' "$ssh_port" "$base/host_key" "$base/key.pub" "$home" > "$base/sshd-$node.conf"
  /usr/sbin/sshd -D -e -f "$base/sshd-$node.conf" 2> "$base/sshd-$node.log" &
  pids+=($!)
  wait_for 20 sh -c 'ssh-keyscan -t ed25519 -p "$1" 127.0.0.1 2> /dev/null | grep -q ed25519' sh "$ssh_port" || { cat "$base/sshd-$node.log"; die "the sshd of $node does not answer"; }
  ssh-keyscan -t ed25519 -p "$ssh_port" 127.0.0.1 2> /dev/null >> "$AZPROXY_HOME/known_hosts"
  HOME="$home" "$azproxy" serve --config "$home/.config/azproxy/azproxy.conf" > "$base/serve-$node.log" 2>&1 &
  pids+=($!)
  wait_for 30 curl -s -o /dev/null "http://127.0.0.1:$plain_port/" || die "the proxy of $node does not answer"
done
run "$base/network.log" "$azproxy" network create main
for node in one two; do
  run "$base/network-$node.log" "$azproxy" network move "$node" main
  # The network has a folder of its own on the server, with the authorities that are trusted there.
  state="$base/$node/.local/share/azproxy"
  trusts_the_test "$state"
  mkdir -p "$state/now/sites/$host"
  chmod 700 "$state/now/sites" "$state/now/sites/$host"
done
at() { https="${https_of[$1]}"; } # the functions above look at the proxy of this server from now on
issuer() { leaf "$host" | openssl x509 -noout -issuer; }
orders() { grep -c 'POST /order-plz' "$base/pebble-long.log" || true; }
both_serve() { # name...: the two servers show one certificate of Pebble, and it is good for each name
  local name shown=() node
  for node in one two; do
    at "$node"
    shown+=("$(served "$host")")
    grep -q Pebble <<< "$(issuer)" || fail "$node: the certificate is not from Pebble: $(issuer)"
    for name in "$@"; do grep -q 'does match' <<< "$(leaf "$host" | openssl x509 -noout -checkhost "$name")" || fail "$node: the certificate is not for $name"; done
  done
  [ -n "${shown[0]}" ] && [ "${shown[0]}" = "${shown[1]}" ] || fail "the two servers do not show one certificate: ${shown[*]}"
}
two="$base/two/.local/share/azproxy"
openssl req -x509 "${ec[@]}" -keyout "$base/hand.key" -out "$base/hand.pem" -days 30 -subj "/CN=$host" -addext "subjectAltName=DNS:$host" 2> /dev/null
chmod 600 "$base/hand.key"
run "$base/hand.log" "$azproxy" cert --root "$two" --site "$host" --cert "$base/hand.pem" --key "$base/hand.key"
hand="$(print_of < "$base/hand.pem")"
at two
wait_for 30 sh -c 'openssl s_client -connect "127.0.0.1:$1" -servername "$2" < /dev/null 2> /dev/null | openssl x509 -noout -fingerprint -sha256 | grep -qF -e "$3"' sh "$https" "$host" "$hand" || fail "the file that was made by hand is not served"

step "on the second server the site is put on ACME: the hand-made file, which is good for 30 days, is replaced now"
TOKEN=hook-secret-1 AZPROXY_HOME="$base/home" run "$base/net-root.log" "$azproxy" cert "$host" --acme --root "$two" --accept-terms --acme-directory "$long" --name "*.$apex" --dns-hook "$base/hook.sh" --dns-hook-env TOKEN --dns-wait 0
has 'asks localhost' "$base/net-root.log"
first="$(served_after "$host" "$hand" 60)" || fail "the hand-made file still serves after a minute"
grep -q Pebble <<< "$(issuer)" || fail "the certificate is not from Pebble"
[ "$(orders)" = 1 ] || fail "$(orders) orders for one certificate"

step "a computer that never saw the host: a name of one server is taken when it is typed, the proof is kept, and the server without a token is named"
cp "$two/now/sites/$host/acme.txt" "$base/acme-before.txt"
if "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$long" --wait 60 > "$base/net0.log" 2>&1; then fail "a name that one server says was taken over"; fi
cat "$base/net0.log"
has "*.$apex is in its certificate only on two" "$base/net0.log"
has "azproxy cert $host --acme --network main --acme-directory $long --accept-terms --name \"*.$apex\"" "$base/net0.log"
if "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$long" --wait 60 --name "*.$apex" > "$base/net1.log" 2>&1; then fail "a server without a token was taken"; fi
cat "$base/net1.log"
has "as before, the proof over DNS with the token that the servers have (says two)" "$base/net1.log"
has 'one: certificate authority: the server has no token' "$base/net1.log"
has 'nothing was changed on any of them' "$base/net1.log"
cmp "$two/now/sites/$host/acme.txt" "$base/acme-before.txt" || fail "the settings of the second server were changed"
[ ! -e "$base/one/.local/share/azproxy/now/sites/$host/acme.txt" ] || fail "the first server got settings"
install -m 0600 "$two/now/sites/$host/acme-dns.txt" "$base/one/.local/share/azproxy/now/sites/$host/acme-dns.txt"
run "$base/net2.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$long" --wait 60 --name "*.$apex"
has 'main: 2 of 2 servers have their certificate' "$base/net2.log"
has "the names of the certificate: *.$apex" "$base/net2.log"
hasnt 'PRIVATE KEY' "$base/net2.log"
hasnt hook-secret "$base/net2.log"
sleep 7
both_serve "$host" "x.$apex"

step "the same command again orders nothing, and a new name is ordered now and comes to both"
count="$(orders)"
run "$base/net3.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$long" --wait 60
sleep 12
[ "$(orders)" = "$count" ] || fail "the same request was ordered again: $count, then $(orders)"
run "$base/net4.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$long" --wait 60 --name b.other.test
has "as before, the names *.$apex" "$base/net4.log"
sleep 7
[ "$(orders)" = $((count + 1)) ] || fail "a new name made $(($(orders) - count)) orders and not one"
both_serve "$host" "x.$apex" b.other.test

step "an order that fails is a status that is not 0 with the reason as the last line, the old certificate serves, and the same command asks again"
mv "$base/hook.sh" "$base/hook.away"
printf '#!/bin/sh\nexit 3\n' > "$base/hook.sh"
chmod 700 "$base/hook.sh"
at one
old="$(served "$host")"
if "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$long" --wait 60 --name c.other.test > "$base/net5.out" 2> "$base/net5.err"; then fail "a request that failed ended with 0"; fi
cat "$base/net5.err"
grep -q 'hook.sh present .* ended with status 3' <<< "$(tail -n 1 "$base/net5.err")" || fail "the last line is not the reason: $(tail -n 1 "$base/net5.err")"
[ "$(served "$host")" = "$old" ] || fail "the certificate changed in a try that failed"
mv "$base/hook.away" "$base/hook.sh"
run "$base/net6.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$long" --wait 60
sleep 7
both_serve "$host" "x.$apex" b.other.test c.other.test

step "acme off on both servers"
run "$base/net-off.log" "$azproxy" acme off "$host" --network main
has "one: $host is off ACME; certificate serving" "$base/net-off.log"
has "two: $host is off ACME; certificate serving" "$base/net-off.log"
for node in one two; do
  for file in acme.txt acme-dns.txt acme-orderer; do [ ! -e "$base/$node/.local/share/azproxy/now/sites/$host/$file" ] || fail "$node: acme off left $file"; done
done
both_serve "$host" c.other.test
[ "$bad" = 0 ]
