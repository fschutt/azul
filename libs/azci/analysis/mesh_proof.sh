#!/usr/bin/env bash
# The proof of the feature `mesh` on a CI runner: the tests (units and the loopback test with two iroh endpoints in one
# process), the headless program for the owner's machines, and the program against itself (two real processes, a join that a
# person accepts, `mesh ls`). Runners only. Every number it prints is measured on the runner that printed it.
#   bash libs/azci/analysis/mesh_proof.sh linux|mac
# One MESHPROOF line for each step; the output is in target/out/mesh, the program for the owner's machine in target/out/bin.
# What it cannot prove: mDNS between two machines (one runner, one network namespace). The smoke dials by address.
set -u
MODE=${1:-linux}
OUT=target/out/mesh
BIN=target/out/bin
W="${RUNNER_TEMP:-$PWD/target}/azci-mesh-proof"
mkdir -p "$OUT" "$BIN" "$W"
now() { date +%s; }
cap() { local seconds=$1; shift; if command -v timeout >/dev/null 2>&1; then timeout "$seconds" "$@"; else "$@"; fi; }
note() { echo "MESHPROOF $*"; }
note "machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, $(rustc --version)"
export CARGO_TERM_COLOR=never
# the file that is handed out: no debug information, no symbols
export CARGO_PROFILE_RELEASE_DEBUG=false
export CARGO_PROFILE_RELEASE_STRIP=symbols
# the commit the files say about themselves; without it they say +gunknown, which `azci update` never takes as the same build
export AZCI_COMMIT="${AZCI_COMMIT:-$(git rev-parse HEAD)}"
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features"
FEATURES=metrics-db,mesh

# the tests: the mesh (units and the loopback test) and, beside them, what the setting of the disk maximum touched
s=$(now)
cargo test --profile $PROFILE $COMMON --features test-hooks,$FEATURES --locked --no-fail-fast -- mesh:: cache:: > "$OUT/test-mesh.txt" 2>&1
code=$?
e=$(now)
passed=$(grep -h '^test result:' "$OUT/test-mesh.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
note "tests (features test-hooks,$FEATURES) exit $code seconds $((e - s)): $passed; warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/test-mesh.txt")"
note "mesh tests ok: $(grep -c '^test mesh::.* ok$' "$OUT/test-mesh.txt"), failed: $(grep -c '^test mesh::.* FAILED$' "$OUT/test-mesh.txt")"
grep -h -e '^test .* FAILED$' -e '^error\[' -e '^error: could not compile' -A6 "$OUT/test-mesh.txt" | head -80 | sed 's/^/MESHPROOF fail: /'
grep -h '^test mesh::net::loopback_tests' "$OUT/test-mesh.txt" | sed 's/^/MESHPROOF loopback: /'

# the program: static for a Linux PC (musl), plain for the Mac
if [ "$MODE" = linux ]; then
  sudo apt-get install -y -qq musl-tools > "$OUT/apt-musl.txt" 2>&1
  rustup target add x86_64-unknown-linux-musl > "$OUT/rustup-musl.txt" 2>&1
  s=$(now)
  CC_x86_64_unknown_linux_musl=musl-gcc cargo build --profile azci-node -p azlin-azci --no-default-features --features $FEATURES --locked --target x86_64-unknown-linux-musl > "$OUT/build-musl.txt" 2>&1
  code=$?
  e=$(now)
  note "build musl exit $code seconds $((e - s)) warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/build-musl.txt")"
  if [ "$code" = 0 ]; then
    cp target/x86_64-unknown-linux-musl/azci-node/azci "$W/azci"
    TARGET_NAME=azci-x86_64-unknown-linux-musl
  else
    # the fallback the brief allows: a glibc build, said plainly
    s=$(now)
    cargo build --profile azci-node -p azlin-azci --no-default-features --features $FEATURES --locked > "$OUT/build-glibc.txt" 2>&1
    code=$?
    e=$(now)
    note "build glibc (the musl build did not link) exit $code seconds $((e - s))"
    [ "$code" = 0 ] && cp target/azci-node/azci "$W/azci"
    TARGET_NAME=azci-x86_64-unknown-linux-gnu
  fi
else
  s=$(now)
  cargo build --profile azci-node -p azlin-azci --no-default-features --features $FEATURES --locked > "$OUT/build-mac.txt" 2>&1
  code=$?
  e=$(now)
  note "build mac exit $code seconds $((e - s)) warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/build-mac.txt")"
  [ "$code" = 0 ] && cp target/azci-node/azci "$W/azci"
  TARGET_NAME=azci-aarch64-apple-darwin
fi
if [ "$code" != 0 ]; then
  grep -h -e '^error' -A8 "$OUT"/build-*.txt | head -120 | sed 's/^/MESHPROOF build error: /'
  note "no binary"
  exit 1
fi
cp "$W/azci" "$BIN/$TARGET_NAME"
file "$W/azci" | sed 's/^/MESHPROOF file: /'
if [ "$MODE" = linux ]; then note "ldd: $(ldd "$W/azci" 2>&1 | head -1)"; fi
note "binary $TARGET_NAME $(wc -c < "$W/azci") bytes sha384 $(openssl dgst -sha384 "$W/azci" | awk '{print $NF}')"
"$W/azci" help > "$OUT/help.txt" 2>&1
note "help has the mesh words: $(grep -c -e 'azci join' -e 'azci node accept' -e 'azci mesh serve' "$OUT/help.txt") of 3"

# the program against itself: a box that serves and founds a mesh, a machine that asks to join, a person who accepts
SM="$W/smoke"
mkdir -p "$SM/box-mesh" "$SM/mac-mesh" "$SM/box-azci" "$SM/mac-azci"
mkfifo "$SM/box-in"
sleep 900 > "$SM/box-in" &
HOLD=$!
box() { AZCI_MESH_HOME="$SM/box-mesh" AZCI_HOME="$SM/box-azci" "$W/azci" "$@"; }
mac() { AZCI_MESH_HOME="$SM/mac-mesh" AZCI_HOME="$SM/mac-azci" "$W/azci" "$@"; }
AZCI_MESH_HOME="$SM/box-mesh" AZCI_HOME="$SM/box-azci" "$W/azci" mesh serve --name box < "$SM/box-in" > "$SM/box.log" 2>&1 &
SERVE=$!
for _ in $(seq 1 60); do grep -q 'is serving' "$SM/box.log" 2>/dev/null && break; sleep 0.5; done
ID=$(sed -n 's/^  id \([0-9a-f]*\), port \([0-9]*\),.*/\1/p' "$SM/box.log" | head -1)
PORT=$(sed -n 's/^  id \([0-9a-f]*\), port \([0-9]*\),.*/\2/p' "$SM/box.log" | head -1)
note "smoke: box serving: id ${ID:0:12} port $PORT; founded: $(grep -c 'founded a new mesh' "$SM/box.log")"
mac join --name mac --box "$ID" --at "127.0.0.1:$PORT" > "$SM/mac.log" 2>&1 &
JOIN=$!
for _ in $(seq 1 60); do box node requests 2>/dev/null | grep -q 'wants to join' && break; sleep 0.5; done
box node requests > "$SM/requests.txt" 2>&1
note "smoke: node requests: $(head -1 "$SM/requests.txt"); last line: $(tail -1 "$SM/requests.txt" | cut -c1-60)"
note "smoke: the joiner shows: $(grep -e 'code:' -e 'fingerprint:' "$SM/mac.log" | tr -s ' ' | tr '\n' ' ')"
note "smoke: node requests --json: $(box node requests --json | head -c 300)"
sleep 2
note "smoke: not accepted by itself: joined so far $(grep -c '^Joined' "$SM/mac.log")"
# the code is the 6 digits that the joiner shows
CODE_MAC=$(sed -n 's/^ *code: *//p' "$SM/mac.log" | head -1 | tr -d ' ')
box node accept mac "$CODE_MAC" > "$SM/accept.txt" 2>&1
note "smoke: node accept exit $?: $(head -1 "$SM/accept.txt"); last line: $(tail -1 "$SM/accept.txt")"
for _ in $(seq 1 40); do grep -q '^Joined' "$SM/mac.log" 2>/dev/null && break; sleep 0.5; done
note "smoke: join: $(grep '^Joined' "$SM/mac.log" | head -1)"
cap 60 "$W/azci" help > /dev/null 2>&1
cap 90 env AZCI_MESH_HOME="$SM/mac-mesh" AZCI_HOME="$SM/mac-azci" "$W/azci" mesh ls > "$SM/ls.txt" 2>&1
note "smoke: mesh ls exit $?: $(tr '\n' '|' < "$SM/ls.txt" | head -c 600)"
mac mesh status > "$SM/status.txt" 2>&1
note "smoke: mesh status: $(grep -e '^mesh:' "$SM/status.txt")"
mac mesh set disk-max 20G > "$SM/set.txt" 2>&1
note "smoke: set disk-max 20G: $(head -1 "$SM/set.txt"); status says: $(mac mesh status 2>&1 | grep '^disk maximum')"
note "smoke: AZCI_CACHE_MAX_MB wins: $(AZCI_CACHE_MAX_MB=1000 AZCI_MESH_HOME="$SM/mac-mesh" AZCI_HOME="$SM/mac-azci" "$W/azci" mesh status 2>&1 | grep '^disk maximum')"

# the words a program reads (--json, version 1) and the one verb set: list, remove, install --ssh. A line that is not JSON, or has a
# wrong key, prints WRONG.
jchk() {
  local label=$1 expr=$2 line
  line=$(tail -1)
  python3 -I -c 'import json,sys; d=json.loads(sys.argv[1]); print("ok" if eval(sys.argv[2]) else "WRONG " + sys.argv[1][:300])' "$line" "$expr" 2>&1 | tail -1 | sed "s/^/MESHPROOF json $label: /"
}
mac mesh ls --json 2>&1 | jchk "mesh ls" 'd["v"]==1 and len(d["machines"])==2 and d["mesh"]["founder"]=="box" and d["machines"][1]["online"] is True'
mac mesh status --json 2>&1 | jchk "mesh status" 'd["v"]==1 and d["mesh"]["members"]==2 and d["mesh"]["role"]=="member" and d["disk_max_mb"]==20480 and d["disk_max_source"]'
mac mesh set disk-max 21G --json 2>&1 | jchk "mesh set" 'd["ok"] is True and d["key"]=="disk-max" and d["mb"]==21504'
mac mesh set disk-max nonsense --json 2>&1 | jchk "mesh set error" 'd["ok"] is False and d["v"]==1 and d["error"]'
box node requests --json 2>&1 | jchk "requests (none open)" 'd["v"]==1 and d["requests"]==[]'
mac list --json 2>&1 | jchk "list (mesh only)" 'd["v"]==1 and len(d["machines"])==2 and d["mesh"]["founder"]=="box" and d["mesh_error"] is None'
# a second machine joins with --json: the waiting lines on stderr, one line of JSON on stdout
mkdir -p "$SM/ann-mesh" "$SM/ann-azci"
ann() { AZCI_MESH_HOME="$SM/ann-mesh" AZCI_HOME="$SM/ann-azci" "$W/azci" "$@"; }
ann join --json --name ann --box "$ID" --at "127.0.0.1:$PORT" > "$SM/ann.out" 2> "$SM/ann.err" &
ANN=$!
for _ in $(seq 1 60); do box node requests 2>/dev/null | grep -q 'ann' && break; sleep 0.5; done
for _ in $(seq 1 40); do grep -q 'code:' "$SM/ann.err" 2>/dev/null && break; sleep 0.5; done
CODE_ANN=$(sed -n 's/^ *code: *//p' "$SM/ann.err" | head -1 | tr -d ' ')
box node accept ann "$CODE_ANN" --json 2>&1 | jchk "accept" 'd["v"]==1 and d["ok"] is True and d["decision"]=="accept"'
for _ in $(seq 1 40); do [ -s "$SM/ann.out" ] && break; sleep 0.5; done
jchk "join" 'd["v"]==1 and d["ok"] is True and d["name"]=="ann" and d["founder"]=="box" and len(d["members"])==3' < "$SM/ann.out"
note "smoke: join --json stdout lines: $(wc -l < "$SM/ann.out" | tr -d ' '), stderr says: $(head -2 "$SM/ann.err" | tr '\n' '|' | cut -c1-120)"
box node refuse nobody --json 2>&1 | jchk "refuse unknown" 'd["v"]==1 and d["ok"] is False'
# an ssh machine next to the mesh: a node file as `install --ssh` writes it (no ssh here), listed and removed
mkdir -p "$SM/mac-azci/nodes"
printf 'login=me@127.0.0.1\nport=22\nkey=/dev/null\n' > "$SM/mac-azci/nodes/vm"
mac list --json 2>&1 | jchk "list (ssh and mesh)" 'd["v"]==1 and [m["kind"] for m in d["machines"]].count("ssh")==1 and [m["kind"] for m in d["machines"]].count("mesh")>=2'
note "smoke: list: $(mac list 2>&1 | cut -c1-80 | tr '\n' '|')"
note "smoke: node ls says: $(mac node ls 2>&1 | tr '\n' '|' | cut -c1-120)"
mac remove vm --json 2>&1 | jchk "remove ssh" 'd["ok"] is True and d["kind"]=="ssh" and d["removed"]=="vm"'
mac remove vm --json 2>&1 | jchk "remove twice" 'd["ok"] is False'
mac install --ssh --json 2>&1 | jchk "install without target" 'd["ok"] is False'
mac install --ssh nobody@127.0.0.1 --key "$SM/no-such-key" --json 2>/dev/null | jchk "install without key" 'd["ok"] is False and "key" in d["error"]'
mac install --json 2>&1 | head -1 | sed 's/^/MESHPROOF install without --ssh (the old install): /' | cut -c1-160
mac run --server vm -- true 2>&1 | head -1 | sed 's/^/MESHPROOF --server is read as --node: /' | cut -c1-160
# a signed release: the founder signs the real file as 0.2.1 (it says 0.2.0 itself); a member sees that it is behind, takes the file
# over the mesh, and the check after the transfer (the file must say the version of the record) refuses the swap. The swap that
# succeeds is proven by the unit tests with scripts that say the right version.
note "smoke: --version says: $("$W/azci" --version 2>&1)"
box update --publish "$W/azci" --version 0.2.1 --json 2>&1 | jchk "update publish" 'd["v"]==1 and d["ok"] is True and d["published"]["version"]=="0.2.1" and d["published"]["size"]>1000000'
box update --publish "$W/azci" --version 0.0.9 --json 2>&1 | jchk "update publish older" 'd["ok"] is False and "older" in d["error"]'
mac update --publish "$W/azci" --version 0.1.2 --json 2>&1 | jchk "update publish by a member" 'd["ok"] is False and "founder" in d["error"]'
mac update --json 2>&1 | jchk "update state" 'd["v"]==1 and [m for m in d["machines"] if m["name"]=="mac"][0]["state"]=="behind" and [m for m in d["machines"] if m["name"]=="mac"][0]["latest"]=="0.2.1"'
note "smoke: update says: $(mac update 2>&1 | cut -c1-110 | tr '\n' '|')"
mac update --apply --json 2>&1 | jchk "update apply refused after the transfer" 'd["ok"] is False and "nothing was changed" in d["error"]'
note "smoke: after the refused update: $("$W/azci" --version 2>&1); files beside it: $(ls "$W" | grep -c -e 'azci.new' -e 'azci.prev')"
mac update --rollback --json 2>&1 | jchk "update rollback without a previous file" 'd["ok"] is False'
note "smoke: install claude still prints the skill: $(mac install claude 2>&1 | head -c 40 | tr '\n' ' ')"
AZCI_MESH_HOME="$SM/box-mesh" AZCI_HOME="$SM/box-azci" cap 180 "$W/azci" remove ann --json 2>&1 | jchk "remove mesh member" 'd["ok"] is True and d["kind"]=="mesh" and d["removed"]=="ann" and d["epoch"]>=3'
ann mesh forget --json 2>&1 | jchk "forget" 'd["v"]==1 and d["ok"] is True and d["forgot"] is True'
note "smoke: help has the update words: $(grep -c -e 'azci update' "$OUT/help.txt") lines"
note "smoke: help has the verbs: $(grep -c -e 'azci install --ssh' -e 'azci list' -e 'azci remove NAME' "$OUT/help.txt") of 3"
echo quit > "$SM/box-in"
sleep 1
kill "$SERVE" "$HOLD" "$JOIN" "$ANN" 2>/dev/null
cp "$SM"/*.log "$SM"/*.txt "$OUT/" 2>/dev/null

# the second server file, for an arm64 Linux machine: cross built with the gnu cross compiler as linker and as C compiler of
# the two crates with C code (ring, zstd-sys). Built only: nothing here runs it (not run on arm64). A failure is said and does not
# fail the run: the file of the owner's PC (x86-64) is the one that counts.
if [ "$MODE" = linux ] && [ "${MESH_AARCH64:-1}" = 1 ]; then
  df -h . | tail -1 | sed 's/^/MESHPROOF disk before the arm64 build: /'
  sudo apt-get install -y -qq gcc-aarch64-linux-gnu > "$OUT/apt-aarch64.txt" 2>&1
  rustup target add aarch64-unknown-linux-musl > "$OUT/rustup-aarch64.txt" 2>&1
  s=$(now)
  CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=aarch64-linux-gnu-gcc CC_aarch64_unknown_linux_musl=aarch64-linux-gnu-gcc \
    CFLAGS_aarch64_unknown_linux_musl="-U_FORTIFY_SOURCE -fno-stack-protector" \
    cargo build --profile azci-node -p azlin-azci --no-default-features --features $FEATURES --locked --target aarch64-unknown-linux-musl > "$OUT/build-musl-aarch64.txt" 2>&1
  code=$?
  e=$(now)
  note "build musl aarch64 exit $code seconds $((e - s))"
  if [ "$code" = 0 ]; then
    cp target/aarch64-unknown-linux-musl/azci-node/azci "$BIN/azci-aarch64-unknown-linux-musl"
    file "$BIN/azci-aarch64-unknown-linux-musl" | sed 's/^/MESHPROOF file: /'
    note "binary azci-aarch64-unknown-linux-musl $(wc -c < "$BIN/azci-aarch64-unknown-linux-musl") bytes sha384 $(openssl dgst -sha384 "$BIN/azci-aarch64-unknown-linux-musl" | awk '{print $NF}') (built, not run on arm64)"
  else
    grep -h -e '^error' -A8 "$OUT/build-musl-aarch64.txt" | head -60 | sed 's/^/MESHPROOF aarch64 build error: /'
  fi
fi
# the window build with the feature `mesh` (the panel of requests to join, the notification): compiled with its tests, not run. It
# builds the dll, so the run that asks for it (MESH_WINDOW=1) is dispatched with --codegen.
if [ "${MESH_WINDOW:-0}" = 1 ]; then
  s=$(now)
  cargo check --profile $PROFILE -p azlin-azci --features test-hooks,mesh --locked --tests > "$OUT/check-window.txt" 2>&1
  code=$?
  e=$(now)
  note "window build (default features and mesh) cargo check --tests exit $code seconds $((e - s)) warnings in libs/azci/src: $(grep -c -e '--> libs/azci/src/' "$OUT/check-window.txt")"
  grep -h -e '^error' -A8 "$OUT/check-window.txt" | head -100 | sed 's/^/MESHPROOF window error: /'
fi
note "done"
