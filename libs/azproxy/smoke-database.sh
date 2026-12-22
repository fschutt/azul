#!/usr/bin/env bash
# `azproxy database` on real systems: two servers and the owner's computer as containers with systemd, MariaDB from the packages of the
# system. It installs, reads and writes over the link between the servers, makes a backup and reads it back, restores, goes back, updates and
# removes. With WORDPRESS it runs a WordPress on the one server and then on the other, loses the server of the database and goes on from a
# copy. It needs podman (rootless is enough), 4 GB of disk and the network for the packages. Nothing of the machine itself is changed.
#   bash libs/azproxy/smoke-database.sh <azproxy of the owner> <azproxy for a server (static)> [ubuntu:24.04 | debian:12 | rockylinux:9]
# WORDPRESS=DIR: a folder with azrun-x86_64-unknown-linux-musl, wasmer-x86_64-unknown-linux-musl, tools/ (the PHP of the template),
# wordpress.zip and sqlite.zip (the plugin sqlite-database-integration). Without it these parts are left out, and the last line says so.
# KEEP=1 leaves the containers for a look; they are named database-bed-*, or BED_NAME-*.
set -euo pipefail
owner="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
from="${3:-ubuntu:24.04}"
name="${BED_NAME:-database-bed}"
net=$name
site=plain.bed.example
blog=wp.bed.example
# The machines keep their addresses, also one that was switched off.
subnet="${BED_SUBNET:-10.98.77}"
base="$(mktemp -d "${TMPDIR:-/tmp}/database-bed.XXXXXX")"
step() { printf '\n== %s\n' "$*"; }
die() { echo "FAIL: $*"; exit 1; }
# One after the other: podman 4.9 stood still for minutes, for everybody on the machine, when one call removed four.
clear() { local where; for where in ctl one two other; do podman rm -f -t 1 "$name-$where" > /dev/null 2>&1 || true; done; }
end() {
  [ -z "${KEEP:-}" ] || { echo "kept: $base and the containers $name-*"; return; }
  clear
  podman network rm "$net" > /dev/null 2>&1 || true
  rm -r "${base:?}"
}
trap end EXIT
on() { local where="$1"; shift; podman exec -i "$name-$where" "$@"; }
azproxy() { on ctl env AZPROXY_HOME=/root/home /bed/azproxy "$@"; }
# A command that has to work: its words are shown when it does not.
must() { local log="$base/must"; "$@" > "$log" 2>&1 || { cat "$log"; die "$*"; }; }
# A command that has to refuse: its words are the answer.
refused() { local log="$base/refused"; if "$@" > "$log" 2>&1; then cat "$log" >&2; die "it was not refused: $*"; fi; cat "$log"; }
has() { case "$2" in *"$1"*) echo "ok: $1" ;; *) die "\"$1\" is not in: $2" ;; esac; }
hasnt() { case "$2" in *"$1"*) die "\"$1\" is in: $2" ;; esac; }
address() { case "$1" in ctl) echo "$subnet.10" ;; one) echo "$subnet.11" ;; two) echo "$subnet.12" ;; *) echo "$subnet.13" ;; esac; }

step "the machines ($from)"
case "$from" in
  *rocky*|*alma*|*fedora*) packages='dnf -q -y install systemd openssh-server openssh-clients curl procps-ng iproute util-linux diffutils unzip' ;;
  *) packages='apt-get -qq update && DEBIAN_FRONTEND=noninteractive apt-get -qq -y install --no-install-recommends systemd systemd-sysv dbus openssh-server openssh-client curl ca-certificates iproute2 procps unzip python3' ;;
esac
tag="$name-2-$(echo "$from" | tr -c 'a-z0-9\n' '-')"
podman image exists "$tag" || podman build -q -t "$tag" - > "$base/image" 2>&1 <<BED || { cat "$base/image"; die "the image"; }
FROM docker.io/library/${from}
RUN $packages
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
BED
clear
podman network exists "$net" || podman network create --subnet "$subnet.0/24" "$net" > /dev/null
mkdir "$base/bin"
cp "$owner" "$base/bin/azproxy"; cp "$server" "$base/bin/azproxy-server"
mounts=(-v "$base/bin:/bed:ro")
[ -z "${WORDPRESS:-}" ] || mounts+=(-v "$(cd "$WORDPRESS" && pwd):/wordpress:ro")
for where in ctl one two other; do
  podman run -d --name "$name-$where" --hostname "$where" --systemd=always --privileged --network "$net" --ip "$(address "$where")" "${mounts[@]}" "$tag" > /dev/null
done
for where in ctl one two other; do
  for _ in $(seq 60); do case "$(on "$where" systemctl is-system-running 2>/dev/null || true)" in running|degraded) break ;; esac; sleep 1; done
  on "$where" bash -c 'systemctl start ssh 2>/dev/null || systemctl start sshd'
done
on ctl ssh-keygen -q -t ed25519 -N '' -f /root/key
key="$(on ctl cat /root/key.pub)"
runner=()
[ -z "${WORDPRESS:-}" ] || runner=(--runner --runner-files /wordpress)
server() { # NAME
  echo "$key" | on "$1" bash -c 'mkdir -p /root/.ssh && chmod 700 /root/.ssh && cat > /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys'
  local print; print="$(on "$1" ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
  must azproxy install --ssh "root@$(address "$1")" --key /root/key --name "$1" --port 8080 --bind 127.0.0.1 --https-bind 0.0.0.0 --host-key "$print" --binary /bed/azproxy-server "${runner[@]}"
}
server one; server two
must azproxy network create main one two
on ctl bash -c "mkdir -p /root/site && echo '<h1>bed</h1>' > /root/site/index.html && printf '{ \"format\": 3, \"site\": { \"name\": \"bed\", \"hosts\": [\"$site\"], \"kind\": \"static\" } }' > /root/site/azproxy.json"
must azproxy deploy /root/site --site "$site" --network main

step "the plan names everything and changes nothing"
plan="$(azproxy database plan --site "$site" --proxy one --network main)"
echo "$plan"
has mariadb-server "$plan"; has "empty at first" "$plan"
on one bash -c 'command -v mariadbd' && die "the plan installed something"

step "install"
time azproxy database install --site "$site" --proxy one --network main 2>&1 | tee "$base/install"
has "uses a database on one" "$(cat "$base/install")"
on two bash -c 'command -v mariadbd' && die "the other server got a database"
must azproxy relay check --site "$site" --network main
has "uses a database on one" "$(azproxy database install --site "$site" --proxy one --network main 2>&1)"

# Every address that anybody outside can reach: ssh and the two ports of azproxy, on both servers.
closed() {
  local where line port
  for where in one two; do
    echo "-- $where: ss -ltnp"; on "$where" ss -ltnp
    while read -r line; do
      port="${line##*:}"
      case "${line%:*}" in 127.*|'[::1]') continue ;; esac
      case "$port" in 22|80|443) ;; *) die "$where listens on $line" ;; esac
    done < <(on "$where" ss -ltnH | awk '{ print $4 }')
    for port in 3306 33060 4567; do
      if on ctl timeout 5 bash -c "exec 3<>/dev/tcp/$(address "$where")/$port" 2>/dev/null; then die "$where:$port takes a connection from outside"; fi
      if on other timeout 5 bash -c "exec 3<>/dev/tcp/$(address "$where")/$port" 2>/dev/null; then die "$where:$port takes a connection from another machine"; fi
    done
    echo "ok: no connection to $(address "$where"):3306 from two other machines"
  done
}
step "nothing of the database listens outside"
closed

step "rows, over the link too"
conf() { on one sed -n "s/^$2=//p" "/var/lib/azproxy-database/sites/$1.conf"; }
database="$(conf "$site" database)"; user="$(conf "$site" user)"
on one mariadb --protocol=socket "$database" -e "CREATE TABLE \`$database\`.posts (id INT PRIMARY KEY AUTO_INCREMENT, title VARCHAR(200) NOT NULL); INSERT INTO \`$database\`.posts (title) SELECT CONCAT('post ', seq) FROM seq_1_to_5000; CREATE DEFINER='$user'@'127.0.0.1' VIEW \`$database\`.newest AS SELECT * FROM \`$database\`.posts ORDER BY id DESC LIMIT 5; CREATE DEFINER='$user'@'127.0.0.1' TRIGGER \`$database\`.t BEFORE INSERT ON \`$database\`.posts FOR EACH ROW SET NEW.title = TRIM(NEW.title)"
echo 'SELECT id, title FROM posts WHERE id = ?' | azproxy relay add --site "$site" --folder /root/site --name one_post > "$base/add"
handle="$(sed -n 's/.*handle \([^,]*\),.*/\1/p' "$base/add" | sed -n 1p)"
must azproxy deploy /root/site --site "$site" --network main
must azproxy relay push-statements --site "$site" --folder /root/site --network main
ask() { # SERVER ID: a visitor of this server reads a row
  on "$1" curl -s -m 20 -H "Host: $site" -H "Origin: http://$site" -H 'Content-Type: application/json' -d "{\"handle\":\"$handle\",\"args\":[$2]}" http://127.0.0.1:8080/_azl/sql
}
for where in one two; do has 'post 42' "$(ask "$where" 42)"; done
echo "200 statements from the other server:"; time (for id in $(seq 1 200); do ask two "$id" > /dev/null; done)

step "the user of a site reaches no other database, and no file"
on one bash -c "umask 077; { echo '[client]'; printf 'password=%s\n' \"\$(cat /var/lib/azproxy/secrets/$site/DB_OWN_PASSWORD)\"; } > /root/login"
as_user() { on one mariadb --defaults-file=/root/login --protocol=tcp -h 127.0.0.1 -u "$user" -N -B -e "$1" 2>&1 || true; }
has "denied" "$(as_user 'SELECT * FROM mysql.global_priv')"
has "denied" "$(as_user "SELECT 1 INTO OUTFILE '/tmp/x'")"
has "denied" "$(as_user 'CREATE DATABASE other')"
on one rm /root/login

step "a backup, read back into an empty server"
time azproxy database backup --site "$site" --proxy one
newest() { azproxy database backups --site "$1" --proxy "$2" | sed -n 1p | cut -d' ' -f1; }
good="$(newest "$site" one)"
status="$(azproxy database status --proxy one)"; echo "$status"
has 'was read back' "$status"
on one mariadb --protocol=socket -e "DELETE FROM \`$database\`.posts WHERE id > 10"

step "restore, and the way back"
sleep 1
azproxy database restore --site "$site" --proxy one --network main --from "$good"
for where in one two; do has 'post 4242' "$(ask "$where" 4242)"; done
azproxy database restore --site "$site" --proxy one --network main --back
for where in one two; do hasnt 'post 4242' "$(ask "$where" 4242)"; done
must azproxy database restore --site "$site" --proxy one --network main --from "$good"
for where in one two; do has 'post 4242' "$(ask "$where" 4242)"; done

step "the database is gone, by the site's own user: restore all the same"
on one mariadb --protocol=socket -e "DROP DATABASE \`$(conf "$site" database)\`"
gone="$(azproxy database restore --site "$site" --proxy one --network main --from "$good" 2>&1)"; echo "$gone"
has 'could not be saved into a backup' "$gone"
for where in one two; do has 'post 4242' "$(ask "$where" 4242)"; done

step "a damaged backup is refused, and the site stays"
on one bash -c "cd /var/lib/azproxy-database/backups/$site && cp -p $good keep && printf x >> $good"
has 'not the file that was written' "$(refused azproxy database restore --site "$site" --proxy one --network main --from "$good")"
on one bash -c "cd /var/lib/azproxy-database/backups/$site && mv keep $good"
has 'post 4242' "$(ask two 4242)"

step "the backup of the night, an update, a restart"
must on one systemctl start azproxy-database-backup.service
on one systemctl list-timers azproxy-database-backup.timer --no-pager | sed -n 1,2p
has 'was read back' "$(azproxy database status --proxy one)"
azproxy database update --proxy one
must on one systemctl restart mariadb
for where in one two; do for _ in $(seq 20); do case "$(ask "$where" 4242)" in *'post 4242'*) break ;; esac; sleep 1; done; has 'post 4242' "$(ask "$where" 4242)"; done

if [ -n "${WORDPRESS:-}" ]; then
  step "a WordPress on the one server, then on the other, and one database"
  must azproxy template init wordpress /root/wp
  on ctl bash -ec "cd /root && sed -i 's/@HOST@/$blog/g; s/@NAME@/Bed/g; s/wp\.example\.org/$blog/g' wp/azproxy.json && unzip -q /wordpress/wordpress.zip && cp -rn wordpress/. wp/app/ && mkdir -p wp/app/wp-content/plugins && unzip -q /wordpress/sqlite.zip -d wp/app/wp-content/plugins && cp wp/app/wp-content/plugins/sqlite-database-integration/db.copy wp/app/wp-content/db.php && rm -r wordpress"
  azproxy deploy /root/wp --site "$blog" --network main > "$base/wp" 2>&1 || { cat "$base/wp"; die "the deploy of the WordPress"; }
  tail -n 12 "$base/wp"
  must azproxy set --site "$blog" --runs-on one --network main
  azproxy database install --site "$blog" --proxy one --network main
  cat > "$base/bin/wp.sh" <<'WP'
#!/bin/bash
# Runs on the owner's computer of the bed. usage: wp.sh ADDRESS HOST install LINK | login | post TITLE | front | see TITLE
set -uo pipefail
H=$2; J=/root/jar-$H; U=https://$H
C() { curl -sk --max-time 120 --connect-to "$H:443:$1:443" -b "$J" -c "$J" "${@:2}"; }
A=$1
case $3 in
up) for _ in $(seq 120); do c=$(C "$A" -o /dev/null -w '%{http_code}' "$U/wp-login.php"); case $c in 200|302) echo "$c"; exit 0;; esac; sleep 2; done; echo "$c"; exit 1;;
install)
  rm -f "$J"; C "$A" -o /dev/null "$4"
  head -c 18 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' > /root/wp-password
  C "$A" "$U/wp-admin/install.php?step=2" --data-urlencode "weblog_title=Bed Blog" --data-urlencode user_name=owner --data-urlencode "admin_password=$(cat /root/wp-password)" --data-urlencode "admin_password2=$(cat /root/wp-password)" --data-urlencode pw_weak=1 --data-urlencode admin_email=owner@bed.example --data-urlencode Submit=Install | sed 's/<[^>]*>//g' | tr -s ' \n\t' ' ' | cut -c1-300;;
login)
  C "$A" -o /dev/null "$U/wp-login.php"
  C "$A" -o /dev/null -w '%{http_code} %{redirect_url}\n' --data-urlencode log=owner --data-urlencode "pwd=$(cat /root/wp-password)" --data-urlencode wp-submit=x --data-urlencode "redirect_to=$U/wp-admin/" --data-urlencode testcookie=1 "$U/wp-login.php";;
post)
  N=$(C "$A" "$U/wp-admin/post-new.php" | grep -o 'createNonceMiddleware( "[a-f0-9]*"' | grep -o '[a-f0-9]\{10\}' | sed -n 1p)
  C "$A" -H "X-WP-Nonce: $N" -H 'Content-Type: application/json' -d "{\"title\":\"$4\",\"content\":\"written here\",\"status\":\"publish\"}" "$U/?rest_route=/wp/v2/posts" | grep -o '"id":[0-9]*' | sed -n 1p;;
see) curl -sk --max-time 60 --connect-to "$H:443:$A:443" "$U/?s=$4" | grep -c "$4";;
esac
WP
  wp() { on ctl bash /bed/wp.sh "$(address "$1")" "$blog" "${@:2}"; }
  link="$(azproxy preview --site "$blog" --network main 2>&1 | grep -o 'https://[^ ]*' | sed -n 1p)"
  [ -n "$link" ] || die "no preview link"
  for _ in $(seq 60); do case "$(on ctl curl -sk -o /dev/null -w '%{http_code}' -L --max-time 60 --connect-to "$blog:443:$(address one):443" -c /root/try -b /root/try "$link")" in 200|302) break ;; esac; sleep 3; done
  has 'Success!' "$(wp one install "$link")"
  must azproxy deploy /root/wp --site "$blog" --network main --percent 100
  wp one up
  has "302 https://$blog/wp-admin/" "$(wp one login)"
  has '"id":' "$(wp one post writtenbyone)"
  blogdb="$(conf "$blog" database)"
  titles() { on "$1" mariadb --protocol=socket -N -B -e "SELECT post_title FROM \`$2\`.wp_posts WHERE post_status='publish' AND post_type='post' ORDER BY ID"; }
  has writtenbyone "$(titles one "$blogdb")"
  must azproxy set --site "$blog" --runs-on two --network main
  echo "the app moves to the other server"
  for _ in $(seq 60); do on two ls /var/lib/azrun/run 2>/dev/null | grep -q . && break; sleep 2; done
  wp two up
  azproxy status --site "$blog" --network main 2>&1 | grep -i 'runs on\|relay' || true
  has "302 https://$blog/wp-admin/" "$(wp two login)"
  has '"id":' "$(wp two post writtenbytwo)"
  all="$(titles one "$blogdb")"; echo "$all"
  has writtenbyone "$all"; has writtenbytwo "$all"
  for where in one two; do for title in writtenbyone writtenbytwo; do [ "$(wp "$where" see "$title")" -gt 0 ] || die "$where does not show $title"; echo "ok: a stranger reads $title on $where"; done; done
  engines="$(for where in one two; do echo "$where $(on "$where" bash -c 'pgrep -c wasmer || true')"; done)"; echo "engines that run: $engines"
  closed
  must azproxy database backup --site "$blog" --proxy one
fi

step "copies on the other server"
# It looks two minutes after its start, and then every hour.
must on two systemctl restart azproxy
for _ in $(seq 60); do on two test -s "/var/lib/azproxy/copies/$site/index" && break; sleep 5; done
on two bash -c 'tail -n 3 /var/lib/azproxy/copies/*/index'

if [ -n "${WORDPRESS:-}" ]; then
  step "the server of the database is lost: an empty one on the other server, from the copy"
  must on two systemctl restart azproxy
  want="$(newest "$blog" one)"
  for _ in $(seq 60); do on two grep -q "$want" "/var/lib/azproxy/copies/$blog/index" 2>/dev/null && break; sleep 5; done
  podman stop -t 5 "$name-one" > /dev/null
  azproxy database install --site "$blog" --proxy two --network main 2>&1 | tee "$base/second" || true
  has "uses a database on two" "$(cat "$base/second")"; has "not on one" "$(cat "$base/second")"
  second="$(on two sed -n 's/^database=//p' "/var/lib/azproxy-database/sites/$blog.conf")"
  [ "$(on two mariadb --protocol=socket -N -B -e "SELECT COUNT(*) FROM information_schema.TABLES WHERE TABLE_SCHEMA='$second'")" = 0 ] || die "the new database is not empty"
  echo "ok: the database on two is empty"
  azproxy database restore --site "$blog" --proxy two --network main --from "copy:$want" 2>&1 | tee "$base/third" || true
  has "is on the restored database" "$(cat "$base/third")"
  wp two up
  for title in writtenbyone writtenbytwo; do [ "$(wp two see "$title")" -gt 0 ] || die "$title is not there after the loss"; echo "ok: a stranger reads $title on two"; done
  step "the lost server is back"
  podman start "$name-one" > /dev/null
  for _ in $(seq 60); do case "$(on one systemctl is-system-running 2>/dev/null || true)" in running|degraded) break ;; esac; sleep 1; done
  on one bash -c 'systemctl start ssh 2>/dev/null || systemctl start sshd'
  azproxy database install --site "$blog" --proxy two --network main 2>&1 | tee "$base/fourth"
  hasnt "not on" "$(cat "$base/fourth")"
  has "link:two" "$(on one cat "/var/lib/azproxy/sites/$blog/relay/config.toml")"
  for title in writtenbyone writtenbytwo; do [ "$(wp one see "$title")" -gt 0 ] || die "one does not show $title after it came back"; echo "ok: a stranger reads $title on one"; done
fi

step "a database of somebody else is left alone"
install_other() { on other bash -c "if command -v apt-get > /dev/null; then DEBIAN_FRONTEND=noninteractive apt-get -qq -y install --no-install-recommends $1; else dnf -q -y install $1; fi" > "$base/pkg" 2>&1 || { tail -n 5 "$base/pkg"; die "$1 on other"; }; }
install_other mariadb-server
on other bash -c 'systemctl restart mariadb && mariadb -e "CREATE DATABASE theirs; CREATE TABLE theirs.t (a INT); INSERT INTO theirs.t VALUES (7)"'
runner=(); server other
must azproxy deploy /root/site --site "$site" --proxy other
before="$(on other bash -c 'find /etc/mysql /etc/my.cnf.d /var/lib/azproxy-database /usr/local/lib -type f 2>/dev/null | sort | xargs -r sha256sum; mariadb -N -e "SELECT COUNT(*) FROM mysql.global_priv; SELECT a FROM theirs.t"')"
for word in install plan; do has 'is left alone' "$(refused azproxy database "$word" --site "$site" --proxy other)"; done
after="$(on other bash -c 'find /etc/mysql /etc/my.cnf.d /var/lib/azproxy-database /usr/local/lib -type f 2>/dev/null | sort | xargs -r sha256sum; mariadb -N -e "SELECT COUNT(*) FROM mysql.global_priv; SELECT a FROM theirs.t"')"
[ "$before" = "$after" ] || die "something of the foreign MariaDB changed"
echo "ok: files, users and rows of the foreign MariaDB are as before"
case "$from" in *ubuntu*)
  must on other bash -c 'systemctl stop mariadb; DEBIAN_FRONTEND=noninteractive apt-get -qq -y purge "mariadb-*" mysql-common; rm -r /var/lib/mysql'
  install_other mysql-server
  has 'is left alone' "$(refused azproxy database install --site "$site" --proxy other)"
  must on other bash -c 'DEBIAN_FRONTEND=noninteractive apt-get -qq -y remove "mysql-server*" "mysql-client*"' ;;
*)
  must on other bash -c 'systemctl stop mariadb; if command -v apt-get > /dev/null; then DEBIAN_FRONTEND=noninteractive apt-get -qq -y remove "mariadb-server*"; else dnf -q -y remove mariadb-server; fi' ;;
esac

step "the data of a server that was removed is left alone"
data() { on other bash -c 'cd /var/lib/mysql && find . -type f | sort | xargs -r sha256sum | sha256sum; ls -A | wc -l'; }
before="$(data)"
has 'lies in /var/lib/mysql' "$(refused azproxy database install --site "$site" --proxy other)"
[ "$before" = "$(data)" ] || die "the data that was left behind changed"
on other bash -c 'command -v mariadbd || command -v mysqld' && die "something was installed over the data"
echo "ok: the data that was left behind is as before"

step "remove: the first time only says what goes"
first="$(refused azproxy database remove --site "$site" --proxy one --network main)"; echo "$first"
has 'with all its rows' "$first"; has 'NOT its backups' "$first"
has 'post 4242' "$(ask one 4242)"
code="$(echo "$first" | sed -n 's/.*--confirm \([0-9a-f]*\).*/\1/p')"
wrong="$(refused azproxy database remove --site "$site" --proxy one --network main --confirm 000000)"
has 'with all its rows' "$wrong"
azproxy database remove --site "$site" --proxy one --network main --confirm "$code"
last="$(on one bash -c "ls /var/lib/azproxy-database/backups/$site | grep '^2.*gz\$' | sort | tail -n 1")"
[ "$(on one bash -c "gzip -dc /var/lib/azproxy-database/backups/$site/$last | grep -c 'post 4242'")" -gt 0 ] || die "the last backup has no rows"
echo "ok: the last backup $last stays, with the rows"
has 'has no database' "$(refused azproxy relay check --site "$site" --proxy two)"
if [ -z "${WORDPRESS:-}" ]; then
  on one bash -c 'command -v mariadbd' && die "the database server is still there"
  step "set up again on the data that azproxy left itself, and remove everything"
  azproxy database install --site "$site" --proxy one --network main
  code="$(refused azproxy database remove --site "$site" --proxy one --network main --with-backups | sed -n 's/.*--confirm \([0-9a-f]*\).*/\1/p')"
  azproxy database remove --site "$site" --proxy one --network main --with-backups --confirm "$code"
  on one bash -c "ls /var/lib/azproxy-database/backups/$site 2>/dev/null" && die "the backups are still there"
  on two bash -c "ls /var/lib/azproxy/copies/$site 2>/dev/null" && die "the copies are still there"
  echo "ok: no backup and no copy is left"
  echo; echo "VERDICT ok ($from), without WordPress"
else
  echo; echo "VERDICT ok ($from), with WordPress"
fi
