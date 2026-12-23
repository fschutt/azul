//! The mail server a team drive names, and what AzMail does with it (mode B): the mail is read from the
//! drive and leaves through the server's submission.
//!
//! The Workspace app writes `.azlin/mail/settings/server.json` into the drive ([`SETTINGS_FILE`]). One server
//! per drive. The file is a plain JSON object in the drive's bucket under `.azlin/`, where the Workspace app puts it
//! with the drive's credentials (the drive layer keeps `.azlin/` as its own place, like the drop keys). It holds no
//! secret: the person types the mailbox's password once and AzMail keeps it in the keyring.
//!
//! ```text
//! { "format": 1, "kind": "server", "mode": "drive", "domain": "example.org", "mail_host": "mail.example.org",
//!   "mailboxes": [ { "address": "anna@example.org" } ],
//!   "submission": { "host": "mail.example.org", "port": 465, "security": "tls" },
//!   "imap": { "host": "mail.example.org", "port": 993, "security": "tls" },
//!   "secret": "keyring" }
//! ```
//!
//! A mailbox can have a `login` (left out: the address) and a `name`.
//!
//! `mode` is `drive` (the server's mail server puts every message into the drive, AzMail reads it there and
//! sends through the submission) or `server` (mail is read from the server by IMAP: an account of its own, not
//! an Azlin account). Unknown fields are ignored. A file of another `format` is not read.
//!
//! Limits: the file is at most [`MAX_BYTES`], a host at most 253 characters, a name at most 200, and at most
//! [`MAX_MAILBOXES`] mailboxes are kept (the rest are left out and [`ServerSettings::cut`] says so).

use azul_storage::{Drive, DriveError, Limit};
use serde::Deserialize;

use crate::{
    account::{Account, Server},
    send::{SendRoute, SendSettings, TlsPolicy},
};

/// Where the file is in the drive.
pub const SETTINGS_FILE: &str = ".azlin/mail/settings/server.json";
/// The `format` this AzMail reads.
pub const FORMAT: u32 = 1;
/// The biggest file that is read, bytes.
pub const MAX_BYTES: usize = 64 * 1024;
/// The most mailboxes that are kept.
pub const MAX_MAILBOXES: usize = 1000;
/// The longest host name, characters.
const MAX_HOST: usize = 253;
/// The longest address or name, characters.
const MAX_TEXT: usize = 200;

/// Where the mail of the drive's mailboxes is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailMode {
    /// From the drive; the server only sends.
    Drive,
    /// From the server (IMAP or JMAP), as before.
    Server,
}

/// How a connection to the server is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// TLS from the first byte (port 465, 993).
    #[default]
    Tls,
    /// STARTTLS (port 587).
    Starttls,
}

/// A server's address and how it is protected.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub security: Security,
}

/// One mailbox of the server.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct Mailbox {
    pub address: String,
    /// The login name; the address for Stalwart.
    #[serde(default)]
    pub login: String,
    /// The display name, when the Workspace knows one.
    #[serde(default)]
    pub name: String,
}

/// The file, read and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSettings {
    pub mode: MailMode,
    pub domain: String,
    pub mail_host: String,
    pub mailboxes: Vec<Mailbox>,
    pub submission: Endpoint,
    pub imap: Option<Endpoint>,
    /// The file named more than [`MAX_MAILBOXES`] mailboxes: the rest were left out.
    pub cut: bool,
}

#[derive(Deserialize)]
struct Raw {
    mode: MailMode,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    mail_host: String,
    #[serde(default)]
    mailboxes: Vec<Mailbox>,
    submission: Endpoint,
    #[serde(default)]
    imap: Option<Endpoint>,
    #[serde(default)]
    secret: Option<String>,
}

/// Whether `host` can be a host name or an address: ASCII letters and digits, dots, dashes and underscores.
fn host_ok(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_HOST
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

fn endpoint_ok(what: &str, endpoint: &Endpoint) -> Result<(), String> {
    if !host_ok(&endpoint.host) {
        return Err(format!("the {what} host {:?} is no host name", endpoint.host));
    }
    if endpoint.port == 0 {
        return Err(format!("the {what} port is 0"));
    }
    Ok(())
}

impl ServerSettings {
    /// Reads the file's bytes.
    ///
    /// # Errors
    ///
    /// The reason in plain words when the file is too big, is no JSON, is of another `format` or `kind`,
    /// names a secret (there is none in the file), or has a host or a port that cannot be used.
    pub fn parse(bytes: &[u8]) -> Result<ServerSettings, String> {
        if bytes.len() > MAX_BYTES {
            return Err(format!("it is {} bytes, more than the {MAX_BYTES} that are read", bytes.len()));
        }
        let value: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|e| format!("it is no JSON ({e})"))?;
        match value.get("format").and_then(serde_json::Value::as_u64) {
            Some(n) if n == u64::from(FORMAT) => {}
            Some(n) => return Err(format!("its format is {n}; this AzMail reads format {FORMAT}")),
            None => return Err(String::from("it has no format")),
        }
        if value.get("kind").and_then(serde_json::Value::as_str) != Some("server") {
            return Err(String::from("it is no description of a mail server"));
        }
        let raw: Raw = serde_json::from_value(value).map_err(|e| format!("it cannot be understood ({e})"))?;
        if let Some(secret) = raw.secret.as_deref() {
            if secret != "keyring" {
                return Err(String::from("it names a secret in the file: the file holds none, the keyring does"));
            }
        }
        endpoint_ok("submission", &raw.submission)?;
        if let Some(imap) = &raw.imap {
            endpoint_ok("IMAP", imap)?;
        }
        if !raw.mail_host.is_empty() && !host_ok(&raw.mail_host) {
            return Err(format!("the mail host {:?} is no host name", raw.mail_host));
        }
        let cut = raw.mailboxes.len() > MAX_MAILBOXES;
        let mut mailboxes = Vec::new();
        for mailbox in raw.mailboxes.into_iter().take(MAX_MAILBOXES) {
            let address = mailbox.address.trim().to_string();
            if !address.contains('@') || address.chars().count() > MAX_TEXT || address.contains(char::is_whitespace) {
                return Err(format!("{address:?} is no address"));
            }
            let login = mailbox.login.trim();
            mailboxes.push(Mailbox {
                login: if login.is_empty() { address.clone() } else { login.to_string() },
                name: mailbox.name.trim().chars().take(MAX_TEXT).collect(),
                address,
            });
        }
        Ok(ServerSettings {
            mode: raw.mode,
            domain: raw.domain.trim().to_string(),
            mail_host: raw.mail_host.trim().to_string(),
            mailboxes,
            submission: raw.submission,
            imap: raw.imap,
            cut,
        })
    }

    /// The mailbox with `address`, in any case.
    #[must_use]
    pub fn mailbox(&self, address: &str) -> Option<&Mailbox> {
        let address = address.trim();
        self.mailboxes.iter().find(|m| m.address.eq_ignore_ascii_case(address))
    }
}

/// The file as `bucket` holds it: `Ok(None)` when there is none. The file is at most [`MAX_BYTES`]; a bigger one is refused
/// before it is read. `.azlin/` is the drive layer's own place, so `bucket` is the bucket itself, not the encrypted drive:
/// the file is plain JSON and holds no secret ([`crate::mail_drive::read_server_settings`] is the door that has the bucket).
///
/// # Errors
///
/// The reason in plain words: the drive could not be asked, or the file cannot be used ([`ServerSettings::parse`]).
pub fn read(bucket: &dyn Drive) -> Result<Option<ServerSettings>, String> {
    let limit = Limit::new("the file about the mail server", MAX_BYTES as u64);
    match bucket.get_limited(SETTINGS_FILE, limit) {
        Ok(bytes) => ServerSettings::parse(&bytes).map(Some),
        Err(DriveError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// What reading the file did for an Azlin account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Adopted {
    /// Nothing to do: the account is no Azlin account, the file does not list its address, the file says the
    /// mail is read from the server (an account of its own), or the account is set up so already.
    Unchanged,
    /// The account and its sending settings as they are from now on: the mail is read from the drive and
    /// leaves through the server's submission.
    Changed(Box<(Account, SendSettings)>),
    /// The mailbox's login is not its address. This AzMail signs in with the address (an Azlin account
    /// keeps no other login), so the mail would not leave. The text is the login.
    LoginDiffers(String),
    /// The server is not at the account's own domain. Everybody with the drive can write the file, so a mailbox password
    /// goes to no other place because of it. The text is the server.
    ServerElsewhere(String),
}

/// Whether `host` is the domain of `address` or a name below it.
fn below_domain(host: &str, address: &str) -> bool {
    let domain = address.rsplit('@').next().unwrap_or_default().trim().to_ascii_lowercase();
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    !domain.is_empty() && (host == domain || host.strip_suffix(&domain).is_some_and(|below| below.ends_with('.')))
}

/// What an Azlin `account` with `send` becomes under `file` (mode B). Pure: nothing is written.
///
/// The account's outgoing server is the file's submission; the route is the account's own submission with the
/// protection the file names; [`SendSettings::azlin_submission`] says that the account's secret for it is the
/// mailbox password in the keyring, not the drive's session.
///
/// A way to send that the person chose (a relay, a server of their own) stays as it is.
#[must_use]
pub fn adopt(account: &Account, send: &SendSettings, file: &ServerSettings) -> Adopted {
    if !account.is_azlin() || file.mode != MailMode::Drive {
        return Adopted::Unchanged;
    }
    let untouched = send.route == SendRoute::Direct || (send.route == SendRoute::Submission && send.azlin_submission);
    if !untouched {
        return Adopted::Unchanged;
    }
    let Some(mailbox) = file.mailbox(&account.email) else {
        return Adopted::Unchanged;
    };
    if !below_domain(&file.submission.host, &account.email) {
        return Adopted::ServerElsewhere(file.submission.host.clone());
    }
    if !mailbox.login.eq_ignore_ascii_case(account.email.trim()) {
        return Adopted::LoginDiffers(mailbox.login.clone());
    }
    let mut next_account = account.clone();
    next_account.smtp = Server {
        host: file.submission.host.clone(),
        port: file.submission.port,
    };
    let mut next_send = send.clone();
    next_send.route = SendRoute::Submission;
    next_send.tls = match file.submission.security {
        Security::Tls => TlsPolicy::Implicit,
        Security::Starttls => TlsPolicy::Required,
    };
    next_send.azlin_submission = true;
    if next_account == *account && next_send == *send {
        return Adopted::Unchanged;
    }
    Adopted::Changed(Box::new((next_account, next_send)))
}

#[cfg(test)]
#[path = "server_settings_test.rs"]
mod server_settings_test;
