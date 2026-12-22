# Written by azproxy (azproxy database). As root: every database that azproxy set up here goes into a file, the file is loaded into an
# empty server of its own, and only then old files go.
# usage: backup [--no-test | --before DATABASE] [HOST]
#   --no-test: the file is not loaded, so no old one goes. --before: another database of this site, from before a restore; no old file goes.
set -u
umask 077
export LC_ALL=C
TEST=1; OTHER=''
case "${1:-}" in --no-test) TEST=0; shift ;; --before) OTHER=$2; shift 2 ;; esac
ONLY="${1:-}"
exec 9>"$BASE/backup.lock"
flock -w 3600 9 || fail backup-busy 50
ended() { # OK FILE BYTES TABLES TESTED WHY: how it ended, for the window. One from before a restore says nothing of the site's own.
  [ -z "$OTHER" ] || return 0
  { echo "ok=$1"; echo "at=$(date +%s)"; echo "file=$2"; echo "bytes=$3"; echo "tables=$4"; echo "tested=$5"; echo "why=$6"; } > "$BASE/status/$HOST.part" && mv -f "$BASE/status/$HOST.part" "$BASE/status/$HOST"
}
bad() { [ -z "${PART:-}" ] || rm -f "$PART"; ended 0 '' 0 0 0 "$1"; return 1; }
files() { ls -1 "$DIR" | grep "^$1" | sort -r; }
one() { # HOST, SOURCE (the database)
  DIR="$BASE/backups/$HOST"; PART=''
  install -d -m 0750 -g "$GROUP" "$BASE/backups" "$DIR" || return 1
  rm -f "$DIR"/*.part
  # Of the files that failed their test the newest stays, to look at.
  for OLD in $(files untested- | tail -n +2); do rm -f "$DIR/$OLD"; done
  # A name with a line break would become a line of its own in the file.
  BAD=$(ask "SELECT (SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA='$SOURCE' AND TABLE_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.COLUMNS WHERE TABLE_SCHEMA='$SOURCE' AND COLUMN_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA='$SOURCE' AND ROUTINE_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA='$SOURCE' AND TRIGGER_NAME REGEXP '[[:cntrl:]]') + (SELECT COUNT(*) FROM information_schema.EVENTS WHERE EVENT_SCHEMA='$SOURCE' AND EVENT_NAME REGEXP '[[:cntrl:]]')") || { bad server; return 1; }
  [ "$BAD" = 0 ] || { bad names; return 1; }
  SIZE=$(ask "SELECT COALESCE(ROUND(SUM(DATA_LENGTH+INDEX_LENGTH)/1024),0) FROM information_schema.TABLES WHERE TABLE_SCHEMA='$SOURCE'")
  FREE=$(df -Pk "$BASE" | awk 'NR==2 {print $4}')
  [ "$FREE" -gt $((SIZE * 2 + 524288)) ] || { bad disk; return 1; }
  # Two in one second would be one file.
  while NAME="$(date -u +%Y-%m-%dT%H%M%SZ)${OTHER:+-before}.sql.gz"; [ -e "$DIR/$NAME" ]; do sleep 1; done
  PART="$DIR/$NAME.part"
  # A trigger may name its database (CREATE TRIGGER a.t ... ON a.posts), and would be made in the old one when it is loaded into another. The
  # triggers and functions stand between two lines with DELIMITER; a row never has a line of its own there.
  NAMES="s/\`$USER\(_r[0-9][0-9]*\)\{0,1\}\`\.//g; s/\(^\|[^A-Za-z0-9_\$\`]\)$USER\(_r[0-9][0-9]*\)\{0,1\}\./\1/g"
  { mariadb-dump --protocol=socket --single-transaction --quick --routines --triggers --events --hex-blob --max-allowed-packet=1G --default-character-set=utf8mb4 "$SOURCE"; echo $? > "$BASE/dump.rc"; } | sed "/^DELIMITER ;;\$/,/^DELIMITER ;\$/{$NAMES;}" | gzip -c > "$PART" || { bad write; return 1; }
  [ "$(cat "$BASE/dump.rc")" = 0 ] || { bad dump; return 1; }
  gzip -dc "$PART" | tail -n 1 | grep -q '^-- Dump completed' || { bad dump; return 1; }
  TABLES=$(gzip -dc "$PART" | grep -c '^CREATE TABLE ')
  if [ "$TEST" = 1 ]; then
    FOUND=$(systemd-run --quiet --wait --pipe --collect -p DynamicUser=yes -p PrivateNetwork=yes -p PrivateTmp=yes -p ProtectSystem=strict -p ProtectHome=yes -p NoNewPrivileges=yes -p InaccessiblePaths=-/var/lib/mysql -p InaccessiblePaths=-/run/mysqld -p MemoryMax=2G -p TasksMax=200 -p Nice=15 -p RuntimeMaxSec=7200 "$LIB/test" "$USER" < "$PART" | sed -n 's/^TABLES=//p')
    if [ "$FOUND" != "$TABLES" ]; then
      mv -f "$PART" "$DIR/untested-$NAME"; ended 0 "untested-$NAME" "$(stat -c %s "$DIR/untested-$NAME")" "$TABLES" 0 test; return 1
    fi
  fi
  chgrp "$GROUP" "$PART" && chmod 0640 "$PART" && mv -f "$PART" "$DIR/$NAME" || { bad write; return 1; }
  # Only a file that was read back lets old ones go, and none without a table does.
  if [ "$TEST" = 1 ] && [ -z "$OTHER" ] && [ "$TABLES" -gt 0 ]; then tidy; fi
  # The line of a file is written once: one that was damaged on the disk since keeps the hash of the good one, and is found out.
  for F in $(files '[0-9]' | grep '\.sql\.gz$' | sort); do
    grep "^$F [0-9]* [0-9a-f]*$" "$DIR/index" 2>/dev/null || echo "$F $(stat -c %s "$DIR/$F") $(sha256sum "$DIR/$F" | cut -c1-64)"
  done > "$DIR/index.part"
  chgrp "$GROUP" "$DIR/index.part" && chmod 0640 "$DIR/index.part" && mv -f "$DIR/index.part" "$DIR/index"
  ended 1 "$NAME" "$(stat -c %s "$DIR/$NAME")" "$TABLES" "$TEST" ''
  echo "AZ-BACKUP=$NAME"
}
tidy() { # Every file of the newest seven days that have one stays, and after them the newest of each of four more weeks. Days are counted and
  # not files: who makes five backups while he looks for the last good day loses none of the days. The last state of a database that a
  # restore let go is in no other file: it stays for five weeks, and takes the place of no week.
  EDGE=$(date -u -d "@$(($(date +%s) - 35 * 86400))" +%Y-%m-%d)
  DAYS=''; D=0; WEEKS=''; W=0
  for OLD in $(files '[0-9]' | grep '\.sql\.gz$'); do
    DAY=$(echo "$OLD" | cut -c1-10)
    case " $DAYS " in *" $DAY "*) continue ;; esac
    if [ "$D" -lt 7 ]; then D=$((D + 1)); DAYS="$DAYS $DAY"; continue; fi
    case "$OLD" in *-before.sql.gz) [ "$DAY" \< "$EDGE" ] && rm -f "$DIR/$OLD"; continue ;; esac
    WEEK=$(date -u -d "$DAY" +%G%V 2>/dev/null || echo none)
    case " $WEEKS " in *" $WEEK "*) ;; *) if [ "$W" -lt 4 ]; then W=$((W + 1)); WEEKS="$WEEKS $WEEK"; continue; fi ;; esac
    rm -f "$DIR/$OLD"
  done
}
FAILED=0
for F in "$BASE"/sites/*.conf; do
  [ -f "$F" ] || continue
  HOST=$(basename "$F" .conf)
  [ -z "$ONLY" ] || [ "$ONLY" = "$HOST" ] || continue
  # In a shell of its own: one site whose file is damaged does not end the backups of the others.
  (open; SOURCE=${OTHER:-$DB}; one) || FAILED=1
done
[ "$FAILED" = 0 ] || fail backup 51
