#!/usr/bin/env bash
# `install --ssh`, `package`, `connect`, `follow`, `deploy`, `cert`, `serve`, and the signed records (`control-key`, `set`, `site remove`) against the sshd of a CI runner: it edits
# ~/.ssh, adds a user and a service, and opens a port. Runners only. The proxy serves the site smoke.test; a second
# site, two.test, joins at the end.
#   bash libs/azproxy/smoke.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features --features server)> <link_sim example>
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
link_sim="$(cd "$(dirname "$3")" && pwd)/$(basename "$3")"
base="$PWD/target/azproxy-smoke-$$"
export AZPROXY_HOME="$base/home"
port=18080
url="http://127.0.0.1:$port"
site=smoke.test
drive=/srv/azproxy-smoke/drive
mkdir -p "$base/site/docs" ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
fingerprint="$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
install_args=(--ssh "$(id -un)@127.0.0.1" --key "$base/key" --name here --port "$port" --bind 127.0.0.1 --host-key "$fingerprint")

has() { # text, file
  grep -qF -- "$1" "$2" || { echo "FAIL: \"$1\" is not in $2:"; cat "$2"; return 1; }
}
site_file() { # folder, host: the azproxy.json that names the host of the folder
  printf '{ "format": 3, "site": { "name": "%s", "hosts": ["%s"], "kind": "static" } }\n' "$2" "$2" > "$1/azproxy.json"
}
expect_code() { # path, status
  local got
  got="$(curl -s -o /dev/null -w '%{http_code}' "$url$1")"
  [ "$got" = "$2" ] || { echo "FAIL: GET $1 answered $got, expected $2"; return 1; }
}
expect_body() { # path, text
  local got
  got="$(curl -sS "$url$1")"
  [ "$got" = "$2" ] || { echo "FAIL: GET $1 answered \"$got\", expected \"$2\""; return 1; }
}

# the proxy answers for one version of the page at a time: fetch / until it says `want` (the old one must keep answering until then)
wait_for() {
  local want="$1" seconds="$2" body=""
  for _ in $(seq 1 "$seconds"); do
    body="$(curl -fsS "$url/" || true)"
    case "$body" in
      "$want") return 0 ;;
      "<h1>one</h1>"|"<h1>two</h1>"|"<h1>three</h1>"|"<h1>four</h1>"|"<h1>five</h1>") ;;
      *) echo "FAIL: / answered \"$body\" while it waited for \"$want\""; return 1 ;;
    esac
    sleep 1
  done
  echo "FAIL: / did not answer \"$want\" in $seconds seconds (last: \"$body\")"
  "$azproxy" status --long --proxy here || true
  return 1
}

echo "== install: four steps, and the proxy answers 503 until it has a page"
"$azproxy" install "${install_args[@]}" --binary "$server" 2>&1 | tee "$base/install.log"
for step in '[1/4]' '[2/4]' '[3/4]' '[4/4]'; do has "$step" "$base/install.log"; done
has '(changed)' "$base/install.log"
has 'HTTP 503: no page yet' "$base/install.log"
test "$(tail -n 1 "$base/install.log")" = "Next: azproxy deploy FOLDER --site HOST"
expect_code / 503
"$azproxy" list | tee "$base/list.log"
has 'not connected' "$base/list.log"

echo "== package a folder, put it in a place, connect the proxy"
sudo mkdir -p "$drive/pages"
sudo chown -R "$(id -un)" /srv/azproxy-smoke
chmod -R go+rX /srv/azproxy-smoke
printf '<h1>one</h1>' > "$base/site/index.html"
printf 'in a folder' > "$base/site/docs/a.txt"
printf 'docs page' > "$base/site/docs/index.html"
printf 'azproxy-place 1\nfolder %s\nobject pages/site.sdt\nfollow latest\n' "$drive" > "$base/place.txt"
site_file "$base/site" "$site"
"$azproxy" package "$base/site" "$drive/pages/site.sdt" --version 1 | tee "$base/package.log"
has 'packaged' "$base/package.log"
"$azproxy" connect "$base/place.txt" --proxy here --site "$site" 2>&1 | tee "$base/connect.log"
has 'status: serving' "$base/connect.log"
has "(site $site)" "$base/connect.log"
test "$(tail -n 1 "$base/connect.log")" = "Next: open http://$site:$port/"
sudo test -f "/var/lib/azproxy/now/sites/$site/place.txt" || { echo "FAIL: the place is not in the folder of the site"; exit 1; }
sudo test -f /var/lib/azproxy/bridge.key || { echo "FAIL: the key of the proxy is not at the root of the state folder"; exit 1; }
if sudo test -e /var/lib/azproxy/place.txt; then echo "FAIL: a place file lies outside the folder of the site"; exit 1; fi
for _ in $(seq 1 30); do curl -s -o /dev/null "$url/" && break; sleep 1; done
wait_for '<h1>one</h1>' 120
expect_body /docs/a.txt "in a folder"
expect_code /nothing-here 404
expect_code /docs 301
expect_body /docs/ 'docs page'
curl -sI "$url/" | tee "$base/head.log"
grep -i '^x-content-type-options: nosniff' "$base/head.log" || { echo "FAIL: no nosniff header"; exit 1; }
"$azproxy" status --long --proxy here | tee "$base/status.log"
has 'serving, version 1' "$base/status.log"

echo "== a file that is no page is refused and the old page keeps answering"
printf 'this is not a page' > "$drive/pages/site.sdt"
touch -d '+1 minute' "$drive/pages/site.sdt"
for _ in $(seq 1 120); do
  "$azproxy" status --long --proxy here > "$base/status.log" || true
  grep -F 'refused' "$base/status.log" && break
  expect_body / '<h1>one</h1>'
  sleep 1
done
has 'refused' "$base/status.log"
expect_body / '<h1>one</h1>'

echo "== a second version replaces the first one after the next look"
printf '<h1>two</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" "$drive/pages/site.sdt" --version 2 | tee "$base/package.log"
touch -d '+2 minutes' "$drive/pages/site.sdt"
wait_for '<h1>two</h1>' 120
"$azproxy" status --long --proxy here | tee "$base/status.log"
has 'serving, version 2' "$base/status.log"

echo "== install again: a changed program updates, the connection stays"
cp "$server" "$base/azproxy-newer"
printf 'x' >> "$base/azproxy-newer"
"$azproxy" install "${install_args[@]}" --binary "$base/azproxy-newer" 2>&1 | tee "$base/install2.log"
has '(changed)' "$base/install2.log"
"$azproxy" list | tee "$base/list.log"
has 'follows pages/site.sdt' "$base/list.log"
wait_for '<h1>two</h1>' 60
"$azproxy" status --long --proxy here | tee "$base/status.log"
has 'serving, version 2' "$base/status.log"

echo "== install the same program again: nothing changes, nothing restarts"
"$azproxy" install "${install_args[@]}" --binary "$base/azproxy-newer" 2>&1 | tee "$base/install3.log"
has 'unchanged: it was as wanted' "$base/install3.log"
wait_for '<h1>two</h1>' 30
echo "== HTTPS: install turns it on, cert puts a certificate in place, a rotation changes what is served"
https_port=18443
redirect_port=18081
"$azproxy" install "${install_args[@]}" --binary "$base/azproxy-newer" --https-bind 127.0.0.1 --https-port "$https_port" --redirect-port "$redirect_port" 2>&1 | tee "$base/install4.log"
has 'HTTPS is on, and there is no certificate yet' "$base/install4.log"
test "$(tail -n 1 "$base/install4.log")" = "Next: azproxy cert --proxy here --site HOST --cert FILE --key FILE"
wait_for '<h1>two</h1>' 60
got="$(curl -s -o /dev/null -w '%{http_code}' -H 'Host: smoke.test' "http://127.0.0.1:$redirect_port/")"
[ "$got" = 308 ] || { echo "FAIL: the redirect answered $got while the self-signed pair serves, expected 308"; exit 1; }
self="$(openssl s_client -connect "127.0.0.1:$https_port" -servername smoke.test </dev/null 2>/dev/null | openssl x509 -noout -subject -issuer)"
case "$self" in *smoke.test*smoke.test*) ;; *) echo "FAIL: no self-signed pair before the certificate: $self"; exit 1 ;; esac
mkcert() { # name
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/$1.key" -out "$base/$1.pem" -days 30 -subj "/CN=smoke.test" -addext "subjectAltName=DNS:smoke.test" 2>/dev/null
  chmod 600 "$base/$1.key"
}
mkcert one
mkcert two
served() { openssl s_client -connect "127.0.0.1:$https_port" -servername smoke.test </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256; }
printed() { openssl x509 -in "$base/$1.pem" -noout -fingerprint -sha256; }
"$azproxy" cert --proxy here --site "$site" --cert "$base/one.pem" --key "$base/one.key" 2>&1 | tee "$base/cert1.log"
has 'here serves it now' "$base/cert1.log"
test "$(tail -n 1 "$base/cert1.log")" = "Next: open https://smoke.test/"
[ "$(served)" = "$(printed one)" ] || { echo "FAIL: the certificate served is not the first one"; exit 1; }
curl -sS --cacert "$base/one.pem" --resolve "smoke.test:$https_port:127.0.0.1" -D "$base/https.head" -o "$base/https.body" "https://smoke.test:$https_port/"
[ "$(cat "$base/https.body")" = '<h1>two</h1>' ] || { echo "FAIL: the page over https is \"$(cat "$base/https.body")\""; exit 1; }
has 'strict-transport-security: max-age=15552000' <(tr 'A-Z' 'a-z' < "$base/https.head")
moved="$(curl -s -o /dev/null -w '%{http_code} %{redirect_url}' -H 'Host: smoke.test' "http://127.0.0.1:$redirect_port/docs/?a=1")"
[ "$moved" = "308 https://smoke.test:$https_port/docs/?a=1" ] || { echo "FAIL: the redirect is \"$moved\""; exit 1; }
other="$(curl -s -o /dev/null -w '%{http_code}' -H 'Host: evil.test' "http://127.0.0.1:$redirect_port/")"
[ "$other" = 421 ] || { echo "FAIL: a host that is not the certificate's answered $other, expected 421"; exit 1; }
"$azproxy" status --long --proxy here | tee "$base/status.log"
has 'certificate   serving' "$base/status.log"
has 'handshakes' "$base/status.log"

echo "== rotation: a second certificate is served from the next handshake; a pair that does not match is refused and the second keeps serving"
"$azproxy" cert --proxy here --site "$site" --cert "$base/two.pem" --key "$base/two.key" 2>&1 | tee "$base/cert2.log"
has 'here serves it now' "$base/cert2.log"
[ "$(served)" = "$(printed two)" ] || { echo "FAIL: the certificate served is not the second one"; exit 1; }
if "$azproxy" cert --proxy here --site "$site" --cert "$base/one.pem" --key "$base/two.key" > "$base/cert3.log" 2>&1; then echo "FAIL: a certificate with the wrong key was taken"; exit 1; fi
has 'not the key of the certificate' "$base/cert3.log"
[ "$(served)" = "$(printed two)" ] || { echo "FAIL: the second certificate stopped serving after a refused pair"; exit 1; }
wait_for '<h1>two</h1>' 30
echo "== follow a public link: the proxy takes the newer file, asks again with its tag, and refuses an older one"
link_port=18090
mkdir -p "$base/link"
printf '<h1>three</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" "$base/link/site.sdt" --version 3 | tee "$base/package3.log"
pk="$(sed -n 's/^a link to this page ends with \(#pk=[0-9a-f]*\)$/\1/p' "$base/package3.log")"
test -n "$pk" || { echo "FAIL: package printed no key for the link"; exit 1; }
"$link_sim" --file "$base/link/site.sdt" --id abcdefghijkl --port "$link_port" > "$base/link-sim.log" 2>&1 &
sim_pid=$!
trap 'kill "$sim_pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 40); do curl -s -o /dev/null "http://127.0.0.1:$link_port/l/abcdefghijkl" && break; sleep 0.5; done
"$azproxy" follow "http://127.0.0.1:$link_port/l/abcdefghijkl$pk" --proxy here --site "$site" 2>&1 | tee "$base/follow.log"
has 'status: serving' "$base/follow.log"
wait_for '<h1>three</h1>' 120
"$azproxy" list | tee "$base/list.log"
has "follows http://127.0.0.1:$link_port/l/abcdefghijkl" "$base/list.log"
# the next look is one small request with the tag: the link answers 304
for _ in $(seq 1 150); do grep -qF 'status: 304' "$base/link-sim.log" && break; sleep 1; done
has 'status: 304' "$base/link-sim.log"
"$azproxy" status --long --proxy here | tee "$base/status.log"
has 'serving, version 3' "$base/status.log"

echo "== deploy: a file by hand goes live at once; an older one is refused with the reason"
printf '<h1>four</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" "$base/push4.sdt" --version 4 | tee "$base/package4.log"
"$azproxy" deploy "$base/push4.sdt" --proxy here --site "$site" 2>&1 | tee "$base/push.log"
has 'accepted: version 4 is live' "$base/push.log"
test "$(tail -n 1 "$base/push.log")" = "Next: azproxy site list --proxy here"
wait_for '<h1>four</h1>' 30
printf '<h1>one</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" "$base/push1.sdt" --version 2 | tee "$base/package5.log"
if "$azproxy" deploy "$base/push1.sdt" --proxy here --site "$site" > "$base/push2.log" 2>&1; then echo "FAIL: an older file was taken"; exit 1; fi
has 'an older version is refused' "$base/push2.log"
expect_body / '<h1>four</h1>'
"$azproxy" status --long --proxy here | tee "$base/status.log"
has 'version 4' "$base/status.log"

echo "== a second site: its own page, a certificate only for the host it names, and a 421 for every other host"
mkdir -p "$base/site2"
printf '<h1>second</h1>' > "$base/site2/index.html"
site_file "$base/site2" two.test
"$azproxy" package "$base/site2" "$base/second.sdt" --version 1 | tee "$base/package6.log"
# a certificate that names another host is refused, and no folder is made for the site
if "$azproxy" cert --proxy here --site two.test --cert "$base/two.pem" --key "$base/two.key" > "$base/cert4.log" 2>&1; then echo "FAIL: a certificate for smoke.test was taken for two.test"; exit 1; fi
has 'the certificate is for smoke.test and not for two.test' "$base/cert4.log"
sudo test ! -e /var/lib/azproxy/now/sites/two.test || { echo "FAIL: the refused certificate made a folder"; exit 1; }
"$azproxy" deploy "$base/second.sdt" --proxy here --site two.test 2>&1 | tee "$base/push3.log"
has 'accepted: version 1 is live' "$base/push3.log"
test "$(tail -n 1 "$base/push3.log")" = "Next: azproxy site list --proxy here"
for _ in $(seq 1 30); do
  [ "$(curl -s -H 'Host: two.test' "$url/")" = '<h1>second</h1>' ] && break
  sleep 1
done
[ "$(curl -s -H 'Host: two.test' "$url/")" = '<h1>second</h1>' ] || { echo "FAIL: two.test does not answer its own page"; exit 1; }
[ "$(curl -s -H "Host: $site" "$url/")" = '<h1>four</h1>' ] || { echo "FAIL: $site lost its page when the second site came"; exit 1; }
got="$(curl -s -o /dev/null -w '%{http_code}' -H 'Host: nobody.test' "$url/")"
[ "$got" = 421 ] || { echo "FAIL: a host that is no site answered $got, expected 421"; exit 1; }
# https: the certificate of one site never carries a request for the other
[ "$(served)" = "$(printed two)" ] || { echo "FAIL: the certificate of $site changed"; exit 1; }
over="$(curl -s -o /dev/null -w '%{http_code}' --cacert "$base/two.pem" --resolve "smoke.test:$https_port:127.0.0.1" -H 'Host: two.test' "https://smoke.test:$https_port/")"
[ "$over" = 421 ] || { echo "FAIL: a request for two.test over the certificate of smoke.test answered $over, expected 421"; exit 1; }
if curl -s -o /dev/null --cacert "$base/two.pem" --resolve "two.test:$https_port:127.0.0.1" "https://two.test:$https_port/"; then echo "FAIL: the certificate of $site was good for two.test"; exit 1; fi
"$azproxy" status --long --proxy here | tee "$base/status.log"
has 'sites         2' "$base/status.log"
has 'site          two.test' "$base/status.log"
has "site          $site" "$base/status.log"
"$azproxy" status --long --proxy here --site two.test | tee "$base/status2.log"
has 'serving, version 1' "$base/status2.log"
echo "== control plane: the server takes the public control key, a settings record and a removal come over ssh"
"$azproxy" control-key > "$base/owner-control.pub" 2> "$base/control-key.err"
test "$(head -n 1 "$base/owner-control.pub")" = 'azproxy-control-public 1' || { echo "FAIL: control-key printed no public key"; exit 1; }
test ! -s "$base/control-key.err" || { echo "FAIL: control-key said something on the error output:"; cat "$base/control-key.err"; exit 1; }
test "$("$azproxy" control-key)" = "$(cat "$base/owner-control.pub")" || { echo "FAIL: control-key made another key the second time"; exit 1; }
cp "$base/owner-control.pub" /srv/azproxy-smoke/owner-control.pub
chmod 644 /srv/azproxy-smoke/owner-control.pub
sudo -n -u azproxy /usr/local/bin/azproxy trust /srv/azproxy-smoke/owner-control.pub --root /var/lib/azproxy 2>&1 | tee "$base/trust.log"
has 'nothing changed' "$base/trust.log"
has 'control key of this computer from now on' "$base/install.log"
if "$azproxy" set poll-seconds=1 --proxy here > "$base/set0.log" 2>&1; then echo "FAIL: a setting below its range was sent"; exit 1; fi
has 'from 5 to' "$base/set0.log"
"$azproxy" set poll-seconds=30 --proxy here 2>&1 | tee "$base/set.log"
has 'applied proxy seq' "$base/set.log"
has 'the proxy was restarted and reads the new settings' "$base/set.log"
sudo grep -qx 'poll-seconds 30' /var/lib/azproxy/control/limits.txt || { echo "FAIL: the settings of the record are not in limits.txt"; exit 1; }
for _ in $(seq 1 60); do curl -s -o /dev/null "$url/" && break; sleep 1; done
[ "$(curl -s -H "Host: $site" "$url/")" = '<h1>four</h1>' ] || { echo "FAIL: $site does not answer its page after the restart"; exit 1; }
"$azproxy" site remove two.test --proxy here --yes 2>&1 | tee "$base/remove.log"
has 'site two.test taken away' "$base/remove.log"
# One site is left, and the plain listener of this computer gives a request that names no site the only site (so that curl on
# 127.0.0.1 works), so a 421 cannot show the removal. The proxy says in its journal that it stopped serving the host.
for _ in $(seq 1 30); do
  grep -q 'two.test: the folder of the site is gone' <<< "$(sudo journalctl -u azproxy.service --no-pager -n 300 2>/dev/null)" && break
  sleep 1
done
grep -q 'two.test: the folder of the site is gone' <<< "$(sudo journalctl -u azproxy.service --no-pager -n 300 2>/dev/null)" || { echo "FAIL: the proxy did not say that it stopped serving two.test after its removal"; sudo journalctl -u azproxy.service --no-pager -n 20 2>/dev/null | cut -c1-200; exit 1; }
[ "$(curl -s -H "Host: $site" "$url/")" = '<h1>four</h1>' ] || { echo "FAIL: $site lost its page when two.test was removed"; exit 1; }
grep -q '^two.test-' <<< "$(sudo ls /var/lib/azproxy/now/sites/.removed)" || { echo "FAIL: the folder of two.test was not kept in sites/.removed"; exit 1; }
"$azproxy" site remove two.test --proxy here --yes 2>&1 | tee "$base/remove2.log"
has 'was not there' "$base/remove2.log"
"$azproxy" site remove two.test --proxy here --out "$base/records.txt" 2>&1 | tee "$base/remove3.log"
has 'signed 1 record' "$base/remove3.log"
cp "$base/records.txt" /srv/azproxy-smoke/records.txt
chmod 644 /srv/azproxy-smoke/records.txt
sudo -n -u azproxy /usr/local/bin/azproxy apply /srv/azproxy-smoke/records.txt --root /var/lib/azproxy 2>&1 | tee "$base/apply.log"
has '1 applied, 0 refused' "$base/apply.log"
sudo -n -u azproxy /usr/local/bin/azproxy apply /srv/azproxy-smoke/records.txt --root /var/lib/azproxy 2>&1 | tee "$base/apply2.log"
has '0 applied, 1 already applied, 0 refused' "$base/apply2.log"
has 'record-replayed' "$base/apply2.log"
echo "== the version a build of a site takes when --version is not given: one more than the highest build of the site"
printf '<h1>five</h1>' > "$base/site/index.html"
top="$(awk '$1 == "build" && $2 + 0 > top { top = $2 + 0 } END { print top + 0 }' "$AZPROXY_HOME/builds/$site.txt")"
test "$top" -ge 1 || { echo "FAIL: the list of builds of $site is empty"; exit 1; }
"$azproxy" package "$base/site" "$base/default1.sdt" | tee "$base/package8.log"
first="$(sed -n 's/.*, version \([0-9][0-9]*\), root .*/\1/p' "$base/package8.log" | head -n 1)"
test -n "$first" || { echo "FAIL: package printed no version"; exit 1; }
test "$first" = "$((top + 1))" || { echo "FAIL: the default version is $first, not $((top + 1))"; exit 1; }
"$azproxy" deploy "$base/default1.sdt" --proxy here --site "$site" 2>&1 | tee "$base/push5.log"
has "accepted: version $first is live" "$base/push5.log"
wait_for '<h1>five</h1>' 90
sleep 2
printf '<h1>six</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" "$base/default2.sdt" | tee "$base/package9.log"
second="$(sed -n 's/.*, version \([0-9][0-9]*\), root .*/\1/p' "$base/package9.log" | head -n 1)"
test "$second" = "$((first + 1))" || { echo "FAIL: the later build has version $second, not $((first + 1))"; exit 1; }
"$azproxy" deploy "$base/default2.sdt" --proxy here --site "$site" 2>&1 | tee "$base/push6.log"
has "accepted: version $second is live" "$base/push6.log"
wait_for '<h1>six</h1>' 90
echo "== the size of a page: measurements, printed as SIZE lines (no assertion on a size)"
mkflat() { # folder, number of files: all in the folder itself
  mkdir -p "$1"
  for ((n = 0; n < $2; n++)); do head -c 1000 /dev/zero | tr '\0' 'a' > "$1/f$n.html"; done
}
mktree() { # folder, number of folders, files in each
  for ((d = 0; d < $2; d++)); do mkflat "$1/d$d" "$3"; done
}
measure() { # label, folder
  local started finished plain
  site_file "$2" "$site"
  started="$(date +%s%N)"
  if "$azproxy" package "$2" "$base/measure.sdt" > "$base/measure.log" 2>&1; then
    finished="$(date +%s%N)"
    plain="$(find "$2" -type f ! -name azproxy.json -print0 | xargs -0 cat | wc -c | tr -d ' ')"
    echo "SIZE $1: files $(find "$2" -type f ! -name azproxy.json | wc -l | tr -d ' '), folders $(find "$2" -mindepth 1 -type d | wc -l | tr -d ' '), plain bytes $plain, file bytes $(wc -c < "$base/measure.sdt" | tr -d ' '), $(sed -n 's/^packaged [^:]*: //p' "$base/measure.log" | head -n 1), $(( (finished - started) / 1000000 )) ms"
  else
    echo "SIZE $1: refused, exit $?: $(tail -n 2 "$base/measure.log" | tr '\n' ' ')"
  fi
}
sizes="$base/sizes"
mkflat "$sizes/a" 3
mktree "$sizes/b" 3 1
mkflat "$sizes/c" 300
mktree "$sizes/d" 30 10
mktree "$sizes/e" 300 1
mktree "$sizes/f" 600 1
mkdir -p "$sizes/g" && head -c 67108864 /dev/urandom > "$sizes/g/big.bin"
measure "3 files in one folder" "$sizes/a"
measure "3 files in 3 folders" "$sizes/b"
measure "300 files in one folder" "$sizes/c"
measure "300 files in 30 folders" "$sizes/d"
measure "300 files in 300 folders" "$sizes/e"
measure "600 files in 600 folders" "$sizes/f"
measure "one file of 64 MiB" "$sizes/g"
echo "ok: azproxy installed, connected, served two versions, updated itself, served https with a rotation, followed a public link, took a deployed file, served a second site, and took a signed settings record and a signed removal, and took two builds made without --version on $(id -un)@127.0.0.1"
