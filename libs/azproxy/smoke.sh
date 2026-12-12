#!/usr/bin/env bash
# `install --ssh`, `package`, `connect` and `serve` against the sshd of a CI runner: it edits ~/.ssh, adds a user and a
# service, and opens a port. Runners only.
#   bash libs/azproxy/smoke.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features)> <link_sim example>
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
link_sim="$(cd "$(dirname "$3")" && pwd)/$(basename "$3")"
base="$PWD/target/azproxy-smoke-$$"
export AZPROXY_HOME="$base/home"
port=18080
url="http://127.0.0.1:$port"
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
      "<h1>one</h1>"|"<h1>two</h1>"|"<h1>three</h1>"|"<h1>four</h1>") ;;
      *) echo "FAIL: / answered \"$body\" while it waited for \"$want\""; return 1 ;;
    esac
    sleep 1
  done
  echo "FAIL: / did not answer \"$want\" in $seconds seconds (last: \"$body\")"
  "$azproxy" status --proxy here || true
  return 1
}

echo "== install: four steps, and the proxy answers 503 until it has a page"
"$azproxy" install "${install_args[@]}" --binary "$server" 2>&1 | tee "$base/install.log"
for step in '[1/4]' '[2/4]' '[3/4]' '[4/4]'; do has "$step" "$base/install.log"; done
has '(changed)' "$base/install.log"
has 'HTTP 503: no page yet' "$base/install.log"
test "$(tail -n 1 "$base/install.log")" = "Next: azproxy follow LINK --proxy here"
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
"$azproxy" package "$base/site" --proxy here --out "$drive/pages/site.sdt" --version 1 | tee "$base/package.log"
has 'packaged' "$base/package.log"
"$azproxy" connect "$base/place.txt" --proxy here --pin-owner 2>&1 | tee "$base/connect.log"
has 'status: serving' "$base/connect.log"
for _ in $(seq 1 30); do curl -s -o /dev/null "$url/" && break; sleep 1; done
wait_for '<h1>one</h1>' 120
expect_body /docs/a.txt "in a folder"
expect_code /nothing-here 404
expect_code /docs 301
expect_body /docs/ 'docs page'
curl -sI "$url/" | tee "$base/head.log"
grep -i '^x-content-type-options: nosniff' "$base/head.log" || { echo "FAIL: no nosniff header"; exit 1; }
"$azproxy" status --proxy here | tee "$base/status.log"
has 'serving, version 1' "$base/status.log"

echo "== a file that is no page is refused and the old page keeps answering"
printf 'this is not a page' > "$drive/pages/site.sdt"
touch -d '+1 minute' "$drive/pages/site.sdt"
for _ in $(seq 1 120); do
  "$azproxy" status --proxy here > "$base/status.log" || true
  grep -F 'refused' "$base/status.log" && break
  expect_body / '<h1>one</h1>'
  sleep 1
done
has 'refused' "$base/status.log"
expect_body / '<h1>one</h1>'

echo "== a second version replaces the first one after the next look"
printf '<h1>two</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" --proxy here --out "$drive/pages/site.sdt" --version 2 | tee "$base/package.log"
touch -d '+2 minutes' "$drive/pages/site.sdt"
wait_for '<h1>two</h1>' 120
"$azproxy" status --proxy here | tee "$base/status.log"
has 'serving, version 2' "$base/status.log"

echo "== install again: a changed program updates, the connection stays"
cp "$server" "$base/azproxy-newer"
printf 'x' >> "$base/azproxy-newer"
"$azproxy" install "${install_args[@]}" --binary "$base/azproxy-newer" 2>&1 | tee "$base/install2.log"
has '(changed)' "$base/install2.log"
"$azproxy" list | tee "$base/list.log"
has 'follows pages/site.sdt' "$base/list.log"
wait_for '<h1>two</h1>' 60
"$azproxy" status --proxy here | tee "$base/status.log"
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
test "$(tail -n 1 "$base/install4.log")" = "Next: azproxy cert --proxy here --cert FILE --key FILE"
wait_for '<h1>two</h1>' 60
got="$(curl -s -o /dev/null -w '%{http_code}' -H 'Host: smoke.test' "http://127.0.0.1:$redirect_port/")"
[ "$got" = 503 ] || { echo "FAIL: the redirect answered $got before there was a certificate, expected 503"; exit 1; }
mkcert() { # name
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$base/$1.key" -out "$base/$1.pem" -days 30 -subj "/CN=smoke.test" -addext "subjectAltName=DNS:smoke.test" 2>/dev/null
  chmod 600 "$base/$1.key"
}
mkcert one
mkcert two
served() { openssl s_client -connect "127.0.0.1:$https_port" -servername smoke.test </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256; }
printed() { openssl x509 -in "$base/$1.pem" -noout -fingerprint -sha256; }
"$azproxy" cert --proxy here --cert "$base/one.pem" --key "$base/one.key" 2>&1 | tee "$base/cert1.log"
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
"$azproxy" status --proxy here | tee "$base/status.log"
has 'certificate   serving' "$base/status.log"
has 'handshakes' "$base/status.log"

echo "== rotation: a second certificate is served from the next handshake; a pair that does not match is refused and the second keeps serving"
"$azproxy" cert --proxy here --cert "$base/two.pem" --key "$base/two.key" 2>&1 | tee "$base/cert2.log"
has 'here serves it now' "$base/cert2.log"
[ "$(served)" = "$(printed two)" ] || { echo "FAIL: the certificate served is not the second one"; exit 1; }
if "$azproxy" cert --proxy here --cert "$base/one.pem" --key "$base/two.key" > "$base/cert3.log" 2>&1; then echo "FAIL: a certificate with the wrong key was taken"; exit 1; fi
has 'not the key of the certificate' "$base/cert3.log"
[ "$(served)" = "$(printed two)" ] || { echo "FAIL: the second certificate stopped serving after a refused pair"; exit 1; }
wait_for '<h1>two</h1>' 30
echo "== follow a public link: the proxy takes the newer file, asks again with its tag, and refuses an older one"
link_port=18090
mkdir -p "$base/link"
printf '<h1>three</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" --proxy here --out "$base/link/site.sdt" --version 3 | tee "$base/package3.log"
pk="$(sed -n 's/^a link to this page ends with \(#pk=[0-9a-f]*\)$/\1/p' "$base/package3.log")"
test -n "$pk" || { echo "FAIL: package printed no key for the link"; exit 1; }
"$link_sim" --file "$base/link/site.sdt" --id abcdefghijkl --port "$link_port" > "$base/link-sim.log" 2>&1 &
sim_pid=$!
trap 'kill "$sim_pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 40); do curl -s -o /dev/null "http://127.0.0.1:$link_port/l/abcdefghijkl" && break; sleep 0.5; done
"$azproxy" follow "http://127.0.0.1:$link_port/l/abcdefghijkl$pk" --proxy here 2>&1 | tee "$base/follow.log"
has 'status: serving' "$base/follow.log"
wait_for '<h1>three</h1>' 120
"$azproxy" list | tee "$base/list.log"
has "follows http://127.0.0.1:$link_port/l/abcdefghijkl" "$base/list.log"
# the next look is one small request with the tag: the link answers 304
for _ in $(seq 1 150); do grep -qF 'status: 304' "$base/link-sim.log" && break; sleep 1; done
has 'status: 304' "$base/link-sim.log"
"$azproxy" status --proxy here | tee "$base/status.log"
has 'serving, version 3' "$base/status.log"

echo "== push: a file by hand goes live at once; an older one is refused with the reason"
printf '<h1>four</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" --proxy here --out "$base/push4.sdt" --version 4 | tee "$base/package4.log"
"$azproxy" push "$base/push4.sdt" --proxy here 2>&1 | tee "$base/push.log"
has 'accepted: version 4 is live' "$base/push.log"
test "$(tail -n 1 "$base/push.log")" = "Next: azproxy status --proxy here"
wait_for '<h1>four</h1>' 30
printf '<h1>one</h1>' > "$base/site/index.html"
"$azproxy" package "$base/site" --proxy here --out "$base/push1.sdt" --version 2 | tee "$base/package5.log"
if "$azproxy" push "$base/push1.sdt" --proxy here > "$base/push2.log" 2>&1; then echo "FAIL: an older file was taken"; exit 1; fi
has 'an older version is refused' "$base/push2.log"
expect_body / '<h1>four</h1>'
"$azproxy" status --proxy here | tee "$base/status.log"
has 'version 4' "$base/status.log"
echo "ok: azproxy installed, connected, served two versions, updated itself, served https with a rotation, followed a public link and took a pushed file on $(id -un)@127.0.0.1"
