#!/usr/bin/env bash
# The real output of the commands the site and the docs show, on a fixed sample, on one CI runner. CI runners only.
#   bash libs/azci/analysis/real_outputs.sh <AzCI>
# One file for each command in target/out/real/: its first line is the command, then the output, then `exit N`. The node is
# an sshd of this runner on the loopback (a real ssh node, not a made-up one); the network of `plan` is the made-up file
# written below. Everything is under the runner's own folder or target/out.
set -u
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
block check-wanted "$HERE" check "$SAMPLE" --manifest "$MANIFEST" --wanted
block check-ready "$HERE" check "$SAMPLE" --manifest "$MANIFEST" --ready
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
block node-add "$HERE" node add "$(id -un)@127.0.0.1:2411" --key "$W/key" --name example-node --binary "$AZCI"
block node-ls "$HERE" node ls
block plan-real-node "$HERE" plan --seconds 60 -- 'echo hello'

RUN=$(ls "$AZLIN_CI_RUNS" 2> /dev/null | head -n 1)
echo "R run of the report: ${RUN:-none}"
block report "$HERE" report "${RUN:-none}"
block explain "$HERE" explain "${RUN:-none}"
ls -1 "$AZLIN_CI_RUNS" 2> /dev/null | sed 's/^/R runs: /'
