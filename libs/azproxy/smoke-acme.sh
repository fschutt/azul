#!/usr/bin/env bash
# `cert --network NAME --site HOST --acme` against a test authority, for two proxies on the sshd of a CI runner. It edits ~/.ssh,
# adds two users and two services, opens ports, and starts two programs of the Pebble project. Runners only.
#   bash libs/azproxy/smoke-acme.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features)>
#
# THE TEST BED. Pebble (https://github.com/letsencrypt/pebble, release v2.10.3) is the test authority that the Let's Encrypt
# project publishes for ACME clients; pebble-challtestsrv of the same release is its DNS server for the DNS-01 challenge. Both are
# downloaded here, on the runner, and checked against the SHA-256 that GitHub shows for each asset of the release. A real
# certificate authority is never asked by this script. The record is really looked up: Pebble asks challtestsrv for the TXT record
# (-dnsserver), and challtestsrv has what the hook put there, so a wrong text or a record that is not there is refused.
# Known deviations from a real authority: it is a test authority (the root and the intermediate are made new at every start, the
# certificates are for 90 days and no browser trusts them), the DNS is a stand-in on a loopback port, the address of the authority
# is a loopback address with a certificate of a root made here (`--acme-trust`), the waits are short (PEBBLE_VA_NOSLEEP, retryAfter 1
# second), there are no rate limits, and PEBBLE_WFE_NONCEREJECT=10 makes it refuse one good nonce in ten, so the answer badNonce
# (and the repeat of the request) happens on its own. The validity of the certificate (90 days) is the default profile of Pebble.
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
test "$(uname -m)" = x86_64 || { echo "this script downloads the Linux x86-64 build of Pebble"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
base="$PWD/target/azproxy-acme-smoke-$$"
export AZPROXY_HOME="$base/home"
port1=18080
port2=18082
https1=18443
https2=18444
redirect1=18081
redirect2=18083
host=acme.test
directory=https://localhost:14000/dir
release=v2.10.3
pebble_sha=7e33cf3e426b67e9e647c44e8cc91683caa8ab331f7a99e5e27fcee291c4c7e2
challtestsrv_sha=00b2c5ef525cd8ad56cda898a7cac6169a10b0fd3f2a7456fe0cec92e7b36cb6
mkdir -p "$base/s" "$base/tools" ~/.ssh
trap 'kill $(jobs -p) 2>/dev/null || true' EXIT

has() { # text, file
  grep -qF -- "$1" "$2" || { echo "FAIL: \"$1\" is not in $2:"; cat "$2"; return 1; }
}
hasnt() { # text, file
  if grep -qF -- "$1" "$2"; then echo "FAIL: \"$1\" is in $2:"; cat "$2"; return 1; fi
}
mode_of() { stat -c %a "$1"; }

echo "== the test authority: Pebble and its DNS server, from the release $release, checked against their SHA-256"
fetch() { # asset name, sha256
  curl -fsSL --retry 3 -o "$base/tools/$1.tar.gz" "https://github.com/letsencrypt/pebble/releases/download/$release/$1.tar.gz"
  echo "$2  $base/tools/$1.tar.gz" | sha256sum -c -
  mkdir -p "$base/tools/$1"
  tar -xzf "$base/tools/$1.tar.gz" -C "$base/tools/$1"
}
fetch pebble-linux-amd64 "$pebble_sha"
fetch pebble-challtestsrv-linux-amd64 "$challtestsrv_sha"
pebble="$(find "$base/tools/pebble-linux-amd64" -type f -name pebble | head -n 1)"
challtestsrv="$(find "$base/tools/pebble-challtestsrv-linux-amd64" -type f -name pebble-challtestsrv | head -n 1)"
test -n "$pebble" && test -n "$challtestsrv" || { echo "FAIL: the release has no pebble and no pebble-challtestsrv:"; find "$base/tools" -type f | head -n 20; exit 1; }
chmod +x "$pebble" "$challtestsrv"

echo "== a root of our own for the address of the authority (it answers over HTTPS only)"
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/root.key" -out "$base/root.pem" -days 2 -subj "/CN=azproxy smoke root" -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign" 2>/dev/null
openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/pebble.key" -out "$base/pebble.csr" -subj "/CN=localhost" 2>/dev/null
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' > "$base/pebble.ext"
openssl x509 -req -in "$base/pebble.csr" -CA "$base/root.pem" -CAkey "$base/root.key" -CAcreateserial -out "$base/pebble.pem" -days 2 -extfile "$base/pebble.ext" 2>/dev/null
cat > "$base/pebble-config.json" <<JSON
{
  "pebble": {
    "listenAddress": "127.0.0.1:14000",
    "managementListenAddress": "127.0.0.1:15000",
    "certificate": "$base/pebble.pem",
    "privateKey": "$base/pebble.key",
    "httpPort": 5002,
    "tlsPort": 5001,
    "ocspResponderURL": "",
    "externalAccountBindingRequired": false,
    "domainBlocklist": ["blocked-domain.example"],
    "retryAfter": { "authz": 1, "order": 1 },
    "keyAlgorithm": "ecdsa",
    "profiles": { "default": { "description": "the default profile", "validityPeriod": 7776000 } }
  }
}
JSON
"$challtestsrv" -http01 "" -https01 "" -tlsalpn01 "" -dnsserver 127.0.0.1:8053 -management 127.0.0.1:8055 > "$base/challtestsrv.log" 2>&1 &
PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=10 "$pebble" -config "$base/pebble-config.json" -dnsserver 127.0.0.1:8053 -strict > "$base/pebble.log" 2>&1 &
for _ in $(seq 1 40); do
  if curl -fsS --cacert "$base/root.pem" -o /dev/null "$directory" 2>/dev/null; then break; fi
  sleep 0.5
done
curl -fsS --cacert "$base/root.pem" "$directory" > "$base/directory.json" || { echo "FAIL: Pebble does not answer"; cat "$base/pebble.log"; exit 1; }
has newOrder "$base/directory.json"

cat > "$base/hook.sh" <<'HOOK'
#!/bin/sh
set -eu
action="$1"
name="_acme-challenge.$2."
value="$3"
case "$action" in
  present) curl -fsS -d "{\"host\":\"$name\",\"value\":\"$value\"}" http://127.0.0.1:8055/set-txt > /dev/null ;;
  cleanup) curl -fsS -d "{\"host\":\"$name\"}" http://127.0.0.1:8055/clear-txt > /dev/null ;;
  *) exit 2 ;;
esac
printf '%s %s\n' "$action" "$2" >> "$(dirname "$0")/hook.log"
HOOK
chmod +x "$base/hook.sh"

ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
fingerprint="$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
login="$(id -un)@127.0.0.1"

echo "== two proxies with HTTPS on, a network of them, and a page for $host"
"$azproxy" install --ssh "$login" --key "$base/key" --name one --port "$port1" --bind 127.0.0.1 --https-bind 127.0.0.1 --https-port "$https1" --redirect-port "$redirect1" --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install1.log"
"$azproxy" install --ssh "$login" --key "$base/key" --name two --instance two --port "$port2" --bind 127.0.0.1 --https-bind 127.0.0.1 --https-port "$https2" --redirect-port "$redirect2" --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install2.log"
"$azproxy" network create main one two 2>&1 | tee "$base/network.log"
printf '<h1>acme</h1>' > "$base/s/index.html"
"$azproxy" deploy "$base/s" --network main --site "$host" --out "$base/s1.sdt" --version 1 2>&1 | tee "$base/deploy.log"
has 'network main: 2 of 2 proxies took the file' "$base/deploy.log"
for _ in $(seq 1 60); do
  [ "$(curl -s -H "Host: $host" "http://127.0.0.1:$port1/")" = '<h1>acme</h1>' ] && [ "$(curl -s -H "Host: $host" "http://127.0.0.1:$port2/")" = '<h1>acme</h1>' ] && break
  sleep 1
done

acme_args=(--network main --site "$host" --acme --acme-directory "$directory" --acme-trust "$base/root.pem" --dns-hook "$base/hook.sh" --dns-wait 0 --email smoke@acme.test --agree-terms)

echo "== the terms of the authority are not agreed by a command that does not say so"
if "$azproxy" cert --network main --site "$host" --acme --acme-directory "$directory" --acme-trust "$base/root.pem" --acme-classical --dns-hook "$base/hook.sh" --dns-wait 0 > "$base/noterms.log" 2>&1; then
  echo "FAIL: a certificate was asked for without --agree-terms"; cat "$base/noterms.log"; exit 1
fi
cat "$base/noterms.log"
has '--agree-terms' "$base/noterms.log"
test -e "$base/hook.log" && { echo "FAIL: the hook ran for a refused request"; exit 1; }
echo "ok: refused without --agree-terms"

echo "== the authority is not trusted unless it is told which root to trust"
if "$azproxy" cert --network main --site "$host" --acme --acme-directory "$directory" --dns-hook "$base/hook.sh" --dns-wait 0 --agree-terms > "$base/untrusted.log" 2>&1; then
  echo "FAIL: a certificate was asked for from an authority whose root is not trusted"; cat "$base/untrusted.log"; exit 1
fi
has 'cannot be reached' "$base/untrusted.log"
test -e "$base/hook.log" && { echo "FAIL: the hook ran for an authority that was not reachable"; exit 1; }
echo "ok: refused, the root is not trusted"

echo "== a certificate for $host, put on both proxies"
run_cert() { # log, extra flags...
  local log="$1"
  shift
  if ! "$azproxy" cert "${acme_args[@]}" "$@" > "$log" 2>&1; then
    echo "NOTE: the first try, with the post-quantum key exchange only, did not work (the lines of it follow); it is tried again with --acme-classical"
    cat "$log"
    "$azproxy" cert "${acme_args[@]}" --acme-classical "$@" > "$log" 2>&1 || { echo "FAIL: the certificate was not made:"; cat "$log"; echo "-- pebble.log"; tail -n 40 "$base/pebble.log"; exit 1; }
    echo "CLASSICAL: the authority needed a classical key exchange group"
  fi
  cat "$log"
}
run_cert "$base/cert1.log"
has 'network main: 2 of 2 proxies took the certificate' "$base/cert1.log"
has "certificate for $host" "$base/cert1.log"
hasnt 'PRIVATE KEY' "$base/cert1.log"
test "$(cat "$base/hook.log")" = "$(printf 'present %s\ncleanup %s' "$host" "$host")" || { echo "FAIL: the hook was not called once to present and once to clean up:"; cat "$base/hook.log"; exit 1; }
account="$AZPROXY_HOME/acme/account-localhost-14000.key"
bundle="$AZPROXY_HOME/acme/certificate-$host.pem"
test -f "$account" && test -f "$bundle" || { echo "FAIL: the files of the account and the certificate are not in $AZPROXY_HOME/acme"; ls -la "$AZPROXY_HOME/acme" || true; exit 1; }
test "$(mode_of "$account")" = 600 && test "$(mode_of "$bundle")" = 600 || { echo "FAIL: a key file is not mode 600"; exit 1; }
test "$(mode_of "$AZPROXY_HOME/acme")" = 700 || { echo "FAIL: the folder of the keys is not mode 700"; exit 1; }
test ! -e "$AZPROXY_HOME/lock" || { echo "FAIL: the lock of the folder was not let go"; exit 1; }
openssl x509 -in "$bundle" -noout -ext subjectAltName | tee "$base/san.log"
has "DNS:$host" "$base/san.log"
openssl x509 -in "$bundle" -noout -issuer -enddate | tee "$base/issuer.log"
has 'Pebble' "$base/issuer.log"

echo "== both proxies serve it, and a client that trusts the root of Pebble takes the chain"
curl -fsS --cacert "$base/root.pem" https://localhost:15000/roots/0 > "$base/pebble-root.pem"
leaf="$(openssl x509 -in "$bundle" -noout -fingerprint -sha256)"
for pair in "$https1" "$https2"; do
  got="$(openssl s_client -connect "127.0.0.1:$pair" -servername "$host" </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256)"
  [ "$got" = "$leaf" ] || { echo "FAIL: port $pair serves \"$got\", the certificate is \"$leaf\""; exit 1; }
  body="$(curl -sS --cacert "$base/pebble-root.pem" --resolve "$host:$pair:127.0.0.1" "https://$host:$pair/")"
  [ "$body" = '<h1>acme</h1>' ] || { echo "FAIL: the page over https on port $pair is \"$body\""; exit 1; }
done
"$azproxy" status --long --network main 2>&1 | tee "$base/status.log"
has 'certificate   serving' "$base/status.log"

echo "== the same command again: the certificate that was asked for is put on the proxies again, the authority and the hook are left alone"
cp "$account" "$base/account.before"
run_cert "$base/cert2.log"
has 'is used again' "$base/cert2.log"
has 'network main: 2 of 2 proxies took the certificate' "$base/cert2.log"
test "$(wc -l < "$base/hook.log")" = 2 || { echo "FAIL: the hook ran again for a certificate that was good:"; cat "$base/hook.log"; exit 1; }
cmp "$account" "$base/account.before" || { echo "FAIL: the account key changed"; exit 1; }

echo "== --renew asks again: another certificate with another key, the same account"
run_cert "$base/cert3.log" --renew
hasnt 'is used again' "$base/cert3.log"
has 'network main: 2 of 2 proxies took the certificate' "$base/cert3.log"
test "$(wc -l < "$base/hook.log")" = 4 || { echo "FAIL: the hook did not run for the new certificate:"; cat "$base/hook.log"; exit 1; }
cmp "$account" "$base/account.before" || { echo "FAIL: the account key changed on a renewal"; exit 1; }
renewed="$(openssl x509 -in "$bundle" -noout -fingerprint -sha256)"
[ "$renewed" != "$leaf" ] || { echo "FAIL: --renew gave the same certificate"; exit 1; }
for pair in "$https1" "$https2"; do
  got="$(openssl s_client -connect "127.0.0.1:$pair" -servername "$host" </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256)"
  [ "$got" = "$renewed" ] || { echo "FAIL: port $pair serves \"$got\" after the renewal, the certificate is \"$renewed\""; exit 1; }
done

echo "== a hook that fails stops the request, and the proxies keep the certificate they have"
if "$azproxy" cert "${acme_args[@]}" --acme-classical --renew --dns-hook /bin/false > "$base/failhook.log" 2>&1; then
  echo "FAIL: a certificate was made with a hook that fails"; cat "$base/failhook.log"; exit 1
fi
cat "$base/failhook.log"
for pair in "$https1" "$https2"; do
  got="$(openssl s_client -connect "127.0.0.1:$pair" -servername "$host" </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256)"
  [ "$got" = "$renewed" ] || { echo "FAIL: port $pair changed its certificate after a request that failed"; exit 1; }
done
test "$(openssl x509 -in "$bundle" -noout -fingerprint -sha256)" = "$renewed" || { echo "FAIL: the saved certificate was changed by a request that failed"; exit 1; }

echo "== a key that others can read is not used"
chmod 644 "$account"
if "$azproxy" cert "${acme_args[@]}" --acme-classical --renew > "$base/open.log" 2>&1; then echo "FAIL: an account key of mode 644 was used"; cat "$base/open.log"; exit 1; fi
has 'readable by others' "$base/open.log"
chmod 600 "$account"

echo "ok: a certificate was asked for from Pebble over ACME with a DNS-01 proof, put on two proxies, served, used again, renewed, and refused where it had to be, on $(id -un)@127.0.0.1"
