# The steps of `azproxy database` that need root, as functions. azproxy sends this file with the values in front (HOST, DB, USER, HASH,
# GROUP, ROOT, ...) and the calls behind it; it is never on the disk of the server.
set -u
umask 022
export LC_ALL=C DEBIAN_FRONTEND=noninteractive NEEDRESTART_MODE=l
cd /
note() { [ -z "${2:-}" ] || printf 'AZ-NOTE=%s\n' "$(printf '%s' "$2" | tr '\n' ' ' | cut -c1-280)" >&2; fail "$1" 60; }
manager() { if command -v apt-get > /dev/null 2>&1; then echo apt; elif command -v dnf > /dev/null 2>&1; then echo dnf; else echo none; fi; }
conf_dir() { if [ "$(manager)" = apt ]; then echo /etc/mysql/mariadb.conf.d; else echo /etc/my.cnf.d; fi; }
have() { # the version of the MariaDB package that is installed, or of another server that speaks MySQL
  if [ "$(manager)" = apt ]; then
    dpkg-query -W -f='${db:Status-Status} ${Package} ${Version}\n' 'mariadb-server*' 'mysql-server*' 'mysql-community-server*' 'percona-server-server*' 2>/dev/null | sed -n 's/^installed //p' | sort | tail -n 1
  else
    rpm -qa --qf '%{NAME} %{VERSION}-%{RELEASE}\n' 'mariadb*-server' 'MariaDB-server' 'mysql*-server' 'Percona-Server-server*' 2>/dev/null | sort | tail -n 1
  fi
}
stamp() { stat -c '%i %Y %s' "$DATA/ibdata1" 2>/dev/null || echo none; }
has_data() { ls -A "$DATA" 2>/dev/null | grep -qv '^lost+found$'; }
left_data() { # whether data lies here that no installed package belongs to and that azproxy did not make: its mark names the very file, so
  # data that a server of somebody else has worked on since is not taken for it
  [ ! -f "$BASE/made" ] && [ -z "$(have)" ] && has_data && [ "$(cat "$BASE/left" 2>/dev/null)" != "$(stamp)" ]
}
leave() { # azproxy's server is gone: what is in the folder of data is azproxy's, and the next set-up may take it
  if has_data; then stamp > "$BASE/left"; fi
  rm -f "$BASE/made"
}
undone() { # an install that failed: without a package a server that comes later is not azproxy's
  [ -n "$(have)" ] || leave
}
quiet() { # runs a command as a unit of its own, so that it ends also when this connection breaks
  LOG=$(systemd-run --quiet --wait --pipe --collect --setenv=DEBIAN_FRONTEND=noninteractive --setenv=NEEDRESTART_MODE=l --setenv=LC_ALL=C "$@" 2>&1 < /dev/null) || return 1
}
look() {
  . /etc/os-release 2>/dev/null
  echo "OS=${PRETTY_NAME:-unknown}"
  echo "MANAGER=$(manager)"
  if [ -d /run/systemd/system ]; then echo SYSTEMD=1; else echo SYSTEMD=0; fi
  echo "HAVE=$(have)"
  if [ -f "$BASE/made" ]; then echo OURS=1; else echo OURS=0; fi
  echo "MEMORY_KB=$(awk '/^MemTotal:/ {print $2}' /proc/meminfo)"
  echo "FREE_KB=$(df -Pk /var/lib | awk 'NR==2 {print $4}')"
  if left_data; then echo DATA=1; else echo DATA=0; fi
  # 0CEA is 3306.
  if cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | awk '$4 == "0A" {print $2}' | grep -q ':0CEA$'; then echo LISTENS=1; else echo LISTENS=0; fi
  if [ "$(manager)" = apt ]; then
    echo "CANDIDATE=$(apt-cache policy mariadb-server 2>/dev/null | sed -n 's/^  Candidate: //p' | grep -v '(none)')"
    apt-get -s -o Debug::NoLocking=1 --no-install-recommends install mariadb-server 2>/dev/null | sed -n 's/^Inst \([a-z0-9.+-]*\) .*(\([^ ]*\).*/PACKAGE=\1 \2/p' | head -n 60
  elif [ "$(manager)" = dnf ]; then
    echo "CANDIDATE=$(dnf -q repoquery --latest-limit=1 --qf '%{version}-%{release}\n' mariadb-server 2>/dev/null | head -n 1)"
  fi
  sites
}

sites() {
  for F in "$BASE"/sites/*.conf; do
    [ -f "$F" ] || continue
    HOST=$(basename "$F" .conf); read_conf || continue
    NOW=$(live)
    KB=$(ask "SELECT COALESCE(ROUND(SUM(DATA_LENGTH+INDEX_LENGTH)/1024),0) FROM information_schema.TABLES WHERE TABLE_SCHEMA='${NOW:-$DB}'" 2>/dev/null)
    TABLES=$(ask "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA='${NOW:-$DB}'" 2>/dev/null)
    echo "SITE=$HOST $DB ${KB:--} ${TABLES:--} ${BEFORE:--} ${NOW:--} $(cat "$BASE/status/$HOST" 2>/dev/null | tr '\n' ' ')"
    sed "s/^/BACKUP=$HOST /" "$BASE/backups/$HOST/index" 2>/dev/null | tail -n 60
  done
}

packages() {
  [ -d /run/systemd/system ] || fail no-systemd 42
  BEFORE=$(have)
  if [ -n "$BEFORE" ] && [ ! -f "$BASE/made" ]; then fail not-ours 43; fi
  if systemctl is-active -q mariadb; then RAN=1; else RAN=0; fi
  # The package would start on it, and what follows takes accounts away.
  if left_data; then fail data-left 52; fi
  install -d -m 0755 "$BASE" "$BASE/sites" "$BASE/status" "$LIB" "$(conf_dir)"
  # Before the first start, so that it never listens on another address.
  CHANGED=$(put 0644 "$(conf_dir)/90-azproxy.cnf" <<AZ_CONF
# Written by azproxy (azproxy database). The server listens on the loopback address of this machine only: the other servers of the
# network reach it over the sealed link of azproxy, and no port is open to the internet.
[mysqld]
bind-address = 127.0.0.1
port = 3306
skip-name-resolve
local-infile = 0
character-set-server = utf8mb4
collation-server = utf8mb4_unicode_ci
max_connections = 250
max_allowed_packet = 1G
innodb_buffer_pool_size = ${POOL_MB}M
AZ_CONF
) || exit 41
  if [ -z "$BEFORE" ]; then
    # Written first: what follows is ours also when it breaks off.
    echo packages > "$BASE/made"
    if [ "$(manager)" = apt ]; then
      quiet apt-get -q -o DPkg::Lock::Timeout=600 update || { undone; note packages "$(printf '%s' "$LOG" | grep '^E:' | head -n 2)"; }
      quiet apt-get -q -y -o DPkg::Lock::Timeout=600 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --no-remove --no-install-recommends install mariadb-server || { undone; note packages "$(printf '%s' "$LOG" | grep '^E:' | head -n 2)"; }
    elif [ "$(manager)" = dnf ]; then
      quiet dnf -q -y install mariadb-server || { undone; note packages "$(printf '%s' "$LOG" | tail -n 2)"; }
    else
      rm -f "$BASE/made"; fail no-packages 44
    fi
    CHANGED=changed
  fi
  systemctl enable mariadb > /dev/null 2>&1
  if [ -n "$CHANGED" ] || ! systemctl is-active -q mariadb; then systemctl restart mariadb || note start "$(journalctl -u mariadb -n 3 -o cat --no-pager 2>/dev/null)"; fi
  running
  # What some packages bring for trying things out.
  if [ -z "$BEFORE" ]; then sql <<'AZ_SQL' || fail sql 45
DELETE FROM mysql.global_priv WHERE User='' OR (User='root' AND Host NOT IN ('localhost'));
DROP DATABASE IF EXISTS test;
DELETE FROM mysql.db WHERE Db='test' OR Db='test\\_%';
FLUSH PRIVILEGES;
AZ_SQL
  fi
  if cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | awk '$4 == "0A" {print $2}' | grep ':0CEA$' | grep -qv '^0100007F:'; then
    # It does not stay open; only one that ran before this call goes on as it was.
    [ "$RAN" = 1 ] || systemctl disable --now mariadb > /dev/null 2>&1
    fail listens-wide 46
  fi
  rm -f "$BASE/left"
  echo "VERSION=$(have)"
}

running() {
  N=0
  until ask 'SELECT 1' > /dev/null 2>&1; do
    N=$((N + 1)); [ "$N" -lt 60 ] || note start "$(journalctl -u mariadb -n 3 -o cat --no-pager 2>/dev/null)"
    sleep 1
  done
}

database() { # HOST, USER (also the name of the first database), HASH, GROUP, ROOT: the database and its user, who reaches nothing else
  mkdir -p "$BASE/sites"
  if [ -f "$BASE/sites/$HOST.conf" ]; then open; else DB=$USER; BEFORE=''; rm -f "$BASE/gone/$HOST"; fi
  sql <<AZ_SQL || fail sql 45
CREATE DATABASE IF NOT EXISTS \`$DB\` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci;
CREATE USER IF NOT EXISTS '$USER'@'127.0.0.1' IDENTIFIED BY PASSWORD '$HASH';
ALTER USER '$USER'@'127.0.0.1' IDENTIFIED BY PASSWORD '$HASH';
GRANT ALL PRIVILEGES ON \`$(escaped "$DB")\`.* TO '$USER'@'127.0.0.1';
AZ_SQL
  record "$DB" "$BEFORE"
  echo "DB=$DB"
}

where_it_is() { # HOST, ROOT: the database that the site uses, written down when it was not
  [ -f "$BASE/sites/$HOST.conf" ] || { echo NONE=1; return 0; }
  read_conf && RECORDED=$BEFORE
  open
  echo "DB=$DB"; echo "BEFORE=$BEFORE"; echo "MOVED=$MOVED"; echo "WAS_BEFORE=${RECORDED:-}"
  if [ -n "$(live)" ]; then echo LIVE=1; else echo LIVE=0; fi
}

timer() { # the two scripts and the clock of the backups
  TIMER=/etc/systemd/system/azproxy-database-backup
  printf '%s' "$NIGHTLY" | base64 -d | put 0755 "$LIB/backup" > /dev/null || exit 41
  printf '%s' "$PROOF" | base64 -d | put 0755 "$LIB/test" > /dev/null || exit 41
  put 0644 "$TIMER.service" > /dev/null <<AZ_UNIT
[Unit]
Description=Backup of the databases of azproxy
After=mariadb.service

[Service]
Type=oneshot
ExecStart=$LIB/backup
Nice=10
IOSchedulingClass=idle
AZ_UNIT
  put 0644 "$TIMER.timer" > /dev/null <<'AZ_UNIT'
[Unit]
Description=Backup of the databases of azproxy, every night

[Timer]
OnCalendar=*-*-* 02:30
RandomizedDelaySec=30min
Persistent=true

[Install]
WantedBy=timers.target
AZ_UNIT
  systemctl daemon-reload && systemctl enable --now azproxy-database-backup.timer > /dev/null 2>&1 || fail timer 47
}

restore() { # HOST, FROM, ROOT, SECRET (the file of the password): a new database with the rows of a backup; its name comes back as NEW
  open
  # What lies in a folder of azproxy is read as its user: a link there leads to nothing that this user cannot read himself.
  case "$FROM" in
    copy:*) DIR="$ROOT/copies/$HOST"; NAME="${FROM#copy:}"; READ="runuser -u $GROUP -- cat" ;;
    *) DIR="$BASE/backups/$HOST"; NAME="$FROM"; READ="cat" ;;
  esac
  FILE="$DIR/$NAME"
  SUM=$($READ "$DIR/index" 2>/dev/null | sed -n "s/^$NAME [0-9]* //p")
  $READ "$FILE" > /dev/null 2>&1 || fail no-backup 48
  [ -n "$SUM" ] && [ "$($READ "$FILE" | sha256sum | cut -c1-64)" = "$SUM" ] || fail backup-damaged 49
  # A full disk stops the site and the proxy, so the room is looked at first: the rows, their keys, and what the site needs meanwhile.
  [ "$(df -Pk "$DATA" | awk 'NR==2 {print $4}')" -gt $(($($READ "$FILE" | gzip -dc | wc -c) / 512 + 524288)) ] || fail room 56
  # A name that is free, and not the one the site stands on: when that database was dropped by hand, visitors would be on the new one while
  # it is still loading. Nothing that exists is ever dropped to make room: CREATE without IF NOT EXISTS is also what tells two calls apart
  # that run at the same moment.
  N=2; NEW=''
  while [ -z "$NEW" ]; do
    [ "$N" -lt 10000 ] || fail sql 45
    if [ "${USER}_r$N" != "$DB" ] && [ "${USER}_r$N" != "$BEFORE" ] && [ "$(ask "SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME='${USER}_r$N'")" = 0 ] && echo "CREATE DATABASE \`${USER}_r$N\` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci" | sql 2>/dev/null; then NEW="${USER}_r$N"; else ask 'SELECT 1' > /dev/null || fail sql 45; fi
    N=$((N + 1))
  done
  echo "GRANT ALL PRIVILEGES ON \`$(escaped "$NEW")\`.* TO '$USER'@'127.0.0.1'" | sql || fail sql 45
  # The file is read as the user of the site, by a program that may do nothing on this machine: what stands in it reaches this site alone.
  LOGIN=$(mktemp) && SAID=$(mktemp) || fail disk 41
  trap 'rm -f "$LOGIN" "$SAID"' EXIT
  trap 'exit 53' HUP INT TERM
  { echo '[client]'; printf 'password=%s\n' "$(runuser -u "$GROUP" -- cat "$SECRET")"; } > "$LOGIN"; chown nobody "$LOGIN"
  $READ "$FILE" | gzip -dc | runuser -u nobody -- mariadb --defaults-file="$LOGIN" --protocol=tcp -h 127.0.0.1 -P 3306 -u "$USER" --max-allowed-packet=1G --default-character-set=utf8mb4 "$NEW" > /dev/null 2> "$SAID"
  RC=$?
  WHY=$(head -c 280 "$SAID"); rm -f "$LOGIN" "$SAID"
  # A program that was killed says nothing.
  [ "$RC" = 0 ] || WHY="${WHY:-the load ended with status $RC}"
  $READ "$FILE" | gzip -dc | tail -n 1 | grep -q '^-- Dump completed' || WHY="${WHY:-the file is cut off}"
  WANT=$($READ "$FILE" | gzip -dc | grep -c '^CREATE TABLE ')
  GOT=$(ask "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA='$NEW' AND TABLE_TYPE='BASE TABLE'")
  # The one that was made a moment ago goes again when it is not whole.
  if [ -n "$WHY" ] || [ "$WANT" != "$GOT" ]; then echo "DROP DATABASE \`$NEW\`" | sql; note restore "${WHY:-$GOT of $WANT tables arrived}"; fi
  echo "NEW=$NEW"; echo "TABLES=$GOT"
}

others() { # the databases of the site but the one it uses
  ask "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME REGEXP '^${USER}(_r[0-9]+)?\$'" | grep -vx "$DB"
}

let_go() { # HOST, ROOT, KEEP (names): the databases from before earlier restores go. Each is saved and read back first, and stays when that
  # fails. The one from before the last restore stays, and what a server used until a moment ago (KEEP): a request may still write to it.
  open
  for ONE in $(others); do
    case " $BEFORE ${KEEP:-} " in *" $ONE "*) continue ;; esac
    if "$LIB/backup" --before "$ONE" "$HOST"; then echo "DROP DATABASE \`$ONE\`" | sql || fail sql 45; else echo "STAYS=$ONE"; fi
  done
}

save_all() { # HOST, ROOT: the last backups before a removal: of the database in use, and of each other one, whose rows may be in no backup
  open
  "$LIB/backup" --no-test "$HOST" || exit 51
  for ONE in $(others); do "$LIB/backup" --before "$ONE" "$HOST" || exit 51; done
}

update() {
  [ -f "$BASE/made" ] || fail not-ours 43
  BEFORE=$(have)
  if [ "$(manager)" = apt ]; then
    quiet apt-get -q -o DPkg::Lock::Timeout=600 update || note packages "$(printf '%s' "$LOG" | grep '^E:' | head -n 2)"
    WANTED=$(dpkg-query -W -f='${db:Status-Status} ${Package}\n' 'mariadb*' 'libmariadb*' 'galera-4' 2>/dev/null | sed -n 's/^installed //p')
    quiet apt-get -q -y -o DPkg::Lock::Timeout=600 -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --no-remove --only-upgrade --no-install-recommends install $WANTED || note packages "$(printf '%s' "$LOG" | grep '^E:' | head -n 2)"
  else
    quiet dnf -q -y upgrade 'mariadb*' || note packages "$(printf '%s' "$LOG" | tail -n 2)"
  fi
  systemctl is-active -q mariadb || systemctl start mariadb || note start "$(journalctl -u mariadb -n 3 -o cat --no-pager 2>/dev/null)"
  running
  echo "BEFORE=$BEFORE"; echo "VERSION=$(have)"
}

remove() { # HOST, USER, ROOT: every database of the site and its user; the backups stay, unless WITH_BACKUPS=1
  if [ -f "$BASE/sites/$HOST.conf" ]; then open; fi
  for ONE in $(ask "SELECT SCHEMA_NAME FROM information_schema.SCHEMATA WHERE SCHEMA_NAME REGEXP '^${USER}(_r[0-9]+)?\$'"); do
    echo "DROP DATABASE \`$ONE\`" | sql || fail sql 45
  done
  echo "DROP USER IF EXISTS '$USER'@'127.0.0.1'" | sql || fail sql 45
  rm -f "$BASE/sites/$HOST.conf" "$BASE/status/$HOST"
  if [ "$WITH_BACKUPS" = 1 ]; then remove_backups; else echo "KEPT=$BASE/backups/$HOST"; fi
  [ -z "$(ls "$BASE/sites")" ] || return 0
  # Nobody needs the server any more; a database that somebody else made keeps it here.
  systemctl disable --now azproxy-database-backup.timer > /dev/null 2>&1
  rm -f /etc/systemd/system/azproxy-database-backup.service /etc/systemd/system/azproxy-database-backup.timer "$LIB/backup" "$LIB/test"
  rmdir "$LIB" 2>/dev/null; systemctl daemon-reload
  OTHER=$(ask "SELECT COUNT(*) FROM information_schema.SCHEMATA WHERE SCHEMA_NAME NOT IN ('mysql','sys','information_schema','performance_schema')")
  if [ "$(cat "$BASE/made" 2>/dev/null)" != packages ] || [ "$OTHER" != 0 ]; then echo SERVER=stays; return 0; fi
  if [ "$(manager)" = apt ]; then
    WANTED=$(dpkg-query -W -f='${db:Status-Status} ${Package}\n' 'mariadb-server*' 2>/dev/null | sed -n 's/^installed //p')
    quiet apt-get -q -y -o DPkg::Lock::Timeout=600 remove $WANTED || note packages "$(printf '%s' "$LOG" | grep '^E:' | head -n 2)"
  else
    quiet dnf -q -y remove mariadb-server || note packages "$(printf '%s' "$LOG" | tail -n 2)"
  fi
  leave
  rm -f "$(conf_dir)/90-azproxy.cnf"
  echo SERVER=removed
}

remove_backups() { # HOST: says how old the oldest one was (OLDEST). Copies on other servers that are older are of another database, one that
  # was lost with its server for example. The word is kept, for a server that is off now and is told later.
  mkdir -p "$BASE/gone"
  if [ -s "$BASE/backups/$HOST/index" ]; then head -n 1 "$BASE/backups/$HOST/index" | cut -d' ' -f1 > "$BASE/gone/$HOST"; fi
  rm -r "$BASE/backups/${HOST:?}" 2>/dev/null
  echo "OLDEST=$(cat "$BASE/gone/$HOST" 2>/dev/null)"
}
