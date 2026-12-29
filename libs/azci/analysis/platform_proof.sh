#!/usr/bin/env bash
# What AzCI does on another system or processor than the x86-64 Linux of the other proofs, on one CI runner. Runners only. Every number
# and line it prints is measured on the runner that printed it; each line starts with PLATPROOF.
#   bash libs/azci/analysis/platform_proof.sh <headless|window>
# headless: the program without a window (what a node is): the build, every test of the crate, the version and the report of the machine, the
#           first job with its Wasmer, the end-to-end smoke of jobs in a guest (smoke.sh), one job of a workflow natively and one in a guest
#           (job_smoke.sh), the regress cases (regress_run.sh, Linux and macOS arm64), a Mac as a node of its own sshd on the loopback (macOS
#           only), the checks of demo_apps.py. On Windows only what has no
#           Wasmer: the build, the tests and the static commands.
# window:   the program with its window (azul linked in) and the mesh: the build, and the version.
# Both phases put the file they built into azci-out/bin (azci-<triple> for the headless one, azci-window-<triple> for the window one),
# with its version, size and sha384 printed; both are built with the feature mesh, so a Mac that runs one is a member of the mesh.
# The output of each step is in azci-out/platform. The proof goes on after a step that failed, and ends with 1 then.
set -u
test -n "${CI:-}" || { echo "for CI runners only: it lets a key of its own in by ssh"; exit 1; }
PHASE=${1:-headless}
HERE="$PWD"
OUT="$HERE/azci-out/platform"
mkdir -p "$OUT"
note() { echo "PLATPROOF $*"; }
bad=0
ended() { # ended <what> <its exit code> [<more>]
  note "$1 exit $2${3:+ $3}"
  [ "$2" = 0 ] || bad=1
}
now() { date +%s; }
cap() { local seconds=$1; shift; if command -v timeout >/dev/null 2>&1; then timeout "$seconds" "$@"; else "$@"; fi; }
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
KIND=$(uname -s)
EXE=azci
case "$KIND" in MINGW* | MSYS* | CYGWIN*) KIND=Windows; EXE=azci.exe ;; esac
HEAD_SHA=$(git -C "$HERE" rev-parse HEAD)
note "machine $(uname -sm) $KIND $(getconf _NPROCESSORS_ONLN 2>/dev/null || echo '?') cpus, $(rustc --version), commit $HEAD_SHA, phase $PHASE"

TRIPLE=$(rustc -vV | sed -n 's/^host: //p')
BIN="$HERE/azci-out/bin"
sha384() { if command -v sha384sum >/dev/null 2>&1; then sha384sum "$1" | awk '{print $1}'; else shasum -a 384 "$1" | awk '{print $1}'; fi; }
publish() { # publish <file name of the build> <name of the file to keep>: copied to azci-out/bin, with its version, size and sha384
  local from="$HERE/target/$PROFILE/$EXE" name=$1
  [ "$KIND" = Windows ] && name="$name.exe"
  mkdir -p "$BIN"
  cp "$from" "$BIN/$name"
  note "file $name: version $(cap 30 "$BIN/$name" --version 2>&1 | head -n 1), size $(wc -c < "$BIN/$name" | tr -d ' ') bytes, sha384 $(sha384 "$BIN/$name")"
}

build() { # build <name> <cargo args...>
  local name=$1 s code
  shift
  s=$(now)
  AZCI_COMMIT="$HEAD_SHA" cargo build --profile $PROFILE "$@" > "$OUT/build-$name.txt" 2>&1
  code=$?
  note "build $name exit $code seconds $(( $(now) - s )) errors $(grep -cE '^error(\[|: could not compile)' "$OUT/build-$name.txt") warnings in libs/azci/src $(grep -c -e '--> libs/azci/src/' "$OUT/build-$name.txt")"
  [ "$code" = 0 ] || { grep -E '^error' -A12 "$OUT/build-$name.txt" | head -n 80; return 1; }
}

if [ "$PHASE" = window ]; then
  build window -p azlin-azci --features mesh || exit 1
  publish "azci-window-$TRIPLE"
  exit 0
fi

build headless -p azlin-azci --no-default-features --features metrics-db,mesh || exit 1
publish "azci-$TRIPLE"
AZCI="$HERE/target/$PROFILE/$EXE"
note "version: $("$AZCI" --version 2>&1 | head -n 1)"
"$AZCI" __facts > "$OUT/facts.txt" 2>&1
note "facts: $(tr '\n' ' ' < "$OUT/facts.txt" | cut -c1-300)"

s=$(now)
cargo test --profile $PROFILE -p azlin-azci --no-default-features --features metrics-db,mesh,test-hooks --no-fail-fast > "$OUT/test.txt" 2>&1
code=$?
passed=$(grep -h '^test result:' "$OUT/test.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
ended tests "$code" "seconds $(( $(now) - s )): $passed; compile errors $(grep -cE '^error(\[|: could not compile)' "$OUT/test.txt")"
grep -E '^test .* FAILED$' "$OUT/test.txt" | head -n 40 | sed 's/^/PLATPROOF /'
grep -E '^error' -A12 "$OUT/test.txt" | head -n 60

# commands that need no engine
for command in "inventory libs/azci/testdata/rust.yml.master" "check libs/azci/testdata/rust.yml.master" "plan -- cargo test" "help"; do
  name=$(echo "$command" | tr ' /' '__' | cut -c1-40)
  # shellcheck disable=SC2086
  cap 120 "$AZCI" $command > "$OUT/cmd-$name.txt" 2>&1
  note "azci $command: exit $? ($(wc -l < "$OUT/cmd-$name.txt" | tr -d ' ') lines)"
done

if [ "$KIND" = Windows ]; then
  note "no Wasmer for Windows in the store of AzCI: the steps that need it did not run"
  exit "$bad"
fi

# Wasmer: the first job of this azci brings the one it pins for this system from the tool store, or says that there is none
W="${RUNNER_TEMP:-$HOME}/azci-platform"
mkdir -p "$W/first"
export AZCI_HOME="$W/home" AZLIN_CI_RUNS="$W/runs"
s=$(now)
( cd "$W/first" && git init -q && echo first > input.txt && git add input.txt && AZCI_ENGINE=binary cap 600 "$AZCI" run --attach -- true ) > "$OUT/first-job.txt" 2>&1
code=$?
ended "first job" "$code" "seconds $(( $(now) - s )): $(tail -n 3 "$OUT/first-job.txt" | tr '\n' ' ' | cut -c1-300)"
if [ "$code" != 0 ]; then
  note "no job runs here: the steps that need one did not run"
else
  cap 1500 bash libs/azci/smoke.sh "$AZCI" > "$OUT/smoke.txt" 2>&1
  ended smoke.sh $? "($(grep -c '^==' "$OUT/smoke.txt") sections); last lines: $(tail -n 3 "$OUT/smoke.txt" | tr '\n' ' ' | cut -c1-300)"
  cap 1500 bash libs/azci/analysis/job_smoke.sh "$AZCI" > "$OUT/job-smoke.txt" 2>&1
  ended job_smoke.sh $?
  grep '^SMOKE' "$OUT/job-smoke.txt" | head -n 12 | sed 's/^/PLATPROOF /'
  cap 2400 bash libs/azci/analysis/regress_run.sh "$AZCI" > "$OUT/regress.txt" 2>&1
  ended regress_run.sh $?
  grep -E '^RG (first job exit|run exit|json exit|wasmer|no wasmer)' "$OUT/regress.txt" | sed 's/^/PLATPROOF /'
  grep -E '^RG run: ' "$OUT/regress.txt" | tail -n 8 | sed 's/^/PLATPROOF /'
  # a Mac as a node: an sshd of this runner on the loopback, the program of this build on it (the runner is thrown away after the run)
  if [ "$KIND" = Darwin ]; then
    # the node takes a program with the record that the release key signed: this Mac block runs a build with the public half of a test
    # key made for this run, and the program it sends gets the record of that key
    bash libs/azci/release-record.sh key "$W/release-key" > "$OUT/mac-release-key.txt" 2>&1 || { note "test release key failed"; cat "$OUT/mac-release-key.txt"; exit 1; }
    ( export AZCI_RELEASE_PUBLIC_KEY="$(cat "$W/release-key/release.pub")"; build headless-key -p azlin-azci --no-default-features --features metrics-db,mesh ) || exit 1
    AZCIK="$W/azci-key"
    cp "$HERE/target/$PROFILE/$EXE" "$AZCIK"
    bash libs/azci/release-record.sh sign --key "$W/release-key" "$AZCIK" > "$OUT/mac-release-record.txt" 2>&1 || { note "record of the node program failed"; cat "$OUT/mac-release-record.txt"; exit 1; }
    mkdir -p ~/.ssh
    ssh-keygen -q -t ed25519 -N '' -f "$W/key"
    ssh-keygen -q -t ed25519 -N '' -f "$W/hostkey"
    cat "$W/key.pub" >> ~/.ssh/authorized_keys
    chmod go-w ~
    chmod 700 ~/.ssh
    chmod 600 ~/.ssh/authorized_keys
    printf '%s\n' "Port 2412" "ListenAddress 127.0.0.1" "HostKey $W/hostkey" "PidFile $W/sshd.pid" \
      "PasswordAuthentication no" "UsePAM no" "StrictModes no" > "$W/sshd_config"
    sudo -n /usr/sbin/sshd -f "$W/sshd_config" > "$OUT/mac-sshd.txt" 2>&1
    ended "sshd of the loopback" $?
    cap 900 "$AZCIK" node add "$(id -un)@127.0.0.1:2412" --key "$W/key" --name mac --binary "$AZCIK" > "$OUT/mac-node-add.txt" 2>&1
    ended "node add of a Mac" $? ": $(tail -n 3 "$OUT/mac-node-add.txt" | tr '\n' ' ' | cut -c1-400)"
    cap 300 "$AZCIK" run --node mac -- 'echo hello from a Mac node' > "$OUT/mac-run.txt" 2>&1
    ended "run --node mac" $? ": $(tail -n 3 "$OUT/mac-run.txt" | tr '\n' ' ' | cut -c1-300)"
    cap 120 "$AZCIK" node ls > "$OUT/mac-node-ls.txt" 2>&1
    ended "node ls" $? ": $(tr '\n' ' ' < "$OUT/mac-node-ls.txt" | sed 's/  */ /g' | cut -c1-300)"
    cap 300 "$AZCIK" node update mac --dry-run > "$OUT/mac-node-update.txt" 2>&1
    ended "node update --dry-run" $? ": $(tr '\n' ' ' < "$OUT/mac-node-update.txt" | sed 's/  */ /g' | cut -c1-300)"
  fi
fi

# the checks of the apps: a package of the workspace without a row in scripts/demo_apps.toml is an error of this script
cap 300 python3 scripts/demo_apps.py check > "$OUT/demo-apps.txt" 2>&1
ended "demo_apps.py check" $? ": $(tail -n 3 "$OUT/demo-apps.txt" | tr '\n' ' ' | cut -c1-300)"
# the source gate
s=$(now)
cap 1800 cargo test --profile $PROFILE -p azlin-srcgate --no-fail-fast > "$OUT/srcgate.txt" 2>&1
ended "srcgate tests" $? "seconds $(( $(now) - s )): $(grep -h '^test result:' "$OUT/srcgate.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')"
note "done"
exit "$bad"
