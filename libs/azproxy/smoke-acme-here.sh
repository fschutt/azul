#!/usr/bin/env bash
# A certificate over ACME against Pebble (the test authority of the ACME working group) as an ordinary user on one Linux computer: no
# root, no sshd, no service, ports of the loopback above 1024. One proxy of its own state folder (`azproxy serve`) and the commands with
# --root. What it shows, each in one step: HTTPS with a self-signed pair before there is a certificate; the certificate over HTTP taken
# without a restart; a renewal that nobody asks for; one certificate for a host and a wildcard over DNS, renewed by the proxy itself, on
# every site it names; `azproxy acme off`; and the read tools of `azproxy mcp` against this proxy.
# The certificates of this authority are good for ten minutes, so the proxy finds each of them due at its next pass (10 seconds): that is
# how a renewal is seen here without waiting 60 days. A real authority is never asked: Pebble and its DNS are checked against their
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
plain=$port https=$((port + 1)) redirect=$((port + 2)) ca=$((port + 3)) ca_admin=$((port + 4)) dns=$((port + 5)) dns_admin=$((port + 6)) tls_unused=$((port + 7))
directory="https://localhost:$ca/dir"
mkdir -p "$base/pebble" "$base/challtestsrv" "$AZPROXY_HOME/acme" "$root/acme" "$keep"
chmod 700 "$root" "$root/acme"
pids=()
bad=0
steps=0

step() { steps=$((steps + 1)); echo "== step $steps: $*"; }
fail() { echo "FAIL: $*"; bad=$((bad + 1)); }
die() { fail "$*"; exit 1; }
finish() {
  local rc=$? pid
  trap - EXIT
  for pid in "${pids[@]:-}"; do [ -n "$pid" ] && kill "$pid" 2> /dev/null || true; done
  if [ "$rc" != 0 ] || [ "$bad" != 0 ]; then
    for name in serve pebble challtestsrv; do echo "---- the last 40 lines of $name.log"; tail -n 40 "$base/$name.log" 2> /dev/null || true; done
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
  [ -f "$keep/$name.tar.gz" ] || curl -fsSL -o "$keep/$name.tar.gz" "https://github.com/letsencrypt/pebble/releases/download/v2.10.3/$name-linux-amd64.tar.gz"
done
printf '%s  %s\n' 7e33cf3e426b67e9e647c44e8cc91683caa8ab331f7a99e5e27fcee291c4c7e2 "$keep/pebble.tar.gz" 00b2c5ef525cd8ad56cda898a7cac6169a10b0fd3f2a7456fe0cec92e7b36cb6 "$keep/pebble-challtestsrv.tar.gz" | sha256sum -c -
tar -xzf "$keep/pebble.tar.gz" -C "$base/pebble"
tar -xzf "$keep/pebble-challtestsrv.tar.gz" -C "$base/challtestsrv"
pebble="$(find "$base/pebble" -type f -name pebble | head -n 1)"
challtestsrv="$(find "$base/challtestsrv" -type f -name pebble-challtestsrv | head -n 1)"
[ -n "$pebble" ] && [ -n "$challtestsrv" ] || die "the archives do not hold pebble and pebble-challtestsrv"
chmod +x "$pebble" "$challtestsrv"

step "the authority: a root of our own for its address, certificates of ten minutes, port $redirect as the port 80 it asks"
ec=(-newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes)
openssl req -x509 "${ec[@]}" -keyout "$base/root.key" -out "$base/root.pem" -days 2 -subj "/CN=azproxy smoke test root" -addext "keyUsage=critical,keyCertSign,cRLSign" 2> /dev/null
openssl req "${ec[@]}" -keyout "$base/pebble.key" -out "$base/pebble.csr" -subj "/CN=localhost" 2> /dev/null
printf 'subjectAltName=DNS:localhost,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' > "$base/pebble.ext"
openssl x509 -req -in "$base/pebble.csr" -CA "$base/root.pem" -CAkey "$base/root.key" -CAcreateserial -out "$base/pebble.pem" -days 2 -extfile "$base/pebble.ext" 2> /dev/null
cat > "$base/pebble.json" << EOF
{ "pebble": { "listenAddress": "127.0.0.1:$ca", "managementListenAddress": "127.0.0.1:$ca_admin", "certificate": "$base/pebble.pem", "privateKey": "$base/pebble.key",
  "httpPort": $redirect, "tlsPort": $tls_unused, "ocspResponderURL": "", "externalAccountBindingRequired": false, "retryAfter": { "authz": 1, "order": 1 }, "keyAlgorithm": "ecdsa",
  "profiles": { "default": { "description": "ten minutes", "validityPeriod": 600 } } } }
EOF
cp "$base/root.pem" "$AZPROXY_HOME/acme/test-roots.pem"
install -m 0600 "$base/root.pem" "$root/acme/test-roots.pem"
"$challtestsrv" -http01 "" -https01 "" -tlsalpn01 "" -doh "" -dnsserver "127.0.0.1:$dns" -management "127.0.0.1:$dns_admin" -defaultIPv4 127.0.0.1 -defaultIPv6 "" > "$base/challtestsrv.log" 2>&1 &
pids+=($!)
PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=0 PEBBLE_AUTHZREUSE=0 "$pebble" -config "$base/pebble.json" -dnsserver "127.0.0.1:$dns" > "$base/pebble.log" 2>&1 &
pids+=($!)
wait_for 60 curl -fsS --cacert "$base/root.pem" "$directory" || die "Pebble does not answer"
curl -fsS --cacert "$base/root.pem" "https://localhost:$ca_admin/roots/0" > "$base/issuer.pem"

step "a proxy of this user with two sites, and no certificate: HTTPS answers with a self-signed pair for each name"
"$azproxy" keygen --root "$root" > /dev/null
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
  openssl x509 -in "$base/self-$name.pem" -noout -checkhost "$name" | grep -q 'does match' || fail "the self-signed pair is not for $name"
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
leaf "$host" | openssl x509 -noout -issuer | grep -q Pebble || fail "the certificate is not from Pebble"
got="$(curl -s -o /dev/null -w '%{http_code}' --cacert "$base/issuer.pem" --resolve "$host:$https:127.0.0.1" "https://$host:$https/")"
[ "$got" = 200 ] || fail "$host answered $got to a visitor who trusts the authority"
[ "$(served "$shop")" = "$(print_of < "$base/self-$shop.pem")" ] || fail "$shop lost its self-signed pair"
run "$base/status-acme.log" "$azproxy" status --config "$base/azproxy.conf" --site "$host"
has 'certificate   serving' "$base/status-acme.log"

step "a renewal that nobody asks for"
second="$(served_after "$host" "$first" 60)" || fail "the certificate was not renewed"

step "one certificate for a host and a wildcard: refused over HTTP, issued over DNS by the proxy itself, and on every site that it names"
if "$azproxy" cert "$host" --acme --root "$root" --accept-terms --acme-directory "$directory" --name "*.$apex" > "$base/wild-http.log" 2>&1; then fail "a wildcard was taken for the proof over HTTP"; fi
has '--dns-01' "$base/wild-http.log"
cat > "$base/hook.sh" << EOF
#!/bin/sh
echo "\$1 \$2 \$TOKEN" >> "$base/hook.log"
case "\$1" in
  present) curl -fsS -X POST -d "{\"host\":\"_acme-challenge.\$2.\",\"value\":\"\$3\"}" "http://127.0.0.1:$dns_admin/set-txt" ;;
  cleanup) curl -fsS -X POST -d "{\"host\":\"_acme-challenge.\$2.\"}" "http://127.0.0.1:$dns_admin/clear-txt" ;;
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
[ "$(stat -c %a "$root/sites/$host/acme-dns.txt")" = 600 ] || fail "what writes the DNS record can be read by others"
count="$(grep -c '^present ' "$base/hook.log")"
[ "$count" -ge 2 ] || fail "the hook was called $count times for two names"
grep -q "^present $apex hook-secret-1\$" "$base/hook.log" || { fail "the hook did not get its words and its variable"; cat "$base/hook.log"; }

step "the renewal over DNS, by the proxy itself, on both sites"
shop2="$(served_after "$shop" "$shop1" 60)" || fail "the wildcard was not renewed"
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
[ ! -e "$root/sites/$host/acme.txt" ] && [ ! -e "$root/sites/$host/acme-dns.txt" ] || fail "acme off left what renews the certificate"
sleep 25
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
[ "$bad" = 0 ]
