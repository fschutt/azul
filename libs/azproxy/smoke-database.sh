#!/usr/bin/env bash
# `azproxy database` on real systems: two servers and the owner's computer as containers with systemd, MariaDB from the packages of the
# system. It installs, reads and writes over the link between the servers, makes a backup and reads it back, restores, goes back, updates and
# removes. It needs podman (rootless is enough), 2 GB of disk and the network for the packages. Nothing of the machine itself is changed.
#   bash libs/azproxy/smoke-database.sh <azproxy of the owner> <azproxy for a server> [ubuntu:24.04 | debian:12 | rockylinux:9]
# KEEP=1 leaves the containers for a look; they are named database-bed-*, or BED_NAME-*.
set -euo pipefail
owner="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"
server="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
from="${3:-ubuntu:24.04}"
name="${BED_NAME:-database-bed}"
net=$name
site=wp.bed.example
base="$(mktemp -d "${TMPDIR:-/tmp}/database-bed.XXXXXX")"
step() { printf '\n== %s\n' "$*"; }
die() { echo "FAIL: $*"; exit 1; }
clear() { podman rm -f -t 1 "$name-ctl" "$name-one" "$name-two" "$name-other" > /dev/null 2>&1 || true; }
end() {
  [ -z "${KEEP:-}" ] || { echo "kept: $base and the containers $name-*"; return; }
  clear
  podman network rm "$net" > /dev/null 2>&1 || true
  rm -r "${base:?}"
}
trap end EXIT
on() { local where="$1"; shift; podman exec -i "$name-$where" "$@"; }
azproxy() { on ctl env AZPROXY_HOME=/root/home /bed/azproxy "$@"; }
sql() { on one mariadb --protocol=socket -N -B -e "$1"; }
has() { case "$2" in *"$1"*) ;; *) die "\"$1\" is not in: $2" ;; esac; }

step "the machines ($from)"
case "$from" in
  *rocky*|*alma*|*fedora*) packages='dnf -q -y install systemd openssh-server openssh-clients curl procps-ng iproute util-linux diffutils' ;;
  *) packages='apt-get -qq update && DEBIAN_FRONTEND=noninteractive apt-get -qq -y install --no-install-recommends systemd systemd-sysv dbus openssh-server openssh-client curl ca-certificates iproute2 procps' ;;
esac
tag="$name-$(echo "$from" | tr -c 'a-z0-9\n' '-')"
podman image exists "$tag" || podman build -q -t "$tag" - <<BED
FROM docker.io/library/${from}
RUN $packages
STOPSIGNAL SIGRTMIN+3
CMD ["/sbin/init"]
BED
clear
podman network exists "$net" || podman network create "$net" > /dev/null
mkdir "$base/bin"
cp "$owner" "$base/bin/azproxy"; cp "$server" "$base/bin/azproxy-server"
for where in ctl one two other; do
  podman run -d --name "$name-$where" --hostname "$where" --systemd=always --privileged --network "$net" -v "$base/bin:/bed:ro" "$tag" > /dev/null
done
for where in ctl one two other; do
  for _ in $(seq 60); do case "$(on "$where" systemctl is-system-running 2>/dev/null || true)" in running|degraded) break ;; esac; sleep 1; done
  on "$where" bash -c 'systemctl start ssh 2>/dev/null || systemctl start sshd'
done
address() { podman inspect "$name-$1" --format "{{(index .NetworkSettings.Networks \"$net\").IPAddress}}"; }
on ctl ssh-keygen -q -t ed25519 -N '' -f /root/key
key="$(on ctl cat /root/key.pub)"
for where in one two; do
  echo "$key" | on "$where" bash -c 'mkdir -p /root/.ssh && chmod 700 /root/.ssh && cat > /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys'
  print="$(on "$where" ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
  azproxy install --ssh "root@$(address "$where")" --key /root/key --name "$where" --port 8080 --bind 127.0.0.1 --https-bind 0.0.0.0 --host-key "$print" --binary /bed/azproxy-server > "$base/server-$where" 2>&1 || { cat "$base/server-$where"; die "azproxy on $where"; }
done
azproxy network create main one two > "$base/network" 2>&1 || { cat "$base/network"; die "the network"; }
on ctl bash -c "mkdir -p /root/site && echo '<h1>bed</h1>' > /root/site/index.html && printf '{ \"format\": 3, \"site\": { \"name\": \"bed\", \"hosts\": [\"$site\"], \"kind\": \"static\" } }' > /root/site/azproxy.json"
azproxy deploy /root/site --site "$site" --network main > "$base/deploy" 2>&1 || { cat "$base/deploy"; die "the deploy"; }

step "the plan changes nothing"
plan="$(azproxy database plan --site "$site" --proxy one --network main)"
echo "$plan"
has mariadb-server "$plan"
on one bash -c 'command -v mariadbd' && die "the plan installed something"

step "install"
time azproxy database install --site "$site" --proxy one --network main 2>&1 | tee "$base/install"
has "uses a database on one" "$(cat "$base/install")"
[ "$(on one ss -ltnH 'sport = :3306' | awk '{ print $4 }')" = '127.0.0.1:3306' ] || die "the database listens somewhere else: $(on one ss -ltnH)"
on two bash -c "exec 3<>/dev/tcp/$(address one)/3306" 2>/dev/null && die "the port of the database is open to the other server"
on two bash -c 'command -v mariadbd' && die "the other server got a database"
azproxy relay check --site "$site" --network main
again="$(azproxy database install --site "$site" --proxy one --network main 2>&1)"
has "uses a database on one" "$again"

step "rows, over the link too"
database="$(on one sed -n 's/^database=//p' /var/lib/azproxy-database/sites/$site.conf)"
user="$(on one sed -n 's/^user=//p' /var/lib/azproxy-database/sites/$site.conf)"
sql "CREATE TABLE \`$database\`.posts (id INT PRIMARY KEY AUTO_INCREMENT, title VARCHAR(200) NOT NULL); INSERT INTO \`$database\`.posts (title) SELECT CONCAT('post ', seq) FROM seq_1_to_5000; CREATE DEFINER='$user'@'127.0.0.1' VIEW \`$database\`.newest AS SELECT * FROM \`$database\`.posts ORDER BY id DESC LIMIT 5; CREATE DEFINER='$user'@'127.0.0.1' TRIGGER \`$database\`.t BEFORE INSERT ON \`$database\`.posts FOR EACH ROW SET NEW.title = TRIM(NEW.title)"
echo 'SELECT id, title FROM posts WHERE id = ?' | azproxy relay add --site "$site" --folder /root/site --name one_post > "$base/add"
handle="$(sed -n 's/.*handle \([^,]*\),.*/\1/p' "$base/add" | head -n 1)"
azproxy deploy /root/site --site "$site" --network main > "$base/deploy2" 2>&1 || { cat "$base/deploy2"; die "the second deploy"; }
azproxy relay push-statements --site "$site" --folder /root/site --network main
ask() { # server, id
  on "$1" curl -s -m 20 -H "Host: $site" -H "Origin: http://$site" -H 'Content-Type: application/json' -d "{\"h\":\"$handle\",\"args\":[$2]}" http://127.0.0.1:8080/_azl/sql
}
for where in one two; do has 'post 42' "$(ask "$where" 42)"; done
time (for id in $(seq 1 200); do ask two "$id" > /dev/null; done)

step "a backup, read back into an empty server"
time azproxy database backup --site "$site" --proxy one
good="$(azproxy database backups --site "$site" --proxy one | head -n 1 | cut -d' ' -f1)"
status="$(azproxy database status --proxy one)"; echo "$status"
has 'was read back' "$status"
sql "DELETE FROM \`$database\`.posts WHERE id > 10"

step "restore, and the way back"
sleep 1
azproxy database restore --site "$site" --proxy one --network main --from "$good"
for where in one two; do has 'post 4242' "$(ask "$where" 4242)"; done
azproxy database restore --site "$site" --proxy one --network main --back
for where in one two; do case "$(ask "$where" 4242)" in *'post 4242'*) die "$where is not on the database from before" ;; esac; done
azproxy database restore --site "$site" --proxy one --network main --from "$good" > /dev/null 2>&1

step "a damaged backup is refused, and the site stays"
on one bash -c "cd /var/lib/azproxy-database/backups/$site && cp -p $good keep && printf x >> $good"
azproxy database restore --site "$site" --proxy one --network main --from "$good" 2>&1 | tee "$base/damaged" || true
has 'not the file that was written' "$(cat "$base/damaged")"
on one bash -c "cd /var/lib/azproxy-database/backups/$site && mv keep $good"
has 'post 4242' "$(ask two 4242)"

step "copies on the other server"
for _ in $(seq 40); do on two test -s "/var/lib/azproxy/copies/$site/index" && break; sleep 5; done
on two cat "/var/lib/azproxy/copies/$site/index"

step "a full table, a night, an update"
on one systemctl start azproxy-database-backup.service
has 'was read back' "$(azproxy database status --proxy one)"
azproxy database update --proxy one
for where in one two; do has 'post 4242' "$(ask "$where" 4242)"; done

step "a database of somebody else is left alone"
echo "$key" | on other bash -c 'mkdir -p /root/.ssh && chmod 700 /root/.ssh && cat > /root/.ssh/authorized_keys'
on other bash -c 'if command -v apt-get > /dev/null; then DEBIAN_FRONTEND=noninteractive apt-get -qq -y install --no-install-recommends mariadb-server; else dnf -q -y install mariadb-server; fi' > /dev/null 2>&1
print="$(on other ssh-keygen -lf /etc/ssh/ssh_host_ed25519_key.pub | awk '{ print $2 }')"
azproxy install --ssh "root@$(address other)" --key /root/key --name other --port 8080 --bind 127.0.0.1 --host-key "$print" --binary /bed/azproxy-server > /dev/null 2>&1
azproxy deploy /root/site --site "$site" --proxy other > /dev/null 2>&1
azproxy database install --site "$site" --proxy other 2>&1 | tee "$base/other" || true
has 'is left alone' "$(cat "$base/other")"

step "remove: the second time with the code"
azproxy database remove --site "$site" --proxy one --network main 2>&1 | tee "$base/remove" || true
code="$(sed -n 's/.*--confirm \([0-9a-f]*\).*/\1/p' "$base/remove")"
azproxy database remove --site "$site" --proxy one --network main --confirm "$code"
on one bash -c 'command -v mariadbd' && die "the database server is still there"
on one bash -c "ls /var/lib/azproxy-database/backups/$site"
azproxy relay check --site "$site" --proxy two 2>&1 | grep -q 'has no database' || die "the other server is still connected"
echo; echo "VERDICT ok ($from)"
