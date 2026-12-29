//! The shell scripts of the mail server's update ([`crate::mail_update`]). They run on the server itself, one at a time.
//!
//! Every script may be run again after it broke off at any line. Example: the computer loses its power while the copy is put back. The next run of
//! [`PUT_BACK`] sees which folders are in their place already and does the rest.
//!
//! A question that got no answer is told as such and never as "no". Example: without the program `ip` the addresses of the server are unknown, so
//! [`DOOR`] says `AZ-DOOR=unknown:...` and not that the server is closed.
//!
//! What a script writes can be read by root alone, because each one begins with `umask 077`. Example: the list of the files of all mailboxes, beside
//! the copy. A file that others have to read gets its mode by name.
//!
//! The password of the administrator goes to port 8080 of the server itself. While the mail server is stopped, any account of the computer can listen
//! there. [`ADMINISTRATION`] therefore asks the kernel which user listens, before a script sends the password.

use crate::stalwart_plan::PRELUDE;

/// The folder of the copies, of the record of an update (`update.json`) and of its lock. Only root may read it.
pub const FOLDER: &str = "/var/backups/azlin";
/// The record of the update that runs, or that waits for a person: [`azlin_update_flow::journal::Place`] writes it.
pub const JOURNAL_FILE: &str = "/var/backups/azlin/update.json";
/// The drop-in of the unit that keeps everybody else out.
pub const HOLD_FILE: &str = "/etc/systemd/system/stalwart.service.d/azlin-hold.conf";
/// Where `systemctl set-property --runtime` keeps what it was told, until the computer is started again.
const LIVE_RULE: &str = "/run/systemd/system.control/stalwart.service.d";

/// Puts values in the place of `@@NAME@@`. The parts of a script come first, because they hold places of their own.
pub(crate) fn script(template: &str, values: &[(&str, &str)]) -> String {
    let mut text = template.to_string();
    let start = format!("umask 077\n{PRELUDE}");
    let parts = [("PRELUDE", start.as_str()), ("LOOKS", LOOKS), ("HELPERS", HELPERS), ("HOLD_FILE", HOLD_FILE), ("LIVE_RULE", LIVE_RULE), ("ROOT", FOLDER)];
    for (name, value) in parts.iter().chain(values) {
        text = text.replace(&format!("@@{name}@@"), value);
    }
    text
}

/// Shell functions that only look.
const LOOKS: &str = r#"service() {
  # active, inactive, failed, activating, ...; unknown when systemd does not say
  S=$($SUDO systemctl is-active stalwart.service 2>/dev/null) || true
  echo "${S:-unknown}"
}
is_down() { case "$(service)" in inactive|failed) return 0 ;; *) return 1 ;; esac; }
place_problem() {
  # why the data cannot be copied and put back by a rename: it is behind a link, on a disk of its own, or not where the set-up put it
  for d in /var/lib/stalwart /var/lib/stalwart/data /etc/stalwart; do
    if ! $SUDO test -d "$d" || $SUDO test -L "$d"; then echo "$d"; return 0; fi
    if [ "$($SUDO stat -c %d "$d")" != "$($SUDO stat -c %d "$(dirname "$d")")" ]; then echo "$d"; return 0; fi
  done
  if ! $SUDO grep -q '"path" *: *"/var/lib/stalwart/data"' /etc/stalwart/config.json; then echo /etc/stalwart/config.json; fi
}
files() {
  # every file with its size and time: two lists are the same only when nothing was written in between, whatever the clock does
  $SUDO find /var/lib/stalwart /etc/stalwart -printf '%p %s %T@\n' | LC_ALL=C sort
}
own_addresses() {
  # the addresses by which others reach this computer. A connection to one of them from here counts as one from outside for the rule of a unit
  ip -o addr show scope global 2>/dev/null | awk '{ sub("/.*", "", $4); print ($3 == "inet6" ? "[" $4 "]" : $4) }'
}
listeners() {
  # listeners <own|all>: who listens for connections, as "<user number> <address>:<port>" in the numbers of the kernel: 8080 is 1F90, and 127.0.0.1 is
  # 0100007F. The kernel knows the user behind a socket. The name of a program proves less, because each program chooses its own
  OWN=$(id -u stalwart 2>/dev/null) || return 1
  cat /proc/net/tcp /proc/net/tcp6 2>/dev/null | awk -v own="$OWN" -v want="$1" '$4 == "0A" && (want == "all" || $8 == own) { print $8, $2 }'
}
mail_ports() {
  # the ports on which the mail server listens for others: 25, 443, 465, 993, ... Its administration listens on 127.0.0.1 and is left out
  listeners own | while read -r _ at; do
    case "$at" in ??????7F:*|0000000000000000FFFF0000??????7F:*|00000000000000000000000001000000:*) continue ;; esac
    echo $((0x${at##*:}))
  done | sort -un
}
admin_port() {
  # who gets what is sent to 127.0.0.1:8080: the mail server (own), somebody else (other), or nobody. A listener on exactly this address comes before
  # one on all addresses
  if ! A=$(listeners all) || [ -z "$A" ]; then echo unknown; return 0; fi
  echo "$A" | awk -v own="$(id -u stalwart)" '
    function note(kind) { seen[kind] = 1; if ($1 != own) foreign[kind] = 1 }
    $2 ~ /^(0000000000000000FFFF0000)?0100007F:1F90$/ { note("exact") }
    $2 ~ /^0+:1F90$/ { note("all") }
    END { kind = seen["exact"] ? "exact" : "all"; print (seen[kind] ? (foreign[kind] ? "other" : "own") : "nobody") }'
}
asks() {
  # asks <address> <port>: the seconds until the connection stood, 0.000000 when it never did
  echo "curl -s -k --noproxy * --connect-timeout 2 --max-time 5 -o /dev/null -w %{time_connect} https://$1:$2/"
}
connects() {
  T=$(set -f; $(asks "$1" "$2") 2>/dev/null </dev/null) || true
  case "$T" in ''|0|0.000000|0,000000) return 1 ;; *) return 0 ;; esac
}
refused_inside() {
  # the same question of a program that has the rule: it must run, and it must not get through
  T=$(set -f; $SUDO systemd-run --quiet --wait --collect --pipe -p IPAddressDeny=any -p IPAddressAllow=localhost $(asks "$1" "$2") 2>/dev/null </dev/null) || true
  case "$T" in 0|0.000000|0,000000) return 0 ;; *) return 1 ;; esac
}
can_hold() {
  # for every address of this computer on which something answers: a program with the rule does not reach it. One address has to be there
  SEEN=1
  for a in $(own_addresses); do
    for p in 22 25 465 443 993; do
      if connects "$a" "$p"; then
        refused_inside "$a" "$p" || return 1
        SEEN=0
        break
      fi
    done
  done
  return "$SEEN"
}
reached_at() {
  # reached_at <ports>: the first address and port of the mail server that answer to others
  for a in $(own_addresses); do
    for p in $1; do
      if connects "$a" "$p"; then echo "$a:$p"; return 0; fi
    done
  done
  return 1
}
door() {
  # whether others reach the mail server: stopped, shut, open:<address and port>, or unknown:<why>
  case "$(service)" in inactive|failed) echo stopped; return 0 ;; unknown) echo unknown:service; return 0 ;; esac
  P=$(mail_ports)
  if [ -z "$P" ]; then echo unknown:ports; return 0; fi
  if [ -z "$(own_addresses)" ]; then echo unknown:addresses; return 0; fi
  if AT=$(reached_at "$P"); then echo "open:$AT"; return 0; fi
  # the question itself has to work: the same one is answered on this computer
  for p in $P; do
    if connects 127.0.0.1 "$p"; then echo shut; return 0; fi
  done
  echo unknown:silent
}
ready() {
  # the answer counts only when it comes from the mail server
  [ "$(admin_port)" = own ] && [ "$(curl -s --noproxy '*' -o /dev/null --max-time 5 -w '%{http_code}' http://127.0.0.1:8080/healthz/ready 2>/dev/null || true)" = 200 ]
}
"#;

/// The functions that change something.
const HELPERS: &str = r#"stop_server() {
  $SUDO systemctl stop stalwart.service >/dev/null 2>&1 || true
  for _ in $(seq 1 60); do
    if is_down; then return 0; fi
    sleep 1
  done
  if [ "$(service)" = unknown ]; then echo 'AZ-ERROR=not-known' >&2; else echo 'AZ-ERROR=stop' >&2; fi
  exit 31
}
wait_until_ready() {
  # wait_until_ready <seconds>: a server that has ended is not waited for
  END=$(($(date +%s) + $1))
  while [ "$(date +%s)" -lt "$END" ]; do
    if ready; then return 0; fi
    if is_down; then break; fi
    sleep 1
  done
  echo "AZ-ERROR=not-ready:$(service)" >&2
  exit 42
}
hold_on() {
  # whatever starts the service from now on: it reaches this computer only, and only this computer reaches it
  $SUDO mkdir -p -m 0755 "$(dirname @@HOLD_FILE@@)"
  printf '[Service]\nIPAddressDeny=any\nIPAddressAllow=localhost\n' | $SUDO tee @@HOLD_FILE@@ >/dev/null
  $SUDO chmod 0644 @@HOLD_FILE@@
  $SUDO systemctl daemon-reload
}
hold_off() {
  $SUDO rm -f @@HOLD_FILE@@
  $SUDO rmdir "$(dirname @@HOLD_FILE@@)" 2>/dev/null || true # drop: another file of the owner may be in it
  $SUDO systemctl daemon-reload
}
"#;

/// Looks at the server before an update. Each number stands in a line of its own; a line that is empty was not answered.
pub(crate) const LOOK: &str = r#"# azlin-mail-update:look
@@PRELUDE@@@@LOOKS@@above() { d="$1"; while [ ! -e "$d" ]; do d=$(dirname "$d"); done; echo "$d"; }
free_kb() { df -Pk "$(above "$1")" 2>/dev/null | awk 'NR==2 { print $4 }'; }
disk_of() { df -Pk "$(above "$1")" 2>/dev/null | awk 'NR==2 { print $1 }'; }
size_kb() { $SUDO du -sk "$1" 2>/dev/null | awk '{ print $1 }'; }
echo "ARCH=$(uname -m)"
echo "CURRENT=$(readlink /opt/stalwart/bin 2>/dev/null | sed 's#.*/##' || true)"
echo "DATA_KB=$(size_kb /var/lib/stalwart)"
echo "CONF_KB=$(size_kb /etc/stalwart)"
echo "BIN_KB=$(size_kb "$(readlink -f /opt/stalwart/bin)")"
echo "FREE_COPIES_KB=$(free_kb @@ROOT@@)"
echo "FREE_PROGRAMS_KB=$(free_kb /opt/stalwart/releases)"
if [ "$(disk_of @@ROOT@@)" = "$(disk_of /opt/stalwart/releases)" ]; then echo 'ONE_DISK=yes'; else echo 'ONE_DISK=no'; fi
if can_hold; then echo 'HOLD=yes'; else echo 'HOLD=no'; fi
echo "PLACE=$(place_problem)"
echo 'AZ-LOOKED=1'
"#;

/// Who listens on the port of the administration, and how the service is. A server that starts is waited for.
pub(crate) const ADMINISTRATION: &str = r#"# azlin-mail-update:administration
@@PRELUDE@@@@LOOKS@@for _ in $(seq 1 60); do
  A=$(admin_port)
  if [ "$A" != nobody ] || is_down; then break; fi
  sleep 1
done
echo "AZ-ADMINISTRATION=$A"
echo "AZ-SERVICE=$(service)"
"#;

/// How much the copy will hold, in kilobytes.
pub(crate) const SIZE: &str = r#"# azlin-mail-update:size
@@PRELUDE@@$SUDO du -sck /var/lib/stalwart /etc/stalwart 2>/dev/null | awk '$2 == "total" { print "KB=" $1 }'
"#;

/// Stops the server. Whatever starts it from here on, for example a restart of the computer, starts it closed to others.
pub(crate) const CLOSE: &str = r#"# azlin-mail-update:close
@@PRELUDE@@@@LOOKS@@@@HELPERS@@stop_server
hold_on
sync
echo "AZ-DOOR=$(door)"
"#;

/// Asks the ports of the server on the addresses that others use.
pub(crate) const DOOR: &str = r#"# azlin-mail-update:door
@@PRELUDE@@@@LOOKS@@echo "AZ-DOOR=$(door)"
"#;

/// Copies the data, the settings and the unit to a folder with the name of the old version.
pub(crate) const KEEP: &str = r#"# azlin-mail-update:keep
@@PRELUDE@@FROM=@@FROM@@
@@LOOKS@@B=@@ROOT@@/$FROM
# the copy is only right when the server is stopped the whole time
if ! is_down; then echo 'AZ-ERROR=not-held' >&2; exit 25; fi
PLACE=$(place_problem)
if [ -n "$PLACE" ]; then echo "AZ-ERROR=place:$PLACE" >&2; exit 38; fi
$SUDO mkdir -p @@ROOT@@
$SUDO chmod 0700 @@ROOT@@
# a copy of this name from an earlier update moves aside
if $SUDO test -e "$B"; then $SUDO mv "$B" "$B-$(date +%s)"; fi
$SUDO rm -rf "$B.partial"
$SUDO mkdir -p "$B.partial"
if ! { $SUDO cp -a /var/lib/stalwart "$B.partial/var-lib-stalwart" && $SUDO cp -a /etc/stalwart "$B.partial/etc-stalwart" && $SUDO cp -a /etc/systemd/system/stalwart.service "$B.partial/stalwart.service"; }; then
  # half a copy may be what fills the disk
  $SUDO rm -rf "$B.partial"
  echo 'AZ-ERROR=copy' >&2
  exit 33
fi
WANT=$($SUDO find /var/lib/stalwart /etc/stalwart | wc -l)
GOT=$($SUDO find "$B.partial/var-lib-stalwart" "$B.partial/etc-stalwart" | wc -l)
if [ "$WANT" != "$GOT" ]; then echo 'AZ-ERROR=copy' >&2; exit 33; fi
files | $SUDO tee "$B.partial/files" >/dev/null
$SUDO readlink /opt/stalwart/bin | $SUDO tee "$B.partial/bin-target" >/dev/null
sync
if ! is_down; then echo 'AZ-ERROR=not-held' >&2; exit 25; fi
$SUDO mv "$B.partial" "$B"
sync
echo "AZ-COPY=$B"
"#;

/// Puts the new program in the place of the old one and starts it, closed to others. The program was fetched and checked before the update began.
pub(crate) const PUT_IN: &str = r#"# azlin-mail-update:put-in
@@PRELUDE@@NEW=/opt/stalwart/releases/@@TO@@
B=@@ROOT@@/@@FROM@@
@@LOOKS@@@@HELPERS@@if ! is_down; then echo 'AZ-ERROR=not-held' >&2; exit 25; fi
for d in var-lib-stalwart etc-stalwart bin-target; do
  if ! $SUDO test -e "$B/$d"; then echo "AZ-ERROR=no-copy:$B" >&2; exit 35; fi
done
if ! (cd "$NEW" && sha256sum -c SHA256SUMS) >/dev/null 2>&1; then echo 'AZ-ERROR=new-program' >&2; exit 26; fi
hold_on
$SUDO ln -sfn "$NEW" /opt/stalwart/bin
sync
$SUDO systemctl start stalwart.service
"#;

/// Everything that the way back needs, looked at without a change. [`PUT_BACK`] begins with the same questions.
const CAN_GO_BACK: &str = r#"FROM=@@FROM@@
RUN=@@RUN@@
B=@@ROOT@@/$FROM
FAILED=@@ROOT@@/failed-@@TO@@-$RUN
OLD=/opt/stalwart/releases/$FROM
if $SUDO test -f "$B/bin-target"; then OLD=$($SUDO cat "$B/bin-target"); fi
is_put() {
  # is_put <folder> <name>: the copy is in the place of the folder, and what the new version left there was moved away
  $SUDO test -d "$1" && { $SUDO test -e "$1.failed-$RUN" || $SUDO test -e "$FAILED/$2"; }
}
is_as_copied() { $SUDO test -f "$B/files" && files | $SUDO cmp -s - "$B/files"; }
can_go_back() {
  if ! $SUDO test -x "$OLD/stalwart"; then echo 'AZ-ERROR=no-old-program' >&2; exit 32; fi
  NEEDED=''
  if ! is_put /var/lib/stalwart var-lib-stalwart; then NEEDED='var-lib-stalwart var-lib-stalwart/data'; fi
  if ! is_put /etc/stalwart etc-stalwart; then NEEDED="$NEEDED etc-stalwart"; fi
  for d in $NEEDED; do
    if ! $SUDO test -d "$B/$d" || $SUDO test -L "$B/$d"; then echo "AZ-ERROR=no-copy:$B" >&2; exit 35; fi
  done
  for d in /var/lib/stalwart /etc/stalwart; do
    if $SUDO test -L "$d" || { $SUDO test -d "$d" && [ "$($SUDO stat -c %d "$d")" != "$($SUDO stat -c %d "$(dirname "$d")")" ]; }; then echo "AZ-ERROR=place:$d" >&2; exit 38; fi
  done
  if ! is_put /var/lib/stalwart var-lib-stalwart && ! $SUDO test -e "/var/lib/stalwart.failed-$RUN"; then
    NEED=$($SUDO du -sk "$B/var-lib-stalwart" | awk '{ print $1 }')
    HALF=$($SUDO du -sck /var/lib/stalwart.azlin-partial 2>/dev/null | awk '$2 == "total" { print $1 }' || true)
    FREE=$(df -Pk /var/lib | awk 'NR==2 { print $4 }')
    case "$NEED:$FREE" in *[!0-9:]*|:*|*:) echo 'AZ-ERROR=room-not-known' >&2; exit 39 ;; esac
    NEED=$((NEED + @@ROOM_KB@@)); FREE=$((FREE + ${HALF:-0}))
    if [ "$FREE" -lt "$NEED" ]; then echo "AZ-ERROR=no-room:$((NEED / 1024)):$((FREE / 1024))" >&2; exit 39; fi
  fi
}
"#;

/// Asked before a person's way back: a server that people use is not stopped for one that cannot work.
pub(crate) const MAY_GO_BACK: &str = r#"# azlin-mail-update:may-go-back
@@PRELUDE@@@@LOOKS@@@@CAN_GO_BACK@@can_go_back
echo 'AZ-CAN=1'
"#;

/// Puts the copy and the old program back. Nothing is started here.
pub(crate) const PUT_BACK: &str = r#"# azlin-mail-update:put-back
@@PRELUDE@@@@LOOKS@@@@HELPERS@@@@CAN_GO_BACK@@exchange() {
  # exchange <copy> <folder> <name>: the copy takes the place of the folder by two renames, so a run that breaks off leaves the one or the other
  # whole. What the new version left waits beside it as <folder>.failed-<run>
  if is_put "$2" "$3"; then return 0; fi
  ASIDE="$2.failed-$RUN"
  $SUDO rm -rf "$2.azlin-partial"
  $SUDO cp -a "$1" "$2.azlin-partial"
  if [ "$($SUDO find "$1" | wc -l)" != "$($SUDO find "$2.azlin-partial" | wc -l)" ]; then echo 'AZ-ERROR=copy' >&2; exit 33; fi
  sync
  if ! $SUDO test -e "$ASIDE"; then
    if $SUDO test -d "$2"; then $SUDO mv "$2" "$ASIDE"; else $SUDO mkdir "$ASIDE"; fi
  fi
  $SUDO mv "$2.azlin-partial" "$2"
}
move_aside() {
  # move_aside <folder> <name>: what the new version left goes to the copies when both are on one disk, else it stays where it is
  ASIDE="$1.failed-$RUN"
  if ! $SUDO test -e "$ASIDE"; then return 0; fi
  if [ "$($SUDO stat -c %d "$ASIDE")" = "$($SUDO stat -c %d "$FAILED")" ]; then $SUDO mv "$ASIDE" "$FAILED/$2"; fi
}
stop_server
hold_on
can_go_back
$SUDO rm -rf "$B.partial" /etc/stalwart.azlin-partial /var/lib/stalwart.azlin-partial
if ! is_as_copied; then
  # no program is linked while the folders change places: a computer that starts again now starts no server on the wrong data
  $SUDO ln -sfn /opt/stalwart/releases/none-while-going-back /opt/stalwart/bin
  exchange "$B/var-lib-stalwart" /var/lib/stalwart var-lib-stalwart
  exchange "$B/etc-stalwart" /etc/stalwart etc-stalwart
fi
if $SUDO test -e "/var/lib/stalwart.failed-$RUN" || $SUDO test -e "/etc/stalwart.failed-$RUN"; then
  $SUDO mkdir -p "$FAILED"
  move_aside /var/lib/stalwart var-lib-stalwart
  move_aside /etc/stalwart etc-stalwart
fi
if $SUDO test -f "$B/stalwart.service"; then $SUDO cp -a "$B/stalwart.service" /etc/systemd/system/stalwart.service; fi
$SUDO systemctl daemon-reload
$SUDO ln -sfn "$OLD" /opt/stalwart/bin
sync
"#;

/// Starts the server that is in place and waits until it says that it is ready. One that runs already goes on.
pub(crate) const START: &str = r#"# azlin-mail-update:start
@@PRELUDE@@@@LOOKS@@@@HELPERS@@$SUDO systemctl start stalwart.service
wait_until_ready @@READY_SECONDS@@
"#;

/// Lets everybody in again, and looks whether they get in.
///
/// The server that was tested goes on, only the rule goes. Taking the file away changes nothing for a service that runs; `set-property` does (seen on
/// systemd 257). A new start is the second way.
pub(crate) const OPEN: &str = r#"# azlin-mail-update:open
@@PRELUDE@@@@LOOKS@@@@HELPERS@@hold_off
sync
LIFTED=0
if $SUDO systemctl set-property --runtime stalwart.service IPAddressDeny= IPAddressAllow= >/dev/null 2>&1; then LIFTED=1; fi
DOOR=$(door)
if [ "$LIFTED" = 0 ] || [ "$DOOR" = shut ]; then
  $SUDO systemctl restart stalwart.service
  wait_until_ready 300
  DOOR=$(door)
fi
# what set-property wrote down goes, so that the next start reads the files of the unit alone
$SUDO rm -f @@LIVE_RULE@@/50-IPAddressDeny.conf @@LIVE_RULE@@/50-IPAddressAllow.conf
$SUDO rmdir @@LIVE_RULE@@ 2>/dev/null || true # drop: another rule of the owner may be in it
$SUDO systemctl daemon-reload
echo "AZ-DOOR=$DOOR"
"#;

/// Which ports others reach, over IPv4 and IPv6, and whether the certificate is good under the name of the server.
///
/// A server behind a router may not reach its own name: curl's code 60 and 51 say that the certificate is wrong, 0 that it is right, and any other
/// that it was not seen.
pub(crate) const OUTSIDE: &str = r#"# azlin-mail-update:outside
@@PRELUDE@@HOST=@@MAIL_HOST@@
@@LOOKS@@ADDRESSES=$(own_addresses)
for p in $(mail_ports); do
  for f in 4 6; do
    SAID=''
    for a in $ADDRESSES; do
      case "$f$a" in 4\[*) continue ;; 4*) ;; 6\[*) ;; *) continue ;; esac
      if connects "$a" "$p"; then SAID=yes; break; else SAID=no; fi
    done
    if [ -n "$SAID" ]; then echo "AZ-PORT=$p $f $SAID"; fi
  done
done
for u in smtps://$HOST:465 imaps://$HOST:993 https://$HOST:443/; do
  C=0; curl -s --noproxy '*' --connect-timeout 5 --max-time 15 -o /dev/null "$u" </dev/null >/dev/null 2>&1 || C=$?
  echo "AZ-CERT=$C"
done
echo 'AZ-LOOKED=1'
"#;

/// The end of an update: half a copy goes, and one line is written to the list of the updates.
pub(crate) const END: &str = r#"# azlin-mail-update:end
@@PRELUDE@@$SUDO rm -rf @@ROOT@@/@@FROM@@.partial
printf '%s %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" @@RESULT@@ | $SUDO tee -a @@ROOT@@/updates.log >/dev/null
"#;

/// [`PUT_BACK`] or [`MAY_GO_BACK`] for the update `run` from `from` to `to`, all of them quoted.
pub(crate) fn way_back(template: &str, from: &str, to: &str, run: &str) -> String {
    script(&template.replace("@@CAN_GO_BACK@@", CAN_GO_BACK), &[("FROM", from), ("TO", to), ("RUN", run), ("ROOM_KB", "65536")])
}

#[cfg(all(test, target_os = "linux"))]
#[path = "mail_update_scripts_test.rs"]
mod tests;
