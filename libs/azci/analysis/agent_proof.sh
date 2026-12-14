#!/usr/bin/env bash
# The proof of the agent tips (caller detection, the guard against polling, the short table and log, `azci mcp`, the hooks) on one
# CI runner. Every number and line it prints is measured on the runner that printed it; a state of a job here is a folder made by hand
# (the same files `azci run` makes), because the proof needs no engine.
#   bash libs/azci/analysis/agent_proof.sh
# One AGENTPROOF line for each step; the output of each command is in azci-out/agent.
set -u
HERE="$PWD"
OUT="$HERE/azci-out/agent"
W="${RUNNER_TEMP:-$HOME}/azci-agent"
mkdir -p "$OUT"
[ -e "$W/home" ] && { echo "AGENTPROOF refuses: $W/home exists"; exit 1; }
mkdir -p "$W"
say() { echo "AGENTPROOF $*"; }
now() { date +%s; }
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features --features metrics-db"
errors() { grep -cE '^error(\[|: could not compile)' "$1"; }
say "machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, $(rustc --version), commit $(git -C "$HERE" rev-parse HEAD)"

# the tests are compiled first: an error shows after minutes, not after the whole run
s=$(now)
cargo test --profile $PROFILE $COMMON --no-run > "$OUT/test-build.txt" 2>&1
code=$?
say "tests compiled: exit $code seconds $(( $(now) - s )) errors: $(errors "$OUT/test-build.txt")"
[ "$code" = 0 ] || { grep -E '^error' -A12 "$OUT/test-build.txt" | head -n 120; exit 1; }
s=$(now)
cargo build --profile $PROFILE $COMMON > "$OUT/build.txt" 2>&1
code=$?
say "build: exit $code seconds $(( $(now) - s )) errors: $(errors "$OUT/build.txt")"
[ "$code" = 0 ] || { tail -n 60 "$OUT/build.txt"; exit 1; }
A="$W/azci"
cp "target/$PROFILE/azci" "$A"

H="$W/home"
export AZCI_HOME="$H"
unset CLAUDECODE CLAUDE_CODE_ENTRYPOINT CLAUDE_CODE_SESSION_ID AZCI_AGENT
code_of() { tail -n 1 "$OUT/$1.txt" | sed 's/^exit //'; }
block() { # block <name> <command...>: the output goes to a file, the last line is the exit code
  local name=$1
  shift
  { "$@" 2>&1; echo "exit $?"; } > "$OUT/$name.txt"
}
lines_of() { grep -vc '^exit ' "$OUT/$1.txt"; }

# twelve jobs made by hand: the files of a job folder, the newest one running
mkjob() { # mkjob <number> <status> <command>
  local d="$H/jobs/$1" ms=$(( $(now) * 1000 ))
  mkdir -p "$d/work"
  printf 'engine=wasmer:cranelift\n\n%s' "$3" > "$d/spec"
  echo "$ms" > "$d/queued"
  : > "$d/log"
  if [ "$2" = running ]; then
    printf 'status=running\nexit=\nstarted=%s\nended=0\n' "$ms" > "$d/state"
  else
    printf 'status=passed\nexit=0\nstarted=1000\nended=3000\n' > "$d/state"
  fi
}
for n in $(seq 1 11); do mkjob "$n" passed "echo job $n"; done
mkjob 12 running "sleep 3600"
for n in $(seq 1 300); do echo "line $n"; done > "$H/jobs/1/log"

# the table: a person sees all twelve jobs, an agent the running one and the newest nine, and a line for the rest
block table-person "$A" status
say "table for a person: $(lines_of table-person) lines (12 jobs and a head: 13)"
CLAUDECODE=1 block table-agent "$A" status
say "table for an agent: $(lines_of table-agent) lines; last: $(grep -v '^exit ' "$OUT/table-agent.txt" | tail -n 1); first job: $(sed -n '2p' "$OUT/table-agent.txt" | awk '{print $1}')"
CLAUDECODE=1 AZCI_AGENT=off block table-off "$A" status
say "table with AZCI_AGENT=off: $(lines_of table-off) lines"

# the log: 300 lines for a person, the last 200 and the path for an agent
block log-person "$A" log 1
say "log for a person: $(lines_of log-person) lines"
CLAUDECODE=1 block log-agent "$A" log 1
say "log for an agent: $(lines_of log-agent) lines; first: $(head -n 1 "$OUT/log-agent.txt" | cut -c1-90)"

# the guard: the third look at the running job, with one session id, is answered by the guard and exit 10
for i in 1 2 3 4; do
  CLAUDE_CODE_SESSION_ID=proof-session block "status-$i" "$A" status 12
  say "status 12, look $i by the agent session: exit $(code_of "status-$i"), $(lines_of "status-$i") lines"
done
say "look 3 and look 4 are the same text: $(cmp -s <(grep -v '^exit ' "$OUT/status-3.txt") <(grep -v '^exit ' "$OUT/status-4.txt") && echo yes || echo no)"
say "the guard text: $(grep -v '^exit ' "$OUT/status-3.txt" | tr '\n' '|')"
CLAUDE_CODE_SESSION_ID=another-session block status-other "$A" status 12
say "status 12 by another session: exit $(code_of status-other), $(lines_of status-other) lines"
for i in 1 2 3 4 5; do block "status-person-$i" "$A" status 12; done
say "status 12 by a person, five looks: exits $(for i in 1 2 3 4 5; do printf '%s ' "$(code_of "status-person-$i")"; done), each $(lines_of status-person-1) lines"
CLAUDE_CODE_SESSION_ID=proof-session block status-ended "$A" status 3
say "status 3 (ended) by the agent session: exit $(code_of status-ended)"
CLAUDE_CODE_SESSION_ID=proof-session block wait-look "$A" wait 12 --timeout 5
say "wait 12 --timeout 5 by the agent session after the looks: exit $(code_of wait-look), $(lines_of wait-look) lines, answered at once: $(head -n 1 "$OUT/wait-look.txt" | cut -c1-60)"

# `azci mcp` on a pipe: initialize, the list of the tools, a wait for an ended job, the tail of a log, a short wait for the running job
# (twice it waits, the third is the guard), and a start of a job (it ends in the error of the tool when this runner has no engine)
mkdir -p "$W/nomaster" && echo '{"format":1,"tools":[],"tables":{}}' > "$W/nomaster/index.json"
send() { printf '%s\n' "$@"; }
call() { printf '{"jsonrpc":"2.0","id":%s,"method":"tools/call","params":{"name":"%s","arguments":%s}}' "$1" "$2" "$3"; }
send '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
  '{"jsonrpc":"2.0","method":"notifications/initialized"}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/list"}' \
  "$(call 3 azci_wait '{"jobs":[3]}')" \
  "$(call 4 azci_log '{"job":1,"tail":3}')" \
  "$(call 5 azci_wait '{"jobs":[12],"timeout_s":1}')" \
  "$(call 6 azci_wait '{"jobs":[12],"timeout_s":1}')" \
  "$(call 7 azci_wait '{"jobs":[12],"timeout_s":1}')" \
  "$(call 8 azci_cancel '{"job":3}')" \
  "$(call 9 azci_watch_github '{"run_id":1}')" \
  "$(call 10 azci_run '{"command":"echo hi"}')" > "$W/mcp-in.jsonl"
s=$(now)
AZCI_MASTER_URL="$W/nomaster" "$A" mcp < "$W/mcp-in.jsonl" > "$OUT/mcp.jsonl" 2> "$OUT/mcp.err"
say "azci mcp over a pipe: exit $? seconds $(( $(now) - s )), $(wc -l < "$OUT/mcp.jsonl") answers for 11 messages (10 asks, 1 notification), stderr $(wc -c < "$OUT/mcp.err") bytes"
python3 -I - "$OUT/mcp.jsonl" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)  # a line that is no JSON is an error of the proof
    if "error" in m:
        print(f"AGENTPROOF   mcp id {m['id']}: error {m['error']['code']}: {m['error']['message'][:80]}")
        continue
    r = m["result"]
    if "tools" in r:
        print(f"AGENTPROOF   mcp id {m['id']}: tools {[t['name'] for t in r['tools']]}")
    elif "content" in r:
        text = r["content"][0]["text"].replace("\n", " | ")
        print(f"AGENTPROOF   mcp id {m['id']}: isError {r['isError']}: {text[:150]}")
    else:
        print(f"AGENTPROOF   mcp id {m['id']}: {str(r)[:150]}")
PY
"$A" mcp --tools | sed 's/^/AGENTPROOF   /'

# what is kept of the session: named by a digest, and no id in any file
say "session folders: $(ls "$H/agent" | wc -l), names: $(ls "$H/agent" | tr '\n' ' ')"
say "the session id is in a file of the store: $(grep -rl 'proof-session' "$H/agent" 2>/dev/null | wc -l) (0 wanted)"

# the code: every test of the crate, and the count of the modules of the agent tips
s=$(now)
cargo test --profile $PROFILE $COMMON --no-fail-fast > "$OUT/test.txt" 2>&1
code=$?
passed=$(grep -h '^test result:' "$OUT/test.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
say "tests exit $code seconds $(( $(now) - s )): $passed; compile errors $(errors "$OUT/test.txt")"
for module in ${AGENT_MODULES:-agent follow mcp}; do
  say "tests of $module: $(grep -c "^test $module::tests::.* ok$" "$OUT/test.txt") ok, $(grep -c "^test $module::tests::.* FAILED$" "$OUT/test.txt") failed"
done
grep -E "^test .* FAILED$" "$OUT/test.txt" | head -n 40 | sed 's/^/AGENTPROOF /'
grep -E "^error" -A12 "$OUT/test.txt" | head -n 80
say "done"
