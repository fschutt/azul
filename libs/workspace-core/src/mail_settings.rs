//! The settings file of the mail server, written into the team drive for AzMail.
//!
//! AzMail reads `.azlin/mail/settings/` of the drive. Its OAuth app IDs are there. This module adds
//! the file `server.json`: where the mail server of the team is, which mailboxes it has, and how
//! to send. The function is pure: it returns the path and the bytes, and the app that holds the
//! drive's credentials puts them into the bucket. The reader is in the same type, so the reader and
//! the writer cannot drift.
//!
//! The file is plain JSON in the bucket: the drive layer does not encrypt `.azlin/mail/settings/`,
//! so whoever runs the storage can read it. It holds the addresses of the mailboxes and nothing
//! else about the people. No secret is in it. The password of a mailbox is shown once to the person who makes the
//! mailbox. AzMail asks the person for it once and keeps it in the keyring.

use serde::{Deserialize, Serialize};

use crate::{
    dns::normalize_name,
    limits::Limits,
    words::{Outcome, Words},
};

/// The folder of the settings below the drive.
pub const MAIL_SETTINGS_DIR: &str = ".azlin/mail/settings";

/// The file of the mail server of the team, below the drive. One mail server per drive.
pub const MAIL_SERVER_SETTINGS_FILE: &str = ".azlin/mail/settings/server.json";

/// The version of the file.
pub const MAIL_SETTINGS_FORMAT: u32 = 1;

/// The most bytes of the file. AzMail reads at most this much.
pub const MAIL_SETTINGS_MAX_BYTES: usize = 64 * 1024;

/// How AzMail gets the mail.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailMode {
    /// The deliver side of `azdrive` puts the mail into the team drive. AzMail reads it there and sends through the server.
    Drive,
    /// AzMail reads the mail from the server (IMAP) and sends through it.
    Server,
}

/// How a connection to the server is protected.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// TLS from the first byte (465, 993).
    Tls,
    /// The connection starts in the clear and switches to TLS (587).
    Starttls,
}

/// Where the password of a mailbox comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SecretSource {
    /// The person is asked once and the keyring keeps it. The only value: the file holds no secret.
    Keyring,
}

/// A server and a port.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailEndpoint {
    pub host: String,
    pub port: u16,
    pub security: Security,
}

/// A mailbox and the name it signs in with (empty, and left out of the file: the address).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxLogin {
    pub address: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub login: String,
    /// The name people see, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// The content of `.azlin/mail/settings/server.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailServerSettings {
    pub format: u32,
    /// Always `server`: the kind of settings this file holds.
    pub kind: String,
    pub mode: MailMode,
    pub domain: String,
    pub mail_host: String,
    pub mailboxes: Vec<MailboxLogin>,
    /// Where mail is sent: port 465 with TLS, or 587 with STARTTLS.
    pub submission: MailEndpoint,
    pub imap: MailEndpoint,
    pub secret: SecretSource,
}

/// A file for the drive: where it goes and what is in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsFile {
    /// The logical path below the drive.
    pub path: String,
    pub bytes: Vec<u8>,
}

impl MailServerSettings {
    /// The settings of the mail server of `domain`, with the ports Stalwart listens on
    /// (submission 465 with TLS, IMAP 993 with TLS) and the mail host `mail.<domain>`.
    ///
    /// # Errors
    ///
    /// As [`MailServerSettings::check`].
    pub fn for_domain(domain: &str, mode: MailMode, mailboxes: Vec<MailboxLogin>, limits: &Limits) -> Outcome<MailServerSettings> {
        let domain = normalize_name(domain, limits)?;
        let host = format!("mail.{domain}");
        let settings = MailServerSettings {
            format: MAIL_SETTINGS_FORMAT,
            kind: "server".to_string(),
            mode,
            domain,
            mail_host: host.clone(),
            mailboxes,
            submission: MailEndpoint { host: host.clone(), port: 465, security: Security::Tls },
            imap: MailEndpoint { host, port: 993, security: Security::Tls },
            secret: SecretSource::Keyring,
        };
        settings.check(limits)?;
        Ok(settings)
    }

    /// A mailbox that signs in with its address.
    #[must_use]
    pub fn login(address: &str, name: Option<&str>) -> MailboxLogin {
        MailboxLogin { address: address.to_string(), login: String::new(), name: name.map(str::to_string) }
    }

    /// Whether the settings can be written and read: the format, the names, the ports, and
    /// mailboxes that are in the domain.
    ///
    /// # Errors
    ///
    /// `azworkspace-mail-settings-bad` with the field.
    pub fn check(&self, limits: &Limits) -> Outcome<()> {
        let bad = |field: &str| Err(Words::new("azworkspace-mail-settings-bad").arg("field", field));
        if self.format != MAIL_SETTINGS_FORMAT {
            return bad("format");
        }
        if self.kind != "server" {
            return bad("kind");
        }
        match normalize_name(&self.domain, limits) {
            Ok(clean) if clean == self.domain => {}
            _ => return bad("domain"),
        }
        for (field, host) in [("mail_host", &self.mail_host), ("submission.host", &self.submission.host), ("imap.host", &self.imap.host)] {
            match normalize_name(host, limits) {
                Ok(clean) if clean == *host => {}
                _ => return bad(field),
            }
        }
        if self.submission.port == 0 {
            return bad("submission.port");
        }
        if self.imap.port == 0 {
            return bad("imap.port");
        }
        if self.mailboxes.len() > limits.users {
            return bad("mailboxes");
        }
        let suffix = format!("@{}", self.domain);
        let safe = |text: &str| {
            text.len() <= limits.address_chars
                && text.matches('@').count() == 1
                && !text.starts_with('@')
                && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_' | b'@' | b'+'))
        };
        for mailbox in &self.mailboxes {
            if !safe(&mailbox.address) || !mailbox.address.ends_with(&suffix) {
                return bad("mailboxes.address");
            }
            if !mailbox.login.is_empty() && !safe(&mailbox.login) {
                return bad("mailboxes.login");
            }
            if let Some(name) = &mailbox.name {
                if name.is_empty() || name.chars().count() > limits.name_chars || name.chars().any(char::is_control) {
                    return bad("mailboxes.name");
                }
            }
        }
        Ok(())
    }

    /// Reads the bytes of a settings file. Fields this version does not know are ignored.
    ///
    /// # Errors
    ///
    /// `azworkspace-mail-settings-bad` with the field `json` for bytes that are not the file, with
    /// `size` for a file over the cap, or with the field that is wrong.
    pub fn parse(bytes: &[u8], limits: &Limits) -> Outcome<MailServerSettings> {
        if bytes.len() > MAIL_SETTINGS_MAX_BYTES {
            return Err(Words::new("azworkspace-mail-settings-bad").arg("field", "size"));
        }
        let settings: MailServerSettings = serde_json::from_slice(bytes).map_err(|_| Words::new("azworkspace-mail-settings-bad").arg("field", "json"))?;
        settings.check(limits)?;
        Ok(settings)
    }
}

/// The file for the drive: the path and the bytes (JSON without spaces, one newline at the end: a big team fits).
///
/// # Errors
///
/// `azworkspace-mail-settings-bad` with the field, or `size` when the file would be over the cap.
pub fn mail_settings_file(settings: &MailServerSettings, limits: &Limits) -> Outcome<SettingsFile> {
    settings.check(limits)?;
    let mut text = serde_json::to_string(settings).map_err(|_| Words::new("azworkspace-mail-settings-bad").arg("field", "json"))?;
    text.push('\n');
    if text.len() > MAIL_SETTINGS_MAX_BYTES {
        return Err(Words::new("azworkspace-mail-settings-bad").arg("field", "size"));
    }
    Ok(SettingsFile { path: MAIL_SERVER_SETTINGS_FILE.to_string(), bytes: text.into_bytes() })
}
