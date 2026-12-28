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
//! Before a file is changed, everything that runs as its user is ended: a program that stays could write the key back. Root and
//! the login of the workspace are left out, because this very connection runs there; of them only the ssh sessions of the
//! key are ended.
//!
//! Taking a key away writes a new file beside the old one with the same mode and swaps
//! it in, so a cut connection never leaves half a file. The key this computer signs in with is
//! never taken away: with it the server would be out of reach. Then the open ssh sessions of the key
//! are ended: the server's log says which key opened which session. The log counts only when it names the
//! session this very script runs in; then, with root, a session it does not name at all is ended too and its
//! person signs in again. A session the log names with a password or another key goes on. A log that cannot
//! be read ends nobody else's session: the step stays open for as long as there are sessions it cannot tell
//! apart, or until a person says that they looked.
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
        model::{outside_name, Entry, Passwords, Ref, RefKind, Seen, MAX_OUTSIDE, MAX_REFS},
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
        r#"{PRELUDE}{AS_USER}{KEY_FILES}if [ "$ALL" = 1 ]; then echo 'AZ-SCOPE=all'; else echo 'AZ-SCOPE=own'; fi
echo "AZ-SETTINGS=$SETTINGS"
printf '%s\n' "$CONF" | awk '$1 == "passwordauthentication" || $1 == "kbdinteractiveauthentication" {{ if ($2 == "yes") print "AZ-PASSWORDS=yes" }}'
printf '%s\n' "$CONF" | awk '($1 == "authorizedkeyscommand" || $1 == "trustedusercakeys" || $1 == "authorizedprincipalscommand") && $2 != "none" {{ print "AZ-WAY=" $0 }}'
$SUDO grep -rils '^[[:space:]]*match[[:space:]]' /etc/ssh/sshd_config /etc/ssh/sshd_config.d 2>/dev/null | sed 's/^/AZ-WAY=Match: /' || true
keyfiles > "$TMP/files"
while IFS="$T" read -r U N F; do
  user_reads "$U" "$N" "$F" "$TMP/copy"
  case "$ANSWER" in
    known)
      echo "AZ-USER=$U"
      sed 's/^/AZ-LINE=/' "$TMP/copy"
      echo ;;
    not-there) ;;
    *) echo "AZ-NOT-READ=$U: $F" ;;
  esac
done < "$TMP/files"
echo 'AZ-END=1'
"#
    )
}

/// Ends the ssh sessions that were opened with one of the keys whose fingerprints are in
/// `$TMP/prints`. Never the session this script runs in.
const END_SESSIONS: &str = r#"
mine() { P=$$; while [ "${P:-0}" -gt 1 ]; do echo "$P"; P=$(ps -o ppid= -p "$P" | tr -d ' '); done; }
mine > "$TMP/mine"
logs() {
  { $SUDO journalctl -b --no-pager -o short-unix _COMM=sshd + _COMM=sshd-session 2>/dev/null || true
    for L in /var/log/auth.log /var/log/secure; do $SUDO cat "$L" 2>/dev/null || true; done; } | grep ' Accepted ' || true
}
# the key of each session, or how else it signed in: a password names no key, and is known all the same
logs | sed -n -e 's/.*sshd[a-z-]*\[\([0-9]*\)\]: Accepted publickey .* \(SHA256:[A-Za-z0-9+\/]*\).*/\1 \2/p' -e 't' -e 's/.*sshd[a-z-]*\[\([0-9]*\)\]: Accepted \([a-z-]*\)[ \/].*/\1 by-\2/p' > "$TMP/opened"
sessions() { ps -eo pid=,ppid=,args= | awk '$3 ~ /^sshd(-session)?:$/ && $0 !~ /\[(listener|accepted|net|preauth)\]/ && $0 !~ /listener/ { split($4, who, "@"); print $1, $2, who[1] }'; }
# a list without this very script in it is no list: the numbers are left out then, and nothing counts as ended
if ! programs_of 0 >/dev/null; then exit 0; fi
# the log is good when it names the session of this script
TRUST=0
while read -r P; do if grep -q "^$P " "$TMP/opened"; then TRUST=1; fi; done < "$TMP/mine"
LEFT=0
UNKNOWN=0
for ROUND in TERM TERM KILL last; do
  sessions | awk -v all="$ALL" -v trust="$TRUST" -v me="$(id -un)" '
    FILENAME == ARGV[1] { mine[$1] = 1; next }
    FILENAME == ARGV[2] { bad[$1] = 1; next }
    FILENAME == ARGV[3] { key[$1] = $2; next }
    {
      if ($1 in mine) next
      k = ($1 in key) ? key[$1] : (($2 in key) ? key[$2] : "")
      if (k in bad || (k == "" && all == 1 && trust == 1)) print "end", $1
      else if (k == "" && (all == 1 || $3 == me)) print "unknown", $1
    }
  ' "$TMP/mine" "$TMP/prints" "$TMP/opened" - > "$TMP/found"
  UNKNOWN=$(grep -c '^unknown' "$TMP/found" || true)
  LEFT=$(grep -c '^end' "$TMP/found" || true)
  if [ "$LEFT" = 0 ] || [ "$ROUND" = last ]; then break; fi
  while read -r WHAT P; do if [ "$WHAT" = end ]; then $SUDO kill -"$ROUND" "$P" 2>/dev/null || true; fi; done < "$TMP/found"
  sleep 1
done
echo "AZ-SESSIONS=$LEFT"
echo "AZ-UNKNOWN=$UNKNOWN"
"#;

/// The script that takes the lines with these keys out of every file, then ends their sessions. It changes nothing at all when the
/// login it runs as does not have `keep` in a file of its own. A user whose programs cannot be ended keeps the file as it is, and
/// is named (`AZ-PROGRAMS=user`): the next try finds the key there and ends them then.
fn take_script(blobs: &[String], prints: &[String], keep: &str) -> String {
    format!(
        r#"{PRELUDE}{AS_USER}{KEY_FILES}cat > "$TMP/keys" <<'AZKEYS'
{keys}
AZKEYS
cat > "$TMP/prints" <<'AZPRINTS'
{prints}
AZPRINTS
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
while IFS="$T" read -r U N F; do
  if [ "$N" != 0 ] && [ "$N" != "$ME" ] && ! end_programs "$U" "$N"; then echo "AZ-PROGRAMS=$U"; continue; fi
  # once more: until now the user could still change it
  if ! without "$U" "$N" "$F"; then continue; fi
  if both; then echo 'AZ-KEY=keep-missing'; exit 3; fi
  if ! user_writes "$U" "$N" "$F" "$TMP/new"; then echo "AZ-NOT-WRITTEN=$U: $F"; fi
done < "$TMP/change"
echo 'AZ-KEY=removed'
{END_SESSIONS}"#,
        keys = blobs.join("\n"),
        prints = prints.join("\n"),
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
}

struct Listed {
    lines: Vec<Line>,
    passwords: Passwords,
    /// Only the login of the workspace could be read.
    partial: bool,
    ways: Vec<String>,
    /// The key files that are there or may be, and could not be read: `user: file`.
    unread: Vec<String>,
    cut: bool,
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
        let mut read = Listed { lines: Vec::new(), passwords: Passwords::NotKnown, partial: false, ways: Vec::new(), unread: Vec::new(), cut: false };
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
            } else if let Some(text) = line.strip_prefix("AZ-LINE=") {
                if text.trim().is_empty() || text.trim_start().starts_with('#') {
                    continue;
                }
                if read.lines.len() >= MAX_REFS {
                    read.cut = true;
                    break;
                }
                let entry = match key_of_line(text) {
                    Some((blob, bytes, label)) => Line { blob: Some(blob), print: fingerprint(&bytes), label: format!("{user}: {label}") },
                    // named by its hash: it can be seen and asked about, and only a person takes it out
                    None => Line { blob: None, print: format!("line-{}", fingerprint(text.trim().as_bytes())), label: format!("{user}: {}", text.trim()) },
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
        let outside = read.unread.into_iter().chain(read.ways).collect();
        Ok(Seen { entries, cut, passwords: read.passwords, partial: read.partial, outside, ..Seen::default() })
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
        let output = self.run(&take_script(&blobs, &prints, &keep_blob))?;
        can_switch(&output)?;
        if output.stdout.lines().any(|l| l == "AZ-KEY=keep-missing") {
            return Err(Off::refused(Words::new("azworkspace-access-shell-keep")));
        }
        if output.code != 0 {
            return Err(no_answer(&last_line(&output.stderr, &[])));
        }
        let count = |name: &str| output.stdout.lines().find_map(|l| l.strip_prefix(name)).and_then(|n| n.trim().parse::<u64>().ok());
        let (sessions, unknown) = (count("AZ-SESSIONS="), count("AZ-UNKNOWN="));
        if unknown != Some(0) {
            taken.open = Some(Words::new("azworkspace-access-open-sessions").arg("count", unknown.unwrap_or(1)));
        }
        let running: Vec<&str> = output.stdout.lines().filter_map(|l| l.strip_prefix("AZ-PROGRAMS=")).take(MAX_OUTSIDE).collect();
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
        for item in items {
            let there = after.lines.iter().any(|l| l.print == item.id);
            (if there || after.cut || sessions != Some(0) { &mut taken.left } else { &mut taken.gone }).push(item.clone());
        }
        Ok(taken)
    }
}

#[cfg(test)]
#[path = "shell_test.rs"]
mod shell_test;
