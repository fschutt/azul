//! The test mail of the set-up: one mail is sent to the new mailbox and read back from it, both on
//! the server over the same connection, and the answer is a check line. The line is `Ok` only
//! when the mail was read back: a mail the server took but that did not arrive in the time is a
//! warning ("not yet"), and a mail the server did not take is a failure.
//!
//! The script runs on the server (it needs no port of the server open to the app). It sends the
//! mail to the server's own SMTP port on the loopback, then asks the server's JMAP service, with
//! the mailbox's own login, for a message with the subject of this test, for up to 30 seconds. It
//! prints the nonce of the test back when it found the mail; the answer is believed only when the
//! nonce is the one this call made. The mail is deleted again after it was found. The password is
//! in the script text (which goes to the standard input of the shell) and in a file that `curl`
//! reads. It is in no argument, no problem, no line shown and no result, and it is sent only while
//! the mail server itself listens.

use crate::{
    checks::{Check, Level},
    limits::Limits,
    mail_admin::{curl_login, LISTENS},
    ssh::{SshTransport, Target},
    stalwart_plan::{sh_quote, values, Secret, StepId, ADMIN_URL},
    stalwart_ssh::run_step,
    words::{Outcome, Words},
};

/// How long the script waits for the mail, in seconds.
pub const WAIT_SECONDS: u64 = 30;

/// What the test mail found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestMail {
    /// The address the mail was sent to.
    pub address: String,
    /// The server took the mail.
    pub sent: bool,
    /// The mail was read back from the mailbox. Only true when `sent` is.
    pub arrived: bool,
    /// Seconds the read-back waited (when it found the mail, how long it took).
    pub waited_seconds: u64,
}

/// Whether `address` may go into the script: one `@`, lower-case letters, digits and a few marks.
fn address_ok(address: &str, limits: &Limits) -> bool {
    address.len() <= limits.address_chars
        && address.matches('@').count() == 1
        && !address.starts_with('@')
        && !address.ends_with('@')
        && address.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_' | b'@' | b'+'))
}

fn script(address: &str, password: &Secret, nonce: &str) -> String {
    format!(
        r#"umask 077
{LISTENS}NONCE={nonce_q}
ADDRESS={address_q}
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
printf '%s\n' {login_q} > "$TMP/auth"
printf 'From: probe@example.net\r\nTo: %s\r\nSubject: Azlin test mail %s\r\nMessage-ID: <%s@azlin.invalid>\r\n\r\nThis mail was sent by Azlin Workspace to try the mailbox. It is deleted again.\r\n' "$ADDRESS" "$NONCE" "$NONCE" > "$TMP/mail.eml"
if curl -s --max-time 30 --url smtp://127.0.0.1:25 --mail-from probe@example.net --mail-rcpt "$ADDRESS" -T "$TMP/mail.eml" >/dev/null 2>&1; then
  echo 'AZ-TEST-SENT=1'
else
  echo 'AZ-TEST-SENT=0'
  exit 0
fi
JMAP='{admin}/jmap/'
ask() {{
  # ask <arguments of curl>: signs in as the mailbox
  mail_server_listens || return 1
  curl -s --noproxy '*' --max-time 15 -K "$TMP/auth" "$@"
}}
mail_server_listens || exit 1
SESSION=$(ask "{admin}/jmap/session")
ACCOUNT=$(printf '%s' "$SESSION" | grep -o '"urn:ietf:params:jmap:mail":"[^"]*"' | head -1 | sed 's/.*:"\([^"]*\)"$/\1/')
i=0
while [ "$i" -lt {tries} ]; do
  REPLY=$(ask -H 'Content-Type: application/json' -d '{{"using":["urn:ietf:params:jmap:core","urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{{"accountId":"'"$ACCOUNT"'","filter":{{"subject":"'"$NONCE"'"}},"calculateTotal":true}},"c"]]}}' "$JMAP")
  TOTAL=$(printf '%s' "$REPLY" | grep -o '"total":[0-9]*' | head -1 | cut -d: -f2)
  if [ "${{TOTAL:-0}}" -ge 1 ] 2>/dev/null; then
    ID=$(printf '%s' "$REPLY" | grep -o '"ids":\["[^"]*"' | head -1 | sed 's/.*\["\([^"]*\)"$/\1/')
    echo "AZ-TEST-ARRIVED=$NONCE"
    echo "AZ-TEST-WAITED=$((i * 2))"
    if [ -n "$ID" ]; then
      # drop: the question was whether the mail arrives. A mail that could not be deleted stays in the mailbox
      ask -H 'Content-Type: application/json' -d '{{"using":["urn:ietf:params:jmap:core","urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{{"accountId":"'"$ACCOUNT"'","destroy":["'"$ID"'"]}},"d"]]}}' "$JMAP" >/dev/null 2>&1 || true
    fi
    exit 0
  fi
  i=$((i + 1))
  sleep 2
done
echo 'AZ-TEST-ARRIVED=0'
echo "AZ-TEST-WAITED=$((i * 2))"
"#,
        nonce_q = sh_quote(nonce),
        address_q = sh_quote(address),
        login_q = sh_quote(&curl_login(address, password.expose())),
        admin = ADMIN_URL,
        tries = WAIT_SECONDS / 2,
    )
}

/// Sends one mail to `address` and reads it back from its mailbox, on the server. `password` is
/// the mailbox's own (the one the server made and showed once, or the one the user gave).
///
/// # Errors
///
/// The address cannot go into the script (`azworkspace-test-mail-address-bad`), the connection
/// fails, or the script fails (its words, without the password).
pub fn test_mail(ssh: &dyn SshTransport, target: &Target, address: &str, password: &Secret, limits: &Limits) -> Outcome<TestMail> {
    if !address_ok(address, limits) {
        return Err(Words::new("azworkspace-test-mail-address-bad").arg("address", address));
    }
    let mut random = [0u8; 8];
    getrandom::getrandom(&mut random).map_err(|_| Words::new("azworkspace-ssh-random-failed"))?;
    let nonce: String = format!("azt{}", random.iter().map(|b| format!("{b:02x}")).collect::<String>());
    let output = run_step(ssh, target, StepId::Verify, &script(address, password, &nonce), WAIT_SECONDS + 60, &[password.expose()], limits)?;
    Ok(read(&output.stdout, address, &nonce, limits))
}

/// What the script printed, as a result. The mail counts as read back only when the server said it
/// took it AND printed the nonce of this test.
fn read(stdout: &str, address: &str, nonce: &str, limits: &Limits) -> TestMail {
    let said = |key: &str| values(stdout, key, 64).into_iter().next_back().unwrap_or("").trim();
    let sent = said("AZ-TEST-SENT") == "1";
    let arrived = sent && said("AZ-TEST-ARRIVED") == nonce;
    let waited_seconds = said("AZ-TEST-WAITED").parse::<u64>().unwrap_or(0).min(limits.command_seconds);
    TestMail { address: address.to_string(), sent, arrived, waited_seconds }
}

/// The check line of a test mail: `Ok` when the mail was read back, a warning when the server took
/// it and it did not arrive in time, a failure when the server did not take it.
#[must_use]
pub fn check_of(result: &TestMail) -> Check {
    let address = result.address.as_str();
    if result.arrived {
        Check::new("test-mail", Level::Ok, Words::new("azworkspace-test-mail-ok").arg("address", address).arg("seconds", result.waited_seconds))
    } else if result.sent {
        Check::new("test-mail", Level::Warn, Words::new("azworkspace-test-mail-late").arg("address", address).arg("seconds", result.waited_seconds))
    } else {
        Check::new("test-mail", Level::Fail, Words::new("azworkspace-test-mail-not-sent").arg("address", address))
    }
}
