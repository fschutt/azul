#!/bin/bash
# Whether one azproxy answers from memory as fast as another: both on this machine, in turns (old new, new old, ...), with the same client. A
# number that was stored says nothing on another machine, or on this one while something else runs; two programs in turns do.
#
#   OLD=bin-old/azproxy NEW=bin-new/azproxy RUNNER=bin/azrun LOAD=bin/load bench/compare.sh OUT
#
# LOAD      the client: cargo build --release -p azlin-azproxy --example load --features loopback-bench
# LEAST     red below so many of 100, for the median of the requests a second and core used, 67: a third lost
# ROUNDS    how often each has its turn, 6; SECONDS_EACH the length of a run, 4
# SERVER    the core of the server, 0; CLIENT the cores of the client, 2-3
#
# Prints the table and leaves it in OUT/compare.tsv (case, percent, words). Ends: 0 no case below LEAST, 1 a case below it, 3 it was not measured
# (a program that does not start, a run without numbers, a case that is missing). 3 is not green.
set -uo pipefail
OUT=${1:?the folder for the results}
OLD=${OLD:?the older azproxy} NEW=${NEW:?the newer azproxy} RUNNER=${RUNNER:?azrun} LOAD=${LOAD:?the load client}
LEAST=${LEAST:-67} ROUNDS=${ROUNDS:-6} SECONDS_EACH=${SECONDS_EACH:-4} SERVER=${SERVER:-0} CLIENT=${CLIENT:-2-3} PORT=${PORT:-26600}
HOST=bench.test
HERE=$(cd "$(dirname "$0")" && pwd)
CASES="1 KB|/1k|connections=64
12 KB|/12k|connections=64
200 KB|/200k|connections=32
304|/12k|connections=64 mode=304
1 KB over HTTP/2|/1k|connections=32 h2=8
12 KB over HTTP/2|/12k|connections=32 h2=8
new connection|/1k|connections=32 mode=new
resumed|/1k|connections=32 mode=resume"
not_measured() { echo "not measured: $1" >&2; exit 3; }
for one in OLD NEW RUNNER LOAD; do
  [ -x "${!one}" ] || not_measured "${!one} is no program"
  # A name without a folder would be looked for in PATH.
  case "${!one}" in /*) ;; *) declare "$one=$PWD/${!one}" ;; esac
done
mkdir -p "$OUT" && OUT=$(cd "$OUT" && pwd) || exit 3
: > "$OUT/lines" || exit 3
THREADS=$(python3 -c 'import sys; print(sum(1 if "-" not in p else int(p.split("-")[1])-int(p.split("-")[0])+1 for p in sys.argv[1].split(",")))' "$CLIENT") || exit 3

running() { [ -n "${1:-}" ] && kill -0 "$1" 2>/dev/null; }
PROXY='' RUNNERS=''
end() {
  local one
  for one in $PROXY $RUNNERS; do running "$one" && kill "$one"; done
  for one in $PROXY $RUNNERS; do for _ in $(seq 300); do running "$one" || break; sleep 0.1; done; done
}
trap end EXIT
program() { if [ "$1" = old ]; then echo "$OLD"; else echo "$NEW"; fi; }
port() { if [ "$1" = old ]; then echo "$PORT"; else echo $((PORT + 200)); fi; }

prepare() { # old or new: a site of its own, with its keys and its runner
  local O=$OUT/$1 P A
  P=$(port "$1") A=$(program "$1")
  export AZPROXY_HOME=$O/home
  mkdir -p "$O/site/tree" "$O/logs" "$O/run" "$O/home" && cp "$HERE/app.py" "$O/app.py" && cp "$HERE/app.py" "$O/site/tree/" || return 1
  sed "s#@HOST@#$HOST#; s#@OUT@#$O#" "$HERE/site.toml" > "$O/site/sdt.toml" || return 1
  "$A" package "$O/site" "$O/site.sdt" > "$O/logs/package.txt" 2>&1 || { cat "$O/logs/package.txt" >&2; return 1; }
  "$A" keygen --root "$O/root" > "$O/logs/keygen.txt" 2>&1 || { cat "$O/logs/keygen.txt" >&2; return 1; }
  printf 'azproxy-config 1\nroot %s\nbind 127.0.0.1\nport %s\npoll 5\nhttps-bind 127.0.0.1\nhttps-port %s\n' "$O/root" "$P" "$((P + 1))" > "$O/azproxy.conf"
  "$RUNNER" serve --home "$O/run" --socket "$O/root/azrun.sock" --set port-first=$((P + 100)) --set port-last=$((P + 119)) --no-sandbox-for-tests > "$O/logs/azrun.log" 2>&1 &
  RUNNERS="$RUNNERS $!"
  for _ in $(seq 50); do [ -S "$O/root/azrun.sock" ] && break; sleep 0.2; done
  "$A" accept "$O/site.sdt" --root "$O/root" --site "$HOST" > "$O/logs/accept.txt" 2>&1 || { cat "$O/logs/accept.txt" >&2; return 1; }
}

turn() { # old or new: one start, every case once
  local O=$OUT/$1 P A ok='' name path words line
  P=$(port "$1") A=$(program "$1")
  export AZPROXY_HOME=$O/home
  if (exec 3<> "/dev/tcp/127.0.0.1/$((P + 1))") 2>/dev/null; then echo "another program listens on port $((P + 1))" >&2; return 1; fi
  taskset -c "$SERVER" "$A" serve --config "$O/azproxy.conf" --root "$O/root" --limit connections=12000 >> "$O/logs/azproxy.log" 2>&1 &
  PROXY=$!
  for _ in $(seq 100); do
    running "$PROXY" || break
    curl -sk -m 30 --resolve "$HOST:$((P + 1)):127.0.0.1" "https://$HOST:$((P + 1))/200k" -o /dev/null -D - 2>/dev/null | grep -i '^age:' > /dev/null && { ok=1; break; }
    sleep 0.3
  done
  [ -n "$ok" ] || { echo "$1 gives no page from memory:" >&2; tail -5 "$O/logs/azproxy.log" >&2; return 1; }
  while IFS='|' read -r name path words; do
    # shellcheck disable=SC2086
    line=$("$LOAD" ask "127.0.0.1:$((P + 1))" "$HOST" "$path" $words "cores=$CLIENT" "threads=$THREADS" "seconds=$SECONDS_EACH" "pid=$PROXY" < /dev/null) || { echo "$1, $name: no numbers" >&2; return 1; }
    echo "$1|$name|$line" >> "$OUT/lines"
  done <<< "$CASES"
  kill "$PROXY"
  wait "$PROXY" 2>/dev/null
  PROXY=''
}

for one in old new; do prepare "$one" || not_measured "the site of the $one program"; done
for round in $(seq "$ROUNDS"); do
  if [ $((round % 2)) = 1 ]; then order="old new"; else order="new old"; fi
  for one in $order; do turn "$one" || not_measured "round $round, $one"; done
done
python3 - "$OUT" "$LEAST" "$ROUNDS" "$CASES" <<'P'
import json, os, statistics, sys
out, least, rounds, cases = sys.argv[1], float(sys.argv[2]), int(sys.argv[3]), [line.split("|")[0] for line in sys.argv[4].splitlines()]
runs = {}
for line in open(os.path.join(out, "lines")):
    which, name, text = line.split("|", 2)
    one = json.loads(text)
    # One core of the server, as far as it was used: a client that is too slow does not make the server look slow.
    if one["requests"] > 0 and one["server_cores_used"] > 0.05:
        runs.setdefault((name, which), []).append((one["per_second"] / one["server_cores_used"], one["user_us_each"], one["system_us_each"]))
missing = [f"{name}, {which}: {len(runs.get((name, which), []))} of {rounds}" for name in cases for which in ("old", "new") if len(runs.get((name, which), [])) != rounds]
if missing:
    print("not measured: runs are missing: " + "; ".join(missing), file=sys.stderr)
    sys.exit(3)
slow = []
print("| One core of the server | old: a second (lowest to highest) | new | new of 100 | CPU us old (own + system) | CPU us new |\n|---|---|---|---|---|---|")
with open(os.path.join(out, "compare.tsv"), "w") as table:
    for name in cases:
        old, new = runs[(name, "old")], runs[(name, "new")]
        mid = lambda rows, at: statistics.median(row[at] for row in rows)
        span = lambda rows: f"{mid(rows, 0):,.0f} ({min(row[0] for row in rows):,.0f} to {max(row[0] for row in rows):,.0f})"
        cost = lambda rows: f"{mid(rows, 1):.2f} + {mid(rows, 2):.2f}"
        percent = 100 * mid(new, 0) / mid(old, 0)
        print(f"| {name} | {span(old)} | {span(new)} | {percent:.0f} | {cost(old)} | {cost(new)} |")
        table.write(f"{name}\t{percent:.0f}\told {span(old)}, new {span(new)} a second and core; CPU us old {cost(old)}, new {cost(new)}\n")
        if percent < least:
            slow.append(f"{name}: {percent:.0f}")
if slow:
    print(f"slower than {least:.0f} of 100: " + "; ".join(slow))
sys.exit(1 if slow else 0)
P
