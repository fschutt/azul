//! Access at a server: whose public keys may sign in over ssh, and taking one away.
//!
//! The look lists every line of every `authorized_keys` file the server reads: with root (or sudo)
//! for every user of the server, without it for the user of the workspace only, and it says which of
//! the two it was. A line this module cannot read is listed too, never dropped: a hidden key would be
//! the one that stays.
//!
//! Every key file is read and changed with the rights of the user it belongs to, see [`crate::as_user`]. A file that cannot be read is
//! reported by name, and the removal then ends with an error and is tried again.
//!
//! The caller says what is ended together with a key ([`Ends`]). The ssh sessions of the key are always ended. All programs and services of
//! the account are ended only when the caller asks for it. Example: when Clara leaves, everything of the account `clara` ends, while the
//! website that runs as `deploy` keeps running. What is ended this way stays stopped after a restart of the server, until somebody runs the
//! `back.sh` that the answer names ([`Taken::kept`]). Ending everything of root or of the login of AzWorkspace is refused, because this
//! connection uses them.
//!
//! Taking a key away writes a new file beside the old one with the same mode and swaps
//! it in, so a cut connection never leaves half a file. The key this computer signs in with is
//! never taken away: with it the server would be out of reach. Then the open ssh sessions of the key
//! are ended: the journal of the server says which key opened which session. Only entries that sshd wrote as root count, because every
//! account can write a line that looks the same (`logger -t sshd`). Sessions that signed in with a password or another key keep running.
//! A session without an entry in the journal keeps running too, and is reported by name (`deploy@pts/0 (4711)`): the step stays open until
//! that session has ended or a person marks the step as done.
//!
//! A program of the account could restore the key. So each changed file is read again right after the change and once more about five
//! seconds later. If the key is back, the step stays open and offers to end all programs of the account ([`Hand::WroteBack`]).
//!
//! [`Hand::WroteBack`]: crate::access::model::Hand::WroteBack
//!
//! Reading the settings of sshd (`sshd -T`) needs root. If that fails, the default paths such as `~/.ssh/authorized_keys` are used, and the
//! step stays open until a person has checked the server, because sshd may be set to other paths.
//!
//! What this cannot do: evict somebody who was root here and prepared for it. Programs of root, a
//! timer that writes a key back, another ssh server, other users of the server stay. The look names what
//! sshd itself says about other ways in (a program that hands out keys, a certificate authority, a `Match`
//! block), and a key that comes back is noticed at the next look.

use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};

use crate::{
    access::{
        model::{outside_name, Account, AccountUse, Aside, Ends, Entry, Names, Passwords, Ref, RefKind, Seen, Sessions, Stops, MAX_OUTSIDE, MAX_REFS},
        seam::{Off, Taken},
    },
    as_user::AS_USER,
    limits::Limits,
    ssh::{SshTransport, Target},
    ssh_keys::fingerprint,
    stalwart_plan::PRELUDE,
    stalwart_ssh::last_line,
    words::Words,
};

/// The functions both scripts share, after [`AS_USER`]. `keyfiles` prints one line `user<TAB>uid<TAB>file` for each
/// path where sshd looks for keys, whether or not the file exists. Example: `deploy<TAB>1001<TAB>/home/deploy/.ssh/authorized_keys`.
const KEY_FILES: &str = r#"set -f
ALL=1
if ! $SUDO true >/dev/null 2>&1; then SUDO=''; ALL=0; fi
if ! can_switch; then echo 'AZ-KEY=no-switch'; exit 6; fi
# if sshd -T fails, use the default paths and print AZ-SETTINGS=not-known
SETTINGS=not-known
PATTERNS=''
if CONF=$(limited sh -c 'PATH="$PATH:/usr/sbin:/sbin"; sshd -T'); then
  PATTERNS=$(printf '%s\n' "$CONF" | awk '$1 == "authorizedkeysfile" { $1 = ""; print }')
  if [ -n "$PATTERNS" ]; then SETTINGS=known; fi
fi
[ -n "$PATTERNS" ] || PATTERNS='.ssh/authorized_keys .ssh/authorized_keys2'
# without the list of users the look would show a server without keys
if [ "$ALL" = 1 ]; then USERS=$(limited getent passwd) && [ -n "$USERS" ] || { echo 'the list of users could not be read' >&2; exit 7; }; fi
people() {
  if [ "$ALL" = 1 ]; then printf '%s\n' "$USERS" | awk -F: '{ print $1 "\t" $3 "\t" $6 }'; else printf '%s\t%s\t%s\n' "$(id -un)" "$(id -u)" "$HOME"; fi
}
T=$(printf '\t')
keyfiles() {
  people | while IFS="$T" read -r U N H; do
    [ -n "$H" ] || continue
    for P in $PATTERNS; do
      F=$(printf '%s' "$P" | sed "s|%h|$H|g; s|%u|$U|g; s|%U|$N|g; s|%%|%|g")
      case "$F" in /*) ;; none) continue ;; *) F="$H/$F" ;; esac
      printf '%s\t%s\t%s\n' "$U" "$N" "$F"
    done
  done | sort -u
}
umask 077
TMP=$(mktemp -d)
trap 'rm -rf "${TMP:?}"' EXIT
"#;

fn look_script() -> String {
    format!(
        r#"{PRELUDE}{AS_USER}{KEY_FILES}{ACCOUNTS}{SESSIONS}if [ "$ALL" = 1 ]; then echo 'AZ-SCOPE=all'; else echo 'AZ-SCOPE=own'; fi
# a Match block can allow passwords for some users, so the settings are only known when the files could be searched. grep ends with 1 when it finds no
# line, and with 2 after an error
MATCHES=$(limited sh -c 'for F in /etc/ssh/sshd_config /etc/ssh/sshd_config.d; do if [ -e "$F" ]; then grep -rils "^[[:space:]]*match[[:space:]]" "$F" || [ $? = 1 ] || exit 2; fi; done') || SETTINGS=not-known
echo "AZ-SETTINGS=$SETTINGS"
printf '%s\n' "$CONF" | awk '$1 == "passwordauthentication" || $1 == "kbdinteractiveauthentication" {{ if ($2 == "yes") print "AZ-PASSWORDS=yes" }}'
printf '%s\n' "$CONF" | awk '($1 == "authorizedkeyscommand" || $1 == "trustedusercakeys" || $1 == "authorizedprincipalscommand") && $2 != "none" {{ print "AZ-WAY=" $0 }}'
printf '%s\n' "$MATCHES" | sed -n 's/^./AZ-WAY=Match: &/p'
keyfiles > "$TMP/files"
ME=$(id -u)
people > "$TMP/people"
: > "$TMP/stops"
while IFS="$T" read -r U N F; do
  user_reads "$U" "$N" "$F" "$TMP/copy"
  case "$ANSWER" in
    known)
      echo "AZ-USER=$U"
      sed 's/^/AZ-LINE=/' "$TMP/copy"
      echo
      if [ "$N" = 0 ] || [ "$N" = "$ME" ]; then echo 'AZ-USE=ours'
      elif ! grep -q '[^[:space:]]' "$TMP/copy"; then echo 'AZ-USE=shared'
      else
        if apart "$U" "$N"; then echo 'AZ-USE=shared'; else echo 'AZ-USE=quiet'; fi
        if ! grep -qxF -e "$U" "$TMP/stops"; then
          echo "$U" >> "$TMP/stops"
          stops "$U" "$N" "$(awk -F "$T" -v u="$U" '$1 == u {{ print $3; exit }}' "$TMP/people")"
        fi
      fi ;;
    not-there) ;;
    *) echo "AZ-NOT-READ=$U: $F" ;;
  esac
done < "$TMP/files"
: > "$TMP/prints"
if read_log && [ "$TRUST" = 1 ] && list_sessions > "$TMP/found"; then
  echo 'AZ-LOG=known'
  awk '{{ print "AZ-OPEN=" $4 }}' "$TMP/found"
fi
echo 'AZ-END=1'
"#
    )
}

/// Shell functions that find and stop what an account runs. They need [`KEY_FILES`].
///
/// `end_everything` also keeps it stopped after a restart of the server: it disables the services, turns lingering off and moves the cron and at
/// files of the account into `/var/lib/azlin-ended`. Example: after the removal of `clara`, `/var/lib/azlin-ended/clara` holds her crontab and `back.sh`.
/// `sh /var/lib/azlin-ended/clara/back.sh` puts the crontab back and starts the services again.
const ACCOUNTS: &str = r#"
# services USER UID: prints the systemd services with User= set to this user, and the timers and sockets that start them, for example
# site.service and site.timer. Leaves out user@UID.service, which systemd starts for each login. Fails when systemctl fails
# or is missing, because another program can start services there
services() {
  # an enabled service can be missing in the list of loaded units, so the enabled ones are asked for by name
  LISTED=$(limited systemctl list-unit-files '*.service' --state=enabled,enabled-runtime --no-legend) || return 1
  LISTED=$(printf '%s\n' "$LISTED" | awk '$1 != "" && $1 !~ /@\./ { print $1 }')
  UNITS=$(limited systemctl show --all '*.service' $LISTED -p Id -p User -p TriggeredBy) || return 1
  printf '%s\n\n' "$UNITS" | awk -v u="$1" -v n="$2" '
    /^Id=/ { id = substr($0, 4) }
    /^User=/ { user = substr($0, 6) }
    /^TriggeredBy=/ { by = substr($0, 13) }
    /^$/ {
      if ((user == u || user == n) && id !~ /^user@/) {
        count = split(id " " by, unit, " ")
        for (i = 1; i <= count; i++) if (!(unit[i] in said)) { said[unit[i]] = 1; print unit[i] }
      }
      id = ""; user = ""; by = ""
    }'
}
# own_services UID: prints the running services that the user started without root (systemctl --user), and "azproxy" when the user runs azproxy.
# The names come from the control groups of the processes. Fails when the processes cannot be read
own_services() {
  LIST=$(table) || return 1
  printf '%s\n' "$LIST" | awk -v who="$1" '$3 == who && $6 == "azproxy" { found = 1 } END { if (found) print "azproxy" }'
  limited sh -c 'grep -H "" /proc/[0-9]*/cgroup' | awk -v who="$1" -v me="/$$/cgroup:" '
    index($0, me) { seen = 1 }
    match($0, "/user@" who "[.]service/.*") {
      count = split(substr($0, RSTART, RLENGTH), part, "/")
      for (i = 3; i <= count; i++) {
        sub(/;.*/, "", part[i])
        if (part[i] ~ /[.]service$/ && !(part[i] in said)) { said[part[i]] = 1; print part[i] }
      }
    }
    END { exit !seen }'
}
# jobs USER UID: prints the crontab and the at files of the user. Fails when a folder cannot be read
jobs() {
  limited sh -c 'for F in "/var/spool/cron/crontabs/$1" "/var/spool/cron/tabs/$1" "/var/spool/cron/$1"; do if [ -f "$F" ]; then echo "$F"; fi; done
for D in /var/spool/cron/atjobs /var/spool/at /var/spool/atjobs; do if [ -d "$D" ]; then find "$D" -maxdepth 1 -type f -user "$2" || exit 1; fi; done' sh "$1" "$2"
}
# root_jobs USER: prints the cron files of root that start programs as the user, for example /etc/cron.d/site. Fails when they cannot be read
root_jobs() {
  # grep ends with 1 when no line matches, and with more when it failed
  LINES=$(limited sh -c 'for F in /etc/crontab /etc/cron.d; do if [ -e "$F" ]; then grep -rHE "^[^#]" "$F" || [ $? = 1 ] || exit 2; fi; done') || return 1
  printf '%s\n' "$LINES" | awk -v u="$1" '
    { file = $0; sub(/:.*/, "", file); sub(/^[^:]*:[ \t]*/, ""); who = ($1 ~ /^@/) ? $2 : $6 }
    who == u && !(file in said) { said[file] = 1; print file }'
}
lingers() { $SUDO sh -c '[ -e "/var/lib/systemd/linger/$1" ]' sh "$1" </dev/null; }
# loose UID: prints the programs of the user that were started outside of an ssh session, for example "node (4711)". Fails when table fails
loose() {
  LIST=$(table) || return 1
  printf '%s\n' "$LIST" | awk -v who="$1" '
    { up[$1] = $2; uid[$1] = $3; name[$1] = $6; if (($3 == who || $4 == who) && $5 !~ /^Z/) its[$1] = 1 }
    END {
      for (p in its) {
        if (name[p] == "systemd" || name[p] == "(sd-pam)") continue
        held = 0
        for (q = p; q + 0 > 1 && (q in up); q = up[q]) if (name[q] ~ /^sshd/ && uid[q] == 0) { held = 1; break }
        if (!held) print name[p] " (" p ")"
      }
    }'
}
# plain TEXT: true when the text can be put into back.sh between single quotes
plain() { case "$1" in -* | *[!A-Za-z0-9/._:=@+\\\$-]*) return 1 ;; esac; }
# plain_name USER: true when the name can also be the name of a folder and of a systemd or cron entry. Names from a directory service can hold
# other signs, for example "CORP\clara". Such an account is reported, and what belongs to it stays as it is
plain_name() { case "$1" in "" | .* | */* | *\\*) return 1 ;; esac; plain "$1"; }
# apart USER UID: true when the account has a service, lingering, a cron or at job, or a program that was started outside of an ssh session.
# Also true when one of these questions fails
apart() {
  plain_name "$1" || return 0
  RUNS=$(services "$1" "$2") || return 0
  JOBS=$(jobs "$1" "$2") || return 0
  LOOSE=$(loose "$2") || return 0
  OF_ROOT=$(root_jobs "$1") || return 0
  if [ -n "$RUNS$JOBS$LOOSE$OF_ROOT" ]; then return 0; fi
  lingers "$1"
}
# stops USER UID HOME: prints what end_everything stops. Each list is followed by a line such as AZ-STOPS=services. That line is missing when the
# list could not be read
stops() {
  plain_name "$1" || return 0
  OWN=$(own_services "$2") || OWN=failed
  if RUNS=$(services "$1" "$2") && [ "$OWN" != failed ]; then
    printf '%s\n' "$RUNS" "$OWN" | awk '$0 != "" && $0 != "azproxy" { print "AZ-SERVICE=" $0 }'
    echo 'AZ-STOPS=services'
  fi
  if JOBS=$(jobs "$1" "$2") && OF_ROOT=$(root_jobs "$1"); then
    printf '%s\n' "$JOBS" | sed -n 's/^./AZ-JOB=&/p'
    printf '%s\n' "$OF_ROOT" | sed -n 's/^./AZ-ROOT-JOB=&/p'
    echo 'AZ-STOPS=jobs'
  fi
  # azproxy keeps one folder per website, for example /var/lib/azproxy/sites/example.org. The folders belong to the account it runs as. When
  # azproxy runs and none of the usual places has its folder, the websites are not known
  case "$OWN" in
    failed) ;;
    *azproxy*)
      if SITES=$(as_user "$1" sh -c 'cd / || exit 1
SEEN=0
for D in "$1"/.local/share/azproxy* /var/lib/azproxy*; do
  if [ -O "$D" ] && [ -d "$D/sites" ]; then ls -1 "$D/sites" || exit 1; SEEN=1; fi
done
[ "$SEEN" = 1 ]' sh "$3" </dev/null 2>/dev/null); then
        printf '%s\n' "$SITES" | sed -n 's/^./AZ-SITE=&/p'
        echo 'AZ-STOPS=sites'
      fi ;;
    *) echo 'AZ-STOPS=sites' ;;
  esac
}
ENDED=/var/lib/azlin-ended
# note USER COMMAND: adds a command to back.sh in the folder of the account. back.sh first renames itself, so it runs once
note() {
  only_root "$ENDED/$1" files || return 1
  printf '%s\n' "$2" | $SUDO sh -c 'set -eu
umask 077
mkdir -p -- "$1"
if [ ! -e "$1/back.sh" ]; then printf "mv -- \047%s\047 \047%s\047\n" "$1/back.sh" "$1/back.sh.done" > "$1/back.sh"; fi
cat >> "$1/back.sh"' sh "$ENDED/$1" 2>/dev/null
}
# jobs_aside USER UID: moves the crontab and the at files of the user into the folder of the account
jobs_aside() {
  JOBS=$(jobs "$1" "$2") || return 1
  for JOB in $JOBS; do
    plain "$JOB" || continue
    TO="$ENDED/$1/job-$(basename -- "$JOB").$$"
    note "$1" "mv -n -- '$TO' '$JOB'" || return 1
    $SUDO mv -- "$JOB" "$TO" </dev/null 2>/dev/null || return 1
  done
}
# unit_state UNIT: sets STARTS (enabled, disabled, static, transient) and ACTIVE (active, inactive, failed). Fails when systemctl gives no answer
unit_state() {
  # systemctl also ends with an error after it has printed "disabled" or "inactive". is-enabled ends with 1 and prints no word for a service
  # without a file, for example after its package was removed. STARTS is then empty
  STARTS=$(limited systemctl is-enabled "$1") || [ $? = 1 ] || [ -n "$STARTS" ] || return 1
  ACTIVE=$(limited systemctl is-active "$1") || [ -n "$ACTIVE" ] || return 1
}
# end_everything USER UID: stops and disables the services of the user, turns lingering off, moves its cron and at files away and then ends all
# remaining programs. Fails when a program keeps running, when a command cannot be written into back.sh or when a cron file cannot be moved. The
# other steps go on after an error, because remains asks for the state again and names each service that still runs or can still start. When
# plain_name refuses the name, it fails before it changes anything
end_everything() {
  plain_name "$1" || return 1
  RUNS=$(services "$1" "$2") || RUNS=''
  for UNIT in $RUNS; do
    plain "$UNIT" || continue
    unit_state "$UNIT" || return 1
    case "$STARTS $ACTIVE" in
      "transient "*) note "$1" " # $UNIT was started by hand and has no file" || return 1 ;;
      "enabled active" | "enabled activating") note "$1" "systemctl enable --now '$UNIT'" || return 1 ;;
      "enabled "*) note "$1" "systemctl enable '$UNIT'" || return 1 ;;
      *" active" | *" activating") note "$1" "systemctl start '$UNIT'" || return 1 ;;
      *) ;;
    esac
    # drop: remains asks systemctl again and names a service that is still enabled
    case "$STARTS" in enabled*) limited systemctl disable "$UNIT" >/dev/null || true ;; esac
  done
  if lingers "$1"; then
    note "$1" "loginctl enable-linger '$1'" || return 1
    # drop: remains looks at the linger file again and names it
    limited loginctl disable-linger "$1" >/dev/null || true
  fi
  jobs_aside "$1" "$2" || return 1
  # drop: end_programs ends what still runs, and remains names a service that is still active
  limited systemctl stop $RUNS "user@$2.service" >/dev/null || true
  end_programs "$1" "$2" || return 1
  # once more, because a program could write a crontab until it ended
  jobs_aside "$1" "$2"
}
# remains USER UID: prints what still runs or can still start, for example AZ-REMAINS=clara: /etc/cron.d/site. Prints AZ-REMAINS-UNREAD=clara when
# one of the questions fails
remains() {
  if RUNS=$(services "$1" "$2") && JOBS=$(jobs "$1" "$2") && OF_ROOT=$(root_jobs "$1") && LOOSE=$(loose "$2"); then
    for UNIT in $RUNS; do
      if ! unit_state "$UNIT"; then echo "AZ-REMAINS-UNREAD=$1"; continue; fi
      case "$STARTS $ACTIVE" in
        enabled* | *" active" | *" activating" | *" reloading") printf 'AZ-REMAINS=%s: %s\n' "$1" "$UNIT" ;;
        *) ;;
      esac
    done
    if lingers "$1"; then echo "AZ-REMAINS=$1: linger"; fi
    printf '%s\n' "$JOBS" "$OF_ROOT" "$LOOSE" | awk -v u="$1" '$0 != "" { print "AZ-REMAINS=" u ": " $0 }'
  else
    echo "AZ-REMAINS-UNREAD=$1"
  fi
}
"#;

/// Shell functions that match ssh sessions to keys with the entries of sshd in the journal. `list_sessions` prints one line
/// `KIND PID USER KEY` per session: `end` for a key in `$TMP/prints`, `named` for another key or a password, `unknown` when the journal has no
/// entry. Example:
/// `end 4711 deploy@pts/0 SHA256:...`. The session of this script is left out. It fails when the processes cannot be read, and the sessions then count
/// as not known.
const SESSIONS: &str = r#"
# mine: prints the process ids of this script and of everything above it, so of our own ssh session
mine() {
  LIST=$(table) || return 1
  printf '%s\n' "$LIST" | awk -v me="$$" '{ up[$1] = $2 } END { for (p = me; p + 0 > 1 && (p in up); p = up[p]) print p }'
}
# opened: prints one line per login: "4711 SHA256:..." for a key, "4711 by-password" for a password. A login with a key whose fingerprint is not
# in the entry is left out, so its session counts as unknown.
# Only entries of a process sshd that ran as root count. Every account can add a line that looks the same with "logger -t sshd", and such a line
# also ends up in /var/log/auth.log, so that file is not read. Without a journal the sessions are not known
opened() {
  ENTRIES=$(limited journalctl -b --no-pager -o short-unix _COMM=sshd _UID=0 + _COMM=sshd-session _UID=0) || return 0
  printf '%s\n' "$ENTRIES" | awk '$3 ~ /^sshd(-session)?\[[0-9]+\]:$/ && $4 == "Accepted" {
    pid = $3; gsub(/[^0-9]/, "", pid)
    way = "by-" $5; sub(/\/.*/, "", way)
    if ($5 == "publickey") {
      at = index($0, " ssh2: ")
      if (!at || split(substr($0, at + 7), word, " ") < 2 || word[2] !~ /^SHA256:[A-Za-z0-9+\/]+$/) next
      way = word[2]
    }
    print pid, way }'
}
# TRUST: 1 when the log contains the session of this script, which shows that the log is complete enough to use
TRUST=0
read_log() {
  mine > "$TMP/mine" || return 1
  opened > "$TMP/opened"
  while read -r P; do if grep -q "^$P " "$TMP/opened"; then TRUST=1; fi; done < "$TMP/mine"
  return 0
}
# processes: prints "PID PPID USER@TERMINAL" for each sshd process of a session. sshd writes that into its command line: "sshd: deploy@pts/0"
processes() {
  LIST=$(table) || return 1
  printf '%s\n' "$LIST" | awk '$6 ~ /^sshd/ && $5 !~ /^Z/ { print $1, $2 }' | while read -r P UP; do
    TITLE=$(limited sh -c 'tr "\0" " " < "/proc/$1/cmdline"' sh "$P") || TITLE=''
    # an empty command line is fine for a process that has ended in the meantime
    if [ -n "$TITLE" ]; then echo "$P $UP $TITLE"; elif [ -e "/proc/$P" ]; then echo "$P $UP unread"; fi
  done | awk '
    $3 == "unread" { bad = 1 }
    $3 ~ /^sshd(-session)?:$/ && $0 !~ /\[(listener|accepted|net|preauth)\]/ && $0 !~ /listener/ { print $1, $2, $4 }
    END { exit bad }'
}
list_sessions() {
  OPEN=$(processes) || return 1
  printf '%s\n' "$OPEN" | awk -v all="$ALL" -v me="$(id -un)" '
    FILENAME == ARGV[1] { mine[$1] = 1; next }
    FILENAME == ARGV[2] { bad[$1] = 1; next }
    FILENAME == ARGV[3] { key[$1] = $2; next }
    $1 != "" { up[$1] = $2; who[$1] = $3; pids[++n] = $1 }
    END {
      for (i = 1; i <= n; i++) {
        p = pids[i]
        # sshd runs two processes per session: only the parent is listed
        if ((p in mine) || (up[p] in who)) continue
        name = who[p]; k = (p in key) ? key[p] : ""
        for (j = 1; j <= n; j++) if (up[pids[j]] == p) { name = who[pids[j]]; if (k == "" && (pids[j] in key)) k = key[pids[j]] }
        split(name, part, "@")
        if (all == 0 && part[1] != me && k == "") continue
        what = "named"
        if (k == "") { what = "unknown"; k = "-" } else if (k in bad) what = "end"
        print what, p, name, k
      }
    }
  ' "$TMP/mine" "$TMP/prints" "$TMP/opened" -
}
"#;

/// Ends the sessions of the keys in `$TMP/prints`. Prints how many of them are still open (`AZ-SESSIONS=0`), and one line for each session
/// without an entry in the log (`AZ-UNKNOWN=deploy@pts/0 (4711)`). When the processes cannot be read it prints neither, and the caller keeps the step
/// open.
const END_SESSIONS: &str = r#"
if read_log; then
  for ROUND in TERM TERM KILL last; do
    LEFT=''
    if ! list_sessions > "$TMP/found"; then break; fi
    LEFT=$(grep -c '^end' "$TMP/found" || true)
    if [ "$LEFT" = 0 ] || [ "$ROUND" = last ]; then break; fi
    while read -r WHAT P REST; do
      if [ "$WHAT" != end ]; then continue; fi
      BELOW=$(processes | awk -v up="$P" '$2 == up { print $1 }')
      # 1: a process has ended by itself. Any other error means that no signal was sent: the sessions stay open and are counted below
      $SUDO sh -c "$SEND" sh "$ROUND" $BELOW "$P" </dev/null 2>/dev/null || [ $? = 1 ] || break 2
    done < "$TMP/found"
    sleep 1
  done
  if [ -n "$LEFT" ]; then
    awk '$1 == "unknown" { print "AZ-UNKNOWN=" $3 " (" $2 ")" }' "$TMP/found"
    echo "AZ-SESSIONS=$LEFT"
  fi
fi
"#;

/// The script that removes the lines with these keys from every key file and then ends their sessions. It first checks that `keep`, the key
/// of this computer, is in a key file of the login it runs as, and stops with `AZ-KEY=keep-missing` if it is not.
///
/// For the accounts in `everything`, all services and programs are ended before the file is changed. If some of them keep running, the script
/// prints `AZ-PROGRAMS=user` and leaves that file as it is, so that the next try starts from the same state. At the end it looks at each ended
/// account again: `AZ-REMAINS=user: site.service` names what still runs or can still start, `AZ-ASIDE=folder` names the folder with the cron
/// and at files and the commands that bring everything back. Each changed file is read again
/// right after the change and about five seconds after the sessions ended. If a removed key is back, the script prints `AZ-BACK=user`.
fn take_script(blobs: &[String], prints: &[String], everything: &[String], keep: &str) -> String {
    format!(
        r#"{PRELUDE}{AS_USER}{KEY_FILES}{ACCOUNTS}{SESSIONS}cat > "$TMP/keys" <<'AZKEYS'
{keys}
AZKEYS
cat > "$TMP/prints" <<'AZPRINTS'
{prints}
AZPRINTS
cat > "$TMP/all" <<'AZALL'
{everything}
AZALL
KEEP='{keep}'
holds() {{ awk -v k="$KEEP" '{{ for (i = 1; i <= NF; i++) if ($i == k) found = 1 }} END {{ exit !found }}' "$1"; }}
# without USER UID FILE: copies the file to $TMP/old and writes it without the removed keys to $TMP/new. True when the two differ
without() {{
  user_reads "$1" "$2" "$3" "$TMP/old"
  if [ "$ANSWER" != known ]; then return 1; fi
  awk 'FILENAME == ARGV[1] {{ gone[$1] = 1; next }} {{ for (i = 1; i <= NF; i++) if ($i in gone) next; print }}' "$TMP/keys" "$TMP/old" > "$TMP/new"
  ! cmp -s "$TMP/old" "$TMP/new"
}}
# true when one line holds both the key of this computer and a removed key, so that removing the line would lock us out
both() {{ holds "$TMP/old" && ! holds "$TMP/new"; }}
ME=$(id -u)
people > "$TMP/people"
# this connection uses root and our own login: refuse before anything is changed
while IFS="$T" read -r U N H; do
  if grep -qxF -e "$U" "$TMP/all" && {{ [ "$N" = 0 ] || [ "$N" = "$ME" ]; }}; then echo 'AZ-KEY=ours'; exit 4; fi
done < "$TMP/people"
keyfiles > "$TMP/files"
FOUND=0
: > "$TMP/change"
while IFS="$T" read -r U N F; do
  if without "$U" "$N" "$F"; then
    if both; then echo 'AZ-KEY=keep-missing'; exit 3; fi
    printf '%s\t%s\t%s\n' "$U" "$N" "$F" >> "$TMP/change"
  fi
  # our key counts only in the file of our own login: in the file of another account it would not let us sign in here
  if [ "$N" = "$ME" ] && holds "$TMP/old"; then FOUND=1; fi
done < "$TMP/files"
if [ "$FOUND" = 0 ]; then echo 'AZ-KEY=keep-missing'; exit 3; fi
: > "$TMP/stuck"
: > "$TMP/ended"
# without root the script can only end its own programs, so every account stays as it is
if [ "$ALL" = 0 ]; then sed -n 's/^./AZ-PROGRAMS=&/p' "$TMP/all"; fi
while IFS="$T" read -r U N H; do
  if ! grep -qxF -e "$U" "$TMP/all"; then continue; fi
  if end_everything "$U" "$N"; then printf '%s\t%s\n' "$U" "$N" >> "$TMP/ended"; else echo "AZ-PROGRAMS=$U"; echo "$U" >> "$TMP/stuck"; fi
done < "$TMP/people"
: > "$TMP/written"
: > "$TMP/back"
# back: reads the changed files again and writes the users whose file holds a removed key again to $TMP/back
back() {{
  while IFS="$T" read -r U N F; do
    if without "$U" "$N" "$F" && ! grep -qxF -e "$U" "$TMP/back"; then echo "$U" >> "$TMP/back"; fi
  done < "$TMP/written"
}}
while IFS="$T" read -r U N F; do
  if grep -qxF -e "$U" "$TMP/stuck"; then continue; fi
  # read the file again, because the user may have changed it in the meantime
  if ! without "$U" "$N" "$F"; then continue; fi
  if both; then echo 'AZ-KEY=keep-missing'; exit 3; fi
  if user_writes "$U" "$N" "$F" "$TMP/new"; then printf '%s\t%s\t%s\n' "$U" "$N" "$F" >> "$TMP/written"; else echo "AZ-NOT-WRITTEN=$U: $F"; fi
done < "$TMP/change"
back
echo 'AZ-KEY=removed'
{END_SESSIONS}if [ -s "$TMP/written" ]; then sleep 5; back; fi
sed 's/^/AZ-BACK=/' "$TMP/back"
while IFS="$T" read -r U N; do
  remains "$U" "$N"
  if $SUDO test -e "$ENDED/$U/back.sh" </dev/null; then echo "AZ-ASIDE=$ENDED/$U"; fi
done < "$TMP/ended"
"#,
        keys = blobs.join("\n"),
        prints = prints.join("\n"),
        everything = everything.join("\n"),
    )
}

/// The type and the key of a line of `authorized_keys`, past its options. Options may hold quoted
/// text with blanks in it, also text that looks like a key. `None`: the line cannot be read.
fn key_of_line(line: &str) -> Option<(String, Vec<u8>, String)> {
    let is_type = |word: &str| ["ssh-", "ecdsa-", "sk-", "webauthn-"].iter().any(|p| word.starts_with(p));
    let mut rest = line.trim();
    if !is_type(rest.split_whitespace().next()?) {
        let mut quoted = false;
        let mut before = ' ';
        let end = rest.char_indices().find_map(|(at, c)| {
            if c == '"' && before != '\\' {
                quoted = !quoted;
            }
            before = c;
            (c.is_whitespace() && !quoted).then_some(at)
        })?;
        rest = rest[end..].trim_start();
    }
    let mut words = rest.split_whitespace();
    let kind = words.next().filter(|k| is_type(k))?;
    let blob = words.next()?;
    let bytes = STANDARD.decode(blob).ok()?;
    Some((blob.to_string(), bytes, format!("{kind} {}", words.collect::<Vec<_>>().join(" "))))
}

/// One key of the server.
struct Line {
    /// The key as the file holds it. `None`: a line that cannot be read.
    blob: Option<String>,
    print: String,
    label: String,
    user: String,
}

struct Listed {
    lines: Vec<Line>,
    passwords: Passwords,
    /// Only the login of the workspace could be read.
    partial: bool,
    ways: Vec<String>,
    /// The key files that could not be read, for example `deploy: /home/deploy/.ssh/authorized_keys`.
    unread: Vec<String>,
    /// Each account with a key file, and its use judged by its programs. [`Self::accounts`] adds the number of keys.
    uses: Vec<(String, AccountUse)>,
    /// What stops with each account when all its programs are ended.
    stops: Vec<(String, Stops)>,
    sessions: Sessions,
    cut: bool,
}

impl Listed {
    /// The accounts with at least one key. An account with two or more keys, or with an unreadable key file, counts as shared.
    fn accounts(&self) -> Vec<Account> {
        let mut out: Vec<Account> = Vec::new();
        for (name, usage) in &self.uses {
            let keys: Vec<String> = self.lines.iter().filter(|l| l.user == *name).map(|l| l.print.clone()).collect();
            if keys.is_empty() || out.iter().any(|a| a.name == *name) {
                continue;
            }
            let least = |a: AccountUse, b: AccountUse| match (a, b) {
                (AccountUse::Ours, _) | (_, AccountUse::Ours) => AccountUse::Ours,
                (AccountUse::Shared, _) | (_, AccountUse::Shared) => AccountUse::Shared,
                (AccountUse::OnePerson, AccountUse::OnePerson) => AccountUse::OnePerson,
            };
            let unread = self.unread.iter().any(|file| file.starts_with(&format!("{name}: ")));
            let by_keys = if keys.len() == 1 && !unread { AccountUse::OnePerson } else { AccountUse::Shared };
            let usage = self.uses.iter().filter(|(other, _)| other == name).map(|(_, usage)| *usage).fold(least(*usage, by_keys), least);
            let stops = self.stops.iter().find(|(other, _)| other == name).map(|(_, stops)| stops.clone()).unwrap_or_default();
            out.push(Account { name: name.clone(), usage, keys, stops });
        }
        out
    }
}

/// The access over ssh of one server.
pub struct ShellAccess<'a> {
    pub ssh: &'a dyn SshTransport,
    pub target: &'a Target,
    /// The public key this computer signs in with (its line). It stays.
    pub keep: &'a str,
    pub limits: &'a Limits,
}

fn no_answer(detail: &str) -> Off {
    Off::unreachable(Words::new("azworkspace-access-shell-answer").arg("detail", detail))
}

/// Adds a name to a list for the page. A long list ends with "…".
fn add_name(names: &mut Vec<String>, name: &str) {
    match names.len() {
        n if n < MAX_OUTSIDE => names.push(outside_name(name)),
        MAX_OUTSIDE => names.push("…".to_string()),
        _ => {}
    }
}

/// Refuses a server that has neither `setpriv` nor `runuser`, because the key files could then only be changed as root.
fn can_switch(output: &crate::ssh::Output) -> Result<(), Off> {
    if output.stdout.lines().any(|l| l == "AZ-KEY=no-switch") {
        return Err(Off::refused(Words::new("azworkspace-access-shell-switch")));
    }
    Ok(())
}

impl ShellAccess<'_> {
    fn run(&self, script: &str) -> Result<crate::ssh::Output, Off> {
        self.ssh.run(self.target, script, Duration::from_secs(120u64.min(self.limits.command_seconds.max(1)))).map_err(Off::unreachable)
    }

    fn read(&self) -> Result<Listed, Off> {
        let output = self.run(&look_script())?;
        can_switch(&output)?;
        // without the end mark the list may be half
        if output.code != 0 || output.truncated || !output.stdout.lines().any(|l| l == "AZ-END=1") {
            return Err(no_answer(&last_line(&output.stderr, &[])));
        }
        let mut read = Listed { lines: Vec::new(), passwords: Passwords::NotKnown, partial: false, ways: Vec::new(), unread: Vec::new(), uses: Vec::new(), stops: Vec::new(), sessions: Sessions::NotKnown, cut: false };
        let mut user = "";
        // the names of a list come before the line that says that the list is complete
        let (mut services, mut jobs, mut root_jobs, mut sites) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for line in output.stdout.lines() {
            if let Some(name) = line.strip_prefix("AZ-USER=") {
                user = name;
                for names in [&mut services, &mut jobs, &mut root_jobs, &mut sites] {
                    names.clear();
                }
            } else if let Some(name) = line.strip_prefix("AZ-SERVICE=") {
                add_name(&mut services, name);
            } else if let Some(name) = line.strip_prefix("AZ-JOB=") {
                add_name(&mut jobs, name);
            } else if let Some(name) = line.strip_prefix("AZ-ROOT-JOB=") {
                add_name(&mut root_jobs, name);
            } else if let Some(name) = line.strip_prefix("AZ-SITE=") {
                add_name(&mut sites, name);
            } else if let Some(list) = line.strip_prefix("AZ-STOPS=") {
                if !read.stops.iter().any(|(name, _)| name == user) {
                    read.stops.push((user.to_string(), Stops::default()));
                }
                let Some((_, stops)) = read.stops.iter_mut().find(|(name, _)| name == user) else { continue };
                match list {
                    "services" => stops.services = Names::Of(std::mem::take(&mut services)),
                    "jobs" => (stops.jobs, stops.root_jobs) = (Names::Of(std::mem::take(&mut jobs)), Names::Of(std::mem::take(&mut root_jobs))),
                    "sites" => stops.sites = Names::Of(std::mem::take(&mut sites)),
                    _ => {}
                }
            } else if line == "AZ-SCOPE=own" {
                read.partial = true;
            } else if line == "AZ-SETTINGS=known" {
                read.passwords = Passwords::KeysOnly;
            } else if line == "AZ-PASSWORDS=yes" {
                read.passwords = Passwords::Taken;
            } else if let Some(way) = line.strip_prefix("AZ-WAY=") {
                if read.ways.len() < MAX_OUTSIDE {
                    read.ways.push(outside_name(way));
                }
            } else if let Some(file) = line.strip_prefix("AZ-NOT-READ=") {
                if read.unread.len() < MAX_OUTSIDE {
                    read.unread.push(outside_name(file));
                }
            } else if let Some(usage) = line.strip_prefix("AZ-USE=") {
                read.uses.push((user.to_string(), match usage {
                    "ours" => AccountUse::Ours,
                    "quiet" => AccountUse::OnePerson,
                    _ => AccountUse::Shared,
                }));
            } else if line == "AZ-LOG=known" {
                read.sessions = Sessions::Of(Vec::new());
            } else if let Some(key) = line.strip_prefix("AZ-OPEN=") {
                if let Sessions::Of(open) = &mut read.sessions {
                    open.push(key.to_string());
                }
            } else if let Some(text) = line.strip_prefix("AZ-LINE=") {
                if text.trim().is_empty() || text.trim_start().starts_with('#') {
                    continue;
                }
                if read.lines.len() >= MAX_REFS {
                    read.cut = true;
                    break;
                }
                let entry = match key_of_line(text) {
                    Some((blob, bytes, label)) => Line { blob: Some(blob), print: fingerprint(&bytes), label: format!("{user}: {label}"), user: user.to_string() },
                    // named by its hash: it can be seen and asked about, and only a person takes it out
                    None => Line { blob: None, print: format!("line-{}", fingerprint(text.trim().as_bytes())), label: format!("{user}: {}", text.trim()), user: user.to_string() },
                };
                read.lines.push(entry);
            }
        }
        Ok(read)
    }

    fn keep_print(&self) -> Result<String, Off> {
        crate::ssh_keys::fingerprint_of_line(self.keep).map_err(Off::refused)
    }

    /// The keys that may sign in, without the one of this computer.
    ///
    /// # Errors
    ///
    /// The server cannot be reached or does not list its files.
    pub fn look(&self) -> Result<Seen, Off> {
        let keep = self.keep_print()?;
        let read = self.read()?;
        let mut entries: Vec<Entry> = Vec::new();
        for line in read.lines.iter().filter(|l| l.print != keep) {
            // one key for two users of the server is one thing with two names
            match entries.iter_mut().find(|e| e.item.id == line.print) {
                Some(known) => known.item = Ref::new(RefKind::SshKey, line.print.as_str(), format!("{}, {}", known.item.label, line.label)),
                None => entries.push(Entry { item: Ref::new(RefKind::SshKey, line.print.as_str(), line.label.as_str()), person: None, made_at: None }),
            }
        }
        // a file that could not be read may hold more keys: the list is marked as incomplete
        let cut = read.cut || !read.unread.is_empty();
        let accounts = read.accounts();
        let outside = read.unread.into_iter().chain(read.ways).collect();
        Ok(Seen { entries, cut, passwords: read.passwords, partial: read.partial, outside, accounts, sessions: read.sessions, ..Seen::default() })
    }

    /// Takes the keys away, ends their sessions, and looks again.
    ///
    /// # Errors
    ///
    /// The server cannot be reached, its files do not hold the key of this computer
    /// (`azworkspace-access-shell-keep`), or one of the keys is the one of this computer. A key file cannot be read
    /// (`azworkspace-access-shell-unread`), or programs of its user would not end (`azworkspace-access-shell-programs`): part of it
    /// may have happened, and it has to be tried again.
    pub fn take(&self, items: &[Ref]) -> Result<Taken, Off> {
        let keep = self.keep_print()?;
        if items.iter().any(|i| i.id == keep) {
            return Err(Off::refused(Words::new("azworkspace-access-shell-own")));
        }
        let mut taken = Taken::default();
        // also with nothing to take: that nothing is there is only true of a server that answered
        let before = self.read()?;
        if items.is_empty() {
            return Ok(taken);
        }
        let blobs: Vec<String> = before.lines.iter().filter(|l| items.iter().any(|i| i.id == l.print)).filter_map(|l| l.blob.clone()).collect();
        let keep_blob = STANDARD.encode(crate::ssh_keys::blob_of_line(self.keep).map_err(Off::refused)?);
        // also when the line is gone already: its sessions may still be open
        let prints: Vec<String> = items.iter().map(|i| i.id.clone()).filter(|p| p.starts_with("SHA256:") && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b':' | b'+' | b'/'))).collect();
        let everything: Vec<String> = items.iter().filter_map(Ends::of).filter_map(|ends| match ends {
            Ends::EverythingOf(account) => Some(account),
            Ends::SessionsOfKey => None,
        }).collect();
        // the name is written into the script, so only the characters of account names are accepted. The function `plain_name` of the
        // script asks the same of the names that the server lists
        if everything.iter().any(|name| name.is_empty() || name.starts_with(['-', '.']) || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'$' | b'@' | b'+'))) {
            return Err(Off::refused(Words::new("azworkspace-model-unknown").arg("what", outside_name(&everything.join(", ")))));
        }
        let ours = |name: &String| before.uses.iter().any(|(other, usage)| other == name && *usage == AccountUse::Ours);
        let refused = || Off::refused(Words::new("azworkspace-access-shell-ours"));
        if everything.iter().any(ours) {
            return Err(refused());
        }
        let output = self.run(&take_script(&blobs, &prints, &everything, &keep_blob))?;
        can_switch(&output)?;
        if output.stdout.lines().any(|l| l == "AZ-KEY=ours") {
            return Err(refused());
        }
        if output.stdout.lines().any(|l| l == "AZ-KEY=keep-missing") {
            return Err(Off::refused(Words::new("azworkspace-access-shell-keep")));
        }
        if output.code != 0 {
            return Err(no_answer(&last_line(&output.stderr, &[])));
        }
        let named = |name: &str| output.stdout.lines().filter_map(|l| l.strip_prefix(name)).take(MAX_OUTSIDE).collect::<Vec<&str>>();
        let sessions = named("AZ-SESSIONS=").first().and_then(|n| n.trim().parse::<u64>().ok());
        let unknown = named("AZ-UNKNOWN=");
        if sessions.is_none() {
            taken.open = Some(Words::new("azworkspace-access-open-sessions-unread"));
        } else if !unknown.is_empty() {
            taken.open = Some(Words::new("azworkspace-access-open-sessions").arg("count", unknown.len()).arg("names", outside_name(&unknown.join(", "))));
        }
        let running = named("AZ-PROGRAMS=");
        if !running.is_empty() {
            return Err(Off::unreachable(Words::new("azworkspace-access-shell-programs").arg("names", outside_name(&running.join(", ")))));
        }
        let after = self.read()?;
        // a step shows one reason at a time: open sessions first, the unread settings after they have ended
        if let (None, Passwords::NotKnown) = (&taken.open, after.passwords) {
            taken.open = Some(Words::new("azworkspace-access-shell-settings"));
        }
        if !after.unread.is_empty() {
            return Err(Off::unreachable(Words::new("azworkspace-access-shell-unread").arg("names", outside_name(&after.unread.join(", ")))));
        }
        let back = named("AZ-BACK=");
        if !back.is_empty() {
            let known: Vec<Account> = before.accounts();
            // an account that appeared after the first look is reported by name, without the offer to end its programs
            let nameless = |name: &str| Account { name: name.to_string(), usage: AccountUse::Ours, keys: Vec::new(), stops: Stops::default() };
            taken.back = back.iter().map(|name| known.iter().find(|a| a.name == *name).cloned().unwrap_or_else(|| nameless(name))).collect();
        }
        taken.kept = named("AZ-ASIDE=").into_iter().map(|folder| Aside::Folder(outside_name(folder))).collect();
        let (remains, unread) = (named("AZ-REMAINS="), named("AZ-REMAINS-UNREAD="));
        if !remains.is_empty() {
            taken.open = Some(Words::new("azworkspace-access-open-remains").arg("names", outside_name(&remains.join(", "))));
        } else if !unread.is_empty() {
            taken.open = Some(Words::new("azworkspace-access-open-remains-unread").arg("names", outside_name(&unread.join(", "))));
        }
        for item in items {
            let still = |name: &&str| name.split(": ").next() == Some(item.id.as_str());
            if item.kind == RefKind::ServerAccount && remains.iter().chain(&unread).any(still) {
                // not in `gone`: `open` says why
                continue;
            }
            let there = item.kind == RefKind::SshKey && after.lines.iter().any(|l| l.print == item.id);
            (if there || after.cut || sessions != Some(0) { &mut taken.left } else { &mut taken.gone }).push(item.clone());
        }
        Ok(taken)
    }
}

#[cfg(test)]
#[path = "shell_test.rs"]
mod shell_test;
