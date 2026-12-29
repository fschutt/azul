#!/bin/bash
# How many requests a second a proxy answers from memory on this machine, without a network: the client and the server on cores of their own,
# over the loopback. Writes OUT/table.md and OUT/lines.jsonl.
#
#   bench/run.sh OUT
#
# BIN       the folder with azproxy, azrun and load (cargo build --release -p azlin-azproxy --bin azproxy; -p azlin-azrun --bin azrun;
#           -p azlin-azproxy --example load --features loopback-bench)
# SERVER    the core counts of the server, "1 2 4 8"; it gets the first cores
# CLIENT    the cores of the client, "8-15"
# SECONDS_EACH  the length of a run, 5
# MOST_LOAD the load of the machine above which nothing is measured, 1.5
set -eu
OUT=${1:?the folder for the results}
BIN=${BIN:?the folder with azproxy, azrun and load}
SERVER=${SERVER:-1 2 4 8}
CLIENT=${CLIENT:-8-15}
SECONDS_EACH=${SECONDS_EACH:-5}
MOST_LOAD=${MOST_LOAD:-1.5}
PORT=${PORT:-26600}
HOST=bench.test
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT/site/tree" "$OUT/logs" "$OUT/run"
OUT=$(cd "$OUT" && pwd)
ROOT=$OUT/root
export AZPROXY_HOME=$OUT/home
mkdir -p "$AZPROXY_HOME"

load() { cut -d' ' -f1 /proc/loadavg; }
quiet() {
  for _ in $(seq 60); do
    awk -v now="$(load)" -v most="$MOST_LOAD" 'BEGIN { exit !(now <= most) }' && return 0
    sleep 5
  done
  echo "the machine is busy (load $(load), the most is $MOST_LOAD): nothing is measured. MOST_LOAD=99 measures all the same, and the table says it" >&2
  return 1
}
running() { [ -n "${1:-}" ] && kill -0 "$1" 2>/dev/null; }
PROXY= RUNNER=
# Waits until they are gone: a server that still closes its connections answers the next run in place of the new one.
end() {
  local one
  for one in $PROXY $RUNNER; do
    running "$one" || continue
    kill "$one"
    for _ in $(seq 300); do running "$one" || break; sleep 0.1; done
    if running "$one"; then echo "$one did not end in 30 s and is stopped hard" >&2; kill -9 "$one"; fi
  done
}
trap end EXIT

# The site: an app with two pages, which the proxy keeps.
cp "$HERE/app.py" "$OUT/site/tree/app.py"
cp "$HERE/app.py" "$OUT/app.py"
cat > "$OUT/site/azproxy.json" <<T
{
  "format": 3,
  "site": { "name": "Bench", "hosts": ["$HOST"], "kind": "wasix" },
  "package": { "root": "tree" },
  "run": {
    "module": "files/app.py",
    "command": ["python3", "$OUT/app.py"],
    "workdir": "/app",
    "limits": { "concurrency": 2, "memory_mb": 512, "queue": 64, "request_seconds": 30 },
    "env": { "PORT": "\${PORT}" },
    "mounts": [{ "guest": "/app", "from": "tree" }]
  },
  "app_cache": { "ttl": "1h", "warm": ["/", "/1k", "/12k", "/200k"], "max_entry_kb": 1024, "bypass": ["/work"] },
  "health": { "path": "/ok", "expect": [200], "interval_seconds": 30 }
}
T
"$BIN/azproxy" package "$OUT/site" "$OUT/site.sdt" > "$OUT/logs/package.txt" 2>&1 || { cat "$OUT/logs/package.txt" >&2; exit 1; }
if [ ! -d "$ROOT" ]; then
  "$BIN/azproxy" keygen --root "$ROOT" > "$OUT/logs/keygen.txt"
fi
printf 'azproxy-config 1\nroot %s\nbind 127.0.0.1\nport %s\npoll 5\nhttps-bind 127.0.0.1\nhttps-port %s\n' "$ROOT" "$PORT" "$((PORT + 1))" > "$OUT/azproxy.conf"
# The runner first: a site with an app is taken only where there is one.
"$BIN/azrun" serve --home "$OUT/run" --socket "$ROOT/azrun.sock" --set port-first=$((PORT + 100)) --set port-last=$((PORT + 119)) --no-sandbox-for-tests > "$OUT/logs/azrun.log" 2>&1 &
RUNNER=$!
for _ in $(seq 50); do [ -S "$ROOT/azrun.sock" ] && break; sleep 0.2; done
"$BIN/azproxy" accept "$OUT/site.sdt" --root "$ROOT" --site "$HOST" > "$OUT/logs/accept.txt" 2>&1 || { cat "$OUT/logs/accept.txt" >&2; exit 1; }

start() { # the number of cores
  if running "$PROXY"; then kill "$PROXY"; wait "$PROXY" 2>/dev/null || true; fi
  if (exec 3<> "/dev/tcp/127.0.0.1/$((PORT + 1))") 2>/dev/null; then
    echo "another program listens on port $((PORT + 1)): it would be measured in place of $BIN/azproxy" >&2
    return 1
  fi
  taskset -c "0-$(($1 - 1))" "$BIN/azproxy" serve --config "$OUT/azproxy.conf" --root "$ROOT" --limit connections=12000 >> "$OUT/logs/azproxy.log" 2>&1 &
  PROXY=$!
  for _ in $(seq 100); do
    running "$PROXY" || { echo "the proxy ended at its start: $OUT/logs/azproxy.log" >&2; return 1; }
    # Twice: the first answer may be the one that is made just now.
    if curl -sk -m 30 --resolve "$HOST:$((PORT + 1)):127.0.0.1" "https://$HOST:$((PORT + 1))/12k" -o /dev/null -D - 2>/dev/null | grep -qi '^age:'; then return 0; fi
    sleep 0.3
  done
  echo "the proxy gives no page from memory: $OUT/logs/azproxy.log" >&2
  return 1
}

LINES=$OUT/lines.jsonl
: > "$LINES"
measure() { # name cores, then what `load ask` takes
  local name=$1 cores=$2; shift 2
  quiet || exit 3
  local line
  line=$("$BIN/load" ask "$1" "$2" "$3" "cores=$CLIENT" "seconds=$SECONDS_EACH" "pid=$PROXY" "${@:4}") || { echo "$name: the run failed" >&2; return 0; }
  python3 -c 'import json,sys; line=json.loads(sys.argv[1]); line["name"]=sys.argv[2]; line["server_cores"]=int(sys.argv[3]); print(json.dumps(line))' "$line" "$name" "$cores" >> "$LINES"
  echo "$name, $cores cores: $(python3 -c 'import json,sys; line=json.loads(sys.argv[1]); print(line["per_second"], "a second,", line["user_us_each"], "+", line["system_us_each"], "us each")' "$line")"
}

THREADS=$(python3 -c 'import sys; print(sum(1 if "-" not in p else int(p.split("-")[1])-int(p.split("-")[0])+1 for p in sys.argv[1].split(",")))' "$CLIENT")
S=127.0.0.1:$((PORT + 1)) P=127.0.0.1:$PORT
for cores in $SERVER; do
  start "$cores"
  for tls in 1 0; do
    at=$S; [ "$tls" = 1 ] || at=$P
    for page in /1k /12k /200k; do
      measure "page $page" "$cores" "$at" "$HOST" "$page" "tls=$tls" "connections=$((cores * 32))" "threads=$THREADS"
    done
    measure "304" "$cores" "$at" "$HOST" /12k "tls=$tls" mode=304 "connections=$((cores * 32))" "threads=$THREADS"
  done
  for page in /1k /12k /200k; do
    measure "page $page, HTTP/2, 8 at once" "$cores" "$S" "$HOST" "$page" h2=8 "connections=$((cores * 16))" "threads=$THREADS"
  done
  measure "new connection, whole handshake" "$cores" "$S" "$HOST" /1k mode=new "connections=$((cores * 8))" "threads=$THREADS"
  measure "new connection, P-384 and ML-KEM-1024" "$cores" "$S" "$HOST" /1k mode=new group=1024 "connections=$((cores * 8))" "threads=$THREADS"
  measure "new connection, resumed" "$cores" "$S" "$HOST" /1k mode=resume "connections=$((cores * 8))" "threads=$THREADS"
  LAST=$cores
done
# Half of what it can: the time that a visitor waits.
half() { python3 -c 'import json,sys; print(next(int(l["per_second"] / 2) for l in map(json.loads, open(sys.argv[1])) if l["name"] == sys.argv[2] and l["tls"] and l["server_cores"] == int(sys.argv[3])))' "$LINES" "$1" "$LAST"; }
for page in /1k /12k; do
  measure "page $page, at half of the most" "$LAST" "$S" "$HOST" "$page" "connections=1000" "threads=$THREADS" "rate=$(half "page $page")"
done
# The same with one connection and with very many: the shape and not the size of the load.
measure "one connection, /12k" "$LAST" "$S" "$HOST" /12k connections=1 threads=1
if [ "$(ulimit -n)" -ge 12000 ]; then
  measure "10,000 connections, /12k" "$LAST" "$S" "$HOST" /12k connections=10000 "threads=$THREADS" seconds=15
fi
for page in /1k /12k /200k; do "$BIN/load" parts "$ROOT" "$HOST" "$page" >> "$OUT/parts.jsonl"; done
"$BIN/azproxy" --version > "$OUT/version.txt" 2>&1 || true
python3 "$HERE/table.py" "$OUT" > "$OUT/table.md"
cat "$OUT/table.md"
