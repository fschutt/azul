#!/usr/bin/env bash
# Jobs of rust.yml that `AzCI check` calls ready, as scripts (`AzCI export`), on one CI runner, in three passes:
#   P  plain: each job script as GitHub runs it, a target folder of its own for each job (a fresh machine for each job)
#   W  the compile cache of AzCI on (RUSTC_WRAPPER=AzCI), empty cache; the jobs share it
#   H  the same jobs again with the cache of W, fresh target folders
# One E6 line for each job and pass: exit code, seconds, user and system CPU seconds, peak of the largest process (MB), cache
# hits and misses. A second part, `py`, runs the python steps of two jobs through AzCI in WASM on two ssh nodes of this runner
# with the numbers of the run on, and prints the report.
#   bash libs/azci/analysis/rust_yml_run.sh <role> <AzCI> <jobs, space separated> [py]
# With py, the nodes take the program with the record that the release key signed: AZCI_TEST_RELEASE_KEY names the folder of the test key of
# this run (`bash libs/azci/release-record.sh key DIR`), and <AzCI> was built with AZCI_RELEASE_PUBLIC_KEY="$(cat DIR/release.pub)".
# The role names the machine in the lines. Needs GNU time (/usr/bin/time), CI runners only.
set -u
ROLE=$1
AZCI=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
JOBS=$3
PY=${4:-}
if [ "$PY" = py ]; then
  test -f "${AZCI_TEST_RELEASE_KEY:-}/release.secret" || { echo "E6 refuses: AZCI_TEST_RELEASE_KEY names the folder of a test release key: bash libs/azci/release-record.sh key DIR"; exit 1; }
fi
FILE=.github/workflows/rust.yml
W="${RUNNER_TEMP:-$HOME}/azci-e6-$ROLE"
mkdir -p "$W" target/out
EX=azci-export
CACHE="$W/cache"
[ -e "$CACHE" ] && { echo "E6 refuses: $CACHE exists"; exit 1; }
mkdir -p "$CACHE"

args=()
for j in $JOBS; do args+=(--job "$j"); done
[ "$PY" = py ] && for j in docs_lock content_state_lint; do args+=(--job "$j"); done
"$AZCI" export "$FILE" --dir "$EX" "${args[@]}" || exit 1
git add -f "$EX" > /dev/null 2>&1

# setup that GitHub does in its own steps: the targets of the jobs and the crates
echo "E6 setup $(rustc --version) $(nproc) cpus $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //') $(free -m | awk '/Mem:/ {print $2}') MB"
rustup target add aarch64-unknown-none wasm32-unknown-unknown > "$W/setup.log" 2>&1
cargo fetch --locked >> "$W/setup.log" 2>&1
echo "E6 setup done: fetch exit=$?"

count() { local n; n=$(grep -c "	$1	" "$CACHE/events.log" 2>/dev/null); echo "${n:-0}"; }

# one <pass> <job> <wrapper yes|no>
one() {
  local pass=$1 job=$2 wrap=$3 t="$W/time-$pass-$job.txt" h0 m0 code
  h0=$(count hit); m0=$(count miss)
  if [ "$wrap" = yes ]; then
    env CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$W/target-$pass-$job" RUSTC_WRAPPER="$AZCI" AZCI_RUSTC_CACHE=1 AZCI_CACHE_DIR="$CACHE" \
      /usr/bin/time -v -o "$t" bash "$EX/$job.sh" > "$W/log-$pass-$job.txt" 2>&1
  else
    env CARGO_INCREMENTAL=0 CARGO_TARGET_DIR="$W/target-$pass-$job" \
      /usr/bin/time -v -o "$t" bash "$EX/$job.sh" > "$W/log-$pass-$job.txt" 2>&1
  fi
  code=$?
  awk -v role="$ROLE" -v pass="$pass" -v job="$job" -v code="$code" -v hits=$(( $(count hit) - h0 )) -v miss=$(( $(count miss) - m0 )) '
    /Elapsed \(wall clock\)/ { n = split($NF, p, ":"); s = 0; for (i = 1; i <= n; i++) s = s * 60 + p[i]; wall = s }
    /User time \(seconds\)/ { user = $NF }
    /System time \(seconds\)/ { sys = $NF }
    /Maximum resident set size/ { rss = $NF / 1024 }
    END { printf "E6 %s %s %s exit=%s wall=%.1f user=%.1f sys=%.1f peak_mb=%.0f hits=%d misses=%d\n", role, pass, job, code, wall, user, sys, rss, hits, miss }' "$t"
}

for pass in P W H; do
  wrap=yes; [ "$pass" = P ] && wrap=no
  start=$(date +%s.%N)
  for job in $JOBS; do one "$pass" "$job" "$wrap"; done
  echo "E6 $ROLE $pass total wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
done
echo "E6 cache $("$AZCI" cache stats --dir "$CACHE" 2>&1 | tr '\n' ' ' | cut -c1-400)"
grep "	skip	" "$CACHE/events.log" | cut -f5 | sed 's/^\(.\{60\}\).*/\1/' | sort | uniq -c | sort -rn | head -8 | sed 's/^/E6 skip /'
for job in $JOBS; do
  for pass in P; do
    tail -n 3 "$W/log-$pass-$job.txt" | sed "s/^/E6 tail $job: /" | cut -c1-200
  done
done

if [ "$PY" = py ]; then
  test -n "${CI:-}" || { echo "for CI runners only: it lets a key of its own in by ssh"; exit 1; }
  echo "E6 py: the python steps of two jobs, WASM, two ssh nodes of this runner"
  base="$W/py"
  mkdir -p "$base/nomaster" ~/.ssh
  echo '{"format":1,"tools":[],"tables":{}}' > "$base/nomaster/index.json"
  export AZCI_HOME="$base/home" AZLIN_CI_RUNS="$base/runs" AZCI_MASTER_URL="$base/nomaster"
  ssh-keygen -q -t ed25519 -N '' -f "$base/key"
  cat "$base/key.pub" >> ~/.ssh/authorized_keys
  chmod go-w ~; chmod 700 ~/.ssh; chmod 600 ~/.ssh/authorized_keys
  sudo systemctl start ssh
  sudo /usr/sbin/sshd -p 2222
  # a copy of the program gets the record of the test key; the nodes take the copy
  cp "$AZCI" "$base/azci-node"
  bash libs/azci/release-record.sh sign --key "$AZCI_TEST_RELEASE_KEY" "$base/azci-node" > "$base/release-record.txt" 2>&1 || { echo "E6 refuses: the record of the node program failed"; cat "$base/release-record.txt"; exit 1; }
  "$AZCI" node add "$(id -un)@127.0.0.1" --key "$base/key" --name one --binary "$base/azci-node" > "$base/node-one.log" 2>&1
  "$AZCI" node add "$(id -un)@127.0.0.1:2222" --key "$base/key" --name two --binary "$base/azci-node" > "$base/node-two.log" 2>&1
  tail -n 2 "$base/node-one.log" "$base/node-two.log" | sed 's/^/E6 py node: /'
  # steps of the jobs given as the fourth word of PYJOBS: one line for each python step script
  : > "$base/steps.txt"
  for f in $(ls "$EX" | grep -E '^(docs_lock|content_state_lint)\.[0-9]+\.sh$'); do
    echo "bash $EX/$f" >> "$base/steps.txt"
  done
  cp "$base/steps.txt" "$EX/py-steps.txt"
  git add -f "$EX" > /dev/null 2>&1
  wc -l < "$base/steps.txt" | sed 's/^/E6 py steps: /'
  # the same steps on this machine without AzCI, one after the other, as a runner of GitHub runs them
  for f in $(cut -d' ' -f2 "$base/steps.txt"); do
    /usr/bin/time -v -o "$base/n.txt" bash "$f" > "$base/n.out" 2>&1
    code=$?
    awk -v f="$f" -v code="$code" '
      /Elapsed \(wall clock\)/ { n = split($NF, p, ":"); s = 0; for (i = 1; i <= n; i++) s = s * 60 + p[i]; wall = s }
      /User time \(seconds\)/ { user = $NF }
      /Maximum resident set size/ { rss = $NF / 1024 }
      END { printf "E6 py native %s exit=%s wall=%.1f user=%.1f peak_mb=%.0f\n", f, code, wall, user, rss }' "$base/n.txt"
    [ "$code" != 0 ] && tail -n 2 "$base/n.out" | cut -c1-200 | sed "s|^|E6 py native $f: |"
  done
  git checkout -q -- . 2>/dev/null
  git add -f "$EX" > /dev/null 2>&1
  start=$(date +%s.%N)
  "$AZCI" split "$EX/py-steps.txt" --node all --use python/python --metrics-to here > "$base/split.log" 2>&1
  echo "E6 py split exit=$? wall=$(awk -v a="$start" -v b="$(date +%s.%N)" 'BEGIN { printf "%.1f", b - a }')"
  cut -c1-220 "$base/split.log" | tail -n 40 | sed 's/^/E6 py split: /'
  run=$(grep -o '^run [^:]*' "$base/split.log" | head -1 | awk '{print $2}')
  echo "E6 py run=$run"
  if [ -n "$run" ]; then
    "$AZCI" report "$run" --json > "$base/report.json" 2>&1
    for job in $(awk '$5 == "failed" { print $4 }' "$base/split.log"); do
      node=$(python3 -I -c "import json,sys; r=json.load(open(sys.argv[1])); print(next((s['node'] for s in r['steps'] if str(s['job'])==sys.argv[2]), ''))" "$base/report.json" "$job")
      echo "E6 py failed job $job on $node"
      "$AZCI" log --node "$node" "$job" -n 5 2>&1 | cut -c1-220 | sed "s|^|E6 py log $job: |"
    done
  fi
  [ -n "$run" ] && "$AZCI" report "$run" 2>&1 | cut -c1-220 | sed 's/^/E6 py report: /'
  [ -n "$run" ] && "$AZCI" report "$run" --json > target/out/py-report.json 2>&1
  cp "$base/split.log" target/out/py-split.log
fi
for f in "$W"/time-*.txt; do cp "$f" target/out/; done
cp "$W"/log-*.txt target/out/ 2>/dev/null
cp "$CACHE/events.log" target/out/events-$ROLE.log 2>/dev/null
cp -r "$EX" "target/out/export-$ROLE" 2>/dev/null
true
