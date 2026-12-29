#!/usr/bin/env bash
# cache_ssh.sh: the compile cache between two machines over ssh, on one CI runner.
#
#   scripts/remote.sh run <sha> ubuntu-22.04 'bash libs/azci/analysis/cache_ssh.sh' --artifacts 'target/out/*'
#
# Two nodes, a and b, are two ssh servers of this runner (ports 2201 and 2202). Each serves its own cache folder (sshd
# gives its sessions AZCI_CACHE_DIR), so `AzCI __cache` on a reads another store than on b. A GitHub runner cannot reach
# another runner, so the machines are one; the requests, the framing and the checks are those of two machines, the network
# between them is the loopback (the bytes that cross it are counted, a real link adds their time).
#
# One build of azul-layout (dev profile), each in a fresh checkout path and a fresh target folder:
#   P   plain, no wrapper
#   L0  the wrapper, empty cache, no peer (the cost of the wrapper alone)
#   A1  node a builds cold, its peer is b: every result is kept on a and pushed to b
#   B1  node b builds the same commit at another path, no peer: what a pushed is in b's store
#   C1  node c builds the same commit with an empty store and peer a: the results are pulled over ssh
#   C2  node c builds a commit that changes one crate (azul-layout): the others are hits, the changed one is built and pushed
#   A2  node a builds that commit: the entry c pushed is there
# Prints SSH lines: seconds, hits (by where they came from), misses, bytes in the stores.
set -u
test -n "${CI:-}" || { echo "for CI runners only: it lets a key of its own in by ssh"; exit 1; }
OUT="$PWD/target/out"
W="${RUNNER_TEMP:-$HOME}/azci-cachessh"
mkdir -p "$OUT" "$W"
[ -e "$W/started" ] && { echo "SSH refuses: $W exists"; exit 1; }
: > "$W/started"
HERE="$PWD"
T=$'\t'

# the nodes take the program with the record that the release key signed: AzCI holds the public half of a test key made for this run
bash libs/azci/release-record.sh key "$W/release-key" || { echo "SSH refuses: the test release key failed"; exit 1; }
AZCI_RELEASE_PUBLIC_KEY="$(cat "$W/release-key/release.pub")" cargo build --profile e2e-dll -p azlin-azci --no-default-features 2>&1 | tail -2
AZCI="$HERE/target/e2e-dll/azci"
[ -x "$AZCI" ] || { echo "no $AZCI"; exit 1; }

export AZCI_HOME="$W/home"
mkdir -p "$W/nomaster" ~/.ssh
echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_MASTER_URL="$W/nomaster"
# both ends take each other's entries without a pool list: this end reads $AZCI_HOME, a session of sshd the folder of the user
for folder in "$AZCI_HOME" "$HOME/.local/share/azci"; do
  mkdir -p "$folder"
  printf '[cache]\npeer_trust = "owner"\n' > "$folder/ci.toml"
done
ssh-keygen -q -t ed25519 -N '' -f "$W/key"
cat "$W/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo systemctl start ssh
CA="$W/cache-a"; CB="$W/cache-b"; CC="$W/cache-c"; CL="$W/cache-l0"
mkdir -p "$CA" "$CB" "$CC" "$CL"
sudo /usr/sbin/sshd -p 2201 -o "SetEnv AZCI_CACHE_DIR=$CA"
sudo /usr/sbin/sshd -p 2202 -o "SetEnv AZCI_CACHE_DIR=$CB"
# a copy of the program gets the record of the test key; the nodes take the copy
cp "$AZCI" "$W/azci-node"
bash libs/azci/release-record.sh sign --key "$W/release-key" "$W/azci-node" || { echo "SSH refuses: the record of the node program failed"; exit 1; }
"$AZCI" node add "$(id -un)@127.0.0.1:2201" --key "$W/key" --name a --binary "$W/azci-node" > "$W/node-a.log" 2>&1
"$AZCI" node add "$(id -un)@127.0.0.1:2202" --key "$W/key" --name b --binary "$W/azci-node" > "$W/node-b.log" 2>&1
tail -n 2 "$W/node-a.log" "$W/node-b.log" | sed 's/^/SSH node: /'
# the proof that the two ends are two stores: a request to a does not show what b holds
"$AZCI" cache stats --dir "$CA" 2>&1 | head -3 | sed 's/^/SSH stats a: /'

echo "SSH setup $(rustc --version) $(nproc) cpus $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //') $(free -m | awk '/Mem:/ {print $2}') MB"
rustup target add wasm32-unknown-unknown > "$W/setup.log" 2>&1
cargo fetch --locked >> "$W/setup.log" 2>&1

# the same commit at three other paths, and a fourth with one crate changed
SHA=$(git rev-parse HEAD)
for name in a b c d; do
  git clone -q --no-checkout "$HERE" "$W/checkout-$name" && (cd "$W/checkout-$name" && git checkout -q "$SHA")
done
echo "// azci cache probe: one crate changes" >> "$W/checkout-d/layout/src/lib.rs"

now() { date +%s.%N; }
span() { awk -v a="$1" -v b="$2" 'BEGIN { printf "%.1f", b - a }'; }
count() { local n; n=$(grep -c "$2" "$1/events.log" 2>/dev/null); echo "${n:-0}"; }
mb() { du -sm "$1" 2>/dev/null | cut -f1; }

# build <name> <checkout> <cache folder> <peers or ->
build() {
  local name=$1 checkout=$2 cache=$3 peers=$4 t0 t1 code h0 m0 hp0 e0
  local wrap=yes; [ "$cache" = - ] && wrap=no
  h0=$(count "$cache" "${T}hit${T}"); m0=$(count "$cache" "${T}miss${T}"); e0=$(count "$cache" "${T}error${T}")
  t0=$(now)
  if [ "$wrap" = yes ]; then
    local extra=()
    [ "$peers" != - ] && extra=(AZCI_CACHE_PEERS="$peers" AZCI_CACHE_STRICT=1)
    (cd "$checkout" && env CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$W/target-$name" RUSTC_WRAPPER="$AZCI" AZCI_RUSTC_CACHE=1 AZCI_CACHE_DIR="$cache" "${extra[@]}" \
      cargo build --profile dev -p azul-layout > "$OUT/ssh-$name.log" 2>&1)
  else
    (cd "$checkout" && env CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$W/target-$name" cargo build --profile dev -p azul-layout > "$OUT/ssh-$name.log" 2>&1)
  fi
  code=$?
  t1=$(now)
  if [ "$wrap" = yes ]; then
    local local_hits peer_hits
    local_hits=$(tail -n +1 "$cache/events.log" | grep -c "${T}hit${T}.*from local")
    peer_hits=$(tail -n +1 "$cache/events.log" | grep -c "${T}hit${T}.*from node")
    echo "SSH $name exit=$code seconds=$(span "$t0" "$t1") hits=$(( $(count "$cache" "${T}hit${T}") - h0 )) misses=$(( $(count "$cache" "${T}miss${T}") - m0 )) errors=$(( $(count "$cache" "${T}error${T}") - e0 )) hits_local_total=$local_hits hits_peer_total=$peer_hits own_cache_mb=$(mb "$cache") a_mb=$(mb "$CA") b_mb=$(mb "$CB") c_mb=$(mb "$CC")"
  else
    echo "SSH $name exit=$code seconds=$(span "$t0" "$t1") rlibs=$(find "$W/target-$name" -name '*.rlib' | wc -l)"
  fi
}

build P  "$W/checkout-a" -      -
build L0 "$W/checkout-a" "$CL"  -
build A1 "$W/checkout-a" "$CA"  b
build B1 "$W/checkout-b" "$CB"  -
build C1 "$W/checkout-c" "$CC"  a
build C2 "$W/checkout-d" "$CC"  a
build A2 "$W/checkout-d" "$CA"  -

# the rlibs of the hits are the rlibs of the build that made them
equal=0; total=0
for f in $(cd "$W/target-A1" && find . -name '*.rlib' | sort); do
  total=$((total + 1))
  [ -f "$W/target-C1/$f" ] && cmp -s "$W/target-A1/$f" "$W/target-C1/$f" && equal=$((equal + 1))
done
echo "SSH rlibs of A1 and of C1 (pulled from a, another path): $equal of $total equal"
equal=0; total=0
for f in $(cd "$W/target-A1" && find . -name '*.rlib' | sort); do
  total=$((total + 1))
  [ -f "$W/target-B1/$f" ] && cmp -s "$W/target-A1/$f" "$W/target-B1/$f" && equal=$((equal + 1))
done
echo "SSH rlibs of A1 and of B1 (pushed to b, another path): $equal of $total equal"
for pair in "a:$CA" "b:$CB" "c:$CC"; do
  "$AZCI" cache stats --dir "${pair#*:}" 2>&1 | head -6 | sed "s/^/SSH stats ${pair%%:*}: /"
done
for f in "$CA" "$CB" "$CC" "$CL"; do cp "$f/events.log" "$OUT/ssh-events-$(basename "$f").log" 2>/dev/null; done
true
