#!/bin/sh
# Written by azproxy (azproxy database). Loads the backup on the standard input into an empty server of its own, without a network and
# without a way to the real one, and says how many tables came out of it. Everything is in the private /tmp of its unit. It loads as a user
# with the name and the rights that the site's own has, as a restore does: what only root could load is found out tonight.
# usage: test USER < BACKUP
set -u
export LC_ALL=C
D=/tmp/data; S=/tmp/s
mkdir "$D" || exit 1
mariadb-install-db --no-defaults --datadir="$D" --auth-root-authentication-method=normal --skip-test-db > /tmp/install.log 2>&1 || { tail -n 3 /tmp/install.log >&2; exit 1; }
SERVER=$(command -v mariadbd || command -v mysqld || echo /usr/sbin/mariadbd)
[ -x "$SERVER" ] || SERVER=/usr/libexec/mariadbd
"$SERVER" --no-defaults --datadir="$D" --socket="$S" --pid-file=/tmp/pid --bind-address=127.0.0.1 --port=3306 --skip-name-resolve --skip-log-bin --max-allowed-packet=1G --innodb-buffer-pool-size=64M > /tmp/server.log 2>&1 &
PID=$!
N=0
until mariadb-admin --no-defaults -S "$S" -u root ping > /dev/null 2>&1; do
  N=$((N + 1)); [ "$N" -lt 120 ] && kill -0 "$PID" 2>/dev/null || { tail -n 3 /tmp/server.log >&2; exit 1; }
  sleep 0.5
done
mariadb --no-defaults -S "$S" -u root -e "CREATE DATABASE proof CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci; CREATE USER '$1'@'127.0.0.1'; GRANT ALL PRIVILEGES ON proof.* TO '$1'@'127.0.0.1'" || exit 1
gzip -dc | mariadb --no-defaults --protocol=tcp -h 127.0.0.1 -P 3306 -u "$1" --max-allowed-packet=1G --default-character-set=utf8mb4 proof || exit 1
TABLES=$(mariadb --no-defaults -S "$S" -u root -N -B -e "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA='proof' AND TABLE_TYPE='BASE TABLE'") || exit 1
# Every table is read once.
for T in $(mariadb --no-defaults -S "$S" -u root -N -B -e "SELECT HEX(TABLE_NAME) FROM information_schema.TABLES WHERE TABLE_SCHEMA='proof' AND TABLE_TYPE='BASE TABLE'"); do
  mariadb --no-defaults -S "$S" -u root -N -B proof -e "SET @t = CONCAT('SELECT COUNT(*) FROM \`', REPLACE(CONVERT(X'$T' USING utf8mb4), '\`', '\`\`'), '\`'); PREPARE q FROM @t; EXECUTE q" > /dev/null || exit 1
done
echo "TABLES=$TABLES"
mariadb-admin --no-defaults -S "$S" -u root shutdown > /dev/null 2>&1
wait "$PID"
exit 0
