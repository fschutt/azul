#!/bin/bash
# The update of the mail server, by the app's own code and with the real programs, on a Linux without root.
#
#   scripts/ci/mail_update_bed.sh TESTS FILES NEW-FOLDER
#
# TESTS: the test program of azlin-workspace-core (cargo test --no-run --features russh,real-stalwart-tests,mail-names --lib).
# FILES: a folder with the published archives, named `<version>-<name>`: v1.3.2-stalwart-aarch64-unknown-linux-musl.tar.gz,
# v1.4.0-stalwart-..., v2.0.1-stalwart-cli-...tar.xz. The app checks their hashes.
#
# Everything happens in a network and in mounts of its own (`unshare -rmn`): /etc, /opt, /var and /run are layers over the real ones that go when the
# script ends, the ports are the real ones and nobody outside sees them. What a user without root cannot have is a stand-in in NEW-FOLDER/bin: systemctl
# (starts and stops the real server), systemd-run, useradd, chown, and curl for the addresses of the archives alone.
set -euo pipefail
if [ "${1:-}" != --inside ]; then
  [ $# = 3 ] || { sed -n '3,5p' "$0"; exit 2; }
  [ ! -e "$3" ] || { echo "$3 is there already: give a new folder" >&2; exit 2; }
  mkdir -p "$3"
  exec unshare -rmn --kill-child -pf bash "$0" --inside "$(readlink -f "$1")" "$(readlink -f "$2")" "$(readlink -f "$3")"
fi
TESTS=$2; FILES=$3; W=$4; HOST=mail.example.org
mount -t proc proc /proc
mkdir "$W/bin" "$W/up" "$W/ca"
mount -t tmpfs tmpfs "$W/up"
for d in etc var; do
  mkdir "$W/up/$d" "$W/up/$d.work"
  mount -t overlay overlay -o "lowerdir=/$d,upperdir=$W/up/$d,workdir=$W/up/$d.work" "/$d"
done
mount -t tmpfs tmpfs /opt; mount -t tmpfs tmpfs /run; mkdir -p /run/systemd/system /var/log/stalwart
ip link set lo up; ip addr add 192.0.2.1/24 dev lo
echo "192.0.2.1 $HOST" >> /etc/hosts

# a certificate everybody here trusts, and one for another name
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -days 9 -keyout "$W/ca/ca.key" -out "$W/ca/ca.pem" -subj "/CN=test authority" 2>/dev/null
cat "$W/ca/ca.pem" >> /etc/ssl/certs/ca-certificates.crt
for name in "$HOST" other.example; do
  openssl req -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -keyout "$W/ca/$name.key" -out "$W/ca/$name.csr" -subj "/CN=$name" 2>/dev/null
  openssl x509 -req -in "$W/ca/$name.csr" -CA "$W/ca/ca.pem" -CAkey "$W/ca/ca.key" -days 9 -extfile <(echo "subjectAltName=DNS:$name") -out "$W/ca/$name.pem" 2>/dev/null
done
mkdir -p /etc/stalwart/tls; cp "$W/ca/$HOST.pem" /etc/stalwart/tls/cert.pem; cp "$W/ca/$HOST.key" /etc/stalwart/tls/key.pem

stand_in() { cat > "$W/bin/$1"; chmod 0755 "$W/bin/$1"; }
stand_in systemctl <<'STUB'
#!/bin/bash
# the unit stalwart.service: the program of ExecStart with the EnvironmentFile, as a process of this bed
P=/run/stalwart.pid
runs() { [ -s $P ] && kill -0 "$(cat $P)" 2>/dev/null; }
stops() {
  runs || return 0
  kill "$(cat $P)"
  for _ in $(seq 600); do runs || break; sleep 0.1; done
  : > $P
}
starts() {
  runs && return 0
  ( set -a; . /etc/stalwart/stalwart.env; set +a; cd /; exec setsid /opt/stalwart/bin/stalwart --config=/etc/stalwart/config.json >> /var/log/stalwart/log 2>&1 < /dev/null ) &
  echo $! > $P
}
[ "$1" = --quiet ] && shift
case "$1" in
  is-active) if runs; then echo active; else echo inactive; exit 3; fi ;;
  start) case "$2" in stalwart.service) starts ;; esac ;;
  stop) case "$2" in stalwart.service) stops ;; stalwart-recovery.service) [ -s /run/recovery.pid ] && { kill "$(cat /run/recovery.pid)" 2>/dev/null; while kill -0 "$(cat /run/recovery.pid)" 2>/dev/null; do sleep 0.1; done; : > /run/recovery.pid; } ;; esac; exit 0 ;;
  restart) stops; starts ;;
  show) if runs; then cat $P; else echo 0; fi ;;
esac
exit 0
STUB
stand_in systemd-run <<'STUB'
#!/bin/bash
( set -a; . /etc/stalwart/stalwart.env; STALWART_RECOVERY_MODE=1; STALWART_RECOVERY_MODE_PORT=8080; set +a; exec setsid /opt/stalwart/bin/stalwart --config=/etc/stalwart/config.json >> /var/log/stalwart/log 2>&1 < /dev/null ) &
echo $! > /run/recovery.pid
STUB
for name in useradd chown journalctl; do stand_in $name <<< '#!/bin/sh'; done
stand_in id <<'STUB'
#!/bin/sh
# there is one user here, and the user of the service is he
[ "$*" = '-u stalwart' ] && { echo 0; exit 0; }
exec /usr/bin/id "$@"
STUB
stand_in install <<'STUB'
#!/bin/bash
args=()
while [ $# -gt 0 ]; do case "$1" in -o|-g) shift 2 ;; *) args+=("$1"); shift ;; esac; done
exec /usr/bin/install "${args[@]}"
STUB
stand_in curl <<STUB
#!/bin/bash
# an archive comes from the folder; every other question is asked
url="\${@: -1}"
case "\$url" in
  https://github.com/stalwartlabs/*/releases/download/*)
    version=\$(basename "\$(dirname "\$url")"); out=
    while [ \$# -gt 0 ]; do [ "\$1" = -o ] && out=\$2; shift; done
    exec cp "$FILES/\$version-\$(basename "\$url")" "\$out" ;;
esac
exec /usr/bin/curl "\$@"
STUB
export PATH="$W/bin:$PATH" AZ_MAIL_UPDATE_BED="$W"
code=0
"$TESTS" mail_update_live --nocapture --test-threads 1 || code=$?
systemctl stop stalwart.service
[ $code = 0 ] || { echo '== the log of the server'; tail -40 /var/log/stalwart/log; }
exit $code
