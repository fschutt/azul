#!/usr/bin/env bash
# `split` over two ssh nodes, both on this CI runner: one behind the system's sshd, one
# behind a second sshd on port 2222 that is killed to make that node drop out.
#   bash libs/azci/mesh-smoke.sh <AzCI> <static binary to install on the nodes>
# The nodes take the program with the record that the release key signed. AZCI_TEST_RELEASE_KEY names the folder of the test
# key of this run (`bash libs/azci/release-record.sh key DIR`), and <AzCI> was built with AZCI_RELEASE_PUBLIC_KEY="$(cat DIR/release.pub)".
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
test -f "${AZCI_TEST_RELEASE_KEY:-}/release.secret" || { echo "AZCI_TEST_RELEASE_KEY names the folder of a test release key: bash libs/azci/release-record.sh key DIR"; exit 1; }
here="$(cd "$(dirname "$0")" && pwd)"
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
binary="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
base="$PWD/target/azci-mesh-smoke-$$"
export AZCI_HOME="$base/home"
# the master is not asked: an empty folder store stands in for it
mkdir -p "$base/nomaster"
# a copy of the program gets the record of the test key; the nodes take the copy
cp "$binary" "$base/azci-node"
bash "$here/release-record.sh" sign --key "$AZCI_TEST_RELEASE_KEY" "$base/azci-node"
binary="$base/azci-node"
echo '{"format":1,"tools":[],"tables":{}}' > "$base/nomaster/index.json"
export AZCI_MASTER_URL="$base/nomaster"
mkdir -p "$base/checkout" ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
cat "$base/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
# what a person reads on the machine before the first contact
hostkey=$(ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{print $2}')
sudo /usr/sbin/sshd -p 2222

"$azci" node add "$(id -un)@127.0.0.1" --key "$base/key" --host-key "$hostkey" --name one --binary "$binary"
"$azci" node add "$(id -un)@127.0.0.1:2222" --key "$base/key" --host-key "$hostkey" --name two --binary "$binary"

cd "$base/checkout"
git init -q .
echo tracked > input.txt
for i in 1 2 3 4 5 6; do
  echo "sleep 20; cat input.txt > out-$i.txt; echo $i >> out-$i.txt" >> steps.txt
done
git add input.txt steps.txt

# every step's file is in the job that collected them
check() {
  local job
  job=$(grep -o 'AzCI files [0-9]*' "$1" | awk '{print $3}')
  for i in 1 2 3 4 5 6; do
    test "$(cat "$AZCI_HOME/jobs/$job/work/out-$i.txt")" = "$(printf 'tracked\n%s' "$i")" ||
      { echo "FAIL: out-$i.txt did not come back"; exit 1; }
  done
}
wall() { grep 'wall time' "$1" | awk '{print $3, $4}'; }

echo "== one node"
"$azci" split steps.txt --node one | tee "$base/one.log"
check "$base/one.log"
echo "== two nodes"
"$azci" split steps.txt --node all | tee "$base/two.log"
check "$base/two.log"
grep ' on two: ' "$base/two.log" > /dev/null
echo "SPEEDUP one node $(wall "$base/one.log"), two nodes $(wall "$base/two.log")"

echo "== what a step gets and gives back"
printf '%s\n' \
  '@send=input.txt for f in *; do echo "$f"; done > seen.txt' \
  'mkdir -p target/debug/deps; echo x > target/debug/deps/cache; echo y > target/debug/app' \
  '@back=all mkdir -p target/release/deps; echo z > target/release/deps/kept' > profile.txt
"$azci" split profile.txt --node one | tee "$base/profile.log"
job=$(grep -o 'AzCI files [0-9]*' "$base/profile.log" | awk '{print $3}')
got="$AZCI_HOME/jobs/$job/work"
grep -qx input.txt "$got/seen.txt" ||
  { echo "FAIL: input.txt was not sent; the step saw: $(cat "$got/seen.txt" 2>&1)"; exit 1; }
! grep -qx steps.txt "$got/seen.txt" || { echo "FAIL: steps.txt was sent too"; exit 1; }
test -f "$got/target/debug/app" || { echo "FAIL: what was built did not come back"; exit 1; }
test ! -e "$got/target/debug/deps/cache" || { echo "FAIL: a cache came back"; exit 1; }
test -f "$got/target/release/deps/kept" || { echo "FAIL: @back=all left a file there"; exit 1; }
echo "PROFILE OK"

echo "== a connection drops, the node is fine"
(sleep 10; pkill -f -- '-p 2222 .*__wait') &
"$azci" split steps.txt --node one --node two | tee "$base/cut.log"
wait
grep 'node two was lost: the connection dropped, the node is fine' "$base/cut.log"
check "$base/cut.log"
"$azci" node ls | tee "$base/ls.log"
grep '^two .*lost .* ago: the connection dropped' "$base/ls.log"

echo "== a node drops out"
(sleep 30; sudo fuser -k -n tcp 2222) &
"$azci" split steps.txt --node one --node two | tee "$base/drop.log"
wait
grep 'node two is gone' "$base/drop.log"
grep 'node two was lost: unreachable' "$base/drop.log"
check "$base/drop.log"
"$azci" node ls | grep '^two .*: unreachable'
echo "MESH OK"
