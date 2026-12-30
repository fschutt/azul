#!/usr/bin/env bash
# The checkout of the example shop (fixtures/shop) end to end, on instances of its own: azproxy with TLS, azrun with the sandboxes of the
# engine, a MariaDB that is there already, and a stand-in for the payment company. Nothing is installed and no service is touched.
#   smoke-functions.sh AZPROXY AZRUN PHP_WEBC PAY_HOST FOLDER
# AZRUN is built with --features sandbox. PAY_HOST is a name of this computer that leads to a PUBLIC address of it: a function reaches no
# other. The database comes from the environment: DB_ADMIN (a command that runs SQL from its input as an administrator), DB_URL
# (mysql://USER@HOST:PORT/DATABASE, an empty database), DB_PASSWORD_FILE, DB_CA.
set -euo pipefail
azproxy=$1 azrun=$2 php=$3 pay_host=$4 base=$5
here="$(cd "$(dirname "$0")" && pwd)"
site=shop.test https=28443 plain=28080 pay_port=28444 trap_port=28445
export AZPROXY_HOME="$base/owner"
umask 077
[ ! -e "$base" ] || { echo "$base is there already: give a new folder"; exit 1; }
mkdir -p "$base"/{azrun/tools,root,tls,owner,pay,log}
fail() { echo "FAIL: $*"; tail -n 25 "$base/log/azproxy" "$base/log/azrun" 2>/dev/null || true; exit 1; }
ok() { echo "ok   $*"; }
pids=()
finish() { for pid in "${pids[@]}"; do kill "$pid" 2>/dev/null || true; done; }
trap finish EXIT

# --- certificates: one authority for the site and for the payment company
cd "$base/tls"
openssl ecparam -name prime256v1 -genkey -noout -out ca.key
openssl req -x509 -new -key ca.key -days 7 -subj "/CN=smoke ca" -addext basicConstraints=critical,CA:TRUE -addext keyUsage=critical,keyCertSign -out ca.crt
for name in "$site" "$pay_host"; do
  openssl ecparam -name prime256v1 -genkey -noout -out k
  openssl req -new -key k -subj "/CN=smoke" -out csr
  printf 'subjectAltName=DNS:%s\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n' "$name" > ext
  openssl x509 -req -in csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 7 -extfile ext -out "$name.crt" 2>/dev/null
  openssl pkcs8 -topk8 -nocrypt -in k -out "$name.key"
  cat ca.crt >> "$name.crt"
done

# --- the payment company, and a place that a function must never reach
printf 'pk-%s' "$(openssl rand -hex 16)" > "$base/pay/pay_key"
printf 'hk-%s' "$(openssl rand -hex 16)" > "$base/pay/hook_key"
address="$(getent ahostsv4 "$pay_host" | awk 'NR==1 {print $1}')"
python3 "$here/smoke-functions-pay.py" "$address" "$pay_port" "$base/tls/$pay_host.crt" "$base/tls/$pay_host.key" "$base/pay" > "$base/log/pay" 2>&1 & pids+=($!)
python3 -c "
import socket,sys
s=socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(('127.0.0.1', $trap_port)); s.listen(); print('ready', flush=True)
while True: c,_=s.accept(); print('CONNECTED', flush=True); c.close()" > "$base/log/trap" 2>&1 & pids+=($!)

# --- the shop
$DB_ADMIN < "$here/fixtures/shop/tables.sql"
cp -r "$here/fixtures/shop" "$base/shop"
cp "$base/tls/ca.crt" "$base/shop/app/src/pay-ca.pem"
sha="$(sha256sum "$php" | cut -d' ' -f1)"
sed -i "s/shop\.example\.org/$site/; s/pay\.example\.org:8443/$pay_host:$pay_port/g; s/sha256-[0-9a-f]\{64\}/sha256-$sha/" "$base/shop/azproxy.json"
cp "$php" "$base/azrun/tools/$sha"
"$azproxy" keygen --root "$base/root" > /dev/null
printf 'azproxy-config 1\nroot %s\nbind 127.0.0.1\nport %s\npoll 5\nhttps-bind 127.0.0.1\nhttps-port %s\n' "$base/root" "$plain" "$https" > "$base/conf"
"$azrun" serve --home "$base/azrun" --engine "$azrun" --socket "$base/root/azrun.sock" > "$base/log/azrun" 2>&1 & pids+=($!)
"$azproxy" package "$base/shop" "$base/shop.sdt" --allow /src/pay-ca.pem > "$base/log/package" 2>&1 || { cat "$base/log/package"; fail package; }
grep -v '^$' "$base/log/package"
"$azproxy" accept "$base/shop.sdt" --root "$base/root" --site "$site" --config "$base/conf" > "$base/log/accept" 2>&1 || { cat "$base/log/accept"; fail accept; }
"$azproxy" cert --root "$base/root" --site "$site" --cert "$base/tls/$site.crt" --key "$base/tls/$site.key" > /dev/null
"$azproxy" set --site "$site" --secret PAY_KEY --root "$base/root" < "$base/pay/pay_key" > /dev/null
"$azproxy" set --site "$site" --secret PAY_HOOK_KEY --root "$base/root" < "$base/pay/hook_key" > /dev/null
"$azproxy" set --site "$site" --secret DB_PASSWORD --root "$base/root" < "$DB_PASSWORD_FILE" > /dev/null
"$azproxy" serve --config "$base/conf" --root "$base/root" > "$base/log/azproxy" 2>&1 & pids+=($!)
"$azproxy" relay bind --site "$site" --root "$base/root" --engine mysql --url "$DB_URL" --access rw --secret DB_PASSWORD --tls ca --ca "$DB_CA" > "$base/log/bind" 2>&1 || { cat "$base/log/bind"; fail bind; }

ask() { # path, body, more words for curl: prints "STATUS BODY"
  local path=$1 body=$2; shift 2
  curl -s --max-time 40 --cacert "$base/tls/ca.crt" --resolve "$site:$https:127.0.0.1" -w '\n%{http_code}' --data-binary "$body" "$@" "https://$site:$https$path" | awk '{l[NR]=$0} END {printf "%s ", l[NR]; for (i=1;i<NR;i++) printf "%s", l[i]; print ""}'
}
call() { local name=$1 body=$2; shift 2; ask "/_azl/fn/$name" "$body" -H "Origin: https://$site:$https" -H 'Content-Type: application/json' "$@"; }
sql() { echo "$1" | $DB_ADMIN; }
expect() { # what, got, pattern
  if [[ "$2" == $3 ]]; then ok "$1: $2"; else fail "$1: got \"$2\", wanted \"$3\""; fi
}

# --- until a sandbox stands by (the first start compiles PHP, which takes up to a minute)
for _ in $(seq 240); do
  got="$(call checkout.begin '{"cart":"nobody"}' || true)"
  [[ "$got" == 422* ]] && break
  sleep 1
done
expect "an empty cart is a sentence for the visitor" "$got" '422 *The cart is empty.*'

# --- the price comes from the database, whatever is sent
got="$(call checkout.begin '{"cart":"demo"}')"
expect "a checkout gives the address of the payment" "$got" "200 *https://$pay_host:$pay_port/pay/ps_1*"
expect "the amount" "$(tail -n 1 "$base/pay/payments")" '*"amount": 5030,*'
got="$(call checkout.begin '{"cart":"demo","cents":1,"price":1,"total":1,"amount":1,"user_id":1}')"
expect "a price in the call" "$got" '200 *ps_2*'
expect "changes nothing" "$(tail -n 1 "$base/pay/payments")" '*"amount": 5030,*'
expect "another cart in the place of a text" "$(call checkout.begin '{"cart":{"$ne":""}}')" '400 *AZ_FN_INPUT*'
expect "a text that is SQL is a text" "$(call checkout.begin "{\"cart\":\"' OR 1=1 -- \"}")" '422 *'
expect "another site" "$(ask /_azl/fn/checkout.begin '{"cart":"demo"}' -H 'Origin: https://evil.example' -H 'Content-Type: application/json')" '403 *AZ_DENIED_ORIGIN*'

# --- the webhook
event='{"id":"ps_1","amount":5030}'
sign() { printf '%s' "$1" | openssl dgst -sha256 -hmac "$(cat "$base/pay/hook_key")" -r | cut -d' ' -f1; }
hook() { ask /_azl/fn/checkout.paid "$1" -H 'Content-Type: application/json' -H "Pay-Signature: $2"; }
expect "a webhook with a bad signature" "$(hook "$event" 00)" '400 bad signature'
expect "the order" "$(sql "SELECT state FROM orders WHERE payment = 'ps_1'")" open
expect "a changed body" "$(hook '{"id":"ps_1","amount":5031}' "$(sign "$event")")" '400 bad signature'
expect "a signed webhook" "$(hook "$event" "$(sign "$event")")" '200 paid'
expect "the order" "$(sql "SELECT state FROM orders WHERE payment = 'ps_1'")" paid
expect "the same webhook again" "$(hook "$event" "$(sign "$event")")" '200 nothing to do'
expect "a page cannot call the webhook's code" "$(call checkout.paid '{}' -H 'Pay-Signature: 00')" '400 bad signature'

# --- no way to another host, not by a redirect either
echo "https://localhost:$trap_port/" > "$base/pay/redirect"
expect "a redirect to another host" "$(call checkout.begin '{"cart":"demo"}')" '502 *AZ_FN_FAILED*'
rm "$base/pay/redirect"
expect "the listener there saw" "$(cat "$base/log/trap")" ready
expect "the failure is told without a detail" "$(call checkout.begin '{"cart":"demo"}')" '200 *'

# --- what a stranger may not see
for path in /_azl/server/azl-boot.php /src/Payments.php /_azl/statements.toml /azproxy.json; do
  got="$(curl -s --cacert "$base/tls/ca.crt" --resolve "$site:$https:127.0.0.1" "https://$site:$https$path")"
  [[ "$got" != *'<?php'* && "$got" != *PAY_KEY* ]] || fail "$path gives source out"
done
ok "no source is given out"
log="$base/root/now/sites/$site/functions/audit.jsonl"
grep -q 'checkout.begin' "$log" && grep -q 'checkout.paid' "$log" || fail "the audit log has no calls"
if grep -qE '5030|demo|ps_1|pk-|hk-' "$log"; then fail "a value stands in the audit log"; fi
if grep -rqE "$(cat "$base/pay/pay_key")|$(cat "$base/pay/hook_key")" "$base/log" "$base/azrun/logs"; then fail "a secret stands in a log"; fi
ok "the audit log has the calls and no value, and no log has a secret"

# --- the browser's half: the page of the shop, with the call in the place of the code. The database and the call go their test way.
half="$base/shop/.azproxy/browser"
[ -f "$half/index.php" ] && [ ! -e "$half/src/Payments.php" ] || fail "the browser's half"
if grep -rqE 'PAY_KEY|INSERT|hash_hmac' "$half"; then fail "server code is in the browser's half"; fi
ok "the browser's half has no server code: $(cd "$half" && find . -name '*.php' | sort | tr '\n' ' ')"

if [ -n "${WASMER:-}" ]; then
  # What the runtime in the browser has under this name goes over the line; here it is a request.
  cat > "$base/shim.php" <<'PHP'
<?php
namespace Azl {
    function call(string $name, array $input = []): array
    {
        $curl = curl_init('https://' . getenv('SITE') . '/_azl/fn/' . $name);
        curl_setopt_array($curl, [CURLOPT_POSTFIELDS => json_encode((object) $input), CURLOPT_HTTPHEADER => ['Content-Type: application/json', 'Origin: https://' . getenv('SITE')],
            CURLOPT_RESOLVE => [getenv('SITE') . ':127.0.0.1'], CURLOPT_CAINFO => '/test/tls/ca.crt', CURLOPT_RETURNTRANSFER => true]);
        return json_decode(curl_exec($curl), true);
    }
}
namespace {
    $_SERVER['REQUEST_METHOD'] = 'POST';
    $_COOKIE['cart'] = 'demo';
    register_shutdown_function(fn () => print(implode("\n", headers_list())));
}
PHP
  mkdir "$base/browser"; cp -r "$half" "$base/browser/app"; mkdir "$base/browser/tls"; cp "$base/tls/ca.crt" "$base/browser/tls/"; cp "$base/shim.php" "$base/browser/"
  got="$(HOME="$base/browser" WASMER_CACHE_DIR="$base/browser/cache" timeout 120 "$WASMER" run --cranelift --net --volume "$base/browser:/test" --env "SITE=$site:$https" "$php" --entrypoint php -- -d auto_prepend_file=/test/shim.php /test/app/index.php 2> "$base/log/browser")" || true
  expect "the page of the browser's half pays through the server function" "$got" "*Location: https://$pay_host:$pay_port/pay/ps_*"
fi

# --- load: 200 calls at once
# --- load: 200 calls at once
before="$(wc -l < "$base/pay/payments")"
began="$(date +%s%N)"
for n in $(seq 200); do call checkout.begin '{"cart":"demo"}' > "$base/log/many-$n" & done
wait $(jobs -p | grep -vxF "$(printf '%s\n' "${pids[@]}")")
took=$((($(date +%s%N) - began) / 1000000))
good="$(cat "$base"/log/many-* | grep -c '^200 ' || true)" busy="$(cat "$base"/log/many-* | grep -cE '^(503|429) ' || true)"
paid=$(($(wc -l < "$base/pay/payments") - before))
[ $((good + busy)) -eq 200 ] || fail "200 calls: $good answered, $busy told to come back: $(cat "$base"/log/many-* | grep -vE '^(200|503|429) ' | head -3)"
[ "$paid" -eq "$good" ] || fail "$good answers and $paid payments: a call ran twice or not at all"
ok "200 calls at once in $took ms: $good answered, $busy told to come back, $paid payments"

# --- one after the other
for n in $(seq 30); do
  sleep 0.2
  curl -s -o /dev/null --cacert "$base/tls/ca.crt" --resolve "$site:$https:127.0.0.1" -w '%{time_total} %{time_appconnect} %{http_code}\n' --data-binary '{"cart":"nobody"}' -H "Origin: https://$site:$https" -H 'Content-Type: application/json' "https://$site:$https/_azl/fn/checkout.begin"
done | awk '$3 == 422 {print ($1 - $2) * 1000}' | sort -n | awk '{t[NR]=$1} END {printf "ok   a call with one query, after the handshake, over %d: half %.1f ms, 95 of 100 %.1f ms, most %.1f ms\n", NR, t[int((NR+1)/2)], t[int(NR*0.95)], t[NR]}'
"$azrun" state --socket "$base/root/azrun.sock" | python3 -c "
import json,sys
v=json.load(sys.stdin)['functions']['sites']['$site']['versions'][0]
print('ok   the pool:', {k: v[k] for k in ('calls','ok','no','failed','timeout','busy','cold','started','start_ms')}, 'mean time in the sandbox', round(v['ran_ms']/max(v['ok'],1),1), 'ms')"

# --- a new version while pages of the old one are open
old="$("$azproxy" status --root "$base/root" --json 2>/dev/null | grep -oE '[0-9a-f]{64}' | head -1 || true)"
sed -i "s/The cart is empty\./Nothing is in the cart./" "$base/shop/app/src/Checkout.php"
"$azproxy" package "$base/shop" "$base/shop2.sdt" --allow /src/pay-ca.pem > /dev/null
"$azproxy" accept "$base/shop2.sdt" --root "$base/root" --site "$site" --config "$base/conf" > /dev/null
for _ in $(seq 60); do
  got="$(call checkout.begin '{"cart":"nobody"}')"
  [[ "$got" == *Nothing* ]] && break
  [[ "$got" == *empty* || "$got" == 503* ]] || fail "while the version changed: $got"
  sleep 1
done
expect "the new version answers" "$got" '422 *Nothing is in the cart.*'
[ -z "$old" ] || expect "a page of the old one still gets the old code" "$(call checkout.begin '{"cart":"nobody"}' -H "Azl-Version: $old")" '422 *The cart is empty.*'

# --- a new secret
printf 'hk-%s' "$(openssl rand -hex 16)" > "$base/pay/hook_key"
"$azproxy" set --site "$site" --secret PAY_HOOK_KEY --root "$base/root" < "$base/pay/hook_key" > /dev/null
event='{"id":"ps_2","amount":5030}'
for _ in $(seq 90); do got="$(hook "$event" "$(sign "$event")")"; [[ "$got" == 200* ]] && break; sleep 1; done
expect "a new key of the webhook is taken without a restart" "$got" '200 paid'
echo "ALL OK"
