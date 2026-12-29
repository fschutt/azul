#!/usr/bin/env bash
# Runs `azdrive monitor` of a built program on this machine, the way the AzWorkspace app relies on it: the history of a server that is
# kept while the app is closed.
#
#   libs/deliver/check-monitor.sh <azdrive> [--systemd]
#
# Without a flag it runs the verbs as the current user on a folder of its own: check on an empty folder says none (exit 2), sample writes
# the ring file and prints how many numbers it took, check says ok, dump prints them back, the two unit texts are printed, a wrong verb is
# usage (exit 64).
#
# With --systemd it also puts the timer on this machine with the same steps as the app's button "Install the history timer"
# (install_script() in azul-workspace-core/src/metrics/source_server.rs): the group, the user azlin-monitor, the folder, the two units the
# program prints, `systemctl enable --now`. Then the unit runs under its own user with its sandbox, and the history it wrote is read back
# as that user. The timer must make a second look by itself. Needs sudo without a password and systemd: a Linux runner.
set -euo pipefail
azdrive="${1:?usage: check-monitor.sh <azdrive> [--systemd]}"
mode="${2:-}"
[ -f "$azdrive" ] || { echo "::error::no file $azdrive"; exit 1; }
chmod +x "$azdrive"
azdrive="$(cd "$(dirname "$azdrive")" && pwd)/$(basename "$azdrive")"

diagnose() {
  if [ "$mode" = "--systemd" ] && command -v systemctl >/dev/null; then
    echo "---- systemctl status azlin-monitor.service"
    sudo systemctl status azlin-monitor.service --no-pager || true
    echo "---- journalctl -u azlin-monitor.service"
    sudo journalctl -u azlin-monitor.service --no-pager -n 60 || true
  fi
}
fail() {
  echo "::error::$*"
  diagnose
  exit 1
}
# Runs a command that must end with the code $1, and keeps what it printed in $out.
expect_code() {
  local want="$1"
  shift
  local code=0
  out="$("$@" 2>&1)" || code=$?
  echo "\$ $* -> exit $code"
  echo "$out"
  [ "$code" = "$want" ] || fail "$* ended with $code, not $want"
}

work="$(mktemp -d)"
state="$work/state"
spool="$work/spool"
mkdir -p "$state" "$spool"

echo "== check on an empty folder: nothing was looked at yet"
expect_code 2 "$azdrive" monitor check --state "$state"
grep -qx 'STATE=none' <<<"$out" || fail "check on an empty folder does not say STATE=none"

echo "== sample: one look at this machine"
expect_code 0 "$azdrive" monitor sample --state "$state" --spool "$spool" --mail
took="$(sed -n 's/^SAMPLES=//p' <<<"$out")"
[ "${took:-0}" -ge 5 ] || fail "sample took ${took:-nothing}, expected at least 5 numbers"
grep -qx 'REFUSED=0' <<<"$out" || fail "sample refused a number"
[ -f "$state/metrics.azm" ] || fail "sample wrote no ring file"
perm="$(stat -c '%a' "$state/metrics.azm")"
[ "$perm" = 600 ] || fail "the ring file has mode $perm, not 600"

echo "== check: the look is fresh"
expect_code 0 "$azdrive" monitor check --state "$state"
grep -qx 'STATE=ok' <<<"$out" || fail "check does not say STATE=ok after a sample"

echo "== dump: what the app reads over SSH"
expect_code 0 "$azdrive" monitor dump --state "$state" --since 0
sed -n 1,4p <<<"$out"
grep -qx 'AZ-MONITOR=1' <<<"$out" || fail "dump has no AZ-MONITOR=1 line"
grep -q '"n":"server.mem.used.pct"' <<<"$out" || fail "dump has no server.mem.used.pct"
grep -q '"n":"server.uptime.seconds"' <<<"$out" || fail "dump has no server.uptime.seconds"
grep -qx 'AZ-TRUNCATED=0' <<<"$out" || fail "dump says it was cut"

echo "== the text of the unit and the timer, and a wrong verb"
grep -q '^ExecStart=/usr/local/bin/azdrive monitor sample' <<< "$("$azdrive" monitor print-unit)" || fail "print-unit has no ExecStart line"
grep -qx 'OnUnitInactiveSec=60' <<< "$("$azdrive" monitor print-timer)" || fail "print-timer is not once a minute"
expect_code 64 "$azdrive" monitor frobnicate

if [ "$mode" != "--systemd" ]; then
  echo "ok: azdrive monitor sample, check, dump and the two unit texts work on this machine"
  exit 0
fi

echo "== the timer on this machine, as the app's button puts it"
home=/var/lib/azlin/monitor
sudo install -m 0755 "$azdrive" /usr/local/bin/azdrive
getent group azlin >/dev/null 2>&1 || sudo groupadd --system azlin
id azlin-monitor >/dev/null 2>&1 || sudo useradd --system --no-create-home --shell /usr/sbin/nologin --groups azlin azlin-monitor
if getent group systemd-journal >/dev/null 2>&1; then sudo usermod -aG systemd-journal azlin-monitor; fi
sudo install -d -m 0755 -o root -g root /var/lib/azlin
sudo install -d -m 0750 -o azlin-monitor -g azlin-monitor "$home"
/usr/local/bin/azdrive monitor print-unit | sudo tee /etc/systemd/system/azlin-monitor.service >/dev/null
/usr/local/bin/azdrive monitor print-timer | sudo tee /etc/systemd/system/azlin-monitor.timer >/dev/null
sudo systemctl daemon-reload
systemd-analyze verify /etc/systemd/system/azlin-monitor.service /etc/systemd/system/azlin-monitor.timer || fail "systemd does not read the unit or the timer"
sudo systemctl enable --now azlin-monitor.timer
sudo systemctl is-active --quiet azlin-monitor.timer || fail "the timer is not active"

echo "== the unit runs once, under its own user and its sandbox"
sudo systemctl start azlin-monitor.service || fail "the unit failed"
expect_code 0 sudo -u azlin-monitor /usr/local/bin/azdrive monitor check --state "$home"
grep -qx 'STATE=ok' <<<"$out" || fail "the unit wrote a look, and check does not say ok"
[ "$(sudo stat -c '%U %a' "$home/metrics.azm")" = "azlin-monitor 600" ] || fail "the ring file is not 0600 of azlin-monitor"
expect_code 0 sudo -u azlin-monitor /usr/local/bin/azdrive monitor dump --state "$home" --since 0
grep -q '"n":"server.mem.used.pct"' <<<"$out" || fail "the dump of the unit has no server.mem.used.pct"

echo "== the timer makes the next look by itself (once a minute: wait up to 150 s)"
looks=0
for _ in $(seq 1 30); do
  sudo -u azlin-monitor /usr/local/bin/azdrive monitor dump --state "$home" --since 0 > "$work/dump.txt"
  looks="$(grep -c '"n":"server.uptime.seconds"' "$work/dump.txt" || true)"
  [ "$looks" -ge 2 ] && break
  sleep 5
done
[ "$looks" -ge 2 ] || fail "the timer made no second look in 150 s"
echo "looks of the uptime in the ring file: $looks"
sudo systemctl show azlin-monitor.timer -p NextElapseUSecMonotonic -p LastTriggerUSec || true

echo "== the sandbox, as systemd scores it"
systemd-analyze security --no-pager azlin-monitor.service || true
echo "ok: the monitor unit runs as azlin-monitor, writes its ring file and the timer looks again by itself"
