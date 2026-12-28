//! Access at a server: whose public keys may sign in over ssh, and taking one away.
//!
//! The look lists every line of every `authorized_keys` file the server reads: with root (or sudo)
//! for every user of the server, without it for the user of the workspace only, and it says which of
//! the two it was. A line this module cannot read is listed too, never dropped: a hidden key would be
//! the one that stays.
//!
//! Every key file is read and changed with the rights of its user, never as root ([`crate::as_user`]): it lies in a folder that
//! the user owns. A file that cannot be read is said to be so, and nothing counts as taken away then.
//!
//! What ends with a key is said beforehand ([`Ends`]). The sessions that were opened with it, always. Everything that runs as the account, its
//! services too, only for an account that was one person's alone, or when somebody chose it: other accounts hold the services of the company.
//! Root and the login of the workspace are left out of that, because this very connection runs there.
//!
//! Taking a key away writes a new file beside the old one with the same mode and swaps
//! it in, so a cut connection never leaves half a file. The key this computer signs in with is
//! never taken away: with it the server would be out of reach. Then the open ssh sessions of the key
//! are ended: the server's log says which key opened which session. A session the log names with a password or another key goes on. One
//! whose key it does not say goes on too, and is named: the step stays open for as long as there is one, or until a person says that they looked.
//!
//! A program that goes on could write the key back. So the changed files are read again, at once and a few seconds later. A key that is there
//! again is no success: a person decides whether everything of that account ends ([`Hand::WroteBack`]).
//!
//! [`Hand::WroteBack`]: crate::access::model::Hand::WroteBack
//!
//! When the settings of sshd cannot be read (a login without root cannot), the usual files are looked at, and the step stays open
//! until a person says that they looked: sshd may read other files.
//!
//! What this cannot do: evict somebody who was root here and prepared for it. Programs of root, a
//! timer that writes a key back, another ssh server, other users of the server stay. The look names what
//! sshd itself says about other ways in (a program that hands out keys, a certificate authority, a `Match`
//! block), and a key that comes back is noticed at the next look.

use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};

use crate::{
    access::{
        model::{outside_name, Account, AccountUse, Ends, Entry, Passwords, Ref, RefKind, Seen, Sessions, MAX_OUTSIDE, MAX_REFS},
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

/// The functions both scripts share, after [`AS_USER`]. `keyfiles` prints `user<TAB>uid<TAB>file` for each file sshd would read,
/// also for one that is not there.
const KEY_FILES: &str = r#"set -f
ALL=1
if ! $SUDO true >/dev/null 2>&1; then SUDO=''; ALL=0; fi
if ! can_switch; then echo 'AZ-KEY=no-switch'; exit 6; fi
# without the settings nobody knows which files sshd reads: the usual ones are looked at, and the answer says that it is not sure
SETTINGS=not-known
PATTERNS=''
if CONF=$($SUDO sh -c 'PATH="$PATH:/usr/sbin:/sbin"; sshd -T' 2>/dev/null </dev/null); then
  PATTERNS=$(printf '%s\n' "$CONF" | awk '$1 == "authorizedkeysfile" { $1 = ""; print }')
  if [ -n "$PATTERNS" ]; then SETTINGS=known; fi
fi
[ -n "$PATTERNS" ] || PATTERNS='.ssh/authorized_keys .ssh/authorized_keys2'
people() {
  if [ "$ALL" = 1 ]; then getent passwd | awk -F: '{ print $1 "\t" $3 "\t" $6 }'; else printf '%s\t%s\t%s\n' "$(id -un)" "$(id -u)" "$HOME"; fi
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
echo "AZ-SETTINGS=$SETTINGS"
printf '%s\n' "$CONF" | awk '$1 == "passwordauthentication" || $1 == "kbdinteractiveauthentication" {{ if ($2 == "yes") print "AZ-PASSWORDS=yes" }}'
printf '%s\n' "$CONF" | awk '($1 == "authorizedkeyscommand" || $1 == "trustedusercakeys" || $1 == "authorizedprincipalscommand") && $2 != "none" {{ print "AZ-WAY=" $0 }}'
$SUDO grep -rils '^[[:space:]]*match[[:space:]]' /etc/ssh/sshd_config /etc/ssh/sshd_config.d 2>/dev/null | sed 's/^/AZ-WAY=Match: /' || true
keyfiles > "$TMP/files"
ME=$(id -u)
while IFS="$T" read -r U N F; do
  user_reads "$U" "$N" "$F" "$TMP/copy"
  case "$ANSWER" in
    known)
      echo "AZ-USER=$U"
      sed 's/^/AZ-LINE=/' "$TMP/copy"
      echo
      if [ "$N" = 0 ] || [ "$N" = "$ME" ]; then echo 'AZ-USE=ours'
      elif ! grep -q '[^[:space:]]' "$TMP/copy" || apart "$U" "$N"; then echo 'AZ-USE=shared'
      else echo 'AZ-USE=quiet'; fi ;;
    not-there) ;;
    *) echo "AZ-NOT-READ=$U: $F" ;;
  esac
done < "$TMP/files"
: > "$TMP/prints"
read_log
if [ "$TRUST" = 1 ] && programs_of 0 >/dev/null; then
  echo 'AZ-LOG=known'
  list_sessions | awk '{{ print "AZ-OPEN=" $4 }}'
fi
echo 'AZ-END=1'
"#
    )
}

/// What runs for an account when none of its people is there, after [`KEY_FILES`].
const ACCOUNTS: &str = r#"
# services USER UID: the units that run as this user, without the one that systemd starts for a login. Fails when nobody can say
services() {
  UNITS=$($SUDO systemctl show --all '*.service' -p Id -p User </dev/null 2>/dev/null) || return 1
  printf '%s\n\n' "$UNITS" | awk -v u="$1" -v n="$2" '
    /^Id=/ { id = substr($0, 4) }
    /^User=/ { user = substr($0, 6) }
    /^$/ { if ((user == u || user == n) && id !~ /^user@/) print id; id = ""; user = "" }'
}
# apart USER UID: whether something runs for this user that no ssh session holds, or can start by itself. Also when nobody can say
apart() {
  RUNS=$(services "$1" "$2") || return 0
  if [ -n "$RUNS" ]; then return 0; fi
  if $SUDO sh -c '[ -e "/var/lib/systemd/linger/$1" ] || [ -e "/var/spool/cron/crontabs/$1" ] || [ -e "/var/spool/cron/$1" ]' sh "$1" </dev/null; then return 0; fi
  if $SUDO grep -rhsE '^[^#]' /etc/crontab /etc/cron.d </dev/null | awk -v u="$1" '{ for (i = 1; i <= NF && i <= 8; i++) if ($i == u) found = 1 } END { exit !found }'; then return 0; fi
  $SUDO ps -eo pid=,ppid=,uid=,ruid=,stat=,comm= </dev/null | awk -v who="$2" -v me="$$" '
    { up[$1] = $2; name[$1] = $6; if (($3 == who || $4 == who) && $5 !~ /^Z/) its[$1] = 1 }
    END {
      if (!(me in up)) exit 0
      for (p in its) {
        if (name[p] == "systemd" || name[p] == "(sd-pam)") continue
        held = 0
        for (q = p; q + 0 > 1 && (q in up); q = up[q]) if (name[q] ~ /^sshd/) { held = 1; break }
        if (!held) exit 0
      }
      exit 1
    }'
}
# end_everything USER UID: stops the services of the user, then ends what still runs
end_everything() {
  UNITS=$(services "$1" "$2") || UNITS=''
  $SUDO systemctl stop $UNITS "user@$2.service" </dev/null >/dev/null 2>&1 || true
  end_programs "$1" "$2"
}
"#;

/// Which key opened which ssh session. `list_sessions` prints `end|named|unknown PID USER KEY`, one line for each session (not one for each of
/// its processes): `end` for the keys whose fingerprints are in `$TMP/prints`. Never the session this script runs in.
const SESSIONS: &str = r#"
mine() { P=$$; while [ "${P:-0}" -gt 1 ]; do echo "$P"; P=$(ps -o ppid= -p "$P" | tr -d ' '); done; }
logs() {
  { $SUDO journalctl -b --no-pager -o short-unix _COMM=sshd + _COMM=sshd-session 2>/dev/null || true
    for L in /var/log/auth.log /var/log/secure; do $SUDO cat "$L" 2>/dev/null || true; done; } | grep ' Accepted ' || true
}
# TRUST: the log is good when it names the session of this script
TRUST=0
read_log() {
  mine > "$TMP/mine"
  # the key of each session, or how else it signed in: a password names no key, and is known all the same
  logs | sed -n -e 's/.*sshd[a-z-]*\[\([0-9]*\)\]: Accepted publickey .* \(SHA256:[A-Za-z0-9+\/]*\).*/\1 \2/p' -e 't' -e 's/.*sshd[a-z-]*\[\([0-9]*\)\]: Accepted \([a-z-]*\)[ \/].*/\1 by-\2/p' > "$TMP/opened"
  while read -r P; do if grep -q "^$P " "$TMP/opened"; then TRUST=1; fi; done < "$TMP/mine"
}
processes() { ps -eo pid=,ppid=,args= | awk '$3 ~ /^sshd(-session)?:$/ && $0 !~ /\[(listener|accepted|net|preauth)\]/ && $0 !~ /listener/ { print $1, $2, $4 }'; }
list_sessions() {
  processes | awk -v all="$ALL" -v me="$(id -un)" '
    FILENAME == ARGV[1] { mine[$1] = 1; next }
    FILENAME == ARGV[2] { bad[$1] = 1; next }
    FILENAME == ARGV[3] { key[$1] = $2; next }
    { up[$1] = $2; who[$1] = $3; pids[++n] = $1 }
    END {
      for (i = 1; i <= n; i++) {
        p = pids[i]
        # the second process of a session comes with its first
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

/// Ends the sessions of the keys in `$TMP/prints`, then says what is left of them, and names those whose key nobody can tell.
const END_SESSIONS: &str = r#"
read_log
# a list without this very script in it is no list: the numbers are left out then, and nothing counts as ended
if programs_of 0 >/dev/null; then
  LEFT=0
  for ROUND in TERM TERM KILL last; do
    list_sessions > "$TMP/found"
    LEFT=$(grep -c '^end' "$TMP/found" || true)
    if [ "$LEFT" = 0 ] || [ "$ROUND" = last ]; then break; fi
    while read -r WHAT P REST; do
      if [ "$WHAT" != end ]; then continue; fi
      BELOW=$(processes | awk -v up="$P" '$2 == up { print $1 }')
      $SUDO kill -"$ROUND" $BELOW "$P" </dev/null 2>/dev/null || true
    done < "$TMP/found"
    sleep 1
  done
  awk '$1 == "unknown" { print "AZ-UNKNOWN=" $3 " (" $2 ")" }' "$TMP/found"
  echo "AZ-SESSIONS=$LEFT"
fi
"#;

/// The script that takes the lines with these keys out of every file, then ends their sessions. It changes nothing at all when the
/// login it runs as does not have `keep` in a file of its own.
///
/// Of the accounts in `everything` all services and programs are ended first. One whose programs cannot be ended keeps the file as it is, and is
/// named (`AZ-PROGRAMS=user`): the next try finds the key there and ends them then. Every file that was changed is read again at once and a few
/// seconds after the sessions ended: a key that is there again is named (`AZ-BACK=user`).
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
# without USER UID FILE: reads the file into old, and makes new of it. Fails when there is nothing to change
without() {{
  user_reads "$1" "$2" "$3" "$TMP/old"
  if [ "$ANSWER" != known ]; then return 1; fi
  awk 'FILENAME == ARGV[1] {{ gone[$1] = 1; next }} {{ for (i = 1; i <= NF; i++) if ($i in gone) next; print }}' "$TMP/keys" "$TMP/old" > "$TMP/new"
  ! cmp -s "$TMP/old" "$TMP/new"
}}
# a line that holds the key of this computer and one that goes: nobody can say whose it is
both() {{ holds "$TMP/old" && ! holds "$TMP/new"; }}
keyfiles > "$TMP/files"
ME=$(id -u)
FOUND=0
: > "$TMP/change"
while IFS="$T" read -r U N F; do
  if without "$U" "$N" "$F"; then
    if both; then echo 'AZ-KEY=keep-missing'; exit 3; fi
    printf '%s\t%s\t%s\n' "$U" "$N" "$F" >> "$TMP/change"
  fi
  # only in a file of this very login: the public key in the file of somebody else lets nobody in here
  if [ "$N" = "$ME" ] && holds "$TMP/old"; then FOUND=1; fi
done < "$TMP/files"
if [ "$FOUND" = 0 ]; then echo 'AZ-KEY=keep-missing'; exit 3; fi
: > "$TMP/stuck"
people > "$TMP/people"
while IFS="$T" read -r U N H; do
  # root and our own login: this very connection runs there
  if [ "$N" = 0 ] || [ "$N" = "$ME" ] || ! grep -qxF -e "$U" "$TMP/all"; then continue; fi
  if ! end_everything "$U" "$N"; then echo "AZ-PROGRAMS=$U"; echo "$U" >> "$TMP/stuck"; fi
done < "$TMP/people"
: > "$TMP/written"
: > "$TMP/back"
# back: which of the changed files have a key again that was taken out
back() {{
  while IFS="$T" read -r U N F; do
    if without "$U" "$N" "$F" && ! grep -qxF -e "$U" "$TMP/back"; then echo "$U" >> "$TMP/back"; fi
  done < "$TMP/written"
}}
while IFS="$T" read -r U N F; do
  if grep -qxF -e "$U" "$TMP/stuck"; then continue; fi
  # once more: until now the user could still change it
  if ! without "$U" "$N" "$F"; then continue; fi
  if both; then echo 'AZ-KEY=keep-missing'; exit 3; fi
  if user_writes "$U" "$N" "$F" "$TMP/new"; then printf '%s\t%s\t%s\n' "$U" "$N" "$F" >> "$TMP/written"; else echo "AZ-NOT-WRITTEN=$U: $F"; fi
done < "$TMP/change"
back
echo 'AZ-KEY=removed'
{END_SESSIONS}if [ -s "$TMP/written" ]; then sleep 5; back; fi
sed 's/^/AZ-BACK=/' "$TMP/back"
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
    /// The key files that are there or may be, and could not be read: `user: file`.
    unread: Vec<String>,
    /// Each account with a file, and its use as far as the server alone can say.
    uses: Vec<(String, AccountUse)>,
    sessions: Sessions,
    cut: bool,
}

impl Listed {
    /// The accounts that somebody has a key for. An account that more than one key opens is shared, also when nothing runs there.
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
            out.push(Account { name: name.clone(), usage, keys });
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

/// A server without a program that takes the rights of a user is left as it is.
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
        let mut read = Listed { lines: Vec::new(), passwords: Passwords::NotKnown, partial: false, ways: Vec::new(), unread: Vec::new(), uses: Vec::new(), sessions: Sessions::NotKnown, cut: false };
        let mut user = "";
        for line in output.stdout.lines() {
            if let Some(name) = line.strip_prefix("AZ-USER=") {
                user = name;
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
        // a file that could not be read may hold any key: the list proves nothing then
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
        // the name goes into a script and is compared there with those of the server: one that cannot be a name is refused
        if everything.iter().any(|name| name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'$' | b'@' | b'+'))) {
            return Err(Off::refused(Words::new("azworkspace-model-unknown").arg("what", outside_name(&everything.join(", ")))));
        }
        let output = self.run(&take_script(&blobs, &prints, &everything, &keep_blob))?;
        can_switch(&output)?;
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
        // the sessions first: they end by themselves, and the next try comes to the settings
        if let (None, Passwords::NotKnown) = (&taken.open, after.passwords) {
            taken.open = Some(Words::new("azworkspace-access-shell-settings"));
        }
        if !after.unread.is_empty() {
            return Err(Off::unreachable(Words::new("azworkspace-access-shell-unread").arg("names", outside_name(&after.unread.join(", ")))));
        }
        let back = named("AZ-BACK=");
        if !back.is_empty() {
            let known: Vec<Account> = before.accounts();
            // one that the look did not have is named, and nothing of it is offered to be ended
            let nameless = |name: &str| Account { name: name.to_string(), usage: AccountUse::Ours, keys: Vec::new() };
            taken.back = back.iter().map(|name| known.iter().find(|a| a.name == *name).cloned().unwrap_or_else(|| nameless(name))).collect();
        }
        for item in items {
            let there = item.kind == RefKind::SshKey && after.lines.iter().any(|l| l.print == item.id);
            (if there || after.cut || sessions != Some(0) { &mut taken.left } else { &mut taken.gone }).push(item.clone());
        }
        Ok(taken)
    }
}

#[cfg(test)]
#[path = "shell_test.rs"]
mod shell_test;
