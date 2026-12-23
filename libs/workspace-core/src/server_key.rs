//! The upload key of the drive on the mail server: how it gets there, how it is kept, how it is changed and
//! taken away.
//!
//! **What the key may do.** It adds objects under `.azlin/drop/`, where each copy is sealed to the drive's
//! public key. It reads no mail, lists nothing and deletes nothing. The app does not take that on trust: the
//! program on the server tries what lies outside, and a key with more rights is not kept ([`give_key`]). The one
//! thing it cannot see is whether the storage lets the key write over a copy: Amazon S3 can forbid that
//! ([`policy_text`]), elsewhere versions of the objects help.
//!
//! **How it travels.** In the text of a script on the standard input of `sh` over SSH. It is no argument, no
//! environment variable and no line of a log; the shown script has `***` in its place, and nothing on this
//! computer keeps it.
//!
//! **How it is kept.** `systemd-creds` seals it to the server (its TPM where it has one, and the host key that
//! only root reads), so the file, a backup of `/etc` or a copied disk image without that key show nothing.
//! systemd opens it for the one unit that uploads, in memory, readable by that unit's user only
//! ([`LOADED_KEY`]). A server whose systemd cannot do that (before 250) is refused.
//!
//! **How it is changed.** The server decides by itself, in one script. It seals the new key into a file of its
//! own and has the program try it in a unit of its own ([`TRY_UNIT`]), while the copy goes on with the key it
//! has. Only a key that the storage takes and that reaches nothing but the drop folder is moved into place; when
//! the copy program does not run with it, the key before comes back. So the file in place is one that was tried,
//! wherever a run is cut off. One change runs at a time ([`alone`]), and none begins before the whole script has
//! arrived.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{
    limits::Limits,
    server_files::{BIN_DIR, DELIVER_UNIT, SYNC_UNIT, SYNC_USER},
    ssh::{Output, SshTransport, Target},
    stalwart_plan::{values, Secret, PRELUDE},
    words::{Outcome, Words},
};

/// The sealed key. Owner root, mode 0600.
pub static KEY_FILE: &str = "/etc/azlin/drive.credentials.json";
/// The key before, while the copy program starts with a new one.
static KEY_BEFORE: &str = "/etc/azlin/drive.credentials.json.before";
/// The name the key is sealed under and given to the unit as.
static KEY_NAME: &str = "drive-key";
/// Where the unit's user reads it while the unit runs.
pub static LOADED_KEY: &str = "/run/credentials/azlin-sync.service/drive-key";
/// The unit a new key is tried in.
static TRY_UNIT: &str = "azlin-key-try.service";
/// Where the program finds the key that is tried.
static TRY_KEY: &str = "/run/credentials/azlin-key-try.service/drive-key";
/// Held by the script that changes the key or stops the copy. Only root writes in `/run`, so no other user of the
/// server can hold it.
static LOCK: &str = "/run/azlin-key.lock";
/// How long a change waits for the one before it, in seconds.
const GIVE_WAIT: u32 = 20;
/// Taking the key away is worth a longer wait.
const TAKE_WAIT: u32 = 60;
/// The lines that give the key to the sync unit.
pub static UNIT_LINES: &str = "/etc/systemd/system/azlin-sync.service.d/azlin-key.conf";
/// The longest access key id and secret that are taken.
pub const MAX_KEY_CHARS: usize = 1024;
/// The longest session token that is taken.
pub const MAX_TOKEN_CHARS: usize = 8192;

/// An upload key. It is a secret: it is never in a log or in a shown script.
#[derive(Clone, PartialEq, Eq)]
pub struct UploadKey {
    pub access_key_id: Secret,
    pub secret_access_key: Secret,
    pub session_token: Option<Secret>,
    /// Unix seconds: when the key stops working; `None` for one that does not end.
    pub expires: Option<u64>,
}

impl std::fmt::Debug for UploadKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UploadKey(***)")
    }
}

/// What the workspace remembers of the key on the server. Nothing of it opens anything.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyNote {
    /// The last four characters of the access key id, to tell one key from another.
    pub tail: String,
    /// The id of the server it is on.
    pub server: String,
    /// Unix seconds: when it was put on the server.
    pub since: u64,
    /// Unix seconds: when it stops working.
    #[serde(default)]
    pub expires: Option<u64>,
}

impl KeyNote {
    #[must_use]
    pub fn of(key: &UploadKey, server: &str, now: u64) -> KeyNote {
        let id = key.access_key_id.expose();
        let from = id.char_indices().rev().nth(3).map_or(0, |(at, _)| at);
        KeyNote { tail: id[from..].to_string(), server: server.to_string(), since: now, expires: key.expires }
    }
}

impl UploadKey {
    /// Checks every part: printable ASCII without a space, inside its length.
    ///
    /// # Errors
    ///
    /// `azworkspace-drive-key-bad` with the field (`id`, `secret`, `token`).
    pub fn check(&self) -> Outcome<()> {
        let fine = |text: &str, max: usize| !text.is_empty() && text.len() <= max && text.bytes().all(|b| b.is_ascii_graphic());
        let bad = |field: &str| Err(Words::new("azworkspace-drive-key-bad").arg("field", field));
        if !fine(self.access_key_id.expose(), MAX_KEY_CHARS) {
            return bad("id");
        }
        if !fine(self.secret_access_key.expose(), MAX_KEY_CHARS) {
            return bad("secret");
        }
        if self.session_token.as_ref().is_some_and(|t| !fine(t.expose(), MAX_TOKEN_CHARS)) {
            return bad("token");
        }
        Ok(())
    }

    /// The text `azdrive` reads (the shape of `credentials` in its contract, on one line).
    fn text(&self) -> Outcome<Secret> {
        #[derive(Serialize)]
        struct Shape<'a> {
            version: u32,
            access_key_id: &'a str,
            secret_access_key: &'a str,
            session_token: Option<&'a str>,
            expire: Option<u64>,
        }
        self.check()?;
        let bad = || Words::new("azworkspace-drive-key-bad").arg("field", "json");
        let token = self.session_token.as_ref().map(Secret::expose);
        // room for every sign escaped: a buffer that grows leaves a copy behind that nobody wipes
        let mut text = Vec::with_capacity(2 * (self.access_key_id.expose().len() + self.secret_access_key.expose().len() + token.map_or(0, str::len)) + 256);
        serde_json::to_writer(
            &mut text,
            &Shape { version: 1, access_key_id: self.access_key_id.expose(), secret_access_key: self.secret_access_key.expose(), session_token: token, expire: self.expires },
        )
        .map_err(|_| bad())?;
        String::from_utf8(text).map(Secret::from_string).map_err(|_| bad())
    }
}

/// The part of a script that defines `alone`: it runs `steps` as root, one such run at a time on the server, and
/// hands its own input to them. A run that finds another one still at work after `wait` seconds ends with
/// `AZ-ERROR=busy`. The steps go on when the connection ends, so the lock is held until they are done.
pub(crate) fn alone(steps: &str, wait: u32) -> String {
    format!(
        r#"STEPS=$(cat <<'AZLIN_STEPS'
{steps}
AZLIN_STEPS
)
alone() {{
  if ! command -v flock >/dev/null 2>&1; then echo 'AZ-ERROR=no-flock' >&2; exit 30; fi
  c=0
  $SUDO sh -c 'umask 077; exec flock -w "$2" -E 75 {LOCK} sh -c "$1"' sh "$STEPS" {wait} || c=$?
  if [ "$c" = 75 ]; then echo 'AZ-ERROR=busy' >&2; fi
  exit "$c"
}}
"#
    )
}

/// What root does with a new key that comes in on the input.
fn give_steps() -> String {
    let folder = UNIT_LINES.rsplit_once('/').map_or(UNIT_LINES, |(folder, _)| folder);
    format!(
        r#"set -eu
placed=0
start_units() {{
  systemctl daemon-reload
  for u in {DELIVER_UNIT} {SYNC_UNIT}; do
    systemctl enable "$u.service" >/dev/null 2>&1
    # several keys in a few seconds are several starts: the count of systemd begins anew
    systemctl reset-failed "$u.service" 2>/dev/null || true
    systemctl restart "$u.service"
  done
}}
key_there() {{
  # a restart comes back before the unit has its key
  n=0
  while ! test -s {LOADED_KEY} && [ "$n" -lt 30 ]; do sleep 0.5; n=$((n + 1)); done
  test -s {LOADED_KEY}
}}
stay_up() {{
  # a side that cannot run ends at once, and systemd starts it again every ten seconds
  n=0
  while [ "$n" -lt 5 ]; do
    sleep 1
    for u in {DELIVER_UNIT} {SYNC_UNIT}; do
      if ! systemctl is-active --quiet "$u.service"; then return 1; fi
    done
    n=$((n + 1))
  done
}}
take_off() {{
  for u in {SYNC_UNIT} {DELIVER_UNIT}; do systemctl disable --now "$u.service" >/dev/null 2>&1 || true; done
  rm -f {KEY_FILE} {UNIT_LINES} && systemctl daemon-reload
}}
back() {{
  # what is undone here is not cut off by the end of the connection
  trap '' HUP INT TERM PIPE
  rm -f {KEY_FILE}.new {KEY_BEFORE}.part
  if [ "$placed" = 0 ]; then return 0; fi
  if test -s {KEY_BEFORE}; then
    {{ mv -f {KEY_BEFORE} {KEY_FILE} && start_units && key_there; }} || echo 'AZ-ERROR=stuck' >&2
  else
    take_off || echo 'AZ-ERROR=stuck' >&2
  fi
}}
if ! command -v systemd-creds >/dev/null 2>&1 || ! command -v systemd-run >/dev/null 2>&1; then echo 'AZ-ERROR=seal-unsupported' >&2; exit 24; fi
if ! test -s /etc/azlin/drive.json; then echo 'AZ-ERROR=no-link' >&2; exit 26; fi
trap 'exit 129' HUP INT TERM PIPE
trap back EXIT
rm -f {KEY_FILE}.new
if ! systemd-creds encrypt --name={KEY_NAME} - {KEY_FILE}.new 2>/dev/null; then echo 'AZ-ERROR=seal-failed' >&2; exit 24; fi
chown root:root {KEY_FILE}.new
chmod 0600 {KEY_FILE}.new
# the new key is tried beside the copy, which goes on with the key it has
systemctl stop {TRY_UNIT} 2>/dev/null || true
systemctl reset-failed {TRY_UNIT} 2>/dev/null || true
c=0
TRIED=$(systemd-run --quiet --wait --pipe --collect --unit={TRY_UNIT} --property=User={SYNC_USER} --property=Group={SYNC_USER} --property=SupplementaryGroups=azlin --property=LoadCredentialEncrypted={KEY_NAME}:{KEY_FILE}.new --property=RuntimeMaxSec=90 --property=NoNewPrivileges=yes --property=CapabilityBoundingSet= --property=ProtectSystem=strict --property=ProtectHome=yes --property=PrivateTmp=yes --property=ReadWritePaths=/var/lib/azlin/sync {BIN_DIR}/azdrive sync check --online --key {TRY_KEY} </dev/null 2>/dev/null) || c=$?
printf '%s
' "$TRIED"
# 200 and more: systemd could not start the program at all
if [ "$c" -ge 200 ] || {{ [ "$c" = 1 ] && [ -z "$TRIED" ]; }}; then echo 'AZ-ERROR=key-not-loaded' >&2; exit 25; fi
if ! printf '%s
' "$TRIED" | grep -qx 'KEY_REACH=drop' || printf '%s
' "$TRIED" | grep -q '^AZ-DRIFT='; then
  echo 'AZ-KEY=refused'
  exit 0
fi
if test -s {KEY_FILE}; then
  cp -p {KEY_FILE} {KEY_BEFORE}.part
  mv -f {KEY_BEFORE}.part {KEY_BEFORE}
else
  rm -f {KEY_BEFORE}
fi
install -d -m 0755 -o root -g root {folder}
placed=1
mv -f {KEY_FILE}.new {KEY_FILE}
printf '%s
' '[Service]' 'LoadCredentialEncrypted={KEY_NAME}:{KEY_FILE}' > {UNIT_LINES}
chmod 0644 {UNIT_LINES}
start_units
if ! key_there; then echo 'AZ-ERROR=key-not-loaded' >&2; exit 25; fi
if ! stay_up; then echo 'AZ-ERROR=not-running' >&2; exit 28; fi
placed=0
rm -f {KEY_BEFORE}
echo 'AZ-KEY=kept'"#
    )
}

fn key_script(key_text: &str) -> String {
    let before = format!(
        r#"{PRELUDE}{alone}give() {{
  # a builtin writes the key into the pipe: no process has it as an argument, and no file
  printf '%s\n' "$KEY" | alone
}}
KEY="#,
        alone = alone(&give_steps(), GIVE_WAIT)
    );
    // room for every sign quoted: a text that grows leaves a copy behind that nobody wipes
    let mut text = String::with_capacity(before.len() + 4 * key_text.len() + 16);
    text.push_str(&before);
    text.push('\'');
    for sign in key_text.chars() {
        if sign == '\'' {
            text.push_str("'\\''");
        } else {
            text.push(sign);
        }
    }
    text.push_str("'\ngive\n");
    text
}

/// The script that puts the key on the server, tries it, and keeps it or leaves the one before in place.
///
/// # Errors
///
/// The key is not valid ([`UploadKey::check`]).
pub fn give_script(key: &UploadKey) -> Outcome<Secret> {
    Ok(Secret::from_string(key_script(key.text()?.expose())))
}

/// The same script with the key blanked, for the page that shows what is done.
#[must_use]
pub fn give_shown() -> String {
    key_script("***")
}

/// The script that takes the key off the server. The copy stops, and mail stays on the server: nothing is
/// deleted without a copy, and nothing new is sealed that could not be sent. It says so only when both sides
/// have stopped.
#[must_use]
pub fn forget_script() -> String {
    let steps = format!(
        r#"set -eu
systemctl stop {TRY_UNIT} 2>/dev/null || true
for u in {SYNC_UNIT} {DELIVER_UNIT}; do systemctl disable --now "$u.service" >/dev/null 2>&1 || true; done
rm -f {KEY_FILE} {KEY_FILE}.new {KEY_BEFORE} {KEY_BEFORE}.part {UNIT_LINES}
systemctl daemon-reload
for u in {SYNC_UNIT} {DELIVER_UNIT}; do
  if systemctl is-active --quiet "$u.service"; then echo 'AZ-ERROR=still-running' >&2; exit 29; fi
done
if test -e {LOADED_KEY}; then echo 'AZ-ERROR=still-running' >&2; exit 29; fi
echo 'AZ-STATE=changed'"#
    );
    format!("{PRELUDE}{}alone </dev/null
", alone(&steps, TAKE_WAIT))
}

/// What the storage says to the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// It adds mail copies and sees nothing else.
    Drop,
    /// It may do more than that.
    Wide,
}

/// Reads what the program on the server said about the key.
///
/// # Errors
///
/// The words of the first problem the program named, or `azworkspace-drive-key-old-program` when it does not
/// say how far the key reaches.
pub fn parse_try(stdout: &str, limits: &Limits) -> Outcome<Reach> {
    if let Some(code) = values(stdout, "AZ-DRIFT", limits.name_chars * 2).into_iter().next() {
        let (name, rest) = code.split_once(':').unwrap_or((code, ""));
        return Err(match name {
            "storage-down" => Words::new("azworkspace-sync-code-storage-down"),
            "storage-denied" | "credentials-missing" | "readback-denied" => Words::new("azworkspace-drive-key-denied"),
            "credentials-expired" => Words::new("azworkspace-drive-key-ended"),
            "storage-full" | "storage-readonly" => Words::new("azworkspace-sync-code-storage-full"),
            "clock-skew" => Words::new("azworkspace-sync-code-clock"),
            "etag-unproven" => Words::new("azworkspace-sync-code-unproven"),
            "storage-unsupported" => Words::new("azworkspace-sync-code-unsupported"),
            "trust-unreadable" => Words::new("azworkspace-sync-code-trust"),
            "link-bad" => Words::new("azworkspace-drive-link-bad").arg("field", if rest.is_empty() { "drive" } else { rest }),
            _ => Words::new("azworkspace-sync-code-other").arg("code", name),
        });
    }
    match values(stdout, "KEY_REACH", 16).into_iter().next() {
        Some("drop") => Ok(Reach::Drop),
        Some("wide") => Ok(Reach::Wide),
        _ => Err(Words::new("azworkspace-drive-key-old-program")),
    }
}

fn wait(limits: &Limits) -> Duration {
    Duration::from_secs(180.min(limits.command_seconds.max(1)))
}

fn said(output: &Output) -> Words {
    let errors = values(&output.stderr, "AZ-ERROR", 60);
    if errors.contains(&"stuck") {
        return Words::new("azworkspace-drive-key-stuck");
    }
    let error = errors.into_iter().next_back().unwrap_or("");
    match error {
        "seal-unsupported" | "seal-failed" => Words::new("azworkspace-drive-key-no-seal"),
        "no-link" => Words::new("azworkspace-drive-key-no-link"),
        "key-not-loaded" => Words::new("azworkspace-drive-key-not-loaded"),
        "not-running" => Words::new("azworkspace-drive-key-not-running"),
        "still-running" => Words::new("azworkspace-drive-key-still-running"),
        "busy" => Words::new("azworkspace-drive-key-busy"),
        _ => Words::new("azworkspace-drive-key-failed").arg("code", output.code),
    }
}

/// Runs a script that has to end well.
fn run(ssh: &dyn SshTransport, target: &Target, script: &str, limits: &Limits) -> Outcome<Output> {
    let output = ssh.run(target, script, wait(limits))?;
    if output.code == 0 {
        Ok(output)
    } else {
        Err(said(&output))
    }
}

/// Puts the key on the server. It stays there only when the storage takes it and it can do nothing but add mail
/// copies; otherwise the key before is back, and the words say why.
///
/// # Errors
///
/// The key is not valid, the server cannot seal it, the storage refuses it, or it is
/// `azworkspace-drive-key-wide`. When the key before could not be put back, the words are
/// `azworkspace-drive-key-stuck`.
pub fn give_key(ssh: &dyn SshTransport, target: &Target, key: &UploadKey, limits: &Limits) -> Outcome<()> {
    let script = give_script(key)?;
    let output = run(ssh, target, script.expose(), limits)?;
    if values(&output.stderr, "AZ-ERROR", 60).contains(&"stuck") {
        return Err(Words::new("azworkspace-drive-key-stuck"));
    }
    match parse_try(&output.stdout, limits)? {
        Reach::Wide => Err(Words::new("azworkspace-drive-key-wide")),
        // the server says itself that it kept the key: what it tried and what it did must agree
        Reach::Drop if values(&output.stdout, "AZ-KEY", 16) == ["kept"] => Ok(()),
        Reach::Drop => Err(Words::new("azworkspace-drive-key-failed").arg("code", output.code)),
    }
}

/// Takes the key off the server.
///
/// # Errors
///
/// The connection or the script failed.
pub fn forget_key(ssh: &dyn SshTransport, target: &Target, limits: &Limits) -> Outcome<()> {
    run(ssh, target, &forget_script(), limits).map(|_| ())
}

/// The rights the key needs, as the policy text of an S3 storage: for a storage where the person makes the
/// key. `None` for a bucket name that cannot stand in it.
///
/// On Amazon S3 the rights also say that an object is only made, never written over ("Enforce conditional
/// writes" in Amazon's guide: a write has to carry `If-None-Match`, and the steps of an upload in parts, which
/// cannot carry it, make no object). Other storages may refuse a policy with conditions they do not know, so
/// they get the plain rights.
#[must_use]
pub fn policy_text(bucket: &str, endpoint: &str) -> Option<String> {
    let fine = !bucket.is_empty() && bucket.len() <= 63 && bucket.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'));
    if !fine {
        return None;
    }
    let host = endpoint.split_once("://").map_or(endpoint, |(_, rest)| rest);
    let host = host.split(['/', ':']).next().unwrap_or_default().to_ascii_lowercase();
    let amazon = [".amazonaws.com", ".amazonaws.com.cn"].iter().any(|end| host.ends_with(end));
    let allow = |action: &str, condition: &str| format!("    {{\n      \"Effect\": \"Allow\",\n      \"Action\": \"{action}\",\n      \"Resource\": \"arn:aws:s3:::{bucket}/.azlin/drop/*\"{condition}\n    }}");
    let mut statements = Vec::new();
    if amazon {
        statements.push(allow("s3:PutObject", ",\n      \"Condition\": { \"Null\": { \"s3:if-none-match\": \"false\" } }"));
        statements.push(allow("s3:PutObject", ",\n      \"Condition\": { \"Bool\": { \"s3:ObjectCreationOperation\": \"false\" } }"));
    } else {
        statements.push(allow("s3:PutObject", ""));
    }
    statements.push(allow("s3:AbortMultipartUpload", ""));
    Some(format!("{{\n  \"Version\": \"2012-10-17\",\n  \"Statement\": [\n{}\n  ]\n}}\n", statements.join(",\n")))
}

#[cfg(test)]
#[path = "server_key_test.rs"]
mod server_key_test;
