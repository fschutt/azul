#!/usr/bin/env bash
# A certificate from a certificate authority over ACME (the proof over HTTP), against Pebble, the test authority of the ACME working
# group, on the sshd of a CI runner. Two proxies on one computer stand for two servers: the first listens on 127.0.0.1 (ports 80 and 443),
# the second, an instance, on 127.0.0.2. Both answer the authority for the one host, either may be asked, and each asks for its own
# certificate and keeps its own key. It edits ~/.ssh, adds two users and two services, and opens ports 80 and 443 on both addresses.
# A real authority is never asked: Pebble and its DNS (pebble-challtestsrv) are downloaded here, checked against their SHA-256 and run
# on this computer; the owner's program and the servers trust the root of the test authority in acme/test-roots.pem, and only the programs
# that were built with the feature acme-test-roots read that file.
# Runners only.
#   bash libs/azproxy/smoke-acme.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features)>
# Both programs must be built with --features acme-test-roots.
set -euo pipefail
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
mkdir -p "$base/pebble" "$base/challtestsrv" "$AZPROXY_HOME/acme" ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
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
has_i() { # text, file (any case)
  grep -qiF -- "$1" "$2" || { echo "FAIL: \"$1\" is not in $2:"; cat "$2"; return 1; }
}
sha_of() { sudo sha256sum "$1" | awk '{ print $1 }'; }
served() { # address, host: the fingerprint of the certificate the address shows for the host
  openssl s_client -connect "$1:443" -servername "$2" </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256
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
install_both() { # redirect port
  "$azproxy" install --ssh "$login" --key "$base/key" --name one --port "$plain1" --bind 127.0.0.1 --https-bind 127.0.0.1 --https-port 443 --redirect-port "$1" --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install-one-$1.log"
  "$azproxy" install --ssh "$login" --key "$base/key" --name two --instance two --port "$plain2" --bind 127.0.0.1 --https-bind 127.0.0.2 --https-port 443 --redirect-port "$1" --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install-two-$1.log"
}

echo "== Pebble and its DNS, from the release v2.10.3, checked against the SHA-256 of the files"
curl -fsSL -o "$base/pebble.tar.gz" https://github.com/letsencrypt/pebble/releases/download/v2.10.3/pebble-linux-amd64.tar.gz
curl -fsSL -o "$base/challtestsrv.tar.gz" https://github.com/letsencrypt/pebble/releases/download/v2.10.3/pebble-challtestsrv-linux-amd64.tar.gz
printf '%s  %s\n' 7e33cf3e426b67e9e647c44e8cc91683caa8ab331f7a99e5e27fcee291c4c7e2 "$base/pebble.tar.gz" 00b2c5ef525cd8ad56cda898a7cac6169a10b0fd3f2a7456fe0cec92e7b36cb6 "$base/challtestsrv.tar.gz" | sha256sum -c -
tar -xzf "$base/pebble.tar.gz" -C "$base/pebble"
tar -xzf "$base/challtestsrv.tar.gz" -C "$base/challtestsrv"
pebble="$(find "$base/pebble" -type f -name pebble | head -n 1)"
challtestsrv="$(find "$base/challtestsrv" -type f -name pebble-challtestsrv | head -n 1)"
test -n "$pebble" && test -n "$challtestsrv" || { echo "FAIL: the archives do not hold pebble and pebble-challtestsrv"; find "$base/pebble" "$base/challtestsrv"; exit 1; }
chmod +x "$pebble" "$challtestsrv"

echo "== a root of our own for the address of Pebble (the owner's program and the servers trust it for their authority and for nothing else)"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/root.key" -out "$base/root.pem" -days 2 -subj "/CN=azproxy smoke test root" -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" 2>/dev/null
openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/pebble.key" -out "$base/pebble.csr" -subj "/CN=localhost" 2>/dev/null
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nkeyUsage=digitalSignature\nextendedKeyUsage=serverAuth\n' > "$base/pebble.ext"
openssl x509 -req -in "$base/pebble.csr" -CA "$base/root.pem" -CAkey "$base/root.key" -CAcreateserial -out "$base/pebble.pem" -days 2 -extfile "$base/pebble.ext" 2>/dev/null
cat > "$base/pebble.json" <<EOF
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

"$challtestsrv" -http01 "" -https01 "" -tlsalpn01 "" -doh "" -dnsserver 127.0.0.1:8053 -management 127.0.0.1:8055 -defaultIPv4 127.0.0.1 -defaultIPv6 "" > "$base/challtestsrv.log" 2>&1 &
dns_pid=$!
PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=0 PEBBLE_AUTHZREUSE=0 "$pebble" -config "$base/pebble.json" -dnsserver 127.0.0.1:8053 > "$base/pebble.log" 2>&1 &
pebble_pid=$!
trap 'kill "$dns_pid" "$pebble_pid" 2>/dev/null || true; sudo pkill -f "http.server 80 --bind 127.0.0.1" 2>/dev/null || true' EXIT
for _ in $(seq 1 60); do curl -s --cacert "$base/root.pem" -o /dev/null "$directory" && break; sleep 1; done
curl -fsS --cacert "$base/root.pem" "$directory" > "$base/directory.json" || { echo "FAIL: Pebble does not answer"; cat "$base/pebble.log"; exit 1; }
has termsOfService "$base/directory.json"
for _ in $(seq 1 30); do curl -s -o /dev/null http://127.0.0.1:8055/ && break; sleep 1; done
curl -s -o /dev/null http://127.0.0.1:8055/ || { echo "FAIL: the DNS of the test bed does not answer"; cat "$base/challtestsrv.log"; exit 1; }
curl -fsS -X POST -d "{\"host\":\"$host\",\"addresses\":[\"127.0.0.1\",\"127.0.0.2\"]}" http://127.0.0.1:8055/add-a
curl -fsS -X POST -d "{\"host\":\"$lost\",\"addresses\":[\"127.0.0.9\"]}" http://127.0.0.1:8055/add-a
curl -fsS --cacert "$base/root.pem" https://localhost:15000/roots/0 > "$base/pebble-issuer.pem"
has 'BEGIN CERTIFICATE' "$base/pebble-issuer.pem"

echo "== two servers: the first has the old names, the second is an instance; HTTPS on, the redirect on a port that is not 80"
install_both "$other_redirect"
for unit in azproxy.service azproxy-two.service; do
  test "$(systemctl is-active "$unit")" = active || { echo "FAIL: $unit is not active"; exit 1; }
done
"$azproxy" network create main one two 2>&1 | tee "$base/network.log"
has 'network main: made, epoch 0, 2 proxies: one, two' "$base/network.log"
# the servers trust the root of the test authority for their authority
for root in /var/lib/azproxy /var/lib/azproxy-two; do
  user="$(basename "$root")"
  sudo install -d -m 0700 -o "$user" -g "$user" "$root/acme"
  sudo install -m 0600 -o "$user" -g "$user" "$base/root.pem" "$root/acme/test-roots.pem"
done

echo "== the terms are shown and nothing is made without --accept-terms"
if "$azproxy" cert "$host" --acme --network main --acme-directory "$directory" > "$base/terms.log" 2>&1; then echo "FAIL: a certificate was asked for without the terms being accepted"; exit 1; fi
has 'has terms of service' "$base/terms.log"
has '--accept-terms' "$base/terms.log"
ls "$AZPROXY_HOME/acme" | grep -q '^account-' && { echo "FAIL: an account key was made before the terms were accepted"; exit 1; }

echo "== a redirect listener that is not on port 80: every server is named and nothing is written anywhere"
if "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 30 > "$base/wrong-port.log" 2>&1; then echo "FAIL: a certificate was asked for with the redirect on port $other_redirect"; exit 1; fi
has "one: the redirect listener is on port $other_redirect and the authority asks only on port 80" "$base/wrong-port.log"
has "two: the redirect listener is on port $other_redirect and the authority asks only on port 80" "$base/wrong-port.log"
has 'nothing was changed on any of them' "$base/wrong-port.log"
sudo test ! -e /var/lib/azproxy/acme/account.key && sudo test ! -e /var/lib/azproxy-two/acme/account.key || { echo "FAIL: an account key was put on a server that was not ready"; exit 1; }
sudo test ! -e "/var/lib/azproxy/sites/$host" && sudo test ! -e "/var/lib/azproxy-two/sites/$host" || { echo "FAIL: a site folder was made on a server that was not ready"; exit 1; }

echo "== the redirect on port 80"
install_both 80
test "$(systemctl is-active azproxy.service)" = active && test "$(systemctl is-active azproxy-two.service)" = active || { echo "FAIL: a service is not active"; exit 1; }
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1/ | tee "$base/port80-one.log"
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.2/ | tee "$base/port80-two.log"

echo "== port 80 taken by another program: the server is named with the program"
sudo systemctl stop azproxy.service azproxy-two.service
sudo python3 -m http.server 80 --bind 127.0.0.1 > "$base/python.log" 2>&1 &
for _ in $(seq 1 20); do curl -s -o /dev/null http://127.0.0.1/ && break; sleep 0.5; done
if "$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 30 > "$base/taken.log" 2>&1; then echo "FAIL: a certificate was asked for with port 80 taken"; exit 1; fi
has_i 'port 80 is taken by' "$base/taken.log"
has 'nothing was changed on any of them' "$base/taken.log"
sudo pkill -f 'http.server 80 --bind 127.0.0.1' || true
sudo systemctl start azproxy.service azproxy-two.service
for _ in $(seq 1 30); do curl -s -o /dev/null http://127.0.0.1/ && curl -s -o /dev/null http://127.0.0.2/ && break; sleep 1; done

echo "== the certificate: both servers ask Pebble for their own, the account key is the same on both and is not printed"
"$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 120 2>&1 | tee "$base/cert1.log"
hasnt 'PRIVATE KEY' "$base/cert1.log"
has 'you agreed to the terms of service' "$base/cert1.log"
has 'one: ' "$base/cert1.log"
has 'two: ' "$base/cert1.log"
tail -n 1 "$base/cert1.log" | grep -q '^Next: azproxy status --network main' || { echo "FAIL: the last line is not the next step"; cat "$base/cert1.log"; exit 1; }
for root in /var/lib/azproxy /var/lib/azproxy-two; do
  user="$(basename "$root")"
  sudo test -f "$root/sites/$host/tls/bundle.pem" || { echo "FAIL: $root has no certificate for $host"; exit 1; }
  test "$(sudo stat -c '%a %U' "$root/acme/account.key")" = "600 $user" || { echo "FAIL: the account key of $root is not mode 600 and the service user's: $(sudo stat -c '%a %U' "$root/acme/account.key")"; exit 1; }
  test "$(sudo stat -c '%a' "$root/acme")" = 700 || { echo "FAIL: the folder of the account key of $root is not mode 700"; exit 1; }
  test "$(sudo stat -c '%a %U' "$root/sites/$host/tls/bundle.pem")" = "600 $user" || { echo "FAIL: the certificate file of $root is not mode 600"; exit 1; }
done
account="$(ls "$AZPROXY_HOME"/acme/account-main-*.key)"
test "$(stat -c %a "$account")" = 600 || { echo "FAIL: the account key of this computer is not mode 600"; exit 1; }
account_sha="$(sha_of "$account")"
[ "$(sha_of /var/lib/azproxy/acme/account.key)" = "$account_sha" ] && [ "$(sha_of /var/lib/azproxy-two/acme/account.key)" = "$account_sha" ] || { echo "FAIL: the account key is not the same on this computer and on both servers"; exit 1; }
[ "$(sudo cat /var/lib/azproxy/acme/account.thumbprint)" = "$(sudo cat /var/lib/azproxy-two/acme/account.thumbprint)" ] || { echo "FAIL: the thumbprint differs between the servers"; exit 1; }
thumbprint="$(sudo cat /var/lib/azproxy/acme/account.thumbprint)"
first1="$(served_after 127.0.0.1 "$host" "")"
first2="$(served_after 127.0.0.2 "$host" "")"
test -n "$first1" && test -n "$first2" || { echo "FAIL: a server shows no certificate for $host"; exit 1; }
[ "$first1" != "$first2" ] || { echo "FAIL: the two servers show one certificate: each asks for its own"; exit 1; }
# a visitor's browser would check the chain against the root of Pebble's issuer: here it is the one that Pebble publishes
for address in 127.0.0.1 127.0.0.2; do
  curl -sS --cacert "$base/pebble-issuer.pem" --resolve "$host:443:$address" -o /dev/null "https://$host/" || { echo "FAIL: the chain that $address shows does not lead to the root of the authority"; exit 1; }
done
sudo journalctl -u azproxy.service -u azproxy-two.service --no-pager > "$base/journal.log"
hasnt 'PRIVATE KEY' "$base/journal.log"
has 'certificate issued' "$base/journal.log"

echo "== the answer to the authority: every server answers every token for the host with the token and the thumbprint, and with nothing else"
for address in 127.0.0.1 127.0.0.2; do
  body="$(curl -s -H "Host: $host" -D "$base/head-$address.txt" "http://$address/.well-known/acme-challenge/some-token_1")"
  [ "$body" = "some-token_1.$thumbprint" ] || { echo "FAIL: $address answered \"$body\""; exit 1; }
  has 'HTTP/1.1 200' "$base/head-$address.txt"
  has_i 'content-type: application/octet-stream' "$base/head-$address.txt"
  hasnt_i=$(tr 'A-Z' 'a-z' < "$base/head-$address.txt"); case "$hasnt_i" in *cache-control*|*set-cookie*|*location*) echo "FAIL: the answer of $address has a header that a challenge has none of"; exit 1;; esac
  [ "$(curl -s -o /dev/null -w '%{http_code}' -H "Host: $host" "http://$address/.well-known/acme-challenge/$(printf 't%.0s' $(seq 1 129))")" = 404 ] || { echo "FAIL: a token of 129 characters was answered"; exit 1; }
  [ "$(curl -s -o /dev/null -w '%{http_code}' -H "Host: $host" "http://$address/.well-known/acme-challenge/a%0d%0aSet-Cookie:%20x")" = 400 ] || { echo "FAIL: a token with a line break was not refused"; exit 1; }
  [ "$(curl -s -o /dev/null -w '%{http_code}' -H "Host: evil.test" "http://$address/.well-known/acme-challenge/some-token_1")" = 404 ] || { echo "FAIL: a host that is no site was answered"; exit 1; }
  [ "$(curl -s -o /dev/null -w '%{http_code}' -X POST -H "Host: $host" "http://$address/.well-known/acme-challenge/some-token_1")" != 200 ] || { echo "FAIL: a POST was answered"; exit 1; }
done

echo "== the status says how the renewal stands"
"$azproxy" status --long --network main 2>&1 | tee "$base/status1.log"
has 'renews it by itself' "$base/status1.log"
"$azproxy" site list --network main 2>&1 | tee "$base/list1.log"
has 'renews by itself' "$base/list1.log"

echo "== a new certificate on both servers: the key of the account does not change, each server's certificate does"
"$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --renew --wait 120 2>&1 | tee "$base/cert2.log"
[ "$(sha_of "$account")" = "$account_sha" ] && [ "$(sha_of /var/lib/azproxy/acme/account.key)" = "$account_sha" ] && [ "$(sha_of /var/lib/azproxy-two/acme/account.key)" = "$account_sha" ] || { echo "FAIL: the account key changed in a renewal"; exit 1; }
second1="$(served_after 127.0.0.1 "$host" "$first1")"
second2="$(served_after 127.0.0.2 "$host" "$first2")"
[ "$second1" != "$first1" ] && [ "$second2" != "$first2" ] || { echo "FAIL: a certificate did not change after --renew"; echo "$first1 -> $second1"; echo "$first2 -> $second2"; exit 1; }
# without --renew a server that has a certificate asks for nothing
curl -s -H "Host: $host" "http://127.0.0.1:$plain1/" > /dev/null || true
"$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --wait 30 2>&1 | tee "$base/cert3.log"
[ "$(served 127.0.0.1 "$host")" = "$second1" ] && [ "$(served 127.0.0.2 "$host")" = "$second2" ] || { echo "FAIL: a command that is run again without --renew changed a certificate"; exit 1; }

echo "== a host whose name leads to no server: the authority's words are the server's note, the old certificate (none here) is not touched"
if "$azproxy" cert "$lost" --acme --network main --accept-terms --acme-directory "$directory" --wait 90 > "$base/lost.log" 2>&1; then echo "FAIL: a certificate for a host that does not answer was reported as good"; cat "$base/lost.log"; exit 1; fi
has 'URGENT: no certificate' "$base/lost.log"
has 'did not give one 1 time' "$base/lost.log"
test "$(sudo stat -c %a /var/lib/azproxy/acme/account.key)" = 600
[ "$(sha_of "$account")" = "$account_sha" ] || { echo "FAIL: the account key changed"; exit 1; }
"$azproxy" status --long --network main 2>&1 | tee "$base/status2.log"
has 'URGENT: no certificate' "$base/status2.log"

echo "== a server that leaves: the line that makes the account good for nothing for it"
"$azproxy" network remove main two 2>&1 | tee "$base/leave.log"
has "Next: azproxy cert HOST --acme --network main --new-account" "$base/leave.log"
has 'the account key of the certificate authority is still on two' "$base/leave.log"
"$azproxy" cert "$host" --acme --network main --accept-terms --acme-directory "$directory" --new-account --wait 120 2>&1 | tee "$base/cert4.log"
[ "$(sha_of "$account")" != "$account_sha" ] || { echo "FAIL: --new-account kept the old key"; exit 1; }
[ "$(sha_of /var/lib/azproxy/acme/account.key)" = "$(sha_of "$account")" ] || { echo "FAIL: the server that stayed has not the new key"; exit 1; }
[ "$(sha_of /var/lib/azproxy-two/acme/account.key)" = "$account_sha" ] || { echo "FAIL: the server that left was given the new key"; exit 1; }
echo "ACME-SMOKE-OK"
