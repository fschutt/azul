#!/usr/bin/env bash
# A certificate from a certificate authority over ACME (the proof over HTTP), against Pebble, the test authority of the ACME working
# group, on the sshd of a CI runner. Two proxies on one computer stand for two servers: the first listens on 127.0.0.1 (ports 80 and 443),
# the second, an instance, on 127.0.0.2. Both answer the authority for the one host and either may be asked; one of them orders the
# certificate and the owner's computer puts it on the other. It edits ~/.ssh, adds two users and two services, and opens ports 80 and 443 on both addresses.
# A real authority is never asked: Pebble and its DNS (pebble-challtestsrv) are downloaded here, checked against their SHA-256 and run
# on this computer; the owner's program and the servers trust the root of the test authority in acme/test-roots.pem, and only the programs
# that were built with the feature acme-test-roots read that file.
# Every step is one line that opens it and one line that says how it went (`== step N ok:` or `== step N RED`); a finding does not stop
# the run unless the next steps cannot be read without it; at the end a run that is not green prints the last 40 lines of Pebble, of its
# DNS, of the journal of the two servers and of the last command of this computer.
# Runners only.
#   bash libs/azproxy/smoke-acme.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features --features server)>
# Both programs must be built with --features acme-test-roots.
# As an ordinary user, on any Linux computer, one proxy on the loopback (wildcard names, the proof over DNS, renewals, acme off, mcp):
#   bash libs/azproxy/smoke-acme.sh --here <azproxy for this computer>
set -euo pipefail
if [ "${1:-}" = --here ]; then
  shift
  exec bash "$(dirname "$0")/smoke-acme-here.sh" "$@"
fi
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
base="$PWD/target/azproxy-acme-smoke-$$"
export AZPROXY_HOME="$base/home"
host=acme.smoke.test
lost=lost.smoke.test
directory=https://localhost:14000/dir
plain1=18080
plain2=18081
other_redirect=18082
dns=http://127.0.0.1:8055
mkdir -p "$base/pebble" "$base/challtestsrv" "$AZPROXY_HOME/acme" ~/.ssh
dns_pid=""
pebble_pid=""

bad=0
steps=0
current=""
at_start=0
close_step() { # the line that says how the step that is open went
  if [ -n "$current" ]; then
    if [ "$bad" = "$at_start" ]; then echo "== step $steps ok: $current"; else echo "== step $steps RED ($((bad - at_start)) finding(s)): $current"; fi
  fi
}
step() {
  close_step
  steps=$((steps + 1))
  current="$*"
  at_start=$bad
  echo "== step $steps: $*"
}
fail() {
  echo "FAIL: $*"
  bad=$((bad + 1))
}
die() {
  fail "$*"
  exit 1
}
finish() {
  local rc=$?
  trap - EXIT
  if [ "$rc" != 0 ] && [ "$bad" = "$at_start" ]; then bad=$((bad + 1)); echo "FAIL: the step stopped with exit $rc"; fi
  close_step
  [ -n "$dns_pid" ] && kill "$dns_pid" 2> /dev/null || true
  [ -n "$pebble_pid" ] && kill "$pebble_pid" 2> /dev/null || true
  sudo pkill -f "[h]ttp.server 80 --bind 127.0.0.1" 2> /dev/null || true
  sudo pkill -x strace 2> /dev/null || true
  if [ "$rc" != 0 ] || [ "$bad" != 0 ]; then
    echo "== the end: $bad finding(s), exit $rc, $steps step(s)"
    for name in pebble challtestsrv; do
      echo "---- the last 40 lines of $name.log"
      tail -n 40 "$base/$name.log" 2> /dev/null || true
    done
    echo "---- the last 40 lines of the journal of the two servers"
    sudo journalctl -u azproxy.service -u azproxy-two.service --no-pager 2> /dev/null | tail -n 40 || true
    last="$(ls -t "$base"/*.log 2> /dev/null | grep -v -e '/pebble.log$' -e '/challtestsrv.log$' -e '/journal.log$' -e '/strace-first.log$' | head -n 1 || true)"
    echo "---- the last 40 lines of the last command of this computer: ${last:-none}"
    [ -n "$last" ] && tail -n 40 "$last" || true
    exit 1
  fi
  echo "ACME-SMOKE-OK ($steps steps)"
}
trap finish EXIT

has() { # text, file
  grep -qF -- "$1" "$2" || { fail "\"$1\" is not in $2:"; cat "$2"; }
}
hasnt() { # text, file
  if grep -qF -- "$1" "$2"; then fail "\"$1\" is in $2:"; cat "$2"; fi
}
has_i() { # text, file (any case)
  grep -qiF -- "$1" "$2" || { fail "\"$1\" is not in $2:"; cat "$2"; }
}
good() { # log, command...: the command must succeed; its words are shown
  local log="$1"
  shift
  "$@" > "$log" 2>&1 || fail "$* exited with $?"
  cat "$log"
}
refused() { # log, command...: the command must fail; its words are shown
  local log="$1"
  shift
  if "$@" > "$log" 2>&1; then fail "$* was taken and must be refused"; fi
  cat "$log"
}
sha_of() { sudo sha256sum "$1" | awk '{ print $1 }'; }
served() { # address, host: the fingerprint of the certificate the address shows for the host
  openssl s_client -connect "$1:443" -servername "$2" < /dev/null 2> /dev/null | openssl x509 -noout -fingerprint -sha256
}
# the fingerprint that the address shows for the host once it shows one that is not `not_this` (the loop that follows the files takes a
# new certificate within a few seconds)
served_after() { # address, host, not_this
  local got="" _
  for _ in $(seq 1 40); do
    got="$(served "$1" "$2" || true)"
    if [ -n "$got" ] && [ "$got" != "${3:-}" ]; then echo "$got"; return 0; fi
    sleep 1
  done
  echo "$got"
}
code_of() { # curl arguments: the status code
  curl -s -o /dev/null -w '%{http_code}' "$@" || true
}
where_is() { # service, root: how the server stands as the kernel and its folder show it (a certificate that does not come)
  local pid task
  pid="$(systemctl show -p MainPID --value "$1" 2> /dev/null || true)"
  echo "---- $1: main process ${pid:-none}"
  if [ -n "$pid" ] && [ "$pid" != 0 ]; then
    for task in /proc/"$pid"/task/*; do
      printf 'thread %s: %s | waits in %s | system call %s\n' "$(basename "$task")" "$(sudo awk '{ print "state " $3 ", user ticks " $14 ", system ticks " $15 }' "$task/stat" 2> /dev/null)" "$(sudo cat "$task/wchan" 2> /dev/null)" "$(sudo cut -d' ' -f1-3 "$task/syscall" 2> /dev/null)"
    done
    sudo ss -tanp 2> /dev/null | grep -F "pid=$pid," || echo "no socket of the server is open"
  fi
  sudo find "$2/now/sites" -maxdepth 3 -type f -name 'acme*' 2> /dev/null | sort | while read -r file; do
    echo "-- $file"
    sudo head -c 700 "$file" || true
    echo
  done
}
install_both() { # redirect port
  "$azproxy" install --ssh "$login" --key "$base/key" --name one --network main --port "$plain1" --bind 127.0.0.1 --https-bind 127.0.0.1 --https-port 443 --redirect-port "$1" --host-key "$fingerprint" --binary "$server" > "$base/install-one-$1.log" 2>&1 || { cat "$base/install-one-$1.log"; die "the first server was not installed"; }
  "$azproxy" install --ssh "$login" --key "$base/key" --name two --instance two --network main --port "$plain2" --bind 127.0.0.1 --https-bind 127.0.0.2 --https-port 443 --redirect-port "$1" --host-key "$fingerprint" --binary "$server" > "$base/install-two-$1.log" 2>&1 || { cat "$base/install-two-$1.log"; die "the second server was not installed"; }
  tail -n 3 "$base/install-one-$1.log" "$base/install-two-$1.log"
}

step "ssh for this computer, and the keys of the smoke"
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~
chmod 700 ~/.ssh
chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
sudo apt-get install -y strace > /dev/null 2>&1 || echo "strace is not there: the system calls of the first server are not written"
fingerprint="$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
login="$(id -un)@127.0.0.1"

step "Pebble and its DNS, from the release v2.10.3, checked against the SHA-256 of the files"
curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$base/pebble.tar.gz" https://github.com/letsencrypt/pebble/releases/download/v2.10.3/pebble-linux-amd64.tar.gz
curl -fsSL --connect-timeout 30 --speed-limit 1000 --speed-time 60 -o "$base/challtestsrv.tar.gz" https://github.com/letsencrypt/pebble/releases/download/v2.10.3/pebble-challtestsrv-linux-amd64.tar.gz
printf '%s  %s\n' 7e33cf3e426b67e9e647c44e8cc91683caa8ab331f7a99e5e27fcee291c4c7e2 "$base/pebble.tar.gz" 00b2c5ef525cd8ad56cda898a7cac6169a10b0fd3f2a7456fe0cec92e7b36cb6 "$base/challtestsrv.tar.gz" | sha256sum -c -
tar -xzf "$base/pebble.tar.gz" -C "$base/pebble"
tar -xzf "$base/challtestsrv.tar.gz" -C "$base/challtestsrv"
pebble="$(find "$base/pebble" -type f -name pebble | head -n 1)"
challtestsrv="$(find "$base/challtestsrv" -type f -name pebble-challtestsrv | head -n 1)"
if [ -z "$pebble" ] || [ -z "$challtestsrv" ]; then find "$base/pebble" "$base/challtestsrv"; die "the archives do not hold pebble and pebble-challtestsrv"; fi
chmod +x "$pebble" "$challtestsrv"

step "a root of our own for the address of Pebble (the owner's program and the servers trust it for their authority and for nothing else)"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/root.key" -out "$base/root.pem" -days 2 -subj "/CN=azproxy smoke test root" -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2> /dev/null
openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/pebble.key" -out "$base/pebble.csr" -subj "/CN=localhost" 2> /dev/null
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\n' > "$base/pebble.ext"
openssl x509 -req -in "$base/pebble.csr" -CA "$base/root.pem" -CAkey "$base/root.key" -CAcreateserial -out "$base/pebble.pem" -days 2 -extfile "$base/pebble.ext" 2> /dev/null
cat > "$base/pebble.json" << EOF
{
  "pebble": {
    "listenAddress": "127.0.0.1:14000",
    "managementListenAddress": "127.0.0.1:15000",
    "certificate": "$base/pebble.pem",
    "privateKey": "$base/pebble.key",
    "httpPort": 80,
    "tlsPort": 5001,
    "ocspResponderURL": "",
    "externalAccountBindingRequired": false,
    "retryAfter": { "authz": 1, "order": 1 },
    "keyAlgorithm": "ecdsa",
    "profiles": { "default": { "description": "the default of the smoke", "validityPeriod": 7776000 } }
  }
}
EOF
cp "$base/root.pem" "$AZPROXY_HOME/acme/test-roots.pem"

step "the DNS of the test bed, then Pebble (it asks that DNS for the names), and the names of the smoke"
# the DNS first: Pebble is told its address; every challenge type but the DNS itself is off (the servers answer the challenge)
"$challtestsrv" -http01 "" -https01 "" -tlsalpn01 "" -doh "" -dnsserver 127.0.0.1:8053 -management 127.0.0.1:8055 -defaultIPv4 127.0.0.1 -defaultIPv6 "" > "$base/challtestsrv.log" 2>&1 &
dns_pid=$!
PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=0 PEBBLE_AUTHZREUSE=0 "$pebble" -config "$base/pebble.json" -dnsserver 127.0.0.1:8053 > "$base/pebble.log" 2>&1 &
pebble_pid=$!
for _ in $(seq 1 60); do curl -s --cacert "$base/root.pem" -o /dev/null "$directory" && break; sleep 1; done
curl -fsS --cacert "$base/root.pem" "$directory" > "$base/directory.json" || die "Pebble does not answer"
has termsOfService "$base/directory.json"
for _ in $(seq 1 30); do curl -s -o /dev/null "$dns/" && break; sleep 1; done
curl -s -o /dev/null "$dns/" || die "the DNS of the test bed does not answer"
curl -fsS -X POST -d "{\"host\":\"$host\",\"addresses\":[\"127.0.0.1\",\"127.0.0.2\"]}" "$dns/add-a"
curl -fsS -X POST -d "{\"host\":\"$lost\",\"addresses\":[\"127.0.0.9\"]}" "$dns/add-a"
curl -fsS --cacert "$base/root.pem" https://localhost:15000/roots/0 > "$base/pebble-issuer.pem"
has 'BEGIN CERTIFICATE' "$base/pebble-issuer.pem"

step "two servers: the first has the old names, the second is an instance; HTTPS on, the redirect on a port that is not 80"
install_both "$other_redirect"
for unit in azproxy.service azproxy-two.service; do
  test "$(systemctl is-active "$unit")" = active || die "$unit is not active"
done
good "$base/network.log" "$azproxy" network
has 'main: 2 servers' "$base/network.log"
# the servers trust the root of the test authority for their authority
for root in /var/lib/azproxy /var/lib/azproxy-two; do
  user="$(basename "$root")"
  sudo install -d -m 0700 -o "$user" -g "$user" "$root/now/acme"
  sudo install -m 0600 -o "$user" -g "$user" "$base/root.pem" "$root/now/acme/test-roots.pem"
done

step "the terms are shown and nothing is made without --accept-terms"
refused "$base/terms.log" "$azproxy" cert "$host" --acme --network main --acme-directory "$directory"
has 'has terms of service' "$base/terms.log"
has '--accept-terms' "$base/terms.log"
if grep -q '^account-' <<< "$(ls "$AZPROXY_HOME/acme")"; then fail "an account key was made before the terms were accepted"; fi

step "a redirect listener that is not on port 80: every server is named and nothing is written anywhere"
refused "$base/wrong-port.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 30
has "one: the redirect listener is on port $other_redirect and the authority asks only on port 80" "$base/wrong-port.log"
has "two: the redirect listener is on port $other_redirect and the authority asks only on port 80" "$base/wrong-port.log"
has 'nothing was changed on any of them' "$base/wrong-port.log"
if [ -n "$(sudo find /var/lib/azproxy/now/acme /var/lib/azproxy-two/now/acme -name 'account-*')" ]; then fail "an account key was put on a server that was not ready"; fi
if sudo test -e "/var/lib/azproxy/now/sites/$host" || sudo test -e "/var/lib/azproxy-two/now/sites/$host"; then fail "a site folder was made on a server that was not ready"; fi

step "the redirect on port 80"
install_both 80
test "$(systemctl is-active azproxy.service)" = active && test "$(systemctl is-active azproxy-two.service)" = active || die "a service is not active"
echo "port 80 on 127.0.0.1 answers $(code_of http://127.0.0.1/), on 127.0.0.2 $(code_of http://127.0.0.2/)"

step "port 80 taken by another program: the server is named with the program"
sudo systemctl stop azproxy.service azproxy-two.service
sudo python3 -m http.server 80 --bind 127.0.0.1 > "$base/python.log" 2>&1 &
for _ in $(seq 1 20); do curl -s -o /dev/null http://127.0.0.1/ && break; sleep 0.5; done
refused "$base/taken.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 30
has_i 'port 80 is taken by' "$base/taken.log"
has 'nothing was changed on any of them' "$base/taken.log"
sudo pkill -f '[h]ttp.server 80 --bind 127.0.0.1' || true
sudo systemctl start azproxy.service azproxy-two.service
for _ in $(seq 1 30); do curl -s -o /dev/null http://127.0.0.1/ && curl -s -o /dev/null http://127.0.0.2/ && break; sleep 1; done

step "the certificate: one server asks Pebble and the other takes it, the account key is the same on both and is not printed"
first_pid="$(systemctl show -p MainPID --value azproxy.service)"
if command -v strace > /dev/null && [ -n "$first_pid" ] && [ "$first_pid" != 0 ]; then
  sudo timeout 400 strace -f -tt -s 120 -e 'trace=!nanosleep,clock_nanosleep,restart_syscall' -p "$first_pid" -o "$base/strace-first.log" > /dev/null 2>&1 &
fi
good "$base/cert1.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 120
if [ "$bad" != "$at_start" ]; then
  where_is azproxy.service /var/lib/azproxy || true
  where_is azproxy-two.service /var/lib/azproxy-two || true
  sudo pkill -x strace || true
  sleep 1
  echo "---- the last 80 lines of the system calls of the first server"
  tail -n 80 "$base/strace-first.log" 2> /dev/null || true
fi
hasnt 'PRIVATE KEY' "$base/cert1.log"
has 'you agreed to the terms of service' "$base/cert1.log"
has 'one: ' "$base/cert1.log"
has 'two: ' "$base/cert1.log"
grep -q '^Next: azproxy status --network main' <<< "$(tail -n 1 "$base/cert1.log")" || fail "the last line is not the next step: $(tail -n 1 "$base/cert1.log")"
# The account of a network has the id of the network in its name.
account="$(ls "$AZPROXY_HOME"/acme/account-*.key | head -n 1)"
key_name="$(basename "$account")"
for root in /var/lib/azproxy /var/lib/azproxy-two; do
  user="$(basename "$root")"
  sudo test -f "$root/now/sites/$host/tls/bundle.pem" || fail "$root has no certificate for $host"
  test "$(sudo stat -c '%a %U' "$root/now/acme/$key_name")" = "600 $user" || fail "the account key of $root is not mode 600 and the service user's: $(sudo stat -c '%a %U' "$root/now/acme/$key_name")"
  test "$(sudo stat -c '%a' "$root/now/acme")" = 700 || fail "the folder of the account key of $root is not mode 700"
  test "$(sudo stat -c '%a %U' "$root/now/sites/$host/tls/bundle.pem")" = "600 $user" || fail "the certificate file of $root is not mode 600 and the service user's"
done
test "$(stat -c %a "$account")" = 600 || fail "the account key of this computer is not mode 600"
account_sha="$(sha_of "$account")"
{ [ "$(sha_of /var/lib/azproxy/now/acme/$key_name)" = "$account_sha" ] && [ "$(sha_of /var/lib/azproxy-two/now/acme/$key_name)" = "$account_sha" ]; } || fail "the account key is not the same on this computer and on both servers"
thumbprint="$(sudo cat "/var/lib/azproxy/now/acme/${key_name%.key}.thumbprint")"
[ "$thumbprint" = "$(sudo cat "/var/lib/azproxy-two/now/acme/${key_name%.key}.thumbprint")" ] || fail "the thumbprint differs between the servers"
first1="$(served_after 127.0.0.1 "$host" "")"
first2="$(served_after 127.0.0.2 "$host" "")"
if [ -z "$first1" ] || [ -z "$first2" ]; then fail "a server shows no certificate for $host"; fi
[ "$first1" = "$first2" ] || fail "the two servers show two certificates: one of them orders for the network"
# a visitor's browser would check the chain against the root of Pebble's issuer: here it is the one that Pebble publishes
for address in 127.0.0.1 127.0.0.2; do
  curl -sS --cacert "$base/pebble-issuer.pem" --resolve "$host:443:$address" -o /dev/null "https://$host/" || fail "the chain that $address shows does not lead to the root of the authority"
done
sudo journalctl -u azproxy.service -u azproxy-two.service --no-pager > "$base/journal.log"
hasnt 'PRIVATE KEY' "$base/journal.log"
has 'certificate issued' "$base/journal.log"

step "the answer to the authority: every server answers every token for the host with the token and the thumbprint, and with nothing else"
for address in 127.0.0.1 127.0.0.2; do
  body="$(curl -s -H "Host: $host" -D "$base/head-$address.txt" "http://$address/.well-known/acme-challenge/some-token_1")"
  [ "$body" = "some-token_1.$thumbprint" ] || fail "$address answered \"$body\""
  has 'HTTP/1.1 200' "$base/head-$address.txt"
  has_i 'content-type: application/octet-stream' "$base/head-$address.txt"
  lowered="$(tr 'A-Z' 'a-z' < "$base/head-$address.txt")"
  case "$lowered" in *cache-control*|*set-cookie*|*location*) fail "the answer of $address has a header that a challenge has none of" ;; esac
  [ "$(code_of -H "Host: $host" "http://$address/.well-known/acme-challenge/$(printf 't%.0s' $(seq 1 129))")" = 404 ] || fail "$address: a token of 129 characters was answered"
  [ "$(code_of -H "Host: $host" "http://$address/.well-known/acme-challenge/a%0d%0aSet-Cookie:%20x")" = 400 ] || fail "$address: a token with a line break was not refused with 400"
  [ "$(code_of -H "Host: evil.test" "http://$address/.well-known/acme-challenge/some-token_1")" = 404 ] || fail "$address: a host that is no site was answered"
  [ "$(code_of -X POST -H "Host: $host" "http://$address/.well-known/acme-challenge/some-token_1")" != 200 ] || fail "$address: a POST was answered"
done

step "the status says how the renewal stands"
good "$base/status1.log" "$azproxy" status --long --network main
has 'renews it by itself' "$base/status1.log"
good "$base/list1.log" "$azproxy" site list --network main
has 'renews by itself' "$base/list1.log"

step "a new certificate on both servers, the authority asked only at the second server: the key of the account does not change, the certificate does"
# every challenge of this step is fetched from 127.0.0.2: the first server's order is answered by the second server
curl -fsS -X POST -d "{\"host\":\"$host\"}" "$dns/clear-a"
curl -fsS -X POST -d "{\"host\":\"$host\",\"addresses\":[\"127.0.0.2\"]}" "$dns/add-a"
good "$base/cert2.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --renew --wait 120
{ [ "$(sha_of "$account")" = "$account_sha" ] && [ "$(sha_of /var/lib/azproxy/now/acme/$key_name)" = "$account_sha" ] && [ "$(sha_of /var/lib/azproxy-two/now/acme/$key_name)" = "$account_sha" ]; } || fail "the account key changed in a renewal"
second1="$(served_after 127.0.0.1 "$host" "$first1")"
second2="$(served_after 127.0.0.2 "$host" "$first2")"
{ [ "$second1" != "$first1" ] && [ "$second2" != "$first2" ]; } || fail "a certificate did not change after --renew: $first1 -> $second1, $first2 -> $second2"
# without --renew a server that has a certificate asks for nothing
good "$base/cert3.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 30
{ [ "$(served 127.0.0.1 "$host")" = "$second1" ] && [ "$(served 127.0.0.2 "$host")" = "$second2" ]; } || fail "a command that is run again without --renew changed a certificate"

step "a host whose name leads to no server: the authority's words are the server's note"
refused "$base/lost.log" "$azproxy" cert "$lost" --acme --network main --accept-terms --acme-directory "$directory" --wait 90
has 'URGENT: no certificate' "$base/lost.log"
has 'did not give one 1 time' "$base/lost.log"
[ "$(sha_of "$account")" = "$account_sha" ] || fail "the account key changed"
good "$base/status2.log" "$azproxy" status --long --network main
has 'URGENT: no certificate' "$base/status2.log"

step "acme off: the settings are gone from both servers, and the certificate in place serves on"
good "$base/off.log" "$azproxy" acme off "$host" --network main
has "one: $host is off ACME; certificate serving" "$base/off.log"
has "two: $host is off ACME; certificate serving" "$base/off.log"
if sudo test -e "/var/lib/azproxy/now/sites/$host/acme.txt" || sudo test -e "/var/lib/azproxy-two/now/sites/$host/acme.txt"; then fail "acme off left the settings on a server"; fi
{ [ "$(served 127.0.0.1 "$host")" = "$second1" ] && [ "$(served 127.0.0.2 "$host")" = "$second2" ]; } || fail "acme off changed the certificate that is served"

step "a server that leaves: the account whose key it knows is ended, and the one that stays has a new account"
good "$base/leave.log" "$azproxy" network remove two
has 'The new ACME account of the network main is on one' "$base/leave.log"
has 'The old ACME account of the network main is ended: its key is good for nothing' "$base/leave.log"
has 'What two still shows of the websites from before gets no new certificate there' "$base/leave.log"
left_sha="$(sha_of "$account")"
[ "$left_sha" != "$account_sha" ] || fail "the removal kept the account that the server knows"
[ "$(sha_of /var/lib/azproxy/now/acme/$key_name)" = "$left_sha" ] || fail "the server that stayed has not the new key after the removal"
good "$base/cert4.log" "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --new-account --wait 120
[ "$(sha_of "$account")" != "$left_sha" ] || fail "--new-account kept the old key"
[ "$(sha_of /var/lib/azproxy/now/acme/$key_name)" = "$(sha_of "$account")" ] || fail "the server that stayed has not the new key"
if sudo test -e "/var/lib/azproxy-two/now/acme/$key_name"; then fail "the server that left has an account in the folder of now"; fi
