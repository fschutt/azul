//! The rule file `/etc/azlin/rules.json`: what to read, for which mailboxes, and what to delete.
//! The Workspace app writes it from these types; the program reads it with [`Rules::parse`].
//!
//! A value over its cap is cut, and the cut is named in the notes of [`Loaded`]. A file that cannot
//! be understood is an error with a code (`rules-bad:<field>`), never a crash.

use serde::{Deserialize, Serialize};

use azlin_drop::handover::sha256_hex;

use crate::http::is_loopback_url;

/// The version of the file this build reads.
pub const RULES_VERSION: u32 = 1;
/// The most bytes of a rule file that are read.
pub const MAX_FILE_BYTES: usize = 1024 * 1024;
/// The most mailboxes of one server.
pub const MAX_MAILBOXES: usize = 1000;
/// The longest safety delay: 30 days.
pub const MAX_DELAY_SECONDS: u64 = 30 * 24 * 3600;
/// The default safety delay: 24 hours.
pub const DEFAULT_DELAY_SECONDS: u64 = 24 * 3600;
/// The shortest and the longest time between two passes.
pub const MIN_POLL_SECONDS: u64 = 5;
pub const MAX_POLL_SECONDS: u64 = 3600;
pub const DEFAULT_POLL_SECONDS: u64 = 20;
/// The spool may hold this much by default, and at least this much.
pub const DEFAULT_SPOOL_MAX_BYTES: u64 = 1024 * 1024 * 1024;
pub const MIN_SPOOL_MAX_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_SPOOL_MAX_BYTES: u64 = 1024 * 1024 * 1024 * 1024;
/// The disk keeps at least this much free by default.
pub const DEFAULT_MIN_FREE_BYTES: u64 = 512 * 1024 * 1024;
/// The default and the largest message that is sealed.
pub const DEFAULT_MAX_MESSAGE_BYTES: u64 = 50 * 1024 * 1024;
/// The largest message a drop can hold, less room for its text line.
pub const MAX_MESSAGE_BYTES: u64 = (azlin_drop::seal::MAX_PLAINTEXT as u64) - 4096;
/// Address, login and path lengths.
pub const MAX_ADDRESS_CHARS: usize = 254;
pub const MAX_PATH_CHARS: usize = 4096;

/// What to do with the mail that was on the server before the rule file was first used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backlog {
    /// The user has not chosen: old mail is neither copied nor deleted.
    #[default]
    Undecided,
    /// Copy it to the drive and keep it on the server.
    Copy,
    /// Copy it, then delete each message after it is checked, like new mail.
    CopyDelete,
}

fn yes() -> bool {
    true
}

fn day() -> u64 {
    DEFAULT_DELAY_SECONDS
}

/// One mailbox.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxRule {
    pub address: String,
    /// The login at Stalwart's JMAP.
    pub login: String,
    /// The file that holds the password, one line. A trailing line break is stripped.
    pub password_file: String,
    #[serde(default = "yes")]
    pub delete_after_sync: bool,
    #[serde(default = "day")]
    pub delay_seconds: u64,
    #[serde(default)]
    pub backlog: Backlog,
}

fn default_jmap() -> String {
    "http://127.0.0.1:8080".to_string()
}

fn default_poll() -> u64 {
    DEFAULT_POLL_SECONDS
}

fn default_spool_max() -> u64 {
    DEFAULT_SPOOL_MAX_BYTES
}

fn default_min_free() -> u64 {
    DEFAULT_MIN_FREE_BYTES
}

fn default_max_message() -> u64 {
    DEFAULT_MAX_MESSAGE_BYTES
}

/// The rule file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    pub version: u32,
    /// Stalwart's address on this computer.
    #[serde(default = "default_jmap")]
    pub jmap: String,
    #[serde(default = "default_poll")]
    pub poll_seconds: u64,
    #[serde(default = "default_spool_max")]
    pub spool_max_bytes: u64,
    #[serde(default = "default_min_free")]
    pub min_free_bytes: u64,
    #[serde(default = "default_max_message")]
    pub max_message_bytes: u64,
    #[serde(default)]
    pub mailboxes: Vec<MailboxRule>,
}

impl Rules {
    /// A file with the defaults and these mailboxes.
    #[must_use]
    pub fn with_mailboxes(mailboxes: Vec<MailboxRule>) -> Rules {
        Rules {
            version: RULES_VERSION,
            jmap: default_jmap(),
            poll_seconds: DEFAULT_POLL_SECONDS,
            spool_max_bytes: DEFAULT_SPOOL_MAX_BYTES,
            min_free_bytes: DEFAULT_MIN_FREE_BYTES,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            mailboxes,
        }
    }

    /// The JSON text of the file.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// A rule file as it is used: the values after their caps, and what was cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    pub rules: Rules,
    /// One `rules-cut:<field>` code for every value that was brought into its cap.
    pub notes: Vec<String>,
    /// One `<code>` for every contradiction the file holds (the check reports them as drift).
    pub drift: Vec<String>,
}

/// The first 8 hexadecimal digits of SHA-256 of the lowercase address: the name of a mailbox in
/// the journal, the status and the codes, which never hold an address.
#[must_use]
pub fn mailbox_id(address: &str) -> String {
    sha256_hex(address.trim().to_ascii_lowercase().as_bytes())
        .chars()
        .take(8)
        .collect()
}

fn address_ok(address: &str) -> bool {
    let chars = address.chars().count();
    chars > 0
        && chars <= MAX_ADDRESS_CHARS
        && address.matches('@').count() == 1
        && !address.starts_with('@')
        && !address.ends_with('@')
        && !address.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn cut(value: u64, min: u64, max: u64, field: &str, notes: &mut Vec<String>) -> u64 {
    let kept = value.clamp(min, max);
    if kept != value {
        notes.push(format!("rules-cut:{field}"));
    }
    kept
}

impl Rules {
    /// Reads the bytes of a rule file.
    ///
    /// # Errors
    ///
    /// `rules-too-big`, `rules-bad:json`, `rules-bad:version` (a version above this build's: it is
    /// refused, not guessed), `rules-bad:jmap` (not a loopback address), `rules-bad:mailboxes.<field>`.
    pub fn parse(bytes: &[u8]) -> Result<Loaded, String> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err("rules-too-big".to_string());
        }
        let mut rules: Rules =
            serde_json::from_slice(bytes).map_err(|_| "rules-bad:json".to_string())?;
        if rules.version == 0 || rules.version > RULES_VERSION {
            return Err("rules-bad:version".to_string());
        }
        if !is_loopback_url(&rules.jmap) {
            return Err("rules-bad:jmap".to_string());
        }
        let mut notes = Vec::new();
        let mut drift = Vec::new();
        rules.poll_seconds = cut(
            rules.poll_seconds,
            MIN_POLL_SECONDS,
            MAX_POLL_SECONDS,
            "poll_seconds",
            &mut notes,
        );
        rules.spool_max_bytes = cut(
            rules.spool_max_bytes,
            MIN_SPOOL_MAX_BYTES,
            MAX_SPOOL_MAX_BYTES,
            "spool_max_bytes",
            &mut notes,
        );
        rules.max_message_bytes = cut(
            rules.max_message_bytes,
            1,
            MAX_MESSAGE_BYTES,
            "max_message_bytes",
            &mut notes,
        );
        if rules.mailboxes.len() > MAX_MAILBOXES {
            rules.mailboxes.truncate(MAX_MAILBOXES);
            notes.push("rules-cut:mailboxes".to_string());
        }
        let mut seen = Vec::new();
        for mailbox in &mut rules.mailboxes {
            mailbox.address = mailbox.address.trim().to_string();
            if !address_ok(&mailbox.address) {
                return Err("rules-bad:mailboxes.address".to_string());
            }
            let id = mailbox_id(&mailbox.address);
            if seen.contains(&id) {
                return Err("rules-bad:mailboxes.address".to_string());
            }
            seen.push(id);
            if mailbox.login.is_empty()
                || mailbox.login.chars().count() > MAX_ADDRESS_CHARS
                || mailbox.login.chars().any(char::is_control)
            {
                return Err("rules-bad:mailboxes.login".to_string());
            }
            if !mailbox.password_file.starts_with('/')
                || mailbox.password_file.chars().count() > MAX_PATH_CHARS
                || mailbox.password_file.contains('\0')
            {
                return Err("rules-bad:mailboxes.password_file".to_string());
            }
            mailbox.delay_seconds = cut(
                mailbox.delay_seconds,
                0,
                MAX_DELAY_SECONDS,
                "delay_seconds",
                &mut notes,
            );
            if mailbox.backlog == Backlog::CopyDelete && !mailbox.delete_after_sync {
                drift.push("delete-without-rule".to_string());
            }
        }
        Ok(Loaded {
            rules,
            notes,
            drift,
        })
    }
}
