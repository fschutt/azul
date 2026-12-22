#!/bin/sh
# Written by azproxy (azproxy database). As root: every database that azproxy set up here goes into a file, the file is loaded into an
# empty server of its own, and only then old files go.
# usage: backup [--no-test] [HOST]
set -u
umask 077
export LC_ALL=C
BASE=/var/lib/azproxy-database
LIB=/usr/local/lib/azproxy-database
TEST=1
if [ "${1:-}" = --no-test ]; then TEST=0; shift; fi
ONLY="${1:-}"
exec 9>"$BASE/backup.lock"
flock -w 3600 9 || { echo 'AZ-ERROR=backup-busy' >&2; exit 50; }
ask() { mariadb --protocol=socket -N -B -e "$1"; }
say() { # HOST OK FILE BYTES TABLES TESTED WHY
  { echo "ok=$2"; echo "at=$(date +%s)"; echo "file=$3"; echo "bytes=$4"; echo "tables=$5"; echo "tested=$6"; echo "why=$7"; } > "$BASE/status/$1.part" && mv -f "$BASE/status/$1.part" "$BASE/status/$1"
}
one() {
  HOST="$1"; DB="$2"; DIR="$BASE/backups/$HOST"
  install -d -m 0750 -g "$GROUP" "$BASE/backups" "$DIR" || return 1
  rm -f "$DIR"/*.part
  # A name with a line break would become a line of its own in the file.
  BAD=$(ask "SELECT (SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA='$DB' AND TABLE_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='$DB' AND COLUMN_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA='$DB' AND ROUTINE_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA='$DB' AND TRIGGER_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.EVENTS WHERE EVENT_SCHEMA='$DB' AND EVENT_NAME REGEXP '[[:cntrl:]]')") || { say "$HOST" 0 '' 0 0 0 server; return 1; }
  [ "$BAD" = 0 ] || { say "$HOST" 0 '' 0 0 0 names; return 1; }
  SIZE=$(ask "SELECT COALESCE(ROUND(SUM(DATA_LENGTH+INDEX_LENGTH)/1024),0) FROM information_schema.TABLES WHERE TABLE_SCHEMA='$DB'")
  FREE=$(df -Pk "$BASE" | awk 'NR==2 {print $4}')
  [ "$FREE" -gt $((SIZE * 2 + 524288)) ] || { say "$HOST" 0 '' 0 0 0 disk; return 1; }
  NAME="$(date -u +%Y-%m-%dT%H%M%SZ).sql.gz"
  PART="$DIR/$NAME.part"
  { mariadb-dump --protocol=socket --single-transaction --quick --routines --triggers --events --hex-blob --default-character-set=utf8mb4 "$DB"; echo $? > "$BASE/dump.rc"; } | gzip -c > "$PART" || { rm -f "$PART"; say "$HOST" 0 '' 0 0 0 write; return 1; }
  [ "$(cat "$BASE/dump.rc")" = 0 ] || { rm -f "$PART"; say "$HOST" 0 '' 0 0 0 dump; return 1; }
  gzip -dc "$PART" | tail -n 1 | grep -q '^-- Dump completed' || { rm -f "$PART"; say "$HOST" 0 '' 0 0 0 dump; return 1; }
  TABLES=$(gzip -dc "$PART" | grep -c '^CREATE TABLE ')
  if [ "$TEST" = 1 ]; then
    FOUND=$(systemd-run --quiet --wait --pipe --collect -p DynamicUser=yes -p PrivateNetwork=yes -p PrivateTmp=yes -p ProtectSystem=strict -p ProtectHome=yes -p NoNewPrivileges=yes -p InaccessiblePaths=-/var/lib/mysql -p InaccessiblePaths=-/run/mysqld -p MemoryMax=1G -p TasksMax=200 -p Nice=15 -p RuntimeMaxSec=7200 "$LIB/test" < "$PART" | sed -n 's/^TABLES=//p')
    if [ "$FOUND" != "$TABLES" ]; then
      mv -f "$PART" "$DIR/untested-$NAME"; say "$HOST" 0 "untested-$NAME" "$(stat -c %s "$DIR/untested-$NAME")" "$TABLES" 0 test; return 1
    fi
  fi
  chgrp "$GROUP" "$PART" && chmod 0640 "$PART" && mv -f "$PART" "$DIR/$NAME" || { say "$HOST" 0 '' 0 0 0 write; return 1; }
  # The newest seven, and after them the newest of each of four more weeks.
  N=0; WEEKS=''; W=0
  for OLD in $(ls -1 "$DIR" | grep '^[0-9].*\.sql\.gz$' | sort -r); do
    N=$((N + 1)); [ "$N" -gt 7 ] || continue
    WEEK=$(date -u -d "$(echo "$OLD" | cut -c1-10)" +%G%V 2>/dev/null || echo none)
    case " $WEEKS " in *" $WEEK "*) ;; *) if [ "$W" -lt 4 ]; then W=$((W + 1)); WEEKS="$WEEKS $WEEK"; continue; fi ;; esac
    rm -f "$DIR/$OLD"
  done
  # One file that failed its test is kept, to look at.
  for OLD in $(ls -1 "$DIR" | grep '^untested-' | sort -r | tail -n +2); do rm -f "$DIR/$OLD"; done
  for F in $(ls -1 "$DIR" | grep '^[0-9].*\.sql\.gz$' | sort); do echo "$F $(stat -c %s "$DIR/$F") $(sha256sum "$DIR/$F" | cut -c1-64)"; done > "$DIR/index.part"
  chgrp "$GROUP" "$DIR/index.part" && chmod 0640 "$DIR/index.part" && mv -f "$DIR/index.part" "$DIR/index"
  say "$HOST" 1 "$NAME" "$(stat -c %s "$DIR/$NAME")" "$TABLES" "$TEST" ''
  echo "AZ-BACKUP=$NAME"
}
FAILED=0
for F in "$BASE"/sites/*.conf; do
  [ -f "$F" ] || continue
  HOST=$(basename "$F" .conf)
  [ -z "$ONLY" ] || [ "$ONLY" = "$HOST" ] || continue
  DB=$(sed -n 's/^database=\([a-z0-9_]*\)$/\1/p' "$F")
  GROUP=$(sed -n 's/^group=\([a-z0-9_-]*\)$/\1/p' "$F")
  [ -n "$DB" ] && [ -n "$GROUP" ] || { FAILED=1; continue; }
  one "$HOST" "$DB" || FAILED=1
done
[ "$FAILED" = 0 ] || { echo 'AZ-ERROR=backup' >&2; exit 51; }
