#!/usr/bin/env bash
# The numbers of a `split` over two ssh nodes on this CI runner: the file of the run, its report (text, JSON,
# HTML), what is not in the file, and the switch that turns the numbers off.
#   bash libs/azci/metrics-smoke.sh <AzCI> <static binary to install on the nodes>
# The nodes take the program with the record that the release key signed. AZCI_TEST_RELEASE_KEY names the folder of the test
# key of this run (`bash libs/azci/release-record.sh key DIR`), and <AzCI> was built with AZCI_RELEASE_PUBLIC_KEY="$(cat DIR/release.pub)".
set -euo pipefail
test -n "${CI:-}" || { echo "for CI runners only"; exit 1; }
test -f "${AZCI_TEST_RELEASE_KEY:-}/release.secret" || { echo "AZCI_TEST_RELEASE_KEY names the folder of a test release key: bash libs/azci/release-record.sh key DIR"; exit 1; }
here="$(cd "$(dirname "$0")" && pwd)"
azci="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
binary="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
base="$PWD/target/azci-metrics-smoke-$$"
export AZCI_HOME="$base/home"
export AZLIN_CI_RUNS="$base/runs"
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
# a step that works for a while, then waits, then writes a file; the marker is in its command line only
for i in 1 2 3 4; do
  echo "n=0; while [ \$n -lt 20000 ]; do n=\$((n+1)); done; sleep 12; echo ARGV-MARKER-$i > out-$i.txt" >> steps.txt
done
git add input.txt steps.txt

fail() { echo "FAIL: $*"; exit 1; }

echo "== two nodes, numbers here"
"$azci" split steps.txt --node all --metrics-to here | tee "$base/split.log"
run=$(grep -o '^run [^:]*' "$base/split.log" | head -1 | awk '{print $2}')
test -n "$run" || fail "no run line"
file="$AZLIN_CI_RUNS/$run/metrics.sqlite"
test -s "$file" || fail "no metrics.sqlite for run $run"
echo "file: $(wc -c < "$file") bytes"

echo "== the report"
"$azci" report "$run" | tee "$base/report.txt"
grep -q 'one' "$base/report.txt" || fail "node one is not in the report"
grep -q 'two' "$base/report.txt" || fail "node two is not in the report"
"$azci" report "$run" --json > "$base/report.json"
python3 -I - "$base/report.json" <<'EOF'
import json, sys
report = json.load(open(sys.argv[1]))
steps = report["steps"]
print("steps in the report:", len(steps))
assert len(steps) >= 4, steps
nodes = {s["node"] for s in steps}
assert {"one", "two"} <= nodes, nodes
for s in steps:
    assert s["samples"] >= 3, ("a step of 12 s or more has at least 3 samples", s["node"], s["job"], s["samples"])
    assert s["wall_ms"] >= 10000, s
    assert s["rss_peak_kb"] > 0, s
    print(s["node"], "job", s["job"], "step", s["step"], "samples", s["samples"], "wall_ms", s["wall_ms"],
          "rss_peak_kb", s["rss_peak_kb"], "cpu_pct", s["cpu_pct"])
EOF
"$azci" report "$run" --html "$base/report.html" > /dev/null
size=$(wc -c < "$base/report.html")
echo "html: $size bytes"
test "$size" -lt 400000 || fail "the HTML file is $size bytes"
grep -q '<svg' "$base/report.html" || fail "no timeline in the HTML"
! grep -qi '<script' "$base/report.html" || fail "the HTML holds a script"
! grep -qiE 'src="http|href="http|url\(http' "$base/report.html" || fail "the HTML loads something from outside"

echo "== what is not in the file"
! grep -qa 'ARGV-MARKER' "$file" || fail "a command line is in the file"
! grep -qa 'ARGV-MARKER' "$base/report.html" || fail "a command line is in the HTML"
! grep -qa "$base" "$file" || fail "a path is in the file"
echo "NOT IN THE FILE OK"

echo "== off by the switch of the machine"
AZCI_METRICS=off "$azci" split steps.txt --node one -j 4 | tee "$base/off.log"
! grep -q '^run ' "$base/off.log" || fail "a run line although the numbers are off"

echo "== off by the repository"
mkdir -p .azlin
printf '[metrics]\noff = true\n' > .azlin/ci.toml
git add .azlin/ci.toml
"$azci" split steps.txt --node one -j 4 | tee "$base/off2.log"
! grep -q '^run ' "$base/off2.log" || fail "a run line although the repository turns the numbers off"
echo "METRICS OK"
