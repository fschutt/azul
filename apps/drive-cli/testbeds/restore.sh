#!/usr/bin/env bash
# The restore bed of azdrive: back up, damage, restore, compare, with real servers in user space. No root, no packages, own ports.
#
#   AZDRIVE=/path/to/azdrive DB=/path/to/the/databases testbeds/restore.sh [bed ...]
#
# DB holds what testbeds/README.md names: pg/bin (PostgreSQL), mariadb/bin (MariaDB), mongod/bin, mongotools/bin, mongosh/bin
# (MongoDB) and bin/ (sqlite3, redis-server, redis-cli, versitygw).
# The beds: postgres mariadb mongodb redis sqlite folder moving servers abort diskfull changing schedule. It prints PASS or FAIL for each check and ends with RESTORE-RESULT.
set -uo pipefail
AZDRIVE="${AZDRIVE:?}"; DB="${DB:?}"
WORK="${WORK:-$(mktemp -d)}"; mkdir -p "$WORK/keys"; chmod 700 "$WORK"
BEDS=("$@"); [ ${#BEDS[@]} -gt 0 ] || BEDS=(postgres mariadb mongodb redis sqlite folder moving servers abort diskfull changing schedule)
export PATH="$DB/bin:$DB/pg/bin:$DB/mongotools/bin:$DB/mongosh/bin:$PATH:$DB/mariadb/bin" LC_ALL=C.UTF-8 HOME="$WORK"
PORT="${PORT:-38110}"; FAILED=0; PIDS=()
pass() { echo "PASS $*"; }
fail() { echo "FAIL $*"; FAILED=1; }
check() { local n="$1"; shift; if "$@" >"$WORK/last.out" 2>&1; then pass "$n"; else fail "$n"; tail -15 "$WORK/last.out" | sed 's/^/  | /'; fi; }
status() { local n="$1" want="$2"; shift 2; "$@" >"$WORK/last.out" 2>&1; local got=$?; if [ $got -eq "$want" ]; then pass "$n"; else fail "$n (status $got, wanted $want)"; tail -15 "$WORK/last.out" | sed 's/^/  | /'; fi; }
equal() { if [ "$2" = "$3" ] && [ -n "$2" ]; then pass "$1"; else fail "$1"; printf '  | wanted %.300s\n  | got    %.300s\n' "$2" "$3"; fi; }
said() { if grep -q -- "$2" "$WORK/last.out"; then pass "$1"; else fail "$1"; tail -5 "$WORK/last.out" | sed 's/^/  | /'; fi; }
wait_for() { for _ in $(seq 1 120); do "$@" >/dev/null 2>&1 && return 0; sleep 0.5; done; return 1; }
stop() { for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done; wait 2>/dev/null; }
trap stop EXIT
az() { "$AZDRIVE" "$@"; }
SECRET="$WORK/keys/backups.key"
printf 'pw-bed-7f3a"x\n' >"$WORK/db.pw"; chmod 600 "$WORK/db.pw"; PW="$(cat "$WORK/db.pw")"

setup() {
  mkdir -p "$WORK/s3data/azdrive"
  ROOT_ACCESS_KEY=bed ROOT_SECRET_KEY=bedsecret123 versitygw --port 127.0.0.1:$PORT posix "$WORK/s3data" >"$WORK/s3.log" 2>&1 &
  PIDS+=($!)
  wait_for curl -s -o /dev/null "http://127.0.0.1:$PORT/" || fail "the S3 server answers"
  az keygen backups --dir "$WORK/keys" >/dev/null 2>&1
  printf '{"access_key_id":"bed","secret_access_key":"bedsecret123","expire":4102444800}\n' >"$WORK/creds.json"; chmod 600 "$WORK/creds.json"
  printf '{"version":1,"drive":"bed","endpoint":"http://127.0.0.1:%s","region":"us-east-1","bucket":"azdrive","path_style":true}\n' "$PORT" >"$WORK/link.json"
  export AZDRIVE_CONFIG_DIR="$WORK/config" AZDRIVE_STATE_DIR="$WORK/state"; mkdir -p -m 700 "$WORK/config" "$WORK/state"
  check "login against the S3 server" az login --from-link "$WORK/link.json" --credentials "$WORK/creds.json" --recipient "$WORK/keys/backups.pub"
}
# No password in the arguments of any program while a command runs: a watcher reads every command line.
watch_args() {
  ( while :; do cat /proc/[0-9]*/cmdline 2>/dev/null | tr '\0' ' ' | grep -a -F -m1 'pw-bed-7f3a' | grep -a -v 'grep' >>"$WORK/leaks"; sleep 0.02; done ) &
  WATCH=$!; : >"$WORK/leaks"
}
no_leaks() { kill "$WATCH" 2>/dev/null; if [ -s "$WORK/leaks" ]; then fail "$1: no password in a command line"; else pass "$1: no password in a command line"; fi; }

SRV=(--host 127.0.0.1 --user bed --password-file "$WORK/db.pw")
# The user of the restore tests: it reaches scratch databases only.
TST=(--host 127.0.0.1 --user tester --password-file "$WORK/db.pw")
# forged ENGINE SET FILE: a backup as somebody makes it who has the public key: a dump tool of his own prints FILE.
forged() {
  mkdir -p "$WORK/forged"
  printf '#!/bin/sh\ncase "$1" in --version) echo forged;; *) cat "%s";; esac\n' "$3" >"$WORK/forged/$4"; chmod 755 "$WORK/forged/$4"
  PATH="$WORK/forged:$PATH" az backup db "$1" "${5:-evil}" --set "$2" ${6:+--method "$6"} >/dev/null 2>&1
}
field() { python3 -I -c 'import json,sys; print(json.loads(open(sys.argv[1]).readline())[sys.argv[2]])' "$WORK/last.out" "$1"; }

bed_postgres() {
  local p=$((PORT+1)) d="$WORK/pg"
  initdb -D "$d" -U bed --pwfile="$WORK/db.pw" --auth=scram-sha-256 -E UTF8 --locale=C >/dev/null 2>&1
  postgres -D "$d" -p $p -c listen_addresses=127.0.0.1 -c unix_socket_directories="$d" >"$WORK/pg.log" 2>&1 & PIDS+=($!)
  wait_for pg_isready -h 127.0.0.1 -p $p
  q() { PGPASSWORD="$PW" psql -XtA -h 127.0.0.1 -p $p -U bed -d "$1" -c "$2"; }
  dump() { PGPASSWORD="$PW" pg_dump -h 127.0.0.1 -p $p -U bed --no-owner "$1" | grep -v '^\\\(un\)\?restrict' | sha256sum; }
  q postgres 'create database shop' >/dev/null
  q shop "create table orders(id int primary key, note text, at timestamptz default '2026-01-01', b bytea); insert into orders select g, 'row '||g||E'\\n\\t\\\\ \"quoted\" ä', '2026-01-01', decode(md5(g::text),'hex') from generate_series(1,20000) g; create table \"Odd \"\"Name\"(x int); insert into \"Odd \"\"Name\" values (1),(2); create schema s; create table s.t(j jsonb); insert into s.t values ('{\"a\":1}'); create view v as select count(*) n from orders; create index on orders(note); create function f() returns int language sql as 'select 1'; create sequence sq start 77" >/dev/null
  q postgres "create role tester login createdb password '$PW'; create role keeper" >/dev/null
  q shop "grant select on orders to keeper; create publication pub for table orders" >/dev/null 2>&1
  local before; before="$(dump shop)"
  local P=("${SRV[@]}" --port $p) T=("${TST[@]}" --port $p)
  watch_args
  check "postgres: backup db" az backup db postgres shop --set postgres-shop "${P[@]}"
  status "postgres: a superuser is refused for the restore test" 2 az backup verify postgres-shop --restore-test --secret-file "$SECRET" "${P[@]}"
  said "postgres: and the reason is named" "the powers of a superuser"
  # Rights that show no other database: a role that can become a superuser, and one that runs programs on the server.
  q postgres "create role hidden login createdb password '$PW'; grant bed to hidden; create role runner login createdb password '$PW'; grant pg_execute_server_program to runner" >/dev/null
  status "postgres: a user that can become a superuser is refused" 2 az backup verify postgres-shop --restore-test --secret-file "$SECRET" --host 127.0.0.1 --port $p --user hidden --password-file "$WORK/db.pw"
  status "postgres: a user that runs programs on the server is refused" 2 az backup verify postgres-shop --restore-test --secret-file "$SECRET" --host 127.0.0.1 --port $p --user runner --password-file "$WORK/db.pw"
  said "postgres: and the role is named" "pg_execute_server_program"
  check "postgres: verify --restore-test" az backup verify postgres-shop --restore-test --secret-file "$SECRET" "${T[@]}"
  said "postgres: 3 tables and 20003 rows were counted" "3 tables with 20003 rows came back"
  equal "postgres: the scratch database is gone" "postgres shop" "$(q postgres "select datname from pg_database where not datistemplate order by 1" | xargs)"
  equal "postgres: the test left the live database as it was" "$before" "$(dump shop)"
  q shop "delete from orders where id % 3 = 0; update orders set note = 'damaged'; drop table s.t" >/dev/null
  status "postgres: a database that is there is refused" 73 az restore db postgres postgres-shop --to shop --secret-file "$SECRET" "${P[@]}"
  check "postgres: restore over the damaged database" az restore db postgres postgres-shop --to shop --overwrite-confirm shop --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  equal "postgres: the restored database is equal" "$before" "$(dump shop)"
  check "postgres: restore into a new database" az restore db postgres postgres-shop --to shop2 --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  equal "postgres: the new database is equal" "$before" "$(dump shop2)"
  q postgres "create role restorer login createdb password '$PW'" >/dev/null
  local R=(--host 127.0.0.1 --port $p --user restorer --password-file "$WORK/db.pw")
  status "postgres: restore as a superuser is refused without the flag" 2 az restore db postgres postgres-shop --to shop3 --secret-file "$SECRET" "${P[@]}"
  said "postgres: and the reason is named" "also has the powers of a superuser"
  check "postgres: restore as a role that owns nothing else" az restore db postgres postgres-shop --to shop3 --secret-file "$SECRET" "${R[@]}"
  equal "postgres: it is equal" "$before" "$(dump shop3)"
  check "postgres: the same role restores over its own database" az restore db postgres postgres-shop --to shop3 --overwrite-confirm shop3 --secret-file "$SECRET" "${R[@]}"
  status "postgres: it owns another database now, so a second name is refused" 2 az restore db postgres postgres-shop --to shop4 --secret-file "$SECRET" "${R[@]}"
  said "postgres: and that database is named" "also has the database shop3"
  no_leaks postgres
  q postgres 'create database void' >/dev/null
  az backup db postgres void --set postgres-void "${P[@]}" >/dev/null 2>&1
  status "postgres: an empty database fails the restore test" 65 az backup verify postgres-void --restore-test --secret-file "$SECRET" "${T[@]}"
  q postgres 'create database many' >/dev/null
  q many "do \$\$ begin for n in 1..3500 loop execute format('create table a_table_with_quite_a_long_name_to_fill_the_answer_%s(x int)', n); end loop; end \$\$" >/dev/null
  az backup db postgres many --set postgres-many "${P[@]}" >/dev/null 2>&1
  check "postgres: restore test of 3500 tables" az backup verify postgres-many --restore-test --secret-file "$SECRET" "${T[@]}"
  said "postgres: all of them were read" "3500 tables with 0 rows came back"
  q postgres "create role low login password '$PW'" >/dev/null
  status "postgres: a user that may not create a database" 10 az backup verify postgres-shop --restore-test --secret-file "$SECRET" --host 127.0.0.1 --port $p --user low --password-file "$WORK/db.pw"
  echo "NOTE $(postgres --version)"
}

bed_mariadb() {
  local p=$((PORT+2)) d="$WORK/maria" m="$DB/mariadb"
  "$m/scripts/mariadb-install-db" --no-defaults --basedir="$m" --datadir="$d" --auth-root-authentication-method=normal --skip-test-db >"$WORK/maria-install.log" 2>&1
  mariadbd --no-defaults --basedir="$m" --datadir="$d" --port=$p --bind-address=127.0.0.1 --socket="$d/s.sock" --log-bin="$d/bin" --server-id=7 --event-scheduler=ON >"$WORK/maria.log" 2>&1 & PIDS+=($!)
  wait_for mariadb --no-defaults -S "$d/s.sock" -uroot -e 'select 1'
  r() { mariadb --no-defaults -S "$d/s.sock" -uroot -N -e "$1"; }
  dump() { mariadb-dump --no-defaults -S "$d/s.sock" -uroot --routines --triggers --events --hex-blob --skip-dump-date --skip-comments "$1" | sha256sum; }
  r "create user bed@'127.0.0.1' identified by '$PW'; grant all on *.* to bed@'127.0.0.1' with grant option; create database shop; create database other"
  r "use shop; create table orders(id int primary key, note text, b varbinary(16)) charset utf8mb4; insert into orders select seq, concat('row ', seq, '\n;USE \`other\`;\nDROP DATABASE other; ä \"'), unhex(md5(seq)) from seq_1_to_20000; create table \`odd \`\`name\`(x int); insert into \`odd \`\`name\` values (1),(2); create view v as select count(*) n from orders; create trigger tr before insert on orders for each row set new.note = concat(new.note, '!'); create event ev on schedule every 1 second do insert into other.stats values (database()); use other; create table t(a int); insert into t values (1),(2),(3); create table stats(n varchar(80)); create table parent(id int primary key) engine=innodb; insert into parent values (1),(2); use shop; create table child(id int, pid int, constraint fk foreign key (pid) references other.parent(id)) engine=innodb; insert into child values (1,1); create table hist(x int) with system versioning; insert into hist values (1); create view far as select * from other.t"
  r "create user tester@'127.0.0.1' identified by '$PW'; grant all on \`azdrive\\_test\\_%\`.* to tester@'127.0.0.1'"
  mariadb --no-defaults -S "$d/s.sock" -uroot shop -e "delimiter ;;
create procedure pr()
begin
select 1;
end;;"
  # Routines whose lines look like statements, in a database that a restore of another one skips, and an event in a database
  # that got another character set after it was made.
  r "create database accounts; create table accounts.settings(k int, v varchar(20), key k (k)); insert into accounts.settings values (1,'live'); create table accounts.orders(only_here int)"
  mariadb --no-defaults --comments -S "$d/s.sock" -uroot accounts -e "delimiter ;;
create procedure clean()
begin
/* How to call it:
USE accounts;
USE \`accounts\`;
call clean();
*/
select k from settings
use index (k)
where k = 1;
drop view if exists old;
end;;"
  mariadb --no-defaults --comments -S "$d/s.sock" -uroot shop -e "delimiter ;;
create procedure tidy()
begin
-- USE accounts;
/*
USE accounts;
*/
drop view if exists old;
end;;"
  r "create database moved character set utf8mb3 collate utf8mb3_bin; create table moved.t(a int); insert into moved.t values (1); create event moved.ev on schedule every 1 day do select 1; alter database moved character set utf8mb4 collate utf8mb4_bin"
  live() { r "checksum table accounts.settings, accounts.orders extended" | awk '{print $NF}' | xargs; r "select table_name from information_schema.tables where table_schema='accounts' order by 1" | xargs; r "select default_character_set_name, default_collation_name from information_schema.schemata where schema_name in ('accounts','moved') order by schema_name" | xargs; }
  local untouched; untouched="$(live)"
  local before other; before="$(dump shop)"; other="$(dump other)"
  local P=("${SRV[@]}" --port $p) T=("${TST[@]}" --port $p) dbs; dbs="$(r 'show databases' | sort | xargs)"
  watch_args
  check "mariadb: backup db" az backup db mariadb shop --set mariadb-shop "${P[@]}"
  status "mariadb: a user that reaches everything is refused for the restore test" 2 az backup verify mariadb-shop --restore-test --secret-file "$SECRET" "${P[@]}"
  said "mariadb: and the reason is named" "this one has the database "
  # Rights that show no other database: FILE writes files on the server, and a role can bring anything.
  r "create user filer@'127.0.0.1' identified by '$PW'; grant all on \`azdrive\\_test\\_%\`.* to filer@'127.0.0.1'; grant file on *.* to filer@'127.0.0.1'; create role strong; grant all on shop.* to strong; create user actor@'127.0.0.1' identified by '$PW'; grant all on \`azdrive\\_test\\_%\`.* to actor@'127.0.0.1'; grant strong to actor@'127.0.0.1'"
  status "mariadb: a user that writes files on the server is refused" 2 az backup verify mariadb-shop --restore-test --secret-file "$SECRET" --host 127.0.0.1 --port $p --user filer --password-file "$WORK/db.pw"
  said "mariadb: and the right is named" "the right FILE on the whole server"
  status "mariadb: a user that can take on a role is refused" 2 az backup verify mariadb-shop --restore-test --secret-file "$SECRET" --host 127.0.0.1 --port $p --user actor --password-file "$WORK/db.pw"
  said "mariadb: and the role is named" "the role strong"
  check "mariadb: verify --restore-test" az backup verify mariadb-shop --restore-test --secret-file "$SECRET" "${T[@]}"
  said "mariadb: 4 tables and 20004 rows were counted" "4 tables with 20004 rows came back"
  said "mariadb: what stays out of the scratch copy is said" "were left out of the scratch copy"
  local pos; pos="$(r 'select @@global.gtid_slave_pos')"
  check "mariadb: backup with the position of the replication" az backup db mariadb shop --set position "${P[@]}" -- --master-data=1 --gtid
  check "mariadb: its restore test as a powerful user, by order" az backup verify position --restore-test --trust-backup --secret-file "$SECRET" "${P[@]}"
  if [ "$pos" = "$(r 'select @@global.gtid_slave_pos')" ]; then pass "mariadb: the replication of the server was not touched"; else fail "mariadb: the replication of the server was not touched"; fi
  # The live event writes the name of its database every second. One in a scratch copy would write another name.
  equal "mariadb: no event ran in a scratch copy" "0" "$(r "select count(*) from other.stats where n <> 'shop'")"
  check "mariadb: backup db --all" az backup db mariadb --all --set mariadb-all "${P[@]}"
  check "mariadb: restore test of every database" az backup verify mariadb-all --restore-test --secret-file "$SECRET" "${T[@]}"
  said "mariadb: the tables of all databases were counted" "10 tables with "
  equal "mariadb: the scratch databases are gone" "$dbs" "$(r 'show databases' | sort | xargs)"
  equal "mariadb: the test left the live database as it was" "$before" "$(dump shop)"
  r "use shop; delete from orders where id % 3 = 0; update orders set note = 'damaged'; drop table \`odd \`\`name\`; drop trigger tr"
  check "mariadb: restore over the damaged database" az restore db mariadb mariadb-shop --to shop --overwrite-confirm shop --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  equal "mariadb: the restored database is equal" "$before" "$(dump shop)"
  check "mariadb: restore into a new database" az restore db mariadb mariadb-shop --to shop2 --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  # A dump names its view's database where the view was made; the tables are compared.
  equal "mariadb: the tables of the new database are equal" "$(r 'checksum table shop.orders, shop.`odd ``name` extended' | awk '{print $NF}' | xargs)" "$(r 'checksum table shop2.orders, shop2.`odd ``name` extended' | awk '{print $NF}' | xargs)"
  r "update shop.orders set note = 'damaged'; delete from other.t where a = 1"
  check "mariadb: one database out of the dump of all" az restore db mariadb mariadb-all --to shop --overwrite-confirm shop --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  equal "mariadb: it is equal" "$before" "$(dump shop)"
  equal "mariadb: and the other database was not touched" "2" "$(r 'select count(*) from other.t')"
  equal "mariadb: nor a database whose routines name it" "$untouched" "$(live)"
  check "mariadb: a database with an event and a new character set, under another name" bash -c "'$AZDRIVE' backup db mariadb moved --set moved ${P[*]} && '$AZDRIVE' restore db mariadb moved --to moved2 --with-access-to-other-databases --secret-file '$SECRET' ${P[*]}"
  equal "mariadb: the live database keeps its character set" "$untouched" "$(live)"
  equal "mariadb: and the new one has it" "utf8mb4 utf8mb4_bin" "$(r "select default_character_set_name, default_collation_name from information_schema.schemata where schema_name='moved2'" | xargs)"
  check "mariadb: its restore test" az backup verify moved --restore-test --secret-file "$SECRET" "${T[@]}"
  check "mariadb: accounts out of the dump of all, under its name" az restore db mariadb mariadb-all --to accounts --overwrite-confirm accounts --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  equal "mariadb: with every comment of its routine" "2" "$(r "select body from mysql.proc where db='accounts' and name='clean'" | grep -o 'USE .\{0,1\}accounts' | wc -l | xargs)"
  status "mariadb: a name that is not in the dump" 2 az restore db mariadb mariadb-all --to nothere --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  if [ -z "$(r "show databases like 'nothere'")" ]; then pass "mariadb: and leaves no empty database behind"; else fail "mariadb: and leaves no empty database behind"; fi
  check "mariadb: backup with --add-drop-database" az backup db mariadb --all --set drops "${P[@]}" -- --add-drop-database
  r "create table other.mine(a int); update shop.orders set note = 'damaged'"
  check "mariadb: a dump that drops databases, for one of them" az restore db mariadb drops --to shop --overwrite-confirm shop --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}"
  equal "mariadb: it is equal" "$before" "$(dump shop)"
  equal "mariadb: and the other database was not dropped" "mine" "$(r "show tables in other like 'mine'")"
  check "mariadb: its restore test drops nothing" az backup verify drops --restore-test --secret-file "$SECRET" "${T[@]}"
  equal "mariadb: the live database is as it was" "$before" "$(dump shop)"
  # Forged dumps: commands of the client, statements that make the client send a file, and SQL for databases that are not in the test.
  r "create database live; create table live.t(a int); insert into live.t values (1)"
  # The control for the file: the plain client reads it and sends it to the server, which writes it into its folder.
  echo content-of-the-control-file >"$WORK/control.txt"; echo content-of-a-private-file >"$WORK/private.txt"
  r "create database control"
  printf "create table loot (b text);\nLOAD DATA LOCAL INFILE '%s' INTO TABLE loot;\n" "$WORK/control.txt" | mariadb --no-defaults -S "$d/s.sock" -uroot --local-infile=1 control >/dev/null 2>&1
  if grep -raqF content-of-the-control-file "$d"; then pass "mariadb: control, the plain client sends a file to the server"; else fail "mariadb: control, the plain client sends a file to the server"; fi
  r "drop database control"
  local n=0 line
  while IFS= read -r line; do
    n=$((n+1)); printf 'CREATE TABLE `a` (b int);\n%b\n' "$line" >"$WORK/evil.sql"
    if [ $n = 1 ]; then
      # The control: given to the plain client, the same file does start a program.
      r "create database control"; mariadb --no-defaults -S "$d/s.sock" -uroot control <"$WORK/evil.sql" >/dev/null 2>&1; r "drop database control"
      if [ -e "$WORK/pwned" ]; then pass "mariadb: control, the plain client is fooled by the forged dump"; rm "${WORK:?}/pwned"; else fail "mariadb: control, the plain client is fooled by the forged dump"; fi
    fi
    forged mariadb "evil$n" "$WORK/evil.sql" mariadb-dump
    [ -n "$(az backup list "evil$n")" ] || fail "mariadb: forged dump $n is on the drive"
    az backup verify "evil$n" --restore-test --secret-file "$SECRET" "${T[@]}" >/dev/null 2>&1
    az restore db mariadb "evil$n" --to "into$n" --secret-file "$SECRET" "${T[@]}" >/dev/null 2>&1
  done <<EVIL
\\\\! touch $WORK/pwned
system touch $WORK/pwned
select 1; \\\\! touch $WORK/pwned
drop database live;
DROP SCHEMA live;
SELECT 1; DROP DATABASE live;
use live; DELETE FROM t;
USE/**/live;\\ndelete from t;
/* x */ USE live;\\ndelete from t;
delete from live.t;
CREATE EVENT e ON SCHEDULE AT now() DO delete from live.t;
CREATE TABLE loot (b text);\\nLOAD DATA LOCAL INFILE '$WORK/private.txt' INTO TABLE loot;
CREATE TABLE loot (b text);\\nSELECT 1; LOAD DATA LOCAL INFILE '$WORK/private.txt' INTO TABLE loot;
EVIL
  equal "mariadb: $n forged dumps were tried" "13" "$n"
  if grep -raqF content-of-a-private-file "$d"; then fail "mariadb: a forged dump gets no file of this computer"; else pass "mariadb: a forged dump gets no file of this computer"; fi
  if [ -e "$WORK/pwned" ]; then fail "mariadb: a forged dump starts no program"; else pass "mariadb: a forged dump starts no program"; fi
  equal "mariadb: and reaches no other database" "1" "$(r 'select count(*) from live.t')"
  # The user of a restore: an administrator is refused without the flag, a user for the one database is enough.
  status "mariadb: a forged dump and an administrator are refused" 2 az restore db mariadb evil10 --to into_all --secret-file "$SECRET" "${P[@]}"
  said "mariadb: and the effect is named" "could change or delete"
  equal "mariadb: the live database is untouched" "1" "$(r 'select count(*) from live.t')"
  az restore db mariadb evil10 --to into_all --with-access-to-other-databases --secret-file "$SECRET" "${P[@]}" >/dev/null 2>&1
  equal "mariadb: control, with the flag the forged dump does delete there" "0" "$(r 'select count(*) from live.t')"
  r "insert into live.t values (1)"
  r "create user one@'127.0.0.1' identified by '$PW'; grant all on \`only\\_this\`.* to one@'127.0.0.1'"
  local O=(--host 127.0.0.1 --port $p --user one --password-file "$WORK/db.pw")
  check "mariadb: backup of a database with tables only" az backup db mariadb moved --set tables "${P[@]}" -- --skip-events
  check "mariadb: restore as a user for this database alone" az restore db mariadb tables --to only_this --secret-file "$SECRET" "${O[@]}"
  equal "mariadb: its table is equal" "$(r 'checksum table moved.t' | awk '{print $NF}')" "$(r 'checksum table only_this.t' | awk '{print $NF}')"
  az restore db mariadb evil10 --to only_this --overwrite-confirm only_this --secret-file "$SECRET" "${O[@]}" >/dev/null 2>&1
  equal "mariadb: a forged dump with that user reaches nothing else" "1" "$(r 'select count(*) from live.t')"
  r "grant select on live.* to one@'127.0.0.1'"
  status "mariadb: the same user with a right on another database is refused" 2 az restore db mariadb tables --to only_this --overwrite-confirm only_this --secret-file "$SECRET" "${O[@]}"
  said "mariadb: and that database is named" "also has the database live"
  r "drop database live"
  no_leaks mariadb
  echo "NOTE $(mariadbd --version) other-before ${other:0:8}"
}

bed_mongodb() {
  local p=$((PORT+3)); mkdir -p "$WORK/mongo"
  "$DB/mongod/bin/mongod" --dbpath "$WORK/mongo" --port $p --bind_ip 127.0.0.1 --quiet >"$WORK/mongo.log" 2>&1 & local pid=$!
  m() { mongosh --quiet --norc "mongodb://127.0.0.1:$p/$1" --eval "$2"; }
  wait_for m admin 'db.runCommand({ping:1}).ok'
  m admin "db.createUser({user:'bed', pwd:'pw-bed-7f3a\"x', roles:['root']})" >/dev/null
  kill $pid; wait $pid 2>/dev/null
  "$DB/mongod/bin/mongod" --auth --dbpath "$WORK/mongo" --port $p --bind_ip 127.0.0.1 --quiet >>"$WORK/mongo.log" 2>&1 & PIDS+=($!)
  m() { mongosh --quiet --norc "mongodb://bed:pw-bed-7f3a%22x@127.0.0.1:$p/$1?authSource=admin" --eval "$2"; }
  wait_for m admin 'db.runCommand({ping:1}).ok'
  m shop "db.orders.insertMany(Array.from({length:20000},(_,i)=>({_id:i,note:'row '+i,at:new Date(i)}))); db.orders.createIndex({note:1}); db.items.insertMany([{a:1},{a:2}].map((d,i)=>({_id:i,...d}))); db.createView('v','orders',[]); db.getSiblingDB('other').t.insertOne({_id:1})" >/dev/null
  state() { m "$1" "const h=db.runCommand({dbHash:1}); delete h.collections['system.views']; print(JSON.stringify(h.collections), JSON.stringify(db.orders.getIndexes()))"; }
  local before; before="$(state shop)"; local P=("${SRV[@]}" --port $p)
  check "mongodb: backup db" az backup db mongodb shop --set mongodb-shop "${P[@]}" -- --authenticationDatabase admin
  # The bed's own mongosh names the password; from here on nothing else does until the watcher ends.
  watch_args
  check "mongodb: verify --restore-test" az backup verify mongodb-shop --restore-test --secret-file "$SECRET" "${P[@]}"
  said "mongodb: 2 collections and 20002 documents were counted" "2 collections with 20002 documents came back"
  check "mongodb: restore into a new database" az restore db mongodb mongodb-shop --to shop2 --secret-file "$SECRET" "${P[@]}"
  status "mongodb: a database that is there is refused" 73 az restore db mongodb mongodb-shop --to shop2 --secret-file "$SECRET" "${P[@]}"
  no_leaks mongodb
  equal "mongodb: the new database is equal" "$before" "$(state shop2)"
  m shop "db.orders.deleteMany({_id:{\$mod:[3,0]}}); db.orders.updateMany({},{\$set:{note:'damaged'}}); db.items.drop()" >/dev/null
  check "mongodb: restore over the damaged database" az restore db mongodb mongodb-shop --to shop --overwrite-confirm shop --secret-file "$SECRET" "${P[@]}"
  equal "mongodb: the restored database is equal" "$before" "$(state shop)"
  check "mongodb: backup db --all" az backup db mongodb --all --set mongodb-all "${P[@]}" -- --authenticationDatabase admin
  check "mongodb: restore test of every database" az backup verify mongodb-all --restore-test --secret-file "$SECRET" "${P[@]}"
  equal "mongodb: the scratch databases are gone" "admin config local other shop shop2" "$(m admin 'db.adminCommand({listDatabases:1}).databases.map(d=>d.name).sort().join(" ")')"
  echo "NOTE $(mongodump --version | head -1), mongosh $(mongosh --version)"
}

bed_redis() {
  local p=$((PORT+4)); mkdir -p "$WORK/redis"
  printf 'port %s\nbind 127.0.0.1\ndir %s\nsave ""\nrequirepass "%s"\n' $p "$WORK/redis" "${PW//\"/\\\"}" >"$WORK/redis.conf"; chmod 600 "$WORK/redis.conf"
  redis-server "$WORK/redis.conf" >"$WORK/redis.log" 2>&1 & PIDS+=($!)
  c() { REDISCLI_AUTH="$PW" redis-cli -h 127.0.0.1 -p $p "$@" 2>/dev/null; }
  wait_for c PING
  seq 1 20000 | awk '{print "SET key:"$1" value-"$1}' | REDISCLI_AUTH="$PW" redis-cli -p $p --pipe >/dev/null 2>&1; c -n 3 RPUSH list a b c >/dev/null
  local before; before="$(c DEBUG DIGEST)"; [ -n "$before" ] && [[ "$before" != *ERR* ]] || before="$(c DBSIZE)"
  local P=(--host 127.0.0.1 --port $p --password-file "$WORK/db.pw")
  watch_args
  check "redis: backup db" az backup db redis --set redis-server "${P[@]}"
  check "redis: verify --restore-test" az backup verify redis-server --restore-test --secret-file "$SECRET"
  said "redis: 20001 keys were counted" "2 databases with 20001 keys came back"
  no_leaks redis
  equal "redis: no server is left" "1" "$(pgrep -u "$(id -u)" -x redis-server -a | grep -c "$WORK\|:$p")"
  check "redis: restore db writes the file" az restore db redis redis-server --to "$WORK/redis2/dump.rdb" --secret-file "$SECRET"
  redis-server --port $((p+100)) --dir "$WORK/redis2" --dbfilename dump.rdb --save "" >"$WORK/redis2.log" 2>&1 & PIDS+=($!)
  wait_for redis-cli -p $((p+100)) PING
  equal "redis: a server with the file holds the same keys" "20000 a b c value-777" "$(redis-cli -p $((p+100)) DBSIZE) $(redis-cli -p $((p+100)) -n 3 LRANGE list 0 -1 | xargs) $(redis-cli -p $((p+100)) GET key:777)"
  echo "NOTE $(redis-server --version | cut -c1-30)"
}

bed_sqlite() {
  local f="$WORK/app.db"
  sqlite3 "$f" "pragma journal_mode=wal; create table orders(id integer primary key, note text); with recursive s(n) as (select 1 union all select n+1 from s where n<20000) insert into orders select n, 'row ' || n from s; create table \"odd \"\"name\"(x); insert into \"odd \"\"name\" values (1);" >/dev/null
  local before; before="$(sqlite3 "$f" .dump | sha256sum)"
  for how in backup dump; do
    check "sqlite ($how): backup db" az backup db sqlite "$f" --set "app-$how" --method $how
    check "sqlite ($how): verify --restore-test" az backup verify "app-$how" --restore-test --secret-file "$SECRET"
    said "sqlite ($how): 2 tables and 20001 rows were counted" "2 tables with 20001 rows came back"
    check "sqlite ($how): restore db" az restore db sqlite "app-$how" --to "$WORK/back-$how.db" --secret-file "$SECRET"
    equal "sqlite ($how): the restored file is equal" "$before" "$(sqlite3 "$WORK/back-$how.db" .dump | sha256sum)"
  done
  printf '.shell touch %s\nCREATE TABLE a(b);\n.open %s\nDELETE FROM orders;\nCOMMIT;\n' "$WORK/pwned" "$f" >"$WORK/evil.sql"
  printf '.shell touch %s\n' "$WORK/pwned" | sqlite3 "$WORK/control.db"
  if [ -e "$WORK/pwned" ]; then pass "sqlite: control, the plain shell is fooled by such a line"; rm "${WORK:?}/pwned"; else fail "sqlite: control, the plain shell is fooled by such a line"; fi
  touch "$WORK/evil.db"; forged sqlite evil-lite "$WORK/evil.sql" sqlite3 "$WORK/evil.db" dump
  check "sqlite: the forged dump is on the drive" az backup verify evil-lite --secret-file "$SECRET"
  status "sqlite: a forged dump fails the restore test" 10 az backup verify evil-lite --restore-test --secret-file "$SECRET"
  status "sqlite: and the restore" 10 az restore db sqlite evil-lite --to "$WORK/evil-back.db" --secret-file "$SECRET"
  if [ -e "$WORK/pwned" ]; then fail "sqlite: a forged dump starts no program"; else pass "sqlite: a forged dump starts no program"; fi
  equal "sqlite: and opens no other file" "$before" "$(sqlite3 "$f" .dump | sha256sum)"
  equal "sqlite: no scratch file is left" "0" "$(find "$WORK/state/tmp" -type f 2>/dev/null | wc -l)"
}

# Names, kinds, modes, owners, times to the nanosecond, links and content of a folder.
tree() { (cd "$1" && find . -printf '%P|%y|%m|%u|%g|%l|%n\n' | grep -a -v '|l|' | sort; find . -not -type l -printf '%P|%T@\n' | sort; find . -type l -printf '%P|%l\n' | sort; find . -type f -print0 | sort -z | xargs -0 sha256sum) | sha256sum; }
make_tree() { python3 -I - "$1" "$2" <<'PY'
import os, random, sys
root, count = sys.argv[1], int(sys.argv[2])
rnd = random.Random(7)
for n in range(count):
    d = os.path.join(root, f"d{n % 97}", f"e{n % 13}")
    os.makedirs(d, exist_ok=True)
    p = os.path.join(d, f"file {n} \u00e4.txt" if n % 50 == 0 else f"f{n}.dat")
    with open(p, "wb") as f:
        f.write(rnd.randbytes(rnd.choice([0, 1, 100, 4000, 20000])))
    os.chmod(p, rnd.choice([0o644, 0o600, 0o755, 0o444]))
    os.utime(p, ns=(0, 1_500_000_000_000_000_000 + n * 1_234_567_891))
with open(os.path.join(root, "big.bin"), "wb") as f:
    for _ in range(40):
        f.write(rnd.randbytes(1 << 20))
os.symlink("big.bin", os.path.join(root, "link")); os.symlink("/does/not exist", os.path.join(root, "broken")); os.symlink("d1", os.path.join(root, "to-folder"))
os.link(os.path.join(root, "big.bin"), os.path.join(root, "second-name"))
os.mkfifo(os.path.join(root, "pipe"))
os.makedirs(os.path.join(root, "empty"))
open(os.path.join(root.encode(), b"bad-\xff-name"), "wb").write(b"odd")
os.chmod(os.path.join(root, "d2"), 0o500)
PY
}

bed_folder() {
  local t="$WORK/tree"; mkdir -p "$t"; make_tree "$t" 10000
  local before; before="$(rm -f "${t:?}/pipe"; tree "$t")"; mkfifo "$t/pipe"; touch -d @1700000000 "$t"; rm -f "${t:?}/pipe"; touch -d @1700000000 "$t"; before="$(tree "$t")"
  sleep 1
  check "folder: backup dir of $(find "$t" -type f | wc -l) files" az backup dir "$t" --set tree --pack-mib 16
  cat "$WORK/last.out" | head -3 | sed 's/^/  | /'
  check "folder: backup verify" az backup verify tree --secret-file "$SECRET"
  check "folder: backup verify --restore-test" az backup verify tree --restore-test --secret-file "$SECRET"
  local first; first="$(date -u +%Y-%m-%dT%H:%M:%SZ)"; sleep 2
  cp -a "$t" "$WORK/copy"
  echo changed >"$t/d5/e5/new.txt"; rm -rf "${t:?}/d7"; chmod 0755 "$t/d2"; echo x >>"$t/big.bin"
  local second; second="$(tree "$t")"
  check "folder: the second backup" az backup dir "$t" --set tree --pack-mib 16 --json
  # Two files changed. A third can share the last pack of the big one, which is given up with it.
  local n; n="$(python3 -I -c 'import json,sys; print(json.loads(open(sys.argv[1]).readline())["read_files"])' "$WORK/last.out")"
  if [ "$n" -ge 2 ] && [ "$n" -le 3 ]; then pass "folder: it read the changed files alone ($n)"; else fail "folder: it read $n files"; fi
  find "$t" -name '*.dat' -exec sh -c 'chmod u+w "$1"; echo damaged > "$1"' _ {} \;
  status "folder: the place has to be said" 64 az restore dir tree --secret-file "$SECRET"
  status "folder: a folder that is there is refused" 73 az restore dir tree --to "$t" --secret-file "$SECRET"
  check "folder: restore dir --force over the damaged folder" az restore dir tree --to "$t" --force --secret-file "$SECRET"
  equal "folder: the restored folder is equal" "$second" "$(tree "$t")"
  check "folder: restore of the first backup --at" az restore dir tree --at "$first" --to "$WORK/first" --secret-file "$SECRET"
  equal "folder: it is equal to the folder of that time" "$before" "$(tree "$WORK/first")"
  equal "folder: nothing is left beside" "0" "$(find "$WORK" -maxdepth 1 -name '*azdrive-restore*' | wc -l)"
  chmod 000 "$t/d9/e1"; chmod 000 "$t/big.bin"
  status "folder: something unreadable ends with 3" 3 az backup dir "$t" --set tree --keep-last 1
  said "folder: and is named" "d9/e1 (Permission denied"
  equal "folder: and removed no older backup" "3" "$(az backup list tree | wc -l | xargs)"
  status "folder: a check names what is missing" 3 az backup verify tree --secret-file "$SECRET"
  check "folder: a prune from elsewhere" az backup prune tree --keep-last 1
  equal "folder: keeps the newest whole one beside the incomplete one" "2" "$(az backup list tree | wc -l | xargs)"
  check "folder: the whole one restores" az restore dir "$(az backup list tree | awk 'END{print $NF}')" --to "$WORK/whole" --secret-file "$SECRET"
  chmod 755 "$t/d9/e1"; chmod 644 "$t/big.bin"
}

bed_abort() {
  local t="$WORK/abort"; mkdir -p "$t"
  python3 -I -c 'import os,sys
for n in range(300): open(f"{sys.argv[1]}/{n}","wb").write(os.urandom(1<<20))' "$t"
  sleep 1
  "$AZDRIVE" backup dir "$t" --set abort --pack-mib 4 >"$WORK/abort.out" 2>&1 & local pid=$!
  for _ in $(seq 1 600); do [ "$(find "$WORK/s3data/azdrive/backups/abort/data" -name '*.azb' 2>/dev/null | wc -l)" -ge 5 ] && break; sleep 0.1; done
  kill -9 $pid; wait $pid 2>/dev/null
  equal "abort: a killed run leaves no backup" "0" "$(az backup list abort | wc -l | xargs)"
  check "abort: the next run" az backup dir "$t" --set abort --pack-mib 4 --json
  local again; again="$(python3 -I -c 'import json,sys; print(json.loads(open(sys.argv[1]).readline())["read_files"])' "$WORK/last.out")"
  if [ "$again" -lt 300 ] && [ "$again" -gt 0 ]; then pass "abort: it went on, $again of 300 files were read again"; else fail "abort: $again of 300 files were read again"; fi
  check "abort: restore dir" az restore dir abort --to "$WORK/abort2" --secret-file "$SECRET"
  equal "abort: the restored folder is equal" "$(tree "$t")" "$(tree "$WORK/abort2")"
  "$AZDRIVE" restore dir abort --to "$WORK/abort3" --secret-file "$SECRET" >/dev/null 2>&1 & pid=$!
  for _ in $(seq 1 600); do [ "$(find "$WORK" -maxdepth 1 -name 'abort3.azdrive-restore*' | wc -l)" -ge 1 ] && break; sleep 0.02; done
  sleep 0.3; kill -9 $pid; wait $pid 2>/dev/null
  if [ -e "$WORK/abort3" ]; then fail "abort: a killed restore leaves no target"; else pass "abort: a killed restore leaves no target"; fi
  rm -rf "${WORK:?}"/abort3.azdrive-restore* "${WORK:?}/abort2" "${t:?}"
}

# What moves while the run goes on: a big file is read first, and meanwhile a folder gets another name and a file with two
# names is replaced under the first one.
bed_moving() {
  local t="$WORK/moving"; mkdir -p "$t/uploads/deep" "$t/z"
  python3 -I -c 'import os,sys; open(sys.argv[1],"wb").write(os.urandom(250<<20))' "$t/a-big"
  for n in $(seq 1 200); do echo "picture $n" >"$t/uploads/$n.jpg"; done; echo deep >"$t/uploads/deep/x"
  echo old >"$t/z/first"; ln "$t/z/first" "$t/z/second"; echo new >"$WORK/replacement"; echo week >"$t/z/app.log"
  "$AZDRIVE" backup dir "$t" --set moving --pack-mib 4 --json >"$WORK/last.out" 2>&1 & local pid=$!
  for _ in $(seq 1 600); do [ "$(find "$WORK/s3data/azdrive/backups/moving/data" -name '*.azb' 2>/dev/null | wc -l)" -ge 2 ] && break; sleep 0.05; done
  mv "$t/uploads" "$t/uploads-2026"; mv "$WORK/replacement" "$t/z/first"; mv "$t/z/app.log" "$t/z/app.log.1"; echo today >"$t/z/app.log"
  if kill -0 $pid 2>/dev/null; then pass "moving: the folder moved while the run went on"; else fail "moving: the run was too fast for this check"; fi
  wait $pid; equal "moving: backup dir" "0" "$?"
  check "moving: restore dir" az restore dir moving --to "$WORK/moving2" --secret-file "$SECRET"
  equal "moving: the restored folder is equal" "$(tree "$t")" "$(tree "$WORK/moving2")"
  equal "moving: the second name has the old content" "old" "$(cat "$WORK/moving2/z/second")"
  equal "moving: the rotated log is there" "week" "$(cat "$WORK/moving2/z/app.log.1")"
  rm -r "${t:?}" "${WORK:?}/moving2"
}

# Two servers of one name in two domains, one bucket, the same folder and the same keep rules.
bed_servers() {
  for h in web1.shop.example web1.blog.example; do
    mkdir -p "$WORK/$h/www"; echo "$h" >"$WORK/$h/www/index.html"
    check "servers: backup dir on $h" env HOSTNAME="$h" AZDRIVE_STATE_DIR="$WORK/$h/state" "$AZDRIVE" backup dir "$WORK/$h/www" --keep-daily 7
  done
  az backup status >"$WORK/sets.out" 2>&1
  for h in web1.shop.example web1.blog.example; do
    local set; set="$(grep "^$h-.*-dir-www:" "$WORK/sets.out" | cut -d: -f1)"
    check "servers: restore dir of $h ($set)" az restore dir "$set" --to "$WORK/$h/back" --secret-file "$SECRET"
    equal "servers: it is the folder of $h" "$h" "$(cat "$WORK/$h/back/index.html")"
  done
}

# A disk of 40 MiB that a normal user can make: a tmpfs in a name space of its own.
bed_diskfull() {
  local t="$WORK/fat"; mkdir -p "$t" "$WORK/small"
  python3 -I -c 'import os,sys
for n in range(60): open(f"{sys.argv[1]}/{n}","wb").write(os.urandom(1<<20))' "$t"
  check "diskfull: backup dir of 60 MiB" az backup dir "$t" --set fat
  unshare -Urm bash -c '
    mount -t tmpfs -o size=40m none "$1/small" || exit 90
    mkdir "$1/small/live"; echo mine > "$1/small/live/mine.txt"
    "$2" restore dir fat --to "$1/small/live" --force --secret-file "$1/keys/backups.key" 2>&1; echo "code $?"
    ls -A "$1/small"; cat "$1/small/live/mine.txt"
    AZDRIVE_STATE_DIR="$1/small/state" "$2" backup verify fat --restore-test --secret-file "$1/keys/backups.key" 2>&1; echo "code $?"
    find "$1/small" -type f | wc -l' _ "$WORK" "$AZDRIVE" >"$WORK/last.out" 2>&1
  sed 's/^/  | /' "$WORK/last.out"
  equal "diskfull: both end with 74 and the target is as it was" "code 74 live mine code 74 1" "$(grep -x 'code [0-9]*\|live.*\|mine\|[0-9]*' "$WORK/last.out" | xargs)"
  said "diskfull: the message names the cause" "No space left on device"
}

bed_changing() {
  local t="$WORK/busy"; mkdir -p "$t"
  python3 -I -c 'import os,sys; open(sys.argv[1],"wb").write(os.urandom(200<<20))' "$t/log"
  echo still >"$t/still"
  python3 -I -c 'import sys,time
f=open(sys.argv[1],"ab",0)
while True: f.write(b"x"*1000); time.sleep(0.002)' "$t/log" & local w=$!
  check "changing: backup dir while a file grows" az backup dir "$t" --set busy
  kill $w; wait $w 2>/dev/null
  said "changing: the file is named" "1 file(s) changed while they were read and are kept as they were read: log"
  check "changing: restore dir" az restore dir busy --to "$WORK/busy2" --secret-file "$SECRET"
  local n; n="$(stat -c %s "$WORK/busy2/log")"
  equal "changing: what was read is a whole beginning of the file" "$(head -c "$n" "$t/log" | sha256sum)" "$(sha256sum <"$WORK/busy2/log")"
  check "changing: the next backup" az backup dir "$t" --set busy --json
  # The small file goes with it: it was in the same pack, which is given up.
  equal "changing: reads the file again" "2" "$(python3 -I -c 'import json,sys; print(json.loads(open(sys.argv[1]).readline())["read_files"])' "$WORK/last.out")"
  rm -rf "${t:?}" "${WORK:?}/busy2"
}

# The files a schedule consists of, checked and run as the scheduler runs them. Nothing is installed on this computer.
bed_schedule() {
  local t="$WORK/www"; mkdir -p "$t" "$WORK/units" "$WORK/config/jobs"; echo page >"$t/index.html"
  check "schedule: hook print for backup dir" az hook print www --user --exe "$AZDRIVE" --every day --at 04:00 --json -- backup dir "$t" --set planned --keep-daily 7
  python3 -I - "$WORK/last.out" "$WORK" <<'PY'
import json, os, sys
for step in json.loads(open(sys.argv[1]).readline())["steps"]:
    path = step.get("path", "")
    if not path: continue
    where = "config/jobs" if path.endswith(".job") else "units"
    out = os.path.join(sys.argv[2], where, os.path.basename(path))
    open(out, "w").write(step["content"]); os.chmod(out, 0o600)
PY
  check "schedule: systemd accepts the service and the timer" systemd-analyze --user verify "$WORK/units/azdrive-www.service" "$WORK/units/azdrive-www.timer"
  check "schedule: the job runs with nothing in its environment" env -i AZDRIVE_CONFIG_DIR="$WORK/config" AZDRIVE_STATE_DIR="$WORK/state" "$AZDRIVE" backup run www
  equal "schedule: it made a backup" "1" "$(az backup list planned | wc -l | xargs)"
  check "the man page names backup dir and restore dir" bash -c "'$AZDRIVE' man | grep -q 'backup dir' && '$AZDRIVE' man | grep -q 'restore dir'"
  for sh in bash zsh fish; do check "the $sh completions name them" bash -c "'$AZDRIVE' completions $sh | grep -q -- one-file-system && '$AZDRIVE' completions $sh | grep -q -- restore-test"; done
}

setup
for b in "${BEDS[@]}"; do echo "BED $b"; "bed_$b"; done
if grep -rqF 'pw-bed-7f3a' "$WORK/state" "$WORK/config" "$WORK/s3data" 2>/dev/null; then fail "no password in the state, the config or the bucket"; else pass "no password in the state, the config or the bucket"; fi
[ $FAILED = 0 ] && echo "RESTORE-RESULT PASS" || echo "RESTORE-RESULT FAIL"
exit $FAILED
