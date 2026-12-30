#!/usr/bin/env bash
# The tests of azproxy in the shared folder of a host (go-live/RULES.md, sections M and Q): test_shared.sh FULLSHA OUTFOLDER
# One run under the lock of the folder; the log is OUTFOLDER/test-SHA10.log, its last line TESTED ... green or RED.
set -uo pipefail
export LC_ALL=C   # `[0-9]` below is the ten digits only; in en_US.UTF-8 bash takes the digits of other writings too
SHA=${1:?full commit id}; OUT=${2:?folder for the log}
[[ $SHA =~ ^[0-9a-f]{40}$ ]] || { echo "not a full commit id"; exit 2; }
mkdir -p "$OUT"; echo $$ > "$OUT/test.pid"; exec > "$OUT/test-${SHA:0:10}.log" 2>&1
export PATH=$HOME/.cargo/bin:$PATH RUSTUP_TOOLCHAIN=1.100.1 RUSTUP_AUTO_INSTALL=0 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_TERM_COLOR=never
export CARGO_TARGET_DIR=$HOME/warm/azproxy/target RUST_TEST_THREADS=4 GIT_TERMINAL_PROMPT=0
free() { df --output=avail -BG "$HOME" | tail -1 | tr -dc 0-9; }
free_mb() { df --output=avail -BM "$HOME" | tail -1 | tr -dc 0-9; }
fits() { [ "$(pgrep -xc cargo)" -lt 4 ] && [ "$(free_mb)" -gt 10240 ]; }
for i in $(seq 180); do fits && break; [ "$i" = 1 ] && echo "waiting since $(date +%T): $(pgrep -xc cargo) cargo runs, $(free_mb) MB free"; sleep 60; done
fits || { echo "TESTED $SHA not run: $(pgrep -xc cargo) cargo runs, $(free_mb) MB free after three hours"; exit 1; }
exec 9> "$HOME/warm/azproxy.lock"; flock -w 5400 9 || { echo "TESTED $SHA not run: the folder is busy"; exit 1; }
case $(hostname) in azbuild-1*) LEAST=10 ;; *) LEAST=8 ;; esac # RULES V: vps1 keeps 10 GB, vps2 keeps 8
[ "$(free)" -ge "$LEAST" ] || { echo "TESTED $SHA not run: under $LEAST GB free"; exit 1; }
cd "$HOME/warm/azproxy/src" || exit 1
timeout 900 git fetch -q --depth 3 https://github.com/fschutt/azul "$SHA" < /dev/null && git checkout -q -f --detach "$SHA" || { echo "TESTED $SHA not run: fetch"; exit 1; }
bad=0
nice -n 19 cargo test --locked -j 3 -p azlin-azproxy --lib --no-fail-fast 9>&- < /dev/null || bad=1
# the program of the servers: without the commands of the owner's computer
nice -n 19 cargo test --locked -j 3 -p azlin-azproxy --lib --no-default-features --features server --no-fail-fast 9>&- < /dev/null || bad=1
echo "TESTED $SHA azproxy --lib, both kinds, $([ $bad = 0 ] && echo green || echo RED), $(date +%T), $(free) GB free"
exit $bad
