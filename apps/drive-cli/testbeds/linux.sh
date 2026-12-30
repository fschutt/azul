#!/usr/bin/env bash
# The test bed of azdrive on a Linux computer: real databases, a real S3 server, a real systemd and a real cron.
# Run it on a throw-away computer (a CI runner, a VM): it installs packages, starts services and writes to /etc.
#
#   AZDRIVE=/path/to/azdrive apps/drive-cli/testbeds/linux.sh [bed ...]
#
# The beds: sqlite postgres sample mysql mariadb mongodb redis systemd cron container. With none named it runs all. It prints one line per check,
# `PASS name` or `FAIL name`, and ends with `TESTBED-RESULT PASS` or `TESTBED-RESULT FAIL`. The sources of every
# stand-in and the known deviations from a real deployment are in apps/drive-cli/testbeds/README.md.
set -uo pipefail
. "$(dirname "${BASH_SOURCE[0]}")/../../../libs/azci-tools/fetch.sh"

AZDRIVE="${AZDRIVE:?set AZDRIVE to the path of the azdrive program}"
case "$AZDRIVE" in /*) ;; *) AZDRIVE="$PWD/$AZDRIVE" ;; esac
WORK="${WORK:-$(mktemp -d)}"
BEDS=("$@")
[ ${#BEDS[@]} -gt 0 ] || BEDS=(sqlite postgres sample mysql mariadb mongodb redis systemd cron container)

S3_USER=azdriveadmin
S3_PASS=azdrivesecret123
S3_URL=http://127.0.0.1:9000
SECRET="$WORK/keys/backups.key"
PUBLIC="$WORK/keys/backups.pub"
FAILED=0

pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; FAILED=1; }
note() { echo "NOTE $*"; }
# check NAME COMMAND...: the command must end with 0.
check() { local name="$1"; shift; if "$@" >"$WORK/last.out" 2>&1; then pass "$name"; else fail "$name"; sed 's/^/  | /' "$WORK/last.out" | tail -20; fi; }
# status NAME CODE COMMAND...: the command must end with exactly this status.
status() {
  local name="$1" want="$2"; shift 2
  "$@" >"$WORK/last.out" 2>&1; local got=$?
  if [ "$got" -eq "$want" ]; then pass "$name"; else fail "$name (status $got, wanted $want)"; sed 's/^/  | /' "$WORK/last.out" | tail -20; fi
}
# equal NAME WANTED GOT
equal() { if [ "$2" = "$3" ]; then pass "$1"; else fail "$1 (wanted '$2', got '$3')"; fi; }
az() { "$AZDRIVE" "$@"; }
sudo_az() { sudo env "PATH=$PATH" "$AZDRIVE" "$@"; }
# A job of root starts a program that belongs to root, and nothing below the folder of this user.
ROOTS_AZDRIVE=/usr/local/bin/azdrive
roots_azdrive() { [ "$(stat -c %u "$AZDRIVE")" = 0 ] && ROOTS_AZDRIVE="$AZDRIVE" || sudo install -o root -g root -m 755 "$AZDRIVE" "$ROOTS_AZDRIVE"; }
apt_install() { sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$@" >/dev/null 2>&1 || { sudo apt-get update -qq >/dev/null 2>&1; sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -qq "$@" >/dev/null; }; }

mkdir -p "$WORK/keys"
chmod 700 "$WORK"

# --- the S3 server: versitygw, one Go binary over a folder, from the releases of github.com/versity/versitygw -
# (MinIO no longer publishes binaries or images: the download page answers 410 since 2025.) ---------------------
setup_s3() {
  if ! curl -s -m 5 -o /dev/null "$S3_URL/" 2>/dev/null; then
    local url="${VERSITYGW_URL:-https://github.com/versity/versitygw/releases/download/v1.12.0/versitygw_v1.12.0_Linux_x86_64.tar.gz}"
    note "s3: $url"
    curl -sfL --connect-timeout 30 --speed-limit 1000 --speed-time 60 "$url" | tar -xz --strip-components=1 -C "$WORK" || { fail "download of versitygw"; return 1; }
    mkdir -p "$WORK/s3data"
    ROOT_ACCESS_KEY=$S3_USER ROOT_SECRET_KEY=$S3_PASS nohup "$WORK/versitygw" --port 127.0.0.1:9000 posix "$WORK/s3data" >"$WORK/s3.log" 2>&1 &
    for _ in $(seq 1 60); do curl -s -m 5 -o /dev/null "$S3_URL/" 2>/dev/null && break; sleep 0.5; done
  fi
  check "the S3 server answers" curl -s -m 5 -o /dev/null "$S3_URL/"
  # The bucket is made with the AWS CLI (on the runners of GitHub; pip install awscli==1.46.3 elsewhere).
  command -v aws >/dev/null || python3 -m pip install --quiet --user awscli==1.46.3 >/dev/null 2>&1
  # fetch: the password of the S3 server that this script has started on this machine
  export AWS_ACCESS_KEY_ID=$S3_USER AWS_SECRET_ACCESS_KEY=$S3_PASS AWS_DEFAULT_REGION=us-east-1
  aws --endpoint-url "$S3_URL" s3 mb s3://azdrive >/dev/null 2>&1 || true
  check "the bucket is there" aws --endpoint-url "$S3_URL" s3 ls s3://azdrive
  [ -s "$WORK/s3.log" ] && tail -3 "$WORK/s3.log" | sed 's/^/  | /'
}

# --- keys and the login of this user -------------------------------------------------------------------------
setup_login() {
  check "keygen writes a secret key and a public key" az keygen backups --dir "$WORK/keys"
  printf '{"access_key_id":"%s","secret_access_key":"%s","expire":4102444800}\n' "$S3_USER" "$S3_PASS" >"$WORK/creds.json"
  chmod 600 "$WORK/creds.json"
  printf '{"version":1,"drive":"testbed","endpoint":"%s","region":"us-east-1","bucket":"azdrive","path_style":true}\n' "$S3_URL" >"$WORK/link.json"
  export AZDRIVE_CONFIG_DIR="$WORK/config" AZDRIVE_STATE_DIR="$WORK/state"
  mkdir -p "$AZDRIVE_CONFIG_DIR" "$AZDRIVE_STATE_DIR"
  chmod 700 "$AZDRIVE_CONFIG_DIR" "$AZDRIVE_STATE_DIR"
  check "login stores the link and checks it against the server" az login --from-link "$WORK/link.json" --credentials "$WORK/creds.json" --recipient "$PUBLIC"
  check "put seals a stream and get opens it with the secret key" bash -c "echo hello-testbed | '$AZDRIVE' put - testbed/hello.txt && [ \"\$('$AZDRIVE' get testbed/hello.txt - --secret-file '$SECRET')\" = hello-testbed ]"
}

# backup_roundtrip ENGINE SET RESTORE-TARGET... : verify the newest backup of the set.
verify_set() { check "$1: backup verify opens every chunk" az backup verify "$1" --secret-file "$SECRET"; }

# --- sqlite --------------------------------------------------------------------------------------------------
bed_sqlite() {
  command -v sqlite3 >/dev/null || apt_install sqlite3
  local db="$WORK/app.db"
  sqlite3 "$db" "create table orders(id integer primary key, note text); with recursive s(n) as (select 1 union all select n+1 from s where n<5000) insert into orders select n, 'row ' || n from s;"
  check "sqlite: backup db sqlite" az backup db sqlite "$db" --set app
  verify_set app
  local copy="$WORK/restored/app.db"
  mkdir -p "$WORK/restored"
  check "sqlite: restore db into a new file" az restore db sqlite app --to "$copy" --secret-file "$SECRET"
  equal "sqlite: the restored file holds the same rows" 5000 "$(sqlite3 "$copy" 'select count(*) from orders')"
  equal "sqlite: and passes the integrity check" ok "$(sqlite3 "$copy" 'pragma integrity_check')"
  status "sqlite: a file that is there is refused (73)" 73 az restore db sqlite app --to "$copy" --secret-file "$SECRET"
  check "sqlite: --overwrite-confirm restores into it" az restore db sqlite app --to "$copy" --overwrite-confirm "$copy" --secret-file "$SECRET"
  check "sqlite: backup db sqlite --method dump" az backup db sqlite "$db" --method dump --set app-sql
  check "sqlite: restore of the SQL dump into a new file" az restore db sqlite app-sql --to "$WORK/restored/from-sql.db" --secret-file "$SECRET"
  equal "sqlite: the SQL restore holds the same rows" 5000 "$(sqlite3 "$WORK/restored/from-sql.db" 'select count(*) from orders')"
  status "sqlite: a backup host with no secret key cannot restore (78)" 78 env -u AZDRIVE_SECRET_FILE "$AZDRIVE" restore db sqlite app --to "$WORK/restored/none.db"
}

# --- postgres ------------------------------------------------------------------------------------------------
bed_postgres() {
  command -v pg_dump >/dev/null || apt_install postgresql postgresql-client
  sudo systemctl start postgresql >/dev/null 2>&1 || sudo service postgresql start >/dev/null 2>&1 || true
  for _ in $(seq 1 30); do pg_isready -q -h 127.0.0.1 && break; sleep 1; done
  check "postgres: the server answers" pg_isready -h 127.0.0.1
  local pw="$WORK/pg.pw"; printf 'azd-pg-secret\n' >"$pw"; chmod 600 "$pw"
  (cd / && sudo -u postgres psql -qc "drop database if exists shop_copy" -c "drop database if exists shop" -c "drop role if exists azd" -c "drop role if exists azr" >/dev/null 2>&1)
  (cd / && sudo -u postgres psql -qc "create role azd login password 'azd-pg-secret' createdb" -c "create role azr login password 'azd-pg-secret' createdb" -c "create database shop owner azd" >/dev/null)
  PGPASSWORD=azd-pg-secret psql -q -h 127.0.0.1 -U azd -d shop -c "create table orders(id int primary key, note text); insert into orders select g, 'row ' || g from generate_series(1,5000) g;" >/dev/null
  check "postgres: backup db postgres with a password file" az backup db postgres shop --set postgres-shop --host 127.0.0.1 --user azd --password-file "$pw"
  verify_set postgres-shop
  status "postgres: a user that owns another database is refused (2)" 2 az restore db postgres postgres-shop --to shop_copy --host 127.0.0.1 --user azd --password-file "$pw" --secret-file "$SECRET"
  check "postgres: restore db into a new database" az restore db postgres postgres-shop --to shop_copy --host 127.0.0.1 --user azr --password-file "$pw" --secret-file "$SECRET"
  equal "postgres: the new database holds the same rows" 5000 "$(PGPASSWORD=azd-pg-secret psql -tA -h 127.0.0.1 -U azr -d shop_copy -c 'select count(*) from orders')"
  status "postgres: a database that is there is refused (73)" 73 az restore db postgres postgres-shop --to shop_copy --host 127.0.0.1 --user azr --password-file "$pw" --secret-file "$SECRET"
  PGPASSWORD=azd-pg-secret psql -q -h 127.0.0.1 -U azr -d shop_copy -c "delete from orders where id > 10" >/dev/null
  check "postgres: --overwrite-confirm restores into it" az restore db postgres postgres-shop --to shop_copy --overwrite-confirm shop_copy --host 127.0.0.1 --user azr --password-file "$pw" --secret-file "$SECRET"
  equal "postgres: and the rows are back" 5000 "$(PGPASSWORD=azd-pg-secret psql -tA -h 127.0.0.1 -U azr -d shop_copy -c 'select count(*) from orders')"
  note "postgres: $(pg_dump --version)"
}

# --- mysql ---------------------------------------------------------------------------------------------------
mysql_admin() { sudo mysql "$@" 2>/dev/null || mysql -uroot -proot "$@"; }
bed_mysql() {
  command -v mysqldump >/dev/null || apt_install mysql-server mysql-client
  sudo systemctl start mysql >/dev/null 2>&1 || sudo service mysql start >/dev/null 2>&1 || true
  for _ in $(seq 1 30); do mysql_admin -e 'select 1' >/dev/null 2>&1 && break; sleep 1; done
  check "mysql: the server answers" mysql_admin -e 'select 1'
  local pw="$WORK/mysql.pw"; printf 'azd-my-secret\n' >"$pw"; chmod 600 "$pw"
  mysql_admin -e "drop database if exists shop; drop database if exists shop_copy; drop user if exists 'azd'@'%'; drop user if exists 'azr'@'%'; create database shop; create user 'azd'@'%' identified by 'azd-my-secret'; grant all on shop.* to 'azd'@'%'; create user 'azr'@'%' identified by 'azd-my-secret'; grant all on \`shop\\_copy\`.* to 'azr'@'%'; grant process, show_routine on *.* to 'azd'@'%';" >/dev/null 2>&1
  mysql_admin -e "set session cte_max_recursion_depth=10000; create table shop.orders(id int primary key, note text); insert into shop.orders with recursive s(n) as (select 1 union all select n+1 from s where n<5000) select n, concat('row ', n) from s;" >/dev/null 2>&1
  check "mysql: backup db mysql with a password file" az backup db mysql shop --set mysql-shop --host 127.0.0.1 --user azd --password-file "$pw"
  verify_set mysql-shop
  status "mysql: a user that reaches another database is refused (2)" 2 az restore db mysql mysql-shop --to shop_copy --host 127.0.0.1 --user azd --password-file "$pw" --secret-file "$SECRET"
  check "mysql: restore db into a new database" az restore db mysql mysql-shop --to shop_copy --host 127.0.0.1 --user azr --password-file "$pw" --secret-file "$SECRET"
  equal "mysql: the new database holds the same rows" 5000 "$(mysql_admin -N -e 'select count(*) from shop_copy.orders')"
  status "mysql: a database that is there is refused (73)" 73 az restore db mysql mysql-shop --to shop_copy --host 127.0.0.1 --user azr --password-file "$pw" --secret-file "$SECRET"
  note "mysql: $(mysqldump --version)"
}

# --- redis ---------------------------------------------------------------------------------------------------
bed_redis() {
  command -v redis-cli >/dev/null || apt_install redis-server redis-tools
  sudo systemctl start redis-server >/dev/null 2>&1 || sudo service redis-server start >/dev/null 2>&1 || true
  for _ in $(seq 1 30); do redis-cli -h 127.0.0.1 ping >/dev/null 2>&1 && break; sleep 1; done
  check "redis: the server answers" redis-cli -h 127.0.0.1 ping
  redis-cli -h 127.0.0.1 set testbed-key testbed-value >/dev/null
  check "redis: backup db redis (redis-cli --rdb)" az backup db redis --set redis-server --host 127.0.0.1
  verify_set redis-server
  check "redis: restore db into a new file" az restore db redis redis-server --to "$WORK/restored/dump.rdb" --secret-file "$SECRET"
  equal "redis: the file is a redis dump" REDIS "$(head -c 5 "$WORK/restored/dump.rdb")"
  status "redis: a file that is there is refused (73)" 73 az restore db redis redis-server --to "$WORK/restored/dump.rdb" --secret-file "$SECRET"
  note "redis: $(redis-cli --version)"
}

# --- systemd -------------------------------------------------------------------------------------------------
bed_systemd() {
  command -v systemctl >/dev/null && [ -d /run/systemd/system ] || { note "systemd: not running here, the bed is skipped"; return 0; }
  command -v sqlite3 >/dev/null || apt_install sqlite3
  local db="$WORK/svc.db"
  roots_azdrive
  sqlite3 "$db" "create table t(a); insert into t values (1);"
  sudo_az login --system --from-link "$WORK/link.json" --credentials "$WORK/creds.json" --recipient "$PUBLIC" >"$WORK/last.out" 2>&1 && pass "systemd: login --system writes /etc/azdrive" || { fail "systemd: login --system"; cat "$WORK/last.out"; return 0; }
  status "systemd: a dry run changes nothing" 0 sudo_az hook install nightly --run-as root --exe "$ROOTS_AZDRIVE" --at 03:15 -- backup db sqlite "$db" --set svc
  [ ! -e /etc/systemd/system/azdrive-nightly.timer ] && pass "systemd: the dry run wrote no unit" || fail "systemd: the dry run wrote a unit"
  check "systemd: hook install --yes" sudo_az hook install nightly --run-as root --exe "$ROOTS_AZDRIVE" --at 03:15 --yes -- backup db sqlite "$db" --set svc
  check "systemd: the service file passes systemd-analyze verify" sudo systemd-analyze verify /etc/systemd/system/azdrive-nightly.service
  check "systemd: the timer file passes systemd-analyze verify" sudo systemd-analyze verify /etc/systemd/system/azdrive-nightly.timer
  check "systemd: the timer is enabled" systemctl is-enabled azdrive-nightly.timer
  check "systemd: the timer is waiting" bash -c "systemctl list-timers --all | grep -q azdrive-nightly"
  check "systemd: hook install again changes nothing" bash -c "sudo env PATH=$PATH '$AZDRIVE' hook install nightly --run-as root --exe '$ROOTS_AZDRIVE' --at 03:15 --yes -- backup db sqlite '$db' --set svc 2>&1 | grep -q 'unchanged'"
  check "systemd: the service runs the backup" sudo systemctl start azdrive-nightly.service
  check "systemd: and the backup is on the drive" bash -c "'$AZDRIVE' backup list svc | grep -q 'svc'"
  check "systemd: hook status shows the job" bash -c "sudo env PATH=$PATH '$AZDRIVE' hook status nightly | grep -q 'nightly: systemd'"
  check "systemd: hook uninstall --yes" sudo_az hook uninstall nightly --yes
  [ ! -e /etc/systemd/system/azdrive-nightly.timer ] && pass "systemd: the timer file is gone" || fail "systemd: the timer file is still there"
  status "systemd: uninstall of a job that is not there ends well" 0 sudo_az hook uninstall nightly --yes
  sudo rm -rf /etc/azdrive
}

# --- cron ----------------------------------------------------------------------------------------------------
bed_cron() {
  command -v sqlite3 >/dev/null || apt_install sqlite3
  command -v crontab >/dev/null || apt_install cron
  local db="$WORK/cron.db"
  roots_azdrive
  sqlite3 "$db" "create table t(a); insert into t values (1);"
  sudo_az login --system --from-link "$WORK/link.json" --credentials "$WORK/creds.json" --recipient "$PUBLIC" >/dev/null 2>&1
  check "cron: hook install --scheduler cron writes a file of /etc/cron.d" sudo_az hook install cronjob --run-as root --exe "$ROOTS_AZDRIVE" --scheduler cron --at 04:20 --yes -- backup db sqlite "$db" --set cron
  check "cron: the file carries the marker" grep -q "azdrive-hook v1 job=cronjob" /etc/cron.d/azdrive-cronjob
  equal "cron: the file is mode 644 and not writable by others" 644 "$(stat -c %a /etc/cron.d/azdrive-cronjob)"
  local line; line="$(grep -v '^#' /etc/cron.d/azdrive-cronjob | grep 'backup run' | head -1)"
  equal "cron: the time fields say 04:20 every day" "20 4 * * *" "$(echo "$line" | awk '{print $1,$2,$3,$4,$5}')"
  # What cron does: the user column, then the command through /bin/sh with the PATH of the file.
  local command; command="$(echo "$line" | cut -d' ' -f7-)"
  check "cron: the command of the line runs the backup" sudo env -i PATH="/usr/bin:/bin" HOME=/root /bin/sh -c "$command"
  check "cron: and the backup is on the drive" bash -c "'$AZDRIVE' backup list cron | grep -q cron"
  check "cron: hook status sees it" bash -c "sudo env PATH=$PATH '$AZDRIVE' hook status cronjob | grep -q 'cronjob: cron'"
  check "cron: hook uninstall --yes" sudo_az hook uninstall cronjob --yes
  [ ! -e /etc/cron.d/azdrive-cronjob ] && pass "cron: the file is gone" || fail "cron: the file is still there"
  # The crontab of a user: a marked block, the other lines stay.
  (crontab -l 2>/dev/null; echo "# my own line"; echo "5 5 * * * /bin/true") | crontab -
  check "cron: a user hook adds a block and keeps the other lines" az hook install usercron --user --scheduler cron --yes -- backup db sqlite "$db" --set usercron
  check "cron: the block is in the crontab" bash -c "crontab -l | grep -q 'BEGIN azdrive-hook v1 job=usercron'"
  check "cron: the other lines are still there" bash -c "crontab -l | grep -q '5 5 \* \* \* /bin/true'"
  check "cron: hook uninstall --user removes only the block" az hook uninstall usercron --user --yes
  check "cron: the block is gone and the other lines stay" bash -c "! crontab -l | grep -q azdrive-hook && crontab -l | grep -q '# my own line'"
  sudo rm -rf /etc/azdrive
}

# --- mariadb: the server and its own client tools in the official image, azdrive mounted into it -------------------
bed_mariadb() {
  command -v docker >/dev/null || { note "mariadb: no docker here, the bed is skipped"; return 0; }
  # The container shares the network of this computer, so 3306 must be free.
  sudo systemctl stop mysql >/dev/null 2>&1 || true
  docker rm -f azd-maria >/dev/null 2>&1
  printf 'azd-maria-secret\n' >"$WORK/maria.pw"; chmod 600 "$WORK/maria.pw"
  docker run -d --name azd-maria --network host -e MARIADB_ROOT_PASSWORD=azd-maria-secret -e MARIADB_DATABASE=shop \
    -v "$AZDRIVE:/usr/local/bin/azdrive:ro" -v "$WORK:$WORK" mariadb:11 >/dev/null || { fail "mariadb: the container starts"; return 0; }
  for _ in $(seq 1 60); do docker exec azd-maria mariadb-admin -uroot -pazd-maria-secret -h127.0.0.1 ping >/dev/null 2>&1 && break; sleep 1; done
  check "mariadb: the server answers" docker exec azd-maria mariadb-admin -uroot -pazd-maria-secret -h127.0.0.1 ping
  docker exec azd-maria mariadb -uroot -pazd-maria-secret -h127.0.0.1 shop -e "create table orders(id int primary key, note text); insert into orders select seq, concat('row ', seq) from seq_1_to_5000;" >/dev/null 2>&1
  inside() { docker exec -e AZDRIVE_CONFIG_DIR="$WORK/config" -e AZDRIVE_STATE_DIR="$WORK/state-maria" azd-maria azdrive "$@"; }
  check "mariadb: backup db mariadb with a password file (mariadb-dump)" inside backup db mariadb shop --set mariadb-shop --host 127.0.0.1 --user root --password-file "$WORK/maria.pw"
  check "mariadb: backup verify opens every chunk" inside backup verify mariadb-shop --secret-file "$SECRET"
  if grep -q 'mariadb-dump' <<< "$(inside backup verify mariadb-shop --secret-file "$SECRET" --json)"; then pass "mariadb: the dump tool was mariadb-dump"; else fail "mariadb: the dump tool was not mariadb-dump"; fi
  check "mariadb: restore db into a new database" inside restore db mariadb mariadb-shop --to shop_copy --with-access-to-other-databases --host 127.0.0.1 --user root --password-file "$WORK/maria.pw" --secret-file "$SECRET"
  equal "mariadb: the new database holds the same rows" 5000 "$(docker exec azd-maria mariadb -uroot -pazd-maria-secret -h127.0.0.1 -N -e 'select count(*) from shop_copy.orders' 2>/dev/null)"
  status "mariadb: a database that is there is refused (73)" 73 inside restore db mariadb mariadb-shop --to shop_copy --with-access-to-other-databases --host 127.0.0.1 --user root --password-file "$WORK/maria.pw" --secret-file "$SECRET"
  note "mariadb: $(docker exec azd-maria mariadb-dump --version)"
  docker rm -f azd-maria >/dev/null 2>&1
}

# --- mongodb: the official image, the database tools from the download page of MongoDB ---------------------------
bed_mongodb() {
  command -v docker >/dev/null || { note "mongodb: no docker here, the bed is skipped"; return 0; }
  if ! command -v mongodump >/dev/null; then
    fetch https://fastdl.mongodb.org/tools/db/mongodb-database-tools-ubuntu2204-x86_64-100.9.4.deb 041e939a99a5b169930b705b8d422c748364aa293fdec0e0da47c5708e36f5dd "$WORK/mongotools.deb" && sudo dpkg -i "$WORK/mongotools.deb" >/dev/null 2>&1 || { fail "mongodb: install of the database tools"; return 0; }
  fi
  docker rm -f azd-mongo >/dev/null 2>&1
  docker run -d --name azd-mongo -p 127.0.0.1:27017:27017 mongo:7 >/dev/null || { fail "mongodb: the container starts"; return 0; }
  for _ in $(seq 1 60); do grep -q 1 <<< "$(docker exec azd-mongo mongosh --quiet --eval 'db.runCommand({ping:1}).ok' 2>/dev/null)" && break; sleep 1; done
  check "mongodb: the server answers" bash -c "docker exec azd-mongo mongosh --quiet --eval 'db.runCommand({ping:1}).ok' | grep -q 1"
  docker exec azd-mongo mongosh --quiet --eval 'db.getSiblingDB("shop").orders.insertMany(Array.from({length:5000},(_, i)=>({_id:i, note:"row "+i})))' >/dev/null 2>&1
  check "mongodb: backup db mongodb (mongodump --archive)" az backup db mongodb shop --set mongodb-shop --host 127.0.0.1
  verify_set mongodb-shop
  note "mongodb: restore db needs mongosh and is tested in restore.sh; here the backup is read with get and given to mongorestore"
  local key; key="$(az backup list mongodb-shop --json | head -1 | sed 's/.*"key":"\([^"]*\)".*/\1/')"
  check "mongodb: get - | mongorestore --archive restores it under another name" bash -c "'$AZDRIVE' get '$key' - --secret-file '$SECRET' | mongorestore --quiet --archive --host 127.0.0.1 --nsFrom 'shop.*' --nsTo 'shop_copy.*'"
  equal "mongodb: the new database holds the same documents" 5000 "$(docker exec azd-mongo mongosh --quiet --eval 'db.getSiblingDB("shop_copy").orders.countDocuments({})' 2>/dev/null)"
  note "mongodb: $(mongodump --version | head -1)"
  docker rm -f azd-mongo >/dev/null 2>&1
}

# --- a container with cron and no systemd: the scheduler is found, not asked for ---------------------------------
bed_container() {
  command -v docker >/dev/null || { note "container: no docker here, the bed is skipped"; return 0; }
  local script="$WORK/container.sh"
  cat >"$script" <<'INNER'
set -eu
export DEBIAN_FRONTEND=noninteractive
# the program belongs to root, as after an installation
install -o root -g root -m 755 /mnt/azdrive /usr/local/bin/azdrive
apt-get update -qq >/dev/null && apt-get install -y -qq cron sqlite3 ca-certificates >/dev/null
sqlite3 /tmp/c.db "create table t(a); insert into t values (1);"
export AZDRIVE_CONFIG_DIR=/etc/azdrive
azdrive login --system --from-link "$WORK/link.json" --credentials "$WORK/creds.json" --recipient "$WORK/keys/backups.pub" >/dev/null
test ! -d /run/systemd/system && echo "PASS container: there is no systemd here"
# shell: this script runs in the container with `set -eu`, without pipefail
azdrive hook install nightly --run-as root --yes -- backup db sqlite /tmp/c.db --set ctr 2>&1 | grep -q "cron (system)" && echo "PASS container: the scheduler found is cron"
test -f /etc/cron.d/azdrive-nightly && echo "PASS container: /etc/cron.d/azdrive-nightly is there"
line="$(grep -v '^#' /etc/cron.d/azdrive-nightly | grep 'backup run' | head -1)"
command="$(echo "$line" | cut -d' ' -f7-)"
env -i PATH=/usr/bin:/bin HOME=/root /bin/sh -c "$command" && echo "PASS container: the cron line runs the backup"
# shell: this script runs in the container with `set -eu`, without pipefail
azdrive backup list ctr | grep -q ctr && echo "PASS container: and the backup is on the drive"
azdrive hook uninstall nightly --yes >/dev/null && test ! -e /etc/cron.d/azdrive-nightly && echo "PASS container: hook uninstall removes the file"
INNER
  docker run --rm --network host -e WORK="$WORK" -v "$AZDRIVE:/mnt/azdrive:ro" -v "$WORK:$WORK" debian:12-slim bash "$script" >"$WORK/container.out" 2>&1
  local code=$?
  cat "$WORK/container.out" | grep -E '^(PASS|FAIL)' || true
  [ "$code" -eq 0 ] && [ "$(grep -c '^PASS' "$WORK/container.out")" -ge 6 ] && pass "container: the whole script ended well" || { fail "container: the script (status $code)"; tail -20 "$WORK/container.out" | sed 's/^/  | /'; }
}

# --- sample: one real session, printed as it ran. The page of the storage server shows lines of this output. It needs the
# postgres bed before it. Every command is a check too: the bed fails when one of them does not end well. -----------
show() {
  echo "SAMPLE \$ azdrive ${*:2}"
  "$@" >"$WORK/last.out" 2>&1; local got=$?
  sed 's/^/SAMPLE | /' "$WORK/last.out"
  [ "$got" -eq 0 ] && pass "sample: ${*:2}" || fail "sample: ${*:2} (status $got)"
}
bed_sample() {
  if ! grep -q postgres-shop <<< "$(az backup list postgres-shop 2>/dev/null)"; then note "sample: no backup of postgres-shop, the postgres bed was not run before: skipped"; return 0; fi
  local pw="$WORK/pg.pw"
  cd "$WORK" || return 0
  show az whoami
  show az backup detect
  show az backup db postgres shop --set postgres-shop --host 127.0.0.1 --user azd --password-file "$pw" --keep-last 7
  show az backup list postgres-shop
  show az backup verify postgres-shop --secret-file "$SECRET"
  show az restore db postgres postgres-shop --to shop_sample --host 127.0.0.1 --user azr --password-file "$pw" --secret-file "$SECRET"
  show az backup prune postgres-shop --keep-last 1 --dry-run
  show az hook install nightly --user --at 03:15 -- backup db postgres shop --host 127.0.0.1 --user azd --password-file "$pw" --keep-daily 7
  echo "SAMPLE \$ azdrive restore db postgres postgres-shop --to shop_sample ... (again, the database is there)"
  az restore db postgres postgres-shop --to shop_sample --host 127.0.0.1 --user azr --password-file "$pw" --secret-file "$SECRET" 2>&1 | sed 's/^/SAMPLE | /'
  echo "SAMPLE | exit status ${PIPESTATUS[0]}"
  (cd / && sudo -u postgres psql -qc "drop database if exists shop_sample" >/dev/null 2>&1)
  cd - >/dev/null || true
}

echo "TESTBED azdrive $("$AZDRIVE" version 2>&1 | head -1) on $(uname -sr), work folder $WORK"
setup_s3 || true
setup_login
for bed in "${BEDS[@]}"; do
  echo "BED $bed"
  case "$bed" in
    sqlite) bed_sqlite ;; postgres) bed_postgres ;; sample) bed_sample ;; mysql) bed_mysql ;; redis) bed_redis ;;
    systemd) bed_systemd ;; cron) bed_cron ;; mariadb) bed_mariadb ;; mongodb) bed_mongodb ;; container) bed_container ;;
    *) fail "no bed called $bed" ;;
  esac
done
if [ "$FAILED" -eq 0 ]; then echo "TESTBED-RESULT PASS"; else echo "TESTBED-RESULT FAIL"; exit 1; fi
