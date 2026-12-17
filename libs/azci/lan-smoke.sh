#!/usr/bin/env bash
# `node announce`, `node discover`, `node add --lan` and the hint of `run`, on one CI runner (it starts sshd and edits ~/.ssh on Linux: runners only).
# Several AzCI processes with their own AZCI_HOME announce on the runner's own network; nothing else is on it, so this proves the
# program against the multicast of one machine, not against a real LAN.
#   bash libs/azci/lan-smoke.sh <AzCI with the feature lan> <AzCI without it> [<static AzCI with the feature lan, for node add on Linux>]
# With the static AzCI, the node takes the program with the record that the release key signed. AZCI_TEST_RELEASE_KEY names the folder of the
# test key of this run (`bash libs/azci/release-record.sh key DIR`), and <AzCI with the feature lan> was built with AZCI_RELEASE_PUBLIC_KEY="$(cat DIR/release.pub)".
# One LAN line for each check: LAN <what> ok | LAN <what> FAIL <why>. The exit code is the number of failed checks.
set -u
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
dir_of() { cd "$(dirname "$1")" && pwd; }
azci="$(dir_of "$1")/$(basename "$1")"
plain="$(dir_of "$2")/$(basename "$2")"
static=""
[ -n "${3:-}" ] && static="$(dir_of "$3")/$(basename "$3")"
os=$(uname -s)
root="$PWD"
base="$root/target/azci-lan-smoke-$$"
mkdir -p "$base/nomaster" "$base/checkout"
if [ -n "$static" ]; then
  # a copy of the static program gets the record of the test key; node add sends the copy
  test -f "${AZCI_TEST_RELEASE_KEY:-}/release.secret" || { echo "AZCI_TEST_RELEASE_KEY names the folder of a test release key: bash libs/azci/release-record.sh key DIR"; exit 1; }
  cp "$static" "$base/azci-node"
  bash "$(dir_of "$0")/release-record.sh" sign --key "$AZCI_TEST_RELEASE_KEY" "$base/azci-node" || { echo "the record of the static program failed"; exit 1; }
  static="$base/azci-node"
fi
echo '{"format":1,"tools":[],"tables":{}}' > "$base/nomaster/index.json"
export AZCI_MASTER_URL="$base/nomaster"
failed=0
ok() { echo "LAN $1 ok"; }
fail() { echo "LAN $1 FAIL $2"; failed=$((failed + 1)); }
check() { # check <name> <command...>
  local name=$1; shift
  if "$@" > "$base/check.out" 2>&1; then ok "$name"; else fail "$name" "exit $?: $(head -c 300 "$base/check.out" | tr '\n' ' ')"; fi
}
has() { grep -qF -- "$2" "$1"; }
home() { echo "$base/home-$1"; }
# a command that does not end in 4 minutes is killed and counts as a failed check; the announcers do not use it (they run as long as the checks)
tmo=""
command -v timeout >/dev/null 2>&1 && tmo="timeout 240"
with() { local h=$1; shift; AZCI_HOME="$(home "$h")" $tmo "$@"; }
pids=""
# ends the announcers; it waits for none of them (a program that does not die must not hold the run)
stop_all() { for p in $pids; do kill "$p" 2>/dev/null; done; sleep 1; for p in $pids; do kill -KILL "$p" 2>/dev/null; done; }
trap stop_all EXIT
echo "LAN machine $(uname -m) $os $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus"
# does the system let a program send to the multicast address of mDNS at all (macOS asks for the permission "Local Network")
python3 -I - > "$base/send-test.txt" 2>&1 <<'PY'
import socket
s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, 16)
try:
    s.sendto(b"", ("224.0.0.251", 5353))
    print("sent")
except OSError as e:
    print("refused", e.errno, e.strerror)
PY
send_test=$(head -c 200 "$base/send-test.txt" | tr '\n' ' ')
echo "LAN multicast: a datagram of a python program to 224.0.0.251:5353: $send_test"
refused=0
case "$send_test" in refused*) refused=1 ;; esac
# a check that needs multicast between the processes: where the system refuses it, it is skipped and says so, it is not green
fail_net() {
  if [ "$refused" = 1 ]; then
    echo "LAN $1 SKIP the system refuses multicast from a program ($send_test)"
    [ "$os" = Darwin ] && echo "LAN note: on a Mac with macOS 15 the terminal that runs azci needs the permission Local Network once (System Settings, Privacy & Security); without it nothing is sent to 224.0.0.251:5353 and nothing is heard"
  else
    fail "$@"
  fi
}

# ---- the build without the feature does not change
"$plain" help > "$base/help-plain.txt" 2>&1
"$azci" help > "$base/help-lan.txt" 2>&1
removed=$(diff "$base/help-plain.txt" "$base/help-lan.txt" | grep -c '^<' || true)
added=$(diff "$base/help-plain.txt" "$base/help-lan.txt" | grep -c '^>' || true)
[ "$removed" = 0 ] && [ "$added" -gt 0 ] && ok "help: $added lines more with the feature, none of the others changed" || fail help "removed $removed added $added"
if has "$base/help-plain.txt" "node discover" || has "$base/help-plain.txt" "AZCI_LAN"; then fail help-plain "the build without the feature lists it"; else ok "help-plain: the build without the feature lists nothing of it"; fi
"$plain" node discover > "$base/plain-discover.txt" 2>&1
code=$?
{ [ "$code" = 2 ] && has "$base/plain-discover.txt" "usage: azci node VERB"; } && ok "plain-discover: exit 2, the usage line of node" || fail plain-discover "exit $code: $(cat "$base/plain-discover.txt")"
"$plain" node announce > "$base/plain-announce.txt" 2>&1
[ "$?" = 2 ] && ok "plain-announce: exit 2" || fail plain-announce "$(cat "$base/plain-announce.txt")"

# ---- off
AZCI_LAN=off with off "$azci" node discover > "$base/off.txt" 2>&1
code=$?
{ [ "$code" = 2 ] && has "$base/off.txt" "the LAN is off here"; } && ok "off: AZCI_LAN=off, exit 2, says why" || fail off "exit $code: $(cat "$base/off.txt")"
mkdir -p "$(home toml)"; printf '[lan]\noff = true\n' > "$(home toml)/ci.toml"
with toml "$azci" node announce > "$base/off-toml.txt" 2>&1
[ "$?" = 2 ] && has "$base/off-toml.txt" "the LAN is off here" && ok "off: [lan] off = true in ci.toml" || fail off-toml "$(cat "$base/off-toml.txt")"

# ---- what a listener sends: one discover alone on the network
# tcpdump ends by itself after the seconds it is given, so that nothing has to be killed and nothing waits for ever
capture() { # capture <seconds> <file>
  sudo timeout -k 2 "$1" tcpdump -nn -l -i any -q 'udp port 5353' > "$2" 2> "$2.err" &
  tcpid=$!
}
echo "LAN step: tcpdump"
if command -v tcpdump >/dev/null 2>&1 || sudo timeout 120 apt-get install -y -qq tcpdump >/dev/null 2>&1 || command -v tcpdump >/dev/null 2>&1; then
  echo "LAN step: listener alone"
  capture 9 "$base/traffic-listen.txt"
  sleep 2
  with lone "$azci" node discover --wait 3 > "$base/lone.txt" 2>&1
  code=$?
  sleep 1
  wait "$tcpid" 2>/dev/null
  packets=$(grep -c 'UDP, length' "$base/traffic-listen.txt" || true)
  sizes=$(grep -o 'UDP, length [0-9]*' "$base/traffic-listen.txt" | awk '{print $3}' | sort -n | uniq -c | awk '{printf "%sx%s ", $1, $2}')
  echo "LAN traffic: one 'node discover --wait 3' alone on the network: $packets packets, lengths ${sizes:-none} (measured with tcpdump on every interface)"
  [ "$code" = 0 ] && has "$base/lone.txt" "no machine answered in 3 s" && ok "discover alone: exit 0, says nothing answered" || fail discover-alone "exit $code: $(cat "$base/lone.txt")"
else
  echo "LAN traffic: tcpdump is not here, not measured"
  with lone "$azci" node discover --wait 3 > "$base/lone.txt" 2>&1
  [ "$?" = 0 ] && has "$base/lone.txt" "no machine answered in 3 s" && ok "discover alone: exit 0, says nothing answered" || fail discover-alone "$(cat "$base/lone.txt")"
fi

# ---- Linux: an sshd, a key, a checkout
if [ "$os" = Linux ]; then
  echo "LAN step: sshd"
  mkdir -p ~/.ssh
  ssh-keygen -q -t ed25519 -N '' -f "$base/key"
  cat "$base/key.pub" >> ~/.ssh/authorized_keys
  chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
  sudo systemctl start ssh
fi

# ---- three machines announce on this network, from one machine, under three names
echo "LAN step: announcers"
AZCI_HOME="$(home a)" "$azci" node announce --name probe-a > "$base/a.log" 2>&1 &
pids="$pids $!"
AZCI_HOME="$(home b)" "$azci" node announce --name probe-b --ssh-port 0 > "$base/b.log" 2>&1 &
pids="$pids $!"
AZCI_HOME="$(home c)" "$azci" node announce --name probe-c > "$base/c.log" 2>&1 &
pids="$pids $!"
sleep 3
for n in a b c; do has "$base/$n.log" "announcing probe-$n on this network" || fail "announce-$n" "$(cat "$base/$n.log")"; done
has "$base/a.log" "announcing probe-a on this network: $(uname -s | tr 'A-Z' 'a-z' | sed 's/darwin/macos/') " && ok "announce: the line says what is announced" || fail announce-line "$(head -3 "$base/a.log")"
# a listener from a fourth AzCI home
with main "$azci" node discover --wait 4 > "$base/discover.txt" 2>&1
code=$?
cat "$base/discover.txt"
[ "$code" = 0 ] && ok "discover: exit 0" || fail discover "exit $code"
for n in a b c; do has "$base/discover.txt" "probe-$n" && ok "discover: probe-$n is listed" || fail_net "discover-$n" "not in the table"; done
with main "$azci" node discover --wait 2 --json > "$base/discover.json" 2>&1
python3 -I - "$base/discover.json" "$os" <<'PY' && ok "discover --json: fields, probe-b has no sshd, probe-a and probe-c can be added on Linux" || fail_net discover-json "$(head -c 400 "$base/discover.json")"
import json, sys
rows = {r["name"]: r for r in json.load(open(sys.argv[1]))}
assert set(rows) >= {"probe-a", "probe-b", "probe-c"}, sorted(rows)
for r in rows.values():
    assert set(r) == {"name", "os", "arch", "cores", "memory_mb", "address", "ssh", "azci", "node_add", "why"}, sorted(r)
    assert r["cores"] >= 1 and r["memory_mb"] > 0 and r["address"].count(".") == 3
b = rows["probe-b"]
assert b["ssh"] == 0 and b["node_add"] is False
if sys.argv[2] == "Linux":
    for n in ("probe-a", "probe-c"):
        assert rows[n]["os"] == "linux" and rows[n]["ssh"] == 22 and rows[n]["node_add"] is True, rows[n]
else:
    assert all(r["node_add"] is False for r in rows.values())
PY
# the announcers wrote what they heard (a round is 5 s)
sleep 7
for n in a b c; do
  seen="$(home $n)/lan/seen.json"
  if [ -f "$seen" ]; then
    python3 -I - "$seen" "probe-$n" <<'PY' && ok "announce: probe-$n heard the others and wrote the file" || fail_net "announce-file-$n" "$(head -c 300 "$seen")"
import json, sys
names = {d["name"] for d in json.load(open(sys.argv[1]))["devices"]}
others = {"probe-a", "probe-b", "probe-c"} - {sys.argv[2]}
assert names >= others, names
assert sys.argv[2] not in names, "heard itself"
PY
  else
    fail "announce-file-$n" "no file"
  fi
done
size=$(wc -c < "$(home a)/lan/seen.json" 2>/dev/null || echo 0)
echo "LAN cache: the file of probe-a is $size bytes for 2 machines"
# nothing else is sent out of it: the files of a home hold no key and no secret
if grep -rIl -e "BEGIN OPENSSH" -e "PRIVATE KEY" "$(home a)" "$(home main)" >/dev/null 2>&1; then fail no-key-in-home "a key is in the home"; else ok "no-key-in-home: no key in the AzCI folders that announce"; fi

# ---- traffic of the announcers (quiet cadence): 20 s with three of them and no listener
if [ -n "${tcpid:-}" ] && command -v tcpdump >/dev/null 2>&1; then
  echo "LAN step: announcers alone"
  capture 21 "$base/traffic-announce.txt"
  sleep 20
  wait "$tcpid" 2>/dev/null
  packets=$(grep -c 'UDP, length' "$base/traffic-announce.txt" || true)
  sizes=$(grep -o 'UDP, length [0-9]*' "$base/traffic-announce.txt" | awk '{print $3}' | sort -n | uniq -c | awk '{printf "%sx%s ", $1, $2}')
  echo "LAN traffic: three announcers, nobody listening, 20 s: $packets packets, lengths ${sizes:-none} (measured with tcpdump on every interface)"
fi

if [ "$os" = Linux ] && [ -n "$static" ]; then
  # ---- node add by the name that was announced
  echo "LAN step: node add"
  known=~/.ssh/known_hosts
  touch "$known"
  fingerprint=$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}')
  wrong="SHA256:$(printf 'A%.0s' $(seq 1 43))"
  before=$(sha256sum "$known" | cut -c1-16)
  with main "$azci" node add "$(id -un)@probe-a" --lan --host-key "$wrong" --key "$base/key" --binary "$static" > "$base/add-wrong.txt" 2>&1
  code=$?
  after=$(sha256sum "$known" | cut -c1-16)
  { [ "$code" = 2 ] && has "$base/add-wrong.txt" "no key with that fingerprint" && [ "$before" = "$after" ]; } && ok "node add --lan: a wrong host key is refused before ssh connects, known_hosts is as it was" || fail add-wrong "exit $code: $(cat "$base/add-wrong.txt")"
  with main "$azci" node add "$(id -un)@probe-a" --lan --key "$base/key" --binary "$static" > "$base/add-nokey.txt" 2>&1
  [ "$?" = 2 ] && has "$base/add-nokey.txt" "--lan needs --host-key" && ok "node add --lan: without --host-key it asks for it" || fail add-nokey "$(cat "$base/add-nokey.txt")"
  with main "$azci" node add "$(id -un)@probe-b" --lan --host-key "$fingerprint" --key "$base/key" --binary "$static" > "$base/add-b.txt" 2>&1
  [ "$?" = 2 ] && has "$base/add-b.txt" "a node must be Linux on x64 or arm64 with an sshd" && ok "node add --lan: a machine without an sshd is refused" || fail add-b "$(cat "$base/add-b.txt")"
  with main "$azci" node add "$(id -un)@no-such-machine" --lan --host-key "$fingerprint" --key "$base/key" --binary "$static" > "$base/add-none.txt" 2>&1
  [ "$?" = 2 ] && has "$base/add-none.txt" 'no machine called "no-such-machine" answered' && ok "node add --lan: a name nobody announced is refused" || fail add-none "$(cat "$base/add-none.txt")"
  # the node gets its Wasmer from this machine's own tool store, as in node-smoke.sh
  with main "$azci" setup > "$base/setup.txt" 2>&1 || true
  here=$(cd "$(dirname "$0")" && pwd)
  bash "$here/make-test-tools.sh" "$base/toolstore" "$(find "$(home main)" -type f -name wasmer | head -n 1)" > "$base/tools.txt" 2>&1 || true
  echo "LAN step: the hint"
  # ---- the hint, before anything is joined: history of one command, jobs ahead of it, and machines on the network that are no node yet.
  # The three announcers are one machine here, so they have one address: probe-b has no sshd, probe-a and probe-c can be added.
  cd "$base/checkout"
  (git init -q . && echo tracked > t.txt && git add t.txt && git -c user.email=a@b -c user.name=n commit -q -m x) >/dev/null 2>&1
  for i in 1 2 3; do with main "$azci" run --and-wait -- 'sleep 15' > "$base/hist-$i.txt" 2>&1; done
  with main "$azci" node discover --wait 3 > /dev/null 2>&1
  for i in 1 2 3 4 5; do with main "$azci" run -- 'sleep 600' > "$base/ahead-$i.txt" 2>&1; done
  $tmo script -qec "env AZCI_HOME=$(home main) $azci run -- 'sleep 15'" /dev/null > "$base/hint-pty.txt" 2>&1
  tr -d '\r' < "$base/hint-pty.txt" > "$base/hint.txt"
  cat "$base/hint.txt"
  has "$base/hint.txt" "jobs run ahead of this one" && { has "$base/hint.txt" "on probe-a" || has "$base/hint.txt" "on probe-c"; } && has "$base/hint.txt" "model output" && ok "hint: at a terminal, suggests a machine that can be added, with model output" || fail hint "$(cat "$base/hint.txt")"
  if has "$base/hint.txt" "on probe-b"; then fail hint-others "suggests a machine without an sshd"; else ok "hint: not probe-b (no sshd)"; fi
  has "$base/hint.txt" "--lan --host-key SHA256:... --key <file>" && has "$base/hint.txt" "azci node add <user>@probe-" && ok "hint: names the command that joins it, joins nothing" || fail hint-command "$(cat "$base/hint.txt")"
  with main "$azci" node ls > "$base/ls-before.txt" 2>&1
  has "$base/ls-before.txt" "probe-" && fail hint-joined "a machine was joined by the hint" || ok "hint: nothing is a node after it"
  with main "$azci" run -- 'sleep 15' > "$base/nopty.out" 2> "$base/nopty.err"
  has "$base/nopty.err" "model output" && fail hint-pipe "a hint went to a pipe" || ok "hint: nothing on stderr that is not a terminal"
  $tmo script -qec "env AZCI_LAN=off AZCI_HOME=$(home main) $azci run -- 'sleep 15'" /dev/null 2>&1 | tr -d '\r' > "$base/hint-off.txt"
  has "$base/hint-off.txt" "model output" && fail hint-off "AZCI_LAN=off still hints" || ok "hint: AZCI_LAN=off gives none"
  $tmo script -qec "env AZCI_HOME=$(home main) $azci run --json -- 'sleep 15'" /dev/null 2>&1 | tr -d '\r' > "$base/hint-json.txt"
  has "$base/hint-json.txt" "model output" && fail hint-json "--json still hints" || ok "hint: --json gives none"

  AZCI_TOOLS="$base/toolstore" with main "$azci" node add "$(id -un)@probe-a" --lan --host-key "$fingerprint" --key "$base/key" --binary "$static" > "$base/add.txt" 2>&1
  code=$?
  cat "$base/add.txt"
  { [ "$code" = 0 ] && has "$base/add.txt" "node probe-a is ready"; } && ok "node add --lan: probe-a was found by its name and is a node, with the smoke job" || fail add "exit $code"
  with main "$azci" node ls > "$base/ls.txt" 2>&1
  has "$base/ls.txt" "probe-a" && ok "node ls: probe-a" || fail node-ls "$(cat "$base/ls.txt")"
  job=$(cd "$base/checkout" && with main "$azci" run --node probe-a -- 'cat t.txt; echo on-the-lan-node' 2>"$base/run.err")
  with main "$azci" wait --node probe-a "$job" > "$base/wait.txt" 2>&1
  with main "$azci" log --node probe-a "$job" > "$base/log.txt" 2>&1
  has "$base/log.txt" "on-the-lan-node" && ok "run --node probe-a: the job ran on the node found by name" || fail run-node "$(cat "$base/log.txt" "$base/run.err")"


  # ---- the hint after the join: probe-a is a node, and the three announcers have one address, so none of them is left to suggest
  echo "LAN step: the hint after the join"
  cd "$base/checkout"
  $tmo script -qec "env AZCI_HOME=$(home main) $azci run -- 'sleep 15'" /dev/null > "$base/hint-after-pty.txt" 2>&1
  tr -d '\r' < "$base/hint-after-pty.txt" > "$base/hint-after.txt"
  has "$base/hint-after.txt" "model output" && fail hint-after "a machine that is a node already is suggested: $(cat "$base/hint-after.txt")" || ok "hint: a machine that is a node already is not suggested"
  for n in $(with main "$azci" status 2>/dev/null | awk 'NR>1 && ($2=="running"||$2=="preparing"){print $1}'); do with main "$azci" cancel "$n" >/dev/null 2>&1; done
fi

# the files of the checks, for whoever reads the run: the logs of the announcers, what they heard, the traffic (no key is in them)
keep="$root/target/out/lan/smoke-files"
mkdir -p "$keep"
for f in "$base"/*.log "$base"/*.txt "$base"/*.json; do [ -f "$f" ] && cp "$f" "$keep/"; done
for n in a b c; do cp "$(home $n)/lan/seen.json" "$keep/seen-$n.json" 2>/dev/null; done
echo "LAN failed checks: $failed"
exit "$failed"
