#!/usr/bin/env bash
# A rollout over a network of two proxies on one server, against the sshd of a CI runner: the mode staged, a share of the
# visitors, a preview link, the way back, and the refusals. The two proxies are installed as in smoke-network.sh (the first
# has the old names, the second is an instance). It edits ~/.ssh, adds two users and two services, and opens two ports.
# Runners only. Run it on its own runner, not after smoke.sh or smoke-network.sh.
#   bash libs/azproxy/smoke-rollout.sh <azproxy for this computer> <azproxy for the server (static, --no-default-features --features server)>
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
azproxy="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
base="$PWD/target/azproxy-rollout-smoke-$$"
export AZPROXY_HOME="$base/home"
port1=18080
port2=18081
mkdir -p "$base/s" "$base/u" ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
fingerprint="$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
login="$(id -un)@127.0.0.1"

site_file() { # folder, host: the azproxy.json that names the host of the folder
  printf '{ "format": 3, "site": { "name": "%s", "hosts": ["%s"], "kind": "static" } }\n' "$2" "$2" > "$1/azproxy.json"
}
site_file "$base/s" s.test
site_file "$base/u" u.test

has() { # text, file
  grep -qF -- "$1" "$2" || { echo "FAIL: \"$1\" is not in $2:"; cat "$2"; return 1; }
}
hasnt() { # text, file
  if grep -qF -- "$1" "$2"; then echo "FAIL: \"$1\" is in $2:"; cat "$2"; return 1; fi
}
body_of() { # port, host
  curl -fs -H "Host: $2" "http://127.0.0.1:$1/" || true
}
# both proxies answer `want` for the host. Until then each answers `old` (a body that is none of the two is a failure).
wait_both() { # host, old, want, seconds
  local host="$1" old="$2" want="$3" seconds="$4" start now got1 got2
  start="$(date +%s)"
  while :; do
    now="$(date +%s)"
    got1="$(body_of "$port1" "$host")"
    got2="$(body_of "$port2" "$host")"
    for got in "$got1" "$got2"; do
      if [ "$got" != "$old" ] && [ "$got" != "$want" ] && [ -n "$got" ]; then echo "FAIL: $host answered \"$got\" while it moved from \"$old\" to \"$want\""; return 1; fi
    done
    if [ "$got1" = "$want" ] && [ "$got2" = "$want" ]; then return 0; fi
    if [ $((now - start)) -ge "$seconds" ]; then
      echo "FAIL: $host did not answer \"$want\" on both proxies in $seconds seconds (first: \"$got1\", second: \"$got2\")"
      "$azproxy" status --long --network main || true
      return 1
    fi
    sleep 1
  done
}
same_on_both() { # host, body
  local got1 got2
  got1="$(body_of "$port1" "$1")"
  got2="$(body_of "$port2" "$1")"
  [ "$got1" = "$2" ] && [ "$got2" = "$2" ] || { echo "FAIL: $1 answers \"$got1\" and \"$got2\", expected \"$2\" on both"; return 1; }
}
# A proxy looks at the folders of its sites and at its plan once a second.
settle() {
  sleep 4
}
# the status of the site on both proxies says `text` (the plan is on both)
status_has() { # text, host, seconds
  local start now
  start="$(date +%s)"
  while :; do
    "$azproxy" status --long --network main --site "$2" > "$base/status-wait.log" 2>&1 || true
    if [ "$(grep -cF -- "$1" "$base/status-wait.log")" = 2 ]; then return 0; fi
    now="$(date +%s)"
    if [ $((now - start)) -ge "$3" ]; then echo "FAIL: not both proxies say \"$1\" for $2:"; cat "$base/status-wait.log"; return 1; fi
    sleep 2
  done
}
versions_of() { # folder of the proxy, host: how many decoded versions of 1, 2 and 3 there are
  sudo ls "$1/sites/$2/versions" | grep -c '^0000000000000000000[123]-' || true
}

cat > "$base/probe.py" <<'PY'
import http.client
import sys

ONE = "<h1>s one</h1>"
TWO = "<h1>s two</h1>"


def get(port, host, agent, cookie=None, path="/"):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    headers = {"Host": host, "User-Agent": agent}
    if cookie:
        headers["Cookie"] = cookie
    connection.request("GET", path, headers=headers)
    response = connection.getresponse()
    body = response.read().decode()
    found = {}
    for name, value in response.getheaders():
        found.setdefault(name.lower(), []).append(value)
    return response.status, body, found


def fail(text):
    print("FAIL: " + text)
    sys.exit(1)


def spread(port1, port2, host, count, low, high, file):
    """The visitors fall on both versions, as a hash does: the count of TWO is in [low, high] on both proxies, the proxies
    agree on each of the first 300 visitors, and the visitors that got TWO are written to `file`."""
    counts = []
    gave = []
    for port in (port1, port2):
        two = 0
        got = []
        for number in range(count):
            status, body, _ = get(port, host, "visitor-%d" % number)
            if status != 200 or body not in (ONE, TWO):
                fail("port %d: visitor %d got %d %r" % (port, number, status, body))
            if body == TWO:
                two += 1
                got.append(number)
        counts.append(two)
        gave.append(got)
    print("SPREAD %s: %d of %d on TWO at port %d, %d at port %d" % (host, counts[0], count, port1, counts[1], port2))
    for two in counts:
        if not low <= two <= high:
            fail("%d of %d visitors got the new version, the range is %d to %d" % (two, count, low, high))
    early = [number for number in gave[0] if number < 300]
    other = [number for number in gave[1] if number < 300]
    if early != other:
        fail("the two proxies do not give the same version to the same visitors: %r and %r" % (early, other))
    with open(file, "w") as out:
        out.write("\n".join(str(number) for number in gave[0]) + "\n")


def rise(port1, port2, host, file, count, low, high):
    """A visitor that was on TWO is still on TWO; the share is the new one."""
    before = [int(line) for line in open(file).read().split()]
    for port in (port1, port2):
        for number in before:
            _, body, _ = get(port, host, "visitor-%d" % number)
            if body != TWO:
                fail("visitor %d was on the new version and went back at port %d" % (number, port))
        two = sum(1 for number in range(count) if get(port, host, "visitor-%d" % number)[1] == TWO)
        print("RISE %s: %d of %d on TWO at port %d" % (host, two, count, port))
        if not low <= two <= high:
            fail("%d of %d visitors got the new version, the range is %d to %d" % (two, count, low, high))


def pin(port, host, file):
    """A visitor with a cookie keeps its version whatever its User-Agent says, and the answers are private."""
    two = [int(line) for line in open(file).read().split()]
    new_number = two[0]
    old_number = next(number for number in range(2000) if number not in set(two))
    for number, want in ((new_number, TWO), (old_number, ONE)):
        status, body, headers = get(port, host, "visitor-%d" % number)
        if body != want:
            fail("visitor %d got %r, expected %r" % (number, body, want))
        cookies = headers.get("set-cookie", [])
        found = [cookie for cookie in cookies if cookie.startswith("azp-bucket=")]
        if len(found) != 1 or "HttpOnly" not in found[0] or "Max-Age=86400" not in found[0] or "SameSite=Lax" not in found[0]:
            fail("no bucket cookie that is as it should be: %r" % cookies)
        if headers.get("vary") != ["Cookie"]:
            fail("Vary is %r" % headers.get("vary"))
        cache = headers.get("cache-control", [""])[0]
        if not cache.startswith("private"):
            fail("Cache-Control is %r while a share is on" % cache)
        cookie = found[0].split(";")[0]
        _, again, more = get(port, host, "somebody-else-entirely", cookie)
        if again != want or "set-cookie" in more:
            fail("the cookie %s did not keep the version: %r, %r" % (cookie, again, more.get("set-cookie")))
        print("PIN %s: visitor %d keeps %r with %s" % (host, number, want, cookie))
    # a cookie of another rollout is ignored and replaced
    _, _, headers = get(port, host, "visitor-1", "azp-bucket=1.deadbeef")
    if not any(cookie.startswith("azp-bucket=") for cookie in headers.get("set-cookie", [])):
        fail("a cookie of another rollout was kept")


def preview(port, host, token, want):
    status, _, headers = get(port, host, "browser", None, "/?azp-preview=" + token)
    if status != 302 or headers.get("location") != ["/"]:
        fail("the link answered %d %r" % (status, headers.get("location")))
    cookies = headers.get("set-cookie", [])
    if not cookies or not cookies[0].startswith("azp-preview=" + token + ";") or "HttpOnly" not in cookies[0]:
        fail("the link set %r" % cookies)
    if headers.get("cache-control") != ["no-store"]:
        fail("the redirect is cached: %r" % headers.get("cache-control"))
    _, body, shown = get(port, host, "browser", "azp-preview=" + token)
    if body != want:
        fail("the browser with the cookie got %r, expected %r" % (body, want))
    if shown.get("vary") != ["Cookie"]:
        fail("the preview answer is not private: %r" % shown.get("vary"))
    status, body, headers = get(port, host, "browser", None, "/?azp-preview=nottheone")
    if status != 200 or body == want or any(cookie.startswith("azp-preview") for cookie in headers.get("set-cookie", [])):
        fail("a link with a wrong token was not the ordinary answer: %d %r %r" % (status, body, headers.get("set-cookie")))
    _, body, _ = get(port, host, "browser", "azp-preview=nottheone")
    if body == want:
        fail("a wrong token in the cookie showed the preview")
    for number in range(100):
        _, body, _ = get(port, host, "visitor-%d" % number)
        if body == want:
            fail("a visitor without the token saw the preview")
    print("PREVIEW %s on port %d: the link, the cookie and the refusals are right" % (host, port))


command = sys.argv[1]
args = sys.argv[2:]
if command == "spread":
    spread(int(args[0]), int(args[1]), args[2], int(args[3]), int(args[4]), int(args[5]), args[6])
elif command == "rise":
    rise(int(args[0]), int(args[1]), args[2], args[3], int(args[4]), int(args[5]), int(args[6]))
elif command == "pin":
    pin(int(args[0]), args[1], args[2])
elif command == "preview":
    preview(int(args[0]), args[1], args[2], args[3])
else:
    fail("unknown command " + command)
PY

echo "== two proxies on one server and a network of them"
"$azproxy" install --ssh "$login" --key "$base/key" --name one --port "$port1" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install1.log"
"$azproxy" install --ssh "$login" --key "$base/key" --name two --instance two --port "$port2" --bind 127.0.0.1 --host-key "$fingerprint" --binary "$server" 2>&1 | tee "$base/install2.log"
"$azproxy" network create main one two 2>&1 | tee "$base/network.log"
has 'network main: made, epoch 0, 2 proxies: one, two' "$base/network.log"
for proxy in one two; do
  "$azproxy" set poll-seconds=5 --proxy "$proxy" 2>&1 | tee "$base/set-$proxy.log"
  has 'the proxy was restarted and reads the new settings' "$base/set-$proxy.log"
done

echo "== s.test, version 1: live at once, and the deploy puts the site in the mode staged for the next version"
printf '<h1>s one</h1>' > "$base/s/index.html"
"$azproxy" deploy "$base/s" --network main --site s.test --version 1 2>&1 | tee "$base/deploy-s1.log"
has 'network main: 2 of 2 proxies took the file' "$base/deploy-s1.log"
has 's.test: version 1 is live for everybody. From now on the site is in the mode staged' "$base/deploy-s1.log"
test "$(tail -n 1 "$base/deploy-s1.log")" = 'Next: azproxy site list --network main' || { echo "FAIL: the last line of the first deploy"; exit 1; }
has 'mode staged' "$AZPROXY_HOME/folders/s.test.txt"
has "folder $base/s" "$AZPROXY_HOME/folders/s.test.txt"
settle
wait_both s.test '' '<h1>s one</h1>' 60
has 'build 1 ' "$AZPROXY_HOME/builds/s.test.txt"

echo "== the mode staged: a new file is kept and the live version keeps answering"
"$azproxy" site mode s.test staged --network main 2>&1 | tee "$base/mode.log"
has 'one: applied page seq' "$base/mode.log"
has 'two: applied page seq' "$base/mode.log"
status_has 'mode          staged' s.test 60
printf '<h1>s two</h1>' > "$base/s/index.html"
"$azproxy" deploy "$base/s" --version 2 --percent 0 2>&1 | tee "$base/deploy-s2.log"
has 'network main: 2 of 2 proxies took the file' "$base/deploy-s2.log"
has 's.test: v2 is on the servers and nobody sees it yet; everybody still sees v1' "$base/deploy-s2.log"
grep -q '^Next: azproxy preview --site s.test --network main' <<< "$(tail -n 1 "$base/deploy-s2.log")" || { echo "FAIL: the last line of the second deploy"; exit 1; }
test -f "$AZPROXY_HOME/builds/s.test.sdt" || { echo "FAIL: a deploy keeps no file in the folder of azproxy"; exit 1; }
sleep 12
same_on_both s.test '<h1>s one</h1>'
test "$(versions_of /var/lib/azproxy s.test)" = 2 && test "$(versions_of /var/lib/azproxy-two s.test)" = 2 || { echo "FAIL: version 2 is not kept on both proxies"; exit 1; }

echo "== 5 percent of the visitors get version 2"
"$azproxy" deploy --percent 5 --site s.test --version 2 --old 1 --network main 2>&1 | tee "$base/rollout5.log"
has 'one: applied rollout seq' "$base/rollout5.log"
has 'two: applied rollout seq' "$base/rollout5.log"
status_has '5% of the visitors get version 2, the rest get version 1' s.test 60
settle
python3 "$base/probe.py" spread "$port1" "$port2" s.test 2000 50 150 "$base/new5.txt"
python3 "$base/probe.py" pin "$port1" s.test "$base/new5.txt"
python3 "$base/probe.py" pin "$port2" s.test "$base/new5.txt"

echo "== 50 percent: nobody goes back, and half of the visitors have the new version"
"$azproxy" deploy --percent 50 --site s.test --version 2 --old 1 --network main 2>&1 | tee "$base/rollout50.log"
status_has '50% of the visitors get version 2, the rest get version 1' s.test 60
settle
python3 "$base/probe.py" rise "$port1" "$port2" s.test "$base/new5.txt" 2000 888 1112

echo "== a preview: one browser sees version 3, nobody else does"
printf '<h1>s three</h1>' > "$base/s/index.html"
"$azproxy" deploy "$base/s" --version 3 --percent 0 2>&1 | tee "$base/deploy-s3.log"
has 'network main: 2 of 2 proxies took the file' "$base/deploy-s3.log"
"$azproxy" preview --site s.test --version 3 --minutes 5 --network main 2>&1 | tee "$base/preview.log"
has 'one: applied preview seq' "$base/preview.log"
has 'two: applied preview seq' "$base/preview.log"
token="$(sed -n 's/^version 3: https:\/\/s\.test\/?azp-preview=\([0-9a-f]*\)$/\1/p' "$base/preview.log")"
test "${#token}" = 32 || { echo "FAIL: the link of the preview has no token of 32 digits"; cat "$base/preview.log"; exit 1; }
if grep -rqF -- "$token" "$AZPROXY_HOME" 2>/dev/null; then echo "FAIL: the token of the preview is kept in the folder of azproxy"; exit 1; fi
if sudo grep -rqF -- "$token" /var/lib/azproxy /var/lib/azproxy-two 2>/dev/null; then echo "FAIL: the token of the preview is on a proxy"; exit 1; fi
status_has 'previews      1 grants' s.test 60
settle
python3 "$base/probe.py" preview "$port1" s.test "$token" '<h1>s three</h1>'
python3 "$base/probe.py" preview "$port2" s.test "$token" '<h1>s three</h1>'

echo "== the mode auto is refused while a share is on"
if "$azproxy" site mode s.test auto --network main > "$base/auto-refused.log" 2>&1; then echo "FAIL: the mode auto was taken while 50 percent had a new version"; cat "$base/auto-refused.log"; exit 1; fi
cat "$base/auto-refused.log"
has 'record-mode' "$base/auto-refused.log"
has '50% of the visitors of s.test get a new version' "$base/auto-refused.log"
status_has 'mode          staged' s.test 30

echo "== 100 percent: everybody gets version 2"
"$azproxy" deploy --percent 100 --site s.test --version 2 --network main 2>&1 | tee "$base/rollout100.log"
wait_both s.test '<h1>s one</h1>' '<h1>s two</h1>' 60
status_has 'everyone gets version 2 (100%' s.test 30
# the first answer of wait_both can come from a visitor that was in the half of 50 percent already, so ten visitors are
# asked again and again for up to 30 seconds (the proxy takes new records at its next look) and all must agree
all_visitors_get() { # port, host, body, seconds
  local start now number got
  start="$(date +%s)"
  while :; do
    got=''
    for number in 1 2 3 4 5 6 7 8 9 10; do
      got="$(curl -s -A "visitor-$number" -H "Host: $2" "http://127.0.0.1:$1/")"
      [ "$got" = "$3" ] || break
    done
    [ "$got" = "$3" ] && return 0
    now="$(date +%s)"
    if [ $((now - start)) -ge "$4" ]; then echo "FAIL: visitor-$number of $2 on port $1 got \"$got\" and not \"$3\" after $4 seconds"; return 1; fi
    sleep 2
  done
}
for port in "$port1" "$port2"; do
  all_visitors_get "$port" s.test '<h1>s two</h1>' 30 || { echo "FAIL: a visitor did not get version 2 at 100 percent"; exit 1; }
done

echo "== 0 percent: the way back, everybody gets version 1 again"
"$azproxy" deploy --percent 0 --site s.test --version 2 --old 1 --network main 2>&1 | tee "$base/rollout0.log"
wait_both s.test '<h1>s two</h1>' '<h1>s one</h1>' 60
status_has 'everyone gets version 1 (0% for version 2' s.test 30

echo "== the mode auto again: the rollout is cleared and a new file is live at once"
"$azproxy" site mode s.test auto --network main 2>&1 | tee "$base/auto.log"
has 'one: applied page seq' "$base/auto.log"
has 'two: applied page seq' "$base/auto.log"
settle
"$azproxy" status --long --network main --site s.test 2>&1 | tee "$base/status-auto.log"
hasnt 'mode          staged' "$base/status-auto.log"
hasnt 'rollout       ' "$base/status-auto.log"
has 'mode auto' "$AZPROXY_HOME/folders/s.test.txt"
printf '<h1>s four</h1>' > "$base/s/index.html"
"$azproxy" deploy "$base/s" --version 4 2>&1 | tee "$base/deploy-s4.log"
has 's.test: version 4 is live for everybody (the site is in the mode auto' "$base/deploy-s4.log"
wait_both s.test '<h1>s one</h1>' '<h1>s four</h1>' 60

echo "== site list, site show and status: the two proxies agree, and the last line says what to type"
settle
"$azproxy" site list --network main 2>&1 | tee "$base/site-list.log"
has 's.test   network main   live v4' "$base/site-list.log"
has 'all 2 servers agree' "$base/site-list.log"
test "$(tail -n 1 "$base/site-list.log" | cut -c1-6)" = 'Next: ' || { echo "FAIL: the last line of site list is not Next:"; exit 1; }
"$azproxy" site show s.test --network main 2>&1 | tee "$base/site-show.log"
has 'live       v4 (root ' "$base/site-show.log"
has 'server one' "$base/site-show.log"
has 'server two' "$base/site-show.log"
"$azproxy" status --network main 2>&1 | tee "$base/status-short.log"
has 'network main: 2 servers, 1 site' "$base/status-short.log"
has 'All 2 servers are ok.' "$base/status-short.log"
"$azproxy" status --network main --json > "$base/status-main.json"
python3 - "$base/status-main.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d["network"] == "main" and len(d["proxies"]) == 2 and all(p["reachable"] for p in d["proxies"]), d
assert [s["host"] for s in d["sites"]] == ["s.test"] and all(s["agree"] for s in d["sites"]), d
assert all(p["sites"][0]["live"]["version"] == 4 for p in d["proxies"]), d
PY

echo "== a site in the mode auto takes no rollout, and the sentence says what to do"
printf '<h1>u one</h1>' > "$base/u/index.html"
"$azproxy" deploy "$base/u" --site u.test --version 1 2>&1 | tee "$base/deploy-u1.log"
"$azproxy" site mode u.test auto --network main 2>&1 | tee "$base/u-auto.log"
has 'two: applied page seq' "$base/u-auto.log"
printf '<h1>u two</h1>' > "$base/u/index.html"
"$azproxy" deploy "$base/u" --version 2 2>&1 | tee "$base/deploy-u2.log"
settle
wait_both u.test '' '<h1>u two</h1>' 60
if "$azproxy" deploy --percent 5 --site u.test --version 2 --old 1 --network main > "$base/auto-rollout.log" 2>&1; then echo "FAIL: a rollout was taken by a site in the mode auto"; exit 1; fi
cat "$base/auto-rollout.log"
has 'record-mode' "$base/auto-rollout.log"
has 'azproxy site mode u.test staged' "$base/auto-rollout.log"
same_on_both u.test '<h1>u two</h1>'

echo "== versions are counted, a rollout needs no numbers, a version that CI built is named by the servers, and rollback"
mkdir -p "$base/v"
printf '<h1>v one</h1>' > "$base/v/index.html"
(site_file "$base/v" v.test; cd "$base/v" && "$azproxy" deploy . --site v.test 2>&1) | tee "$base/deploy-v1.log"
has 'version 1, root' "$base/deploy-v1.log"
has 'v.test: version 1 is live for everybody. From now on the site is in the mode staged' "$base/deploy-v1.log"
printf '<h1>v two</h1>' > "$base/v/index.html"
(cd "$base/v" && "$azproxy" deploy . --percent 0 2>&1) | tee "$base/deploy-v2.log"
has 'version 2, root' "$base/deploy-v2.log"
has 'v.test: v2 is on the servers and nobody sees it yet; everybody still sees v1' "$base/deploy-v2.log"
# a build that CI or another computer made: this computer has no line for it
rm -f "$AZPROXY_HOME/builds/v.test.txt"
printf '<h1>v three</h1>' > "$base/v/index.html"
(cd "$base/v" && "$azproxy" deploy . --percent 0 2>&1) | tee "$base/deploy-v3.log"
has 'version 3, root' "$base/deploy-v3.log"
has 'everybody still sees v1' "$base/deploy-v3.log"
rm -f "$AZPROXY_HOME/builds/v.test.txt"
(cd "$base/v" && "$azproxy" preview --minutes 5 2>&1) | tee "$base/v-preview.log"
has 'version 3: https://v.test/?azp-preview=' "$base/v-preview.log"
(cd "$base/v" && "$azproxy" deploy --percent 5 2>&1) | tee "$base/v-rollout5.log"
has 'v.test: v3 to 5 of every 100 visitors, v1 to the rest' "$base/v-rollout5.log"
has 'one: applied rollout seq' "$base/v-rollout5.log"
grep -q '^Next: azproxy deploy --percent 25 --site v.test' <<< "$(tail -n 1 "$base/v-rollout5.log")" || { echo "FAIL: the last line of rollout 5"; exit 1; }
status_has '5% of the visitors get version 3, the rest get version 1' v.test 60
(cd "$base/v" && "$azproxy" deploy --percent 100 2>&1) | tee "$base/v-rollout100.log"
has 'v.test: v3 is live for everybody' "$base/v-rollout100.log"
status_has 'everyone gets version 3 (100%' v.test 60
settle
(cd "$base/v" && "$azproxy" rollback 2>&1) | tee "$base/v-rollback.log"
has 'v.test: everybody is back on v2. v3 stays on the servers and nobody sees it.' "$base/v-rollback.log"
has 'Next: azproxy deploy ' "$base/v-rollback.log"
wait_both v.test '<h1>v three</h1>' '<h1>v two</h1>' 60
status_has 'everyone gets version 2 (0% for version 3' v.test 60

echo "== a version that this computer did not build is refused before anything is sent"
if "$azproxy" deploy --percent 100 --site s.test --version 99 --network main > "$base/unknown.log" 2>&1; then echo "FAIL: a rollout of a version that was never built was signed"; exit 1; fi
has 'no build 99 of s.test' "$base/unknown.log"
echo "ok: a rollout over two proxies of a network: staged mode, 5 and 50 percent with a binomial check on 2000 visitors for each proxy, the bucket cookie, a preview link, the refusals, 100 and 0 percent, and the mode auto again, on $login"
