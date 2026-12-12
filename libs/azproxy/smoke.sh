#!/usr/bin/env bash
# `install --ssh`, `package`, `connect` and `serve` against the sshd of a CI runner: it edits ~/.ssh, adds a user and a
# service, and opens a port. Runners only.
#   bash libs/azproxy/smoke.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features)>
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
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
      "<h1>one</h1>"|"<h1>two</h1>") ;;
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
test "$(tail -n 1 "$base/install.log")" = "Next: azproxy connect PLACE-FILE --proxy here"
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
echo "ok: azproxy installed, connected, served two versions and updated itself on $(id -un)@127.0.0.1"
