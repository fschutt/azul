#!/usr/bin/env bash
# The real output of the commands the site and the docs show, on a fixed sample, on one CI runner. CI runners only.
#   bash libs/azci/analysis/real_outputs.sh <AzCI>
# The node takes the program with the record that the release key signed: AZCI_TEST_RELEASE_KEY names the folder of the test key of this run
# (`bash libs/azci/release-record.sh key DIR`), and <AzCI> was built with AZCI_RELEASE_PUBLIC_KEY="$(cat DIR/release.pub)".
# One file for each command in target/out/real/: its first line is the command, then the output, then `exit N`. The node is
# an sshd of this runner on the loopback (a real ssh node, not a made-up one); the network of `plan` is the made-up file
# written below. Everything is under the runner's own folder or target/out.
set -u
test -n "${CI:-}" || { echo "for CI runners only: it lets a key of its own in by ssh"; exit 1; }
test -f "${AZCI_TEST_RELEASE_KEY:-}/release.secret" || { echo "R refuses: AZCI_TEST_RELEASE_KEY names the folder of a test release key: bash libs/azci/release-record.sh key DIR"; exit 1; }
AZCI=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
HERE="$PWD"
OUT="$HERE/target/out/real"
W="${RUNNER_TEMP:-$HOME}/azci-real"
mkdir -p "$OUT" "$W/nomaster"
[ -e "$W/home" ] && { echo "R refuses: $W/home exists"; exit 1; }
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"
SAMPLE=libs/azci/testdata/rust.yml.master
MANIFEST=libs/azci/testdata/tools.json.sample
COSTS=libs/azci/testdata/costs.rust.toml
git -C "$HERE" rev-parse HEAD | sed 's/^/R commit /'

# a small repository for the commands that copy the checkout
REPO="$W/repo"
mkdir -p "$REPO"
(cd "$REPO" && git init -q && git config user.email sample@example.invalid && git config user.name sample && \
  printf 'echo one\necho two\necho three\n' > steps.txt && echo seed > seed.txt && git add -A && git commit -q -m seed)

cat > "$OUT/fake-network.toml" <<'TOML'
[[node]]
name = "example-node-a"
count = 1
os = "linux"
arch = "x86_64"
cores = 8
memory_gb = 16
speed = 1000
link_mbps = 1000

[[node]]
name = "example-node-b"
count = 2
os = "linux"
arch = "x86_64"
cores = 4
memory_gb = 8
speed = 700
link_mbps = 100
TOML
cp "$OUT/fake-network.toml" "$W/fake-network.toml"

n=0
# block <name> <dir to run in> <AzCI arguments...>
block() {
  local name=$1 dir=$2
  shift 2
  n=$((n + 1))
  local file; file=$(printf '%s/%02d-%s.txt' "$OUT" "$n" "$name")
  {
    printf '$ azci'; printf ' %q' "$@"; printf '\n'
    (cd "$dir" && "$AZCI" "$@" 2>&1)
    echo "exit $?"
  } > "$file" 2>&1
  echo "R $name: $(tail -n 1 "$file")"
}

block help "$HERE" help
block run "$REPO" run -- 'echo hello'
block status "$REPO" status
block wait "$REPO" wait 1
block log "$REPO" log 1
block files "$REPO" files 1
block split "$REPO" split steps.txt -j 2 --metrics-to here
block inventory "$HERE" inventory "$SAMPLE"
block check-plain "$HERE" check "$SAMPLE"
block check-manifest "$HERE" check "$SAMPLE" --manifest "$MANIFEST"
block plan-none "$HERE" plan "$SAMPLE" --manifest "$MANIFEST" --costs "$COSTS"
block plan-fake "$HERE" plan "$SAMPLE" --manifest "$MANIFEST" --costs "$COSTS" --network "fake:$W/fake-network.toml"
block plan-command "$HERE" plan -- 'cargo test'
block plan-command-fake "$HERE" plan --network "fake:$W/fake-network.toml" --seconds 60 -- 'echo hello'
block cache-stats "$HERE" cache stats --dir "$W/cache"
block tool-ls "$HERE" tool ls
block node-ls-empty "$HERE" node ls
block workaround-ls "$HERE" workaround ls

# a real node: an sshd of this runner on the loopback
mkdir -p ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$W/key"
cat "$W/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo -n systemctl start ssh
sudo -n /usr/sbin/sshd -p 2411
# a copy of the program gets the record of the test key; the node takes the copy
cp "$AZCI" "$W/azci-node"
bash libs/azci/release-record.sh sign --key "$AZCI_TEST_RELEASE_KEY" "$W/azci-node" || { echo "R refuses: the record of the node program failed"; exit 1; }
block node-add "$HERE" node add "$(id -un)@127.0.0.1:2411" --key "$W/key" --name example-node --binary "$W/azci-node"
block node-ls "$HERE" node ls
block plan-real-node "$HERE" plan --seconds 60 -- 'echo hello'

RUN=$(ls "$AZLIN_CI_RUNS" 2> /dev/null | head -n 1)
echo "R run of the report: ${RUN:-none}"
block report "$HERE" report "${RUN:-none}"
block explain "$HERE" explain "${RUN:-none}"
ls -1 "$AZLIN_CI_RUNS" 2> /dev/null | sed 's/^/R runs: /'

# following jobs without polling (wait with several jobs, watch, run --json, run --and-wait). A job that never ends is a bash loop with no program.
block run-json "$REPO" run --json -- 'echo hello'
block run-and-wait "$REPO" run --and-wait -- 'echo hello'
block run-and-wait-failed "$REPO" run --and-wait -- 'for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25; do echo line $i; done; exit 7'
A=$(cd "$REPO" && "$AZCI" run -- 'while :; do :; done')
B=$(cd "$REPO" && "$AZCI" run -- 'echo quick')
block wait-any "$REPO" wait "$A" "$B" --any
block wait-timeout "$REPO" wait "$A" --timeout 1s
block wait-timeout-json "$REPO" wait "$A" "$B" --timeout 1s --json
block cancel-endless "$REPO" cancel "$A"
block wait-cancelled "$REPO" wait "$A"
C=$(cd "$REPO" && "$AZCI" run -- 'echo one; echo two')
block watch "$REPO" watch "$C"
D=$(cd "$REPO" && "$AZCI" run -- 'echo before; exit 3')
block watch-failed-json "$REPO" watch "$D" --json
block wait-two-failed "$REPO" wait "$D" "$(cd "$REPO" && "$AZCI" run -- 'echo other; exit 9')" --all
# a workflow job: the steps of its workspace job, as they ended
mkdir -p "$REPO/.github/workflows"
cat > "$REPO/.github/workflows/flow.yml" <<'YAML'
name: flow
on: push
jobs:
  t:
    runs-on: ubuntu-22.04
    steps:
      - name: First step
        run: echo build ok
      - name: Second step
        run: |
          echo before the failure
          exit 4
      - name: Third step
        run: echo after
YAML
(cd "$REPO" && git add -A && git commit -q -m flow)
(cd "$REPO" && "$AZCI" job .github/workflows/flow.yml t > "$OUT/job-flow-output.txt" 2>&1; echo "R job flow exit $?")
WS=$("$AZCI" status | awk '$(NF-1)=="job" && $NF=="t" {print $1; exit}')
echo "R workspace job: ${WS:-none}"
block job-wait "$REPO" wait "${WS:-0}"
block job-watch "$REPO" watch "${WS:-0}"
block install-claude "$HERE" install claude
block wait-help "$HERE" wait --help
