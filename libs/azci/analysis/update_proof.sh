#!/usr/bin/env bash
# The proof of `azci node update`, the warning of `azci run`, the build string with the commit and the forge code, on one CI runner. Runners only
# (it edits ~/.ssh and starts an sshd). Every number and line it prints is measured on the runner that printed it.
#   bash libs/azci/analysis/update_proof.sh
# One UPDPROOF line for each step; the output of each command is in azci-out/update.
# The node is an sshd of this runner on the loopback: a real ssh node on ONE Linux machine, not the network of the owner.
set -u
HERE="$PWD"
OUT="$HERE/azci-out/update"
W="${RUNNER_TEMP:-$HOME}/azci-update"
mkdir -p "$OUT" "$W/nomaster"
[ -e "$W/home" ] && { echo "UPDPROOF refuses: $W/home exists"; exit 1; }
note() { echo "UPDPROOF $*"; }
now() { date +%s; }
cap() { local seconds=$1; shift; if command -v timeout >/dev/null 2>&1; then timeout "$seconds" "$@"; else "$@"; fi; }
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features --features metrics-db"
HEAD_SHA=$(git -C "$HERE" rev-parse HEAD)
note "machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, $(rustc --version), commit $HEAD_SHA"

# the tests are compiled first: an error in the code of the tests shows after minutes, not after the whole run
s=$(now)
cargo test --profile $PROFILE $COMMON --no-run > "$OUT/test-build.txt" 2>&1
code=$?
note "tests compiled: exit $code seconds $(( $(now) - s )) errors: $(grep -cE '^error(\[|: could not compile)' "$OUT/test-build.txt")"
[ "$code" = 0 ] || { grep -E '^error' -A12 "$OUT/test-build.txt" | head -n 120; exit 1; }

# a program goes to a node with the record that the release key signed: both builds hold the public half of a test key made for this
# run, and the programs that the proof sends get the record of that key
KEY="$W/release-key-$$"
bash libs/azci/release-record.sh key "$KEY" > "$OUT/release-key.txt" 2>&1 || { note "test release key failed"; cat "$OUT/release-key.txt"; exit 1; }
export AZCI_RELEASE_PUBLIC_KEY="$(cat "$KEY/release.pub")"

# two builds: the commit of this checkout, and another one (a build that differs only in its commit)
build() { # build <name> <commit>
  local s code
  s=$(now)
  AZCI_COMMIT="$2" cargo build --profile $PROFILE $COMMON > "$OUT/build-$1.txt" 2>&1
  code=$?
  note "build $1 (AZCI_COMMIT=${2:0:12}) exit $code seconds $(( $(now) - s )) errors: $(grep -cE '^error(\[|: could not compile)' "$OUT/build-$1.txt")"
  [ "$code" = 0 ] || { tail -n 60 "$OUT/build-$1.txt"; return 1; }
  cp "target/$PROFILE/azci" "$W/azci-$1"
}
build a "$HEAD_SHA" || exit 1
build b aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa || exit 1
A="$W/azci-a"
B="$W/azci-b"
note "version of a: $("$A" --version)"
note "version of b: $("$B" --version)"
"$A" __facts > "$OUT/facts-a.txt"
note "facts of a: $(grep -E '^(azci|cpu|target|proto)=' "$OUT/facts-a.txt" | tr '\n' ' ')"
note "running jobs here (__running): $("$A" __running)"
note "sha384 a $(sha384sum "$A" | cut -c1-16), b $(sha384sum "$B" | cut -c1-16)"
bash libs/azci/release-record.sh sign --key "$KEY" "$A" "$B" > "$OUT/release-record.txt" 2>&1 || { note "records of a and b failed"; cat "$OUT/release-record.txt"; exit 1; }

echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs" AZCI_MASTER_URL="$W/nomaster"
REPO="$W/repo"
mkdir -p "$REPO"
(cd "$REPO" && git init -q && git config user.email sample@example.invalid && git config user.name sample && echo seed > seed.txt && git add -A && git commit -q -m seed)

block() { # block <name> <timeout seconds> <command...>: the output goes to a file, one line says how it ended
  local name=$1 limit=$2 code
  shift 2
  { echo "\$ $*"; (cd "$REPO" && cap "$limit" "$@") 2>&1; echo "exit $?"; } > "$OUT/$name.txt" 2>&1
  code=$(tail -n 1 "$OUT/$name.txt" | sed 's/^exit //')
  note "$name: exit $code"
  return 0
}
code_of() { tail -n 1 "$OUT/$1.txt" | sed 's/^exit //'; }
job_of() { grep -E '^[0-9]+$' "$OUT/$1.txt" | tail -n 1; } # the job number: the one line that is only digits (the warnings above it are not)

# the node: an sshd of this runner on the loopback, holding the build b
mkdir -p ~/.ssh
ssh-keygen -q -t ed25519 -N '' -f "$W/key"
cat "$W/key.pub" >> ~/.ssh/authorized_keys
chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
sudo -n systemctl start ssh
sudo -n /usr/sbin/sshd -p 2411
block node-add 900 "$A" node add "$(id -un)@127.0.0.1:2411" --key "$W/key" --name here --binary "$B"
NODE_BIN="$HOME/.local/bin/azci"
there() { ssh -i "$W/key" -p 2411 -o StrictHostKeyChecking=accept-new -o BatchMode=yes "$(id -un)@127.0.0.1" "$@"; }
digest_there() { there 'sha384sum "$HOME"/.local/bin/azci' 2>/dev/null | cut -c1-16; }
note "the node runs $(there '"$HOME"/.local/bin/azci --version' 2>&1)"
note "node program sha384 $(digest_there) (b is $(sha384sum "$B" | cut -c1-16))"

# the list before anything was read: the version is not read
block ls-before 60 "$A" node ls
note "node ls before: $(grep '^here' "$OUT/ls-before.txt" | sed 's/  */ /g')"

# the warning after the job number, on a terminal (script gives the command one)
block run-hint 300 script -qec "$A run --node here -- 'echo hello from the node'" "$OUT/typescript-hint.txt"
note "the line after the job number: $(grep -c 'The builds differ' "$OUT/typescript-hint.txt") line(s) say the builds differ"
grep -E 'AzCI: node|Update it' "$OUT/typescript-hint.txt" | sed 's/^/UPDPROOF   /' | tr -d '\r'
block ls-after 60 "$A" node ls
note "node ls after: $(grep '^here' "$OUT/ls-after.txt" | sed 's/  */ /g')"
# the second job in the hours: no line again
block run-again 300 script -qec "$A run --node here -- 'echo again'" "$OUT/typescript-again.txt"
note "the second job: $(grep -c 'The builds differ' "$OUT/typescript-again.txt") line(s) (once in 24 hours: 0)"
# off by variable
block run-off 300 script -qec "AZCI_UPDATE_HINT=off $A run --node here -- 'echo off'" "$OUT/typescript-off.txt"
note "with AZCI_UPDATE_HINT=off: $(grep -c 'AzCI: node' "$OUT/typescript-off.txt") line(s)"
# to a pipe: no line at all
block run-pipe 300 bash -c "$A run --node here -- 'echo pipe' 2>&1 | cat"
note "to a pipe: $(grep -c 'AzCI: node' "$OUT/run-pipe.txt") line(s)"

# ignore
block ignore 60 "$A" node ignore-version here
block ls-ignored 60 "$A" node ls
note "node ls after ignore-version: $(grep '^here' "$OUT/ls-ignored.txt" | sed 's/  */ /g')"
block ignore-clear 60 "$A" node ignore-version here --clear
block ignore-bad 60 "$A" node ignore-version here --for 0
note "ignore --for 0 exit $(code_of ignore-bad) (not 0)"

# a dry run changes nothing
block update-dry 300 "$A" node update here --binary "$A" --dry-run
note "dry run exit $(code_of update-dry); the program there is still $(digest_there)"

# a job that runs: refused, nothing sent
block long-job 120 "$A" run --node here -- 'while :; do :; done'
JOB=$(job_of long-job)
note "a job that does not end on the node: number $JOB; running there $(there '"$HOME"/.local/bin/azci __running')"
block update-busy 300 "$A" node update here --binary "$A"
note "update with a job running: exit $(code_of update-busy) (not 0); $(grep -c 'refused' "$OUT/update-busy.txt") refused line(s); the program there is still $(digest_there)"
block cancel 120 "$A" cancel "$JOB" --node here
sleep 3
note "after the cancel, running there: $(there '"$HOME"/.local/bin/azci __running')"

# a program that is not an AzCI: the smoke job fails and the old program comes back
cp /bin/true "$W/not-azci"
bash libs/azci/release-record.sh sign --key "$KEY" "$W/not-azci" > "$OUT/release-record-not-azci.txt" 2>&1
block update-bad 600 "$A" node update here --binary "$W/not-azci"
note "update with a program that is no AzCI: exit $(code_of update-bad) (not 0); the program there is $(digest_there) (b is $(sha384sum "$B" | cut -c1-16))"
# a script is no program of a node at all
printf '#!/bin/sh\nexit 0\nexit 0\n' > "$W/script"
block update-script 60 "$A" node update here --binary "$W/script"
note "update with a script: exit $(code_of update-script) (not 0); $(grep -c 'no ELF header' "$OUT/update-script.txt") line(s) say no ELF header"

# the real update: b becomes a
block update 600 "$A" node update here --binary "$A"
note "update exit $(code_of update); the node runs $(there '"$HOME"/.local/bin/azci --version' 2>&1), the program there is $(digest_there) (a is $(sha384sum "$A" | cut -c1-16))"
note "azci.prev holds the old program: $(there 'sha384sum "$HOME"/.local/bin/azci.prev' 2>/dev/null | cut -c1-16) (b is $(sha384sum "$B" | cut -c1-16)); azci.new left: $(there 'test -e "$HOME"/.local/bin/azci.new && echo yes || echo no')"
grep -E '^here:' "$OUT/update.txt" | sed 's/^/UPDPROOF   /'
block update-again 300 "$A" node update here --binary "$A"
note "update again exit $(code_of update-again): $(grep '^here:' "$OUT/update-again.txt")"
block ls-final 60 "$A" node ls
note "node ls at the end: $(grep '^here' "$OUT/ls-final.txt" | sed 's/  */ /g')"
block smoke-after 300 "$A" run --node here -- 'echo the new program runs a job'
SJOB=$(job_of smoke-after)
block smoke-wait 300 "$A" wait --node here "$SJOB"
block smoke-log 60 "$A" log --node here "$SJOB"
note "a job on the updated node: $(grep -c 'the new program runs a job' "$OUT/smoke-log.txt") line(s) of its log"
block all 300 "$A" node update --all --binary "$A" --dry-run
note "update --all --dry-run exit $(code_of all)"

# G21: why the lane model scaled nothing for the demos replay (run 48315972528): the plan of its jobs with and without the model, and what each job
# gave the model (compile_s: the seconds of its steps that compile Rust, null when no step of the job is a cargo command that compiles)
R=libs/azci/analysis/replay/48315972528
sha=$(python3 -I -c "import json,sys; print(json.load(open(sys.argv[1]))['sha'])" "$R/run.json" 2>/dev/null)
mkdir -p "$W/replay"
if [ -n "$sha" ] && git fetch -q --depth=1 origin "$sha" 2>/dev/null && git archive "$sha" .github | tar -x -C "$W/replay"; then
  python3 -I libs/azci/analysis/whatif_network.py "$R/account.toml" 4 "$W/own4.toml" 8 1000 1000 lockdown
  for mode in off lanes; do
    flags=""; [ "$mode" = lanes ] && flags="--lanes builtin"
    # shellcheck disable=SC2086
    "$A" plan "$W/replay/.github/workflows/rust.yml" --manifest libs/azci/testdata/tools.json.sample --costs "$R/costs.toml" \
      --network "fake:$W/own4.toml" --assume-runnable --json $flags > "$OUT/lanes-demos-$mode.json" 2> "$OUT/lanes-demos-$mode.err"
    note "G21 plan $mode: exit $? $(wc -c < "$OUT/lanes-demos-$mode.json") bytes of json"
  done
  "$A" plan "$W/replay/.github/workflows/rust.yml" --manifest libs/azci/testdata/tools.json.sample --costs "$R/costs.toml" \
    --network "fake:$W/own4.toml" --assume-runnable --lanes builtin > "$OUT/lanes-demos-text.txt" 2>&1
  grep '^lanes:' "$OUT/lanes-demos-text.txt" | cut -c1-330 | sed 's/^/UPDPROOF G21 /'
  python3 -I - "$OUT/lanes-demos-off.json" "$OUT/lanes-demos-lanes.json" <<'PY'
import json, sys
off, on = (json.load(open(f)) for f in sys.argv[1:3])
jobs = on["jobs"]
placed = [j for j in jobs if j["placed"]]
with_compile = [j for j in placed if j.get("compile_s") is not None]
print(f"UPDPROOF G21 jobs {len(jobs)}, placed {len(placed)}, with compile seconds {len(with_compile)}, makespan off {off['makespan_s']} s, with lanes {on['makespan_s']} s, summed off {off['summed_s']} s, with lanes {on['summed_s']} s")
by_name = {j["name"]: j for j in off["jobs"]}
changed = [j for j in placed if j["placed"]["run_s"] != (by_name[j["name"]]["placed"] or {}).get("run_s")]
print(f"UPDPROOF G21 jobs whose run seconds the model changed: {len(changed)}")
for j in placed[:40]:
    print(f"UPDPROOF G21   {j['name'][:46]:<46} seconds {j['seconds']:>5} compile_s {j.get('compile_s')} steps {len(j.get('steps', []))}")
PY
else
  note "G21: the commit $sha could not be fetched"
fi

# the plan of the real rust.yml as json (MODEL OUTPUT): the seconds the cost model gives the four jobs of the pipeline run, for G32
"$A" plan "$HERE/.github/workflows/rust.yml" --json > "$OUT/plan-rust.json" 2> "$OUT/plan-rust.err"
note "plan of rust.yml (model output): exit $?, $(wc -c < "$OUT/plan-rust.json") bytes"

# the code of the forge and of this change: every test of the crate (the rewritten test of the plan among them)
s=$(now)
cargo test --profile $PROFILE $COMMON --no-fail-fast > "$OUT/test.txt" 2>&1
code=$?
passed=$(grep -h '^test result:' "$OUT/test.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
note "tests exit $code seconds $(( $(now) - s )): $passed; compile errors $(grep -cE '^error(\[|: could not compile)' "$OUT/test.txt")"
# the feature lan: the announcement of the build over the network (lan.rs is built only with it)
s=$(now)
cargo test --profile $PROFILE -p azlin-azci --no-default-features --features metrics-db,lan lan --no-fail-fast > "$OUT/test-lan.txt" 2>&1
note "tests with the feature lan (names with lan): exit $? seconds $(( $(now) - s )): $(grep -h '^test result:' "$OUT/test-lan.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}'); compile errors $(grep -cE '^error(\[|: could not compile)' "$OUT/test-lan.txt")"
grep -E '^error' -A12 "$OUT/test-lan.txt" | head -n 60
for module in forge offload update plan node advise hook context_pack follow engine; do
  note "tests of $module: $(grep -c "^test $module::tests::.* ok$" "$OUT/test.txt") ok, $(grep -c "^test $module::tests::.* FAILED$" "$OUT/test.txt") failed"
done
grep -E "^test .* FAILED$" "$OUT/test.txt" | head -n 40 | sed 's/^/UPDPROOF /'
grep -E "^error" -A12 "$OUT/test.txt" | head -n 80
note "done"
