#!/usr/bin/env bash
# Starts an S3 server on this computer and measures the sync on an encrypted drive in it
# (libs/cloud-kit/src/bin/azsync_bench.rs says what is measured).
#
#   cargo build --release -p azlin-cloud-kit --features encryption,state-db --bin azsync_bench
#   scripts/sync_proof.sh WORK target/release/azsync_bench kill --kills 50 --seed 1
#   scripts/sync_proof.sh WORK target/release/azsync_bench speed --files 20000 --big 5368709120
#
# WORK is a new folder: the server's files, both computers' folders and the logs stay in it. VERSITYGW names the
# server's program (github.com/versity/versitygw/releases, v1.12.0), DELAY_MS what every request waits (20),
# PORT the server's port on 127.0.0.1 (39100). Only the server that this script started is ended.
# MOST_GB (4) and LEAVE_GB (10): the run ends, exit 3, when WORK has grown past the one or the disk has less than the
# other left. A kill run keeps every version of every file, 2 GB for 150 kills; the speed run needs 3 GB, and four
# times the size of --big. RULES of our hosts: not on a live server.
set -euo pipefail
WORK=${1:?usage: sync_proof.sh WORK BENCH kill|speed [--name value]...}; BENCH=${2:?}; WHAT=${3:?}; shift 3
: "${VERSITYGW:?the path of versitygw is needed}"
PORT=${PORT:-39100}
mkdir "$WORK" "$WORK/s3" "$WORK/s3/bench"
printf 'bench\n%s\n' "$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')" > "$WORK/keys"
chmod 600 "$WORK/keys"
if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then echo "port $PORT is taken: set PORT" >&2; exit 1; fi
ROOT_ACCESS_KEY=$(sed -n 1p "$WORK/keys") ROOT_SECRET_KEY=$(sed -n 2p "$WORK/keys") \
  "$VERSITYGW" --port "127.0.0.1:$PORT" posix "$WORK/s3" > "$WORK/server.log" 2>&1 &
SERVER=$!
trap 'kill "$SERVER" 2>/dev/null || true' EXIT
for _ in $(seq 1 50); do
  if (exec 3<>"/dev/tcp/127.0.0.1/$PORT") 2>/dev/null; then break; fi
  kill -0 "$SERVER" || { tail -5 "$WORK/server.log" >&2; exit 1; }
  sleep 0.2
done
"$BENCH" init --home "$WORK/run" --server "http://127.0.0.1:$PORT" --bucket bench --keys "$WORK/keys" --delay-ms "${DELAY_MS:-20}"
"$BENCH" "$WHAT" --home "$WORK/run" "$@" &
RUN=$!
while kill -0 "$RUN" 2>/dev/null; do
  sleep 5
  # (Files come and go while du looks: its complaint is no reason to end.)
  HAS=$({ du -sm "$WORK" 2>/dev/null || true; } | cut -f1); LEFT=$(df --output=avail -m "$WORK" | tail -1 | tr -dc 0-9)
  if [ "${HAS:-0}" -gt $((${MOST_GB:-4} * 1024)) ] || [ "$LEFT" -lt $((${LEAVE_GB:-10} * 1024)) ]; then
    kill "$RUN"; echo "ended: $WORK has $HAS MB, the disk $LEFT MB left (MOST_GB, LEAVE_GB)" >&2; exit 3
  fi
done
wait "$RUN"
