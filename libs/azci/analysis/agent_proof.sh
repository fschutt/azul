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
note() { echo "AGENTPROOF $*"; }
now() { date +%s; }
export CARGO_TERM_COLOR=never
PROFILE=e2e-dll
COMMON="-p azlin-azci --no-default-features --features metrics-db"
errors() { grep -cE '^error(\[|: could not compile)' "$1"; }
note "machine $(uname -sm) $(getconf _NPROCESSORS_ONLN 2>/dev/null) cpus, $(rustc --version), commit $(git -C "$HERE" rev-parse HEAD)"

# the tests are compiled first: an error shows after minutes, not after the whole run
s=$(now)
cargo test --profile $PROFILE $COMMON --no-run > "$OUT/test-build.txt" 2>&1
code=$?
note "tests compiled: exit $code seconds $(( $(now) - s )) errors: $(errors "$OUT/test-build.txt")"
[ "$code" = 0 ] || { grep -E '^error' -A12 "$OUT/test-build.txt" | head -n 120; exit 1; }
s=$(now)
cargo build --profile $PROFILE $COMMON > "$OUT/build.txt" 2>&1
code=$?
note "build: exit $code seconds $(( $(now) - s )) errors: $(errors "$OUT/build.txt")"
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
note "table for a person: $(lines_of table-person) lines (12 jobs and a head: 13)"
CLAUDECODE=1 block table-agent "$A" status
note "table for an agent: $(lines_of table-agent) lines; last: $(grep -v '^exit ' "$OUT/table-agent.txt" | tail -n 1); first job: $(sed -n '2p' "$OUT/table-agent.txt" | awk '{print $1}')"
CLAUDECODE=1 AZCI_AGENT=off block table-off "$A" status
note "table with AZCI_AGENT=off: $(lines_of table-off) lines"

# the log: 300 lines for a person, the last 200 and the path for an agent
block log-person "$A" log 1
note "log for a person: $(lines_of log-person) lines"
CLAUDECODE=1 block log-agent "$A" log 1
note "log for an agent: $(lines_of log-agent) lines; first: $(head -n 1 "$OUT/log-agent.txt" | cut -c1-90)"

# the guard: the third look at the running job, with one session id, is answered by the guard and exit 10
for i in 1 2 3 4; do
  CLAUDE_CODE_SESSION_ID=proof-session block "status-$i" "$A" status 12
  note "status 12, look $i by the agent session: exit $(code_of "status-$i"), $(lines_of "status-$i") lines"
done
note "look 3 and look 4 are the same text: $(cmp -s <(grep -v '^exit ' "$OUT/status-3.txt") <(grep -v '^exit ' "$OUT/status-4.txt") && echo yes || echo no)"
note "the guard text: $(grep -v '^exit ' "$OUT/status-3.txt" | tr '\n' '|')"
CLAUDE_CODE_SESSION_ID=another-session block status-other "$A" status 12
note "status 12 by another session: exit $(code_of status-other), $(lines_of status-other) lines"
for i in 1 2 3 4 5; do block "status-person-$i" "$A" status 12; done
note "status 12 by a person, five looks: exits $(for i in 1 2 3 4 5; do printf '%s ' "$(code_of "status-person-$i")"; done), each $(lines_of status-person-1) lines"
CLAUDE_CODE_SESSION_ID=proof-session block status-ended "$A" status 3
note "status 3 (ended) by the agent session: exit $(code_of status-ended)"
CLAUDE_CODE_SESSION_ID=proof-session block wait-look "$A" wait 12 --timeout 5
note "wait 12 --timeout 5 by the agent session after the looks: exit $(code_of wait-look), $(lines_of wait-look) lines, answered at once: $(head -n 1 "$OUT/wait-look.txt" | cut -c1-60)"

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
note "azci mcp over a pipe: exit $? seconds $(( $(now) - s )), $(wc -l < "$OUT/mcp.jsonl") answers for 11 messages (10 asks, 1 notification), stderr $(wc -c < "$OUT/mcp.err") bytes"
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

# the hooks of a job on the real binary. The intent files are the ones `azci run --on-finish ...` writes; the jobs are folders made by hand.
mkhook() { # mkhook <job> <status> <lines of the intent...>: the job folder, its intent and its place in the pending list
  local n=$1 status=$2 d="$H/jobs/$1"
  shift 2
  mkjob "$n" "$status" "echo hook $n"
  mkdir -p "$d/hooks" "$H/hooks/pending"
  { echo "azci-hooks 1"; for line in "$@"; do echo "$line"; done; echo "cwd=$W"; echo "skips=0"; echo "attempts=0"; } > "$d/hooks/intent"
  : > "$H/hooks/pending/$n"
}
endjob() { # endjob <job> <passed|failed>
  printf 'status=%s\nexit=%s\nstarted=1000\nended=3000\n' "$2" "$([ "$2" = passed ] && echo 0 || echo 1)" > "$H/jobs/$1/state"
}
HOOKOUT="$W/hook-seen.txt"
cat > "$W/on-end.sh" <<EOS
#!/bin/sh
echo "\$1 job \$2 :: \$AZCI_DIGEST" >> "$HOOKOUT"
EOS
chmod 755 "$W/on-end.sh"
seen() { if [ -f "$HOOKOUT" ]; then wc -l < "$HOOKOUT" | tr -d ' '; else echo 0; fi; }

# 1. kill of both: a job ended while no process of azci was there; the next start of any command delivers it, once
mkhook 20 passed "on_finish=exec:$W/on-end.sh" "on_fail=exec:$W/on-end.sh"
block sweep-1 "$A" status 20
note "hooks, sweep at the next start: script ran $(seen) time(s) (1 wanted); line: $(tail -n 1 "$HOOKOUT" 2>/dev/null | cut -c1-100)"
block sweep-2 "$A" status 20
note "hooks, the start after that: script ran $(seen) time(s) (still 1 wanted); delivered file: $([ -f "$H/jobs/20/hooks/delivered" ] && echo yes || echo no); pending marker: $([ -f "$H/hooks/pending/20" ] && echo left || echo gone)"
# 2. the process of hook-run waits, and delivers when the job ends
mkhook 21 running "on_finish=exec:$W/on-end.sh" "on_fail=exec:$W/on-end.sh"
"$A" hook-run 21 > "$OUT/hook-run-21.txt" 2>&1 &
SUP=$!
sleep 3
note "hooks, hook-run 21 while the job runs: script ran $(seen) time(s) (1 still), the process is $(kill -0 $SUP 2>/dev/null && echo alive || echo gone)"
endjob 21 failed
n=0; while kill -0 $SUP 2>/dev/null && [ $n -lt 40 ]; do n=$((n+1)); sleep 1; done
note "hooks, the job 21 failed: the process of hook-run ended after $n s, script ran $(seen) time(s) (2 wanted); last line: $(tail -n 1 "$HOOKOUT" | cut -c1-110)"
# 3. SIGKILL of the process that waits: the sweep delivers
mkhook 22 running "on_finish=exec:$W/on-end.sh" "on_fail=exec:$W/on-end.sh"
"$A" hook-run 22 > /dev/null 2>&1 &
SUP2=$!
sleep 1
kill -9 $SUP2 2>/dev/null
wait $SUP2 2>/dev/null
endjob 22 passed
sleep 1
note "hooks, hook-run 22 killed with SIGKILL, job passed: script ran $(seen) time(s) (still 2)"
block sweep-3 "$A" status 22
note "hooks, the next start of azci: script ran $(seen) time(s) (3 wanted)"
# 4. a job lost: its supervisor was silent for long
mkhook 23 running "on_fail=exec:$W/on-end.sh"
printf 1 > "$H/jobs/23/alive"   # as beat() writes it: no newline, the reader takes only digits
block sweep-4 "$A" status 23
note "hooks, lost job: script ran $(seen) time(s) (4 wanted); line: $(tail -n 1 "$HOOKOUT" | cut -c1-110)"
# 5. resume: the program that is started is the one AZCI_CLAUDE names (a fake that writes its arguments), in the folder of the intent
cat > "$W/fake-claude" <<EOS
#!/bin/sh
echo "\$@" > "$W/claude-args.txt"
pwd >> "$W/claude-args.txt"
EOS
chmod 755 "$W/fake-claude"
mkhook 24 passed "on_finish=resume" "on_fail=resume" "session=proof-session-24"
AZCI_CLAUDE="$W/fake-claude" block sweep-5 "$A" status 24
sleep 2
note "hooks, resume: claude was called with: $(head -n 1 "$W/claude-args.txt" 2>/dev/null | cut -c1-150); in: $(sed -n 2p "$W/claude-args.txt" 2>/dev/null)"
note "hooks, the record of job 24: $(grep '^result=' "$H/jobs/24/hooks/delivered" | tr '\n' '|')"
# 6. a resume with no session in the caller is refused before anything starts, and a hook needs a valid action
block then-resume "$A" run --then-resume -- 'echo hi'
note "run --then-resume with no session: exit $(code_of then-resume): $(head -n 1 "$OUT/then-resume.txt" | cut -c1-140)"
CLAUDE_CODE_SESSION_ID=x block bad-action "$A" run --on-finish restart -- 'echo hi'
note "run --on-finish restart: exit $(code_of bad-action): $(head -n 1 "$OUT/bad-action.txt" | cut -c1-100)"
block pending "$A" hooks pending
note "hooks pending: $(grep -vc '^exit ' "$OUT/pending.txt") line(s): $(grep -v '^exit ' "$OUT/pending.txt" | head -n 3 | tr '\n' '|')"

# the timers: the [agent] table of ci.toml in the AzCI folder (values out of range are brought right, one line each), the refusals before a
# job starts, and the look and the wake of a job that runs, on the real binary with the real clock
cat > "$H/ci.toml" <<'EOT'
[agent]
check_every = "10s"
max_resumes = 500
keepalive_every = "4m"
quiet_hours = "25:00-07:00"
max_wakes_per_hour = 0
read_price = 0.1
write_price = 1.25
colour = "green"
EOT
block cfg-bad "$A" hooks config
note "timers, hooks config over a ci.toml with 5 wrong values: exit $(code_of cfg-bad); diagnostics $(grep -c '^AzCI: ci.toml' "$OUT/cfg-bad.txt") (5 wanted)"
grep '^AzCI: ci.toml' "$OUT/cfg-bad.txt" | cut -c1-200 | sed 's/^/AGENTPROOF   /'
note "timers, the values that are used: $(grep -E '^  (check_every|max_resumes|max_wakes_per_hour|quiet_hours|cache_ttl) =' "$OUT/cfg-bad.txt" | sed 's/^  //' | tr '\n' ';')"
note "timers, the keepalive line of hooks config: $(grep -E '^  (the cache time|a keepalive|keepalive)' "$OUT/cfg-bad.txt" | cut -c1-160)"
jobs_before=$(ls "$H/jobs" | wc -l | tr -d ' ')
CLAUDE_CODE_SESSION_ID=proof-session-31 block keep-5m "$A" run --on-finish resume --wake-after 4h --keepalive-every 4m -- 'echo hi'
note "run --keepalive-every 4m with the cache time of 5m: exit $(code_of keep-5m) (2 wanted): $(grep -m1 'cache time' "$OUT/keep-5m.txt" | cut -c1-150)"
CLAUDE_CODE_SESSION_ID=proof-session-31 block keep-late "$A" run --on-finish resume --wake-after 4h --keepalive-every 6m --force-keepalive -- 'echo hi'
note "run --keepalive-every 6m (after the lapse of the cache), even with --force-keepalive: exit $(code_of keep-late) (2 wanted): $(grep -m1 'has lapsed' "$OUT/keep-late.txt" | cut -c1-150)"
block wake-nosession "$A" run --wake-after 4h -- 'echo hi'
note "run --wake-after 4h with no session: exit $(code_of wake-nosession) (2 wanted): $(grep -m1 'CLAUDE_CODE_SESSION_ID' "$OUT/wake-nosession.txt" | cut -c1-120)"
note "timers, jobs made by the three refused runs: $(( $(ls "$H/jobs" | wc -l | tr -d ' ') - jobs_before )) (0 wanted)"
: > "$H/ci.toml"
block cfg-default "$A" hooks config
note "timers, hooks config over an empty ci.toml: diagnostics $(grep -c '^AzCI: ci.toml' "$OUT/cfg-default.txt") (0 wanted); $(grep -E '^  (check_every|max_resumes|keepalive_every|max_wakes_per_hour|on_lost) =' "$OUT/cfg-default.txt" | sed 's/^  //' | tr '\n' ';')"
# a job that runs 12 seconds: a look every 2 seconds that runs the script of on-check, the wake at 7 seconds, the end that wakes again
LOOKOUT="$W/look-seen.txt"
cat > "$W/on-look.sh" <<EOS
#!/bin/sh
echo "\$1 job \$2 :: \$AZCI_DIGEST" >> "$LOOKOUT"
EOS
chmod 755 "$W/on-look.sh"
cat > "$W/fake-claude-30" <<EOS
#!/bin/sh
echo "\$@" >> "$W/claude-args-30.txt"
EOS
chmod 755 "$W/fake-claude-30"
mkhook 30 running "session=proof-session-30" "on_check=exec:$W/on-look.sh" "on_finish=resume" "check_every_s=2" "wake_after_s=7" "max_resumes=3"
AZCI_CLAUDE="$W/fake-claude-30" "$A" hook-run 30 > "$OUT/hook-run-30.txt" 2>&1 &
SUP3=$!
sleep 12
looks=$(grep -c '^check job 30' "$LOOKOUT" 2>/dev/null)
note "timers, job 30 after 12 s: the script of on-check ran ${looks:-0} time(s) (4 or more wanted); first line: $(head -n 1 "$LOOKOUT" 2>/dev/null | cut -c1-150)"
note "timers, the wake at 7 s: claude was called $(wc -l < "$W/claude-args-30.txt" 2>/dev/null | tr -d ' ') time(s) (1 wanted): $(head -n 1 "$W/claude-args-30.txt" 2>/dev/null | cut -c1-200)"
note "timers, files of the job: $(ls "$H/jobs/30/hooks" | tr '\n' ' '); pulse: $(tr '\n' ' ' < "$H/jobs/30/hooks/pulse" 2>/dev/null | sed 's/check=[0-9]*/check=T/')"
note "timers, the process of hook-run 30 is $(kill -0 $SUP3 2>/dev/null && echo alive || echo gone) while the job runs (alive wanted)"
endjob 30 passed
n=0; while kill -0 $SUP3 2>/dev/null && [ $n -lt 40 ]; do n=$((n+1)); sleep 1; done
sleep 2
note "timers, the job 30 passed: hook-run ended after $n s; claude was called $(wc -l < "$W/claude-args-30.txt" 2>/dev/null | tr -d ' ') time(s) (2 wanted: the wake and the end); last: $(tail -n 1 "$W/claude-args-30.txt" 2>/dev/null | cut -c1-120)"
note "timers, the end of job 30 is delivered once: $(grep -c '^result=' "$H/jobs/30/hooks/delivered" 2>/dev/null) record line(s)"

# what is kept of the session: named by a digest, and no id in any file
note "session folders: $(ls "$H/agent" | wc -l), names: $(ls "$H/agent" | tr '\n' ' ')"
note "the session id is in a file of the store: $(grep -rl 'proof-session' "$H/agent" 2>/dev/null | wc -l) (0 wanted)"

# the code: every test of the crate, and the count of the modules of the agent tips
s=$(now)
cargo test --profile $PROFILE $COMMON --no-fail-fast > "$OUT/test.txt" 2>&1
code=$?
passed=$(grep -h '^test result:' "$OUT/test.txt" | awk '{p += $4; f += $6} END {print p+0 " passed, " f+0 " failed"}')
note "tests exit $code seconds $(( $(now) - s )): $passed; compile errors $(errors "$OUT/test.txt")"
for module in ${AGENT_MODULES:-agent agentcfg follow mcp jobhook}; do
  note "tests of $module: $(grep -c "^test $module::tests::.* ok$" "$OUT/test.txt") ok, $(grep -c "^test $module::tests::.* FAILED$" "$OUT/test.txt") failed"
done
grep -E "^test .* FAILED$" "$OUT/test.txt" | head -n 40 | sed 's/^/AGENTPROOF /'
grep -E "^error" -A12 "$OUT/test.txt" | head -n 80
note "done"
