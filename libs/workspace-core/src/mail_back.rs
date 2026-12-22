//! A mailbox out of the storage and back onto the mail server.
//!
//! A computer that holds the drive's key opens the copies ([`Copies`]) and sends them over the SSH connection the
//! server is set up with. `azdrive deliver restore` puts them into the mailbox there. The storage key of the server
//! cannot read a copy, and the drive's key never goes to the server.
//!
//! Each batch arrives whole before anything is done. Then root stops the copy program, hands over the messages and
//! starts the program again, however it ends and whether or not the connection is still there. So nothing that is
//! put back is taken for new mail, and a connection that breaks leaves the copy running. A batch that broke is sent
//! again: it waits for the one before it ([`server_key::alone`]), and what is there already is left alone.
//!
//! Stalwart takes 1000 uploads and 50 MB of one account in an hour, and each message is an upload. When a mailbox
//! is bigger, its limits are raised for the time of the work ([`limits_script`]) and put back at the end. Each of
//! the two restarts the mail program, which takes a few seconds.

use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine as _};

use crate::{
    limits::Limits,
    server_files::{mailbox_secret_path, BIN_DIR, DELIVER_UNIT, DELIVER_USER},
    server_key,
    ssh::{Output, SshTransport, Target},
    stalwart_plan::{values, CLI_FUNCTION, PRELUDE},
    words::{Outcome, Words},
};

/// How often a batch is sent when the connection breaks.
const TRIES: usize = 3;
/// The time one batch may take.
const BATCH_TIME: Duration = Duration::from_secs(900);
/// How long a batch waits for one that is still at work, in seconds.
const BATCH_WAIT: u32 = 600;

/// The limits while a mailbox is brought back: a million messages, and a million megabytes.
const OPEN_UPLOADS: u64 = 1_000_000;
const OPEN_BYTES: u64 = 1_000_000_000_000;
/// The limits from before, while they are raised.
static LIMITS_FILE: &str = "/etc/azlin/jmap-limits.json";

/// One batch: the frames and how many messages they are.
pub struct Batch {
    pub frames: Vec<u8>,
    pub messages: u64,
}

/// The copies of one mailbox, oldest first.
pub trait Copies {
    /// How many messages there are in all.
    fn total(&self) -> u64;

    /// The next batch; `None` after the last.
    ///
    /// # Errors
    ///
    /// The storage did not answer.
    fn next_batch(&mut self) -> Outcome<Option<Batch>>;
}

/// What came of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Back {
    pub restored: u64,
    /// In the mailbox already.
    pub present: u64,
    pub failed: u64,
}

impl Back {
    #[must_use]
    pub fn done(&self) -> u64 {
        self.restored + self.present + self.failed
    }
}

/// The script of one batch. `None` for an address that cannot stand in a script.
#[must_use]
pub fn batch_script(address: &str, frames: &[u8]) -> Option<String> {
    let fine = address.len() <= 254 && address.matches('@').count() == 1 && address.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-' | b'@' | b'%'));
    if !fine {
        return None;
    }
    let steps = format!(
        r#"set -eu
if ! test -s '{secret}'; then echo 'AZ-ERROR=password-missing' >&2; exit 27; fi
back() {{
  trap '' HUP INT TERM PIPE
  # a server without an upload key has the program switched off
  if [ "$(systemctl is-enabled {DELIVER_UNIT}.service 2>/dev/null || true)" != enabled ]; then return 0; fi
  # a unit that starts for each batch reaches the limit of starts of systemd: the count begins anew
  systemctl reset-failed {DELIVER_UNIT}.service 2>/dev/null || true
  systemctl start {DELIVER_UNIT}.service || echo 'AZ-ERROR=not-started' >&2
}}
trap 'exit 129' HUP INT TERM PIPE
trap back EXIT
systemctl stop {DELIVER_UNIT}.service
runuser -u {DELIVER_USER} -- {BIN_DIR}/azdrive deliver restore --mailbox '{address}'"#,
        secret = mailbox_secret_path(address),
    );
    let mut text = String::with_capacity(frames.len() / 3 * 4 + frames.len() / 57 + steps.len() + 2048);
    text.push_str(PRELUDE);
    text.push_str(&server_key::alone(&steps, BATCH_WAIT));
    // the lines of a function are read to its end before any of it runs
    text.push_str("bring() {\nbase64 -d <<'AZLIN_MAIL_BACK' | alone\n");
    // 57 bytes are one line of 76 characters
    for line in frames.chunks(57) {
        text.push_str(&STANDARD.encode(line));
        text.push('\n');
    }
    text.push_str("AZLIN_MAIL_BACK\n}\nbring\n");
    Some(text)
}

/// The script that raises the upload limits of the mail program (`open`), or puts back the ones from before. The
/// ones from before are kept in a file on the server, so a run that broke off is made good by the next one.
#[must_use]
pub fn limits_script(open: bool) -> String {
    let common = format!(
        r#"set -eu
SUDO=''
{CLI_FUNCTION}restart() {{
  systemctl restart stalwart.service
  n=0
  while [ "$n" -lt 60 ]; do
    if curl -s -o /dev/null http://127.0.0.1:8080/healthz/live; then return 0; fi
    sleep 1
    n=$((n + 1))
  done
  echo 'AZ-ERROR=mail-not-up' >&2
  return 1
}}
"#
    );
    let steps = if open {
        format!(
            r#"{common}number() {{ printf '%s' "$NOW" | tr -d ' \n' | sed -n "s/.*\"$1\":\([0-9][0-9]*\).*/\1/p"; }}
NOW=$(cli get Jmap --json)
COUNT=$(number maxUploadCount)
BYTES=$(number uploadQuota)
if [ "${{COUNT:-{OPEN_UPLOADS}}}" -ge {OPEN_UPLOADS} ] && [ "${{BYTES:-{OPEN_BYTES}}}" -ge {OPEN_BYTES} ]; then echo 'AZ-LIMITS=open'; exit 0; fi
if ! test -s {LIMITS_FILE}; then
  printf '{{"maxUploadCount":%s,"uploadQuota":%s}}\n' "${{COUNT:-null}}" "${{BYTES:-null}}" > {LIMITS_FILE}.part
  mv -f {LIMITS_FILE}.part {LIMITS_FILE}
fi
cli update Jmap --json '{{"maxUploadCount":{OPEN_UPLOADS},"uploadQuota":{OPEN_BYTES}}}' >/dev/null
restart
echo 'AZ-LIMITS=open'"#
        )
    } else {
        format!(
            r#"{common}if ! test -s {LIMITS_FILE}; then echo 'AZ-LIMITS=closed'; exit 0; fi
cli update Jmap --json "$(cat {LIMITS_FILE})" >/dev/null
rm -f {LIMITS_FILE}
restart
echo 'AZ-LIMITS=closed'"#
        )
    };
    format!("{PRELUDE}{}alone </dev/null\n", server_key::alone(&steps, BATCH_WAIT))
}

fn set_limits(ssh: &dyn SshTransport, target: &Target, open: bool) -> bool {
    let wanted = if open { "open" } else { "closed" };
    ssh.run(target, &limits_script(open), Duration::from_secs(180)).is_ok_and(|output| output.code == 0 && values(&output.stdout, "AZ-LIMITS", 16) == [wanted])
}

/// Whether the program stopped because Stalwart takes no more uploads in this hour.
fn quota(stdout: &str) -> bool {
    stdout.lines().any(|l| l.trim().starts_with("AZ-ERROR=jmap-quota"))
}

/// Reads what the program printed. A program that printed no count did nothing.
fn read(stdout: &str, limits: &Limits) -> Outcome<Back> {
    let number = |key: &str| values(stdout, key, 20).into_iter().next().and_then(|v| v.parse::<u64>().ok());
    match (number("RESTORED"), number("PRESENT"), number("FAILED")) {
        (Some(restored), Some(present), Some(failed)) => Ok(Back { restored, present, failed }),
        _ => {
            let code = values(stdout, "AZ-ERROR", limits.name_chars).into_iter().next().unwrap_or("none");
            let name = code.split(':').next().unwrap_or(code);
            Err(match name {
                "mailbox-unknown" | "rules-missing" => Words::new("azworkspace-back-no-rule"),
                "password-missing" | "password-bad" | "jmap-denied" => Words::new("azworkspace-back-password"),
                "jmap-down" => Words::new("azworkspace-sync-code-jmap-down"),
                "jmap-quota" => Words::new("azworkspace-back-quota"),
                _ => Words::new("azworkspace-back-failed").arg("code", name),
            })
        }
    }
}

/// Puts every message of `copies` back into the mailbox `address`. `progress` is told after each batch and says
/// whether to go on.
///
/// # Errors
///
/// The address is not valid, the storage or the server did not answer, the server has no such mailbox, or the
/// copy program did not start again after a batch. What was put back stays, and the next run goes on.
pub fn bring_back(ssh: &dyn SshTransport, target: &Target, address: &str, copies: &mut dyn Copies, limits: &Limits, progress: &mut dyn FnMut(Back, u64) -> bool) -> Outcome<Back> {
    let mut raised = false;
    let result = every_batch(ssh, target, address, copies, limits, progress, &mut raised);
    if raised {
        // when this does not work the limits stay raised until the next mailbox is brought back: nothing is lost by it
        let _put_back = set_limits(ssh, target, false);
    }
    result
}

fn every_batch(ssh: &dyn SshTransport, target: &Target, address: &str, copies: &mut dyn Copies, limits: &Limits, progress: &mut dyn FnMut(Back, u64) -> bool, raised: &mut bool) -> Outcome<Back> {
    let mut sum = Back::default();
    while let Some(batch) = copies.next_batch()? {
        if batch.messages == 0 {
            continue;
        }
        let script = batch_script(address, &batch.frames).ok_or_else(|| Words::new("azworkspace-back-failed").arg("code", "address"))?;
        let mut output = send(ssh, target, &script)?;
        if quota(&output.stdout) && !*raised {
            *raised = true;
            if !set_limits(ssh, target, true) {
                return Err(Words::new("azworkspace-back-quota"));
            }
            output = send(ssh, target, &script)?;
        }
        let said = |code: &str| output.stderr.lines().any(|l| l.trim().strip_prefix("AZ-ERROR=") == Some(code));
        if said("password-missing") {
            return Err(Words::new("azworkspace-back-password"));
        }
        if said("busy") {
            return Err(Words::new("azworkspace-drive-key-busy"));
        }
        let back = read(&output.stdout, limits)?;
        if said("not-started") {
            return Err(Words::new("azworkspace-back-not-started"));
        }
        sum.restored += back.restored;
        sum.present += back.present;
        sum.failed += back.failed;
        if !progress(sum, copies.total()) {
            break;
        }
    }
    Ok(sum)
}

/// Sends one batch, again when the connection breaks.
fn send(ssh: &dyn SshTransport, target: &Target, script: &str) -> Outcome<Output> {
    let mut tries = 0;
    loop {
        tries += 1;
        match ssh.run(target, script, BATCH_TIME) {
            Ok(output) => return Ok(output),
            Err(words) if tries >= TRIES => return Err(words),
            Err(_) => {}
        }
    }
}

#[cfg(test)]
#[path = "mail_back_test.rs"]
mod mail_back_test;
