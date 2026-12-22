//! Sending mail: the message, the outbox, the route, the per-domain policy and the Sent folder.
//!
//! [`send_mail`] (blocking: call it from an azul `Thread`, never from a callback):
//!
//! 1. builds the message with micromail's MIME builder (RFC 5322: Date, From, To, Cc,
//!    Subject, Message-ID, In-Reply-To, References; text, `multipart/alternative` with the HTML,
//!    `multipart/mixed` with the attachments; RFC 2047 headers; quoted-printable or base64;
//!    CRLF everywhere; Bcc only in the envelope);
//! 2. writes it, unsigned, to `<AzMail folder>/<account>/outbox/<id>.eml`, with its delivery
//!    state in `<id>.json` (every recipient: pending, sent or failed; attempts; the next
//!    attempt);
//! 3. signs it with DKIM for each attempt when the account signs (client-side DKIM, the key
//!    from the keyring - `crate::dkim` makes it and its DNS record); an account that signs but
//!    whose key is not in memory yet waits, due again at once, never unsigned;
//! 4. delivers it ([`SendRoute`]): `Direct` hands each recipient domain to its mail exchangers
//!    (MX lookup, by preference, port 25, STARTTLS when offered) - except domains the policy
//!    list ([`PolicyList`], `send_policy.json`) says take mail only from a trusted relay (a
//!    signed mail passes the shipped defaults, not a learned refusal), and except while this
//!    connection is known to block port 25 ([`Port25Check`]: when no exchanger of a domain can
//!    even be connected to, a probe of big providers' exchangers tells which); `Smtp` hands
//!    everything to one server (`host:port`, STARTTLS optional, no sign-in); `Submission`
//!    (optional, never the default) signs in to the account's own outgoing server from
//!    `account.json` with its user name and secret ([`SendSettings::sign_in`]) and hands
//!    everything over there (`crate::submit`, lettre's client: implicit TLS on 465, STARTTLS
//!    required elsewhere); a mail whose password is not in memory yet, or whose sign-in was
//!    refused, waits for the user, due again at once;
//! 5. files the result: when every recipient is done and at least one took it, the message as
//!    it went out (signed) moves into the account's Sent folder in MAIL1's layout
//!    (`mail/sent/<yyyy>/<mm>/<uid>.eml`, a line in `mail/sent/index.jsonl`, `state.json`), so
//!    it lists like a synced mail; a temporary failure (4xx, no connection) leaves it queued
//!    with its reason and a later attempt ([`retry_outbox`]) sends to the recipients still
//!    pending; a 5xx from a recipient's own server in direct mode puts that domain into the
//!    policy list as "needs a relay" with its cause ([`RefusalCause`]: a home address list such
//!    as Spamhaus PBL, no reverse DNS, SPF / DKIM / DMARC) - unless the 5xx names the address
//!    itself, 5.1.x / 5.2.x. The relay fallback later reads where it is needed from there.
//!
//! The MIME builder and DKIM are micromail's (the user's crate; the same client azul's crash
//! mail uses), and so is the SMTP client of direct delivery and the relay; submission's signed-in
//! client is lettre's (`crate::submit`). None of them is AzMail's own.
//!
//! Files next to `account.json` (`<AzMail folder>/<account>/`): `sending.json` (the
//! [`SendSettings`], never a secret), `send_policy.json`, `outbox/`. The DKIM private key is
//! either a file the settings name or the OS keyring entry [`dkim_keyring_key`], which the
//! caller reads in a callback and hands over in [`SendSettings::dkim_key`]; it is never
//! written, logged or printed by this module.

use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

#[path = "send_sealed.rs"]
mod sealed;
pub use sealed::{send_sealed, SealedCopy, SealedMail};

pub use crate::jmap_submit::JmapLink;
use micromail::{RecipientOutcome, RecipientStatus, Reply};
use serde::{Deserialize, Serialize};

use crate::{
    account::{self, Secret},
    folders::Role,
    message,
    store::{self, DriveFolder, FolderState, IndexEntry, MailStore},
    submit::{SubmitFailure, SubmitTarget},
};

// ==== the interface AzMail's windows code against ====

/// A file attached to an outgoing mail.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Attachment {
    pub file_name: String,
    pub mime_type: String,
    pub bytes: Vec<u8>,
}

/// A mail to send. Addresses are `Name <local@domain>` or `local@domain`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutgoingMail {
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    /// In the envelope only, never in the message.
    pub bcc: Vec<String>,
    pub subject: String,
    pub text_body: String,
    pub html_body: Option<String>,
    /// The Message-ID this mail answers.
    pub in_reply_to: Option<String>,
    /// The thread's Message-IDs, oldest first.
    pub references: Vec<String>,
    pub attachments: Vec<Attachment>,
}

/// How a mail leaves this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SendRoute {
    /// Straight to each recipient domain's mail exchangers (MX, port 25): no account and no
    /// server of our own. Domains in the policy list that need a trusted relay wait.
    #[default]
    Direct,
    /// Everything to one SMTP server (a relay; a test server on this computer).
    Smtp { host: String, port: u16 },
    /// Everything to the account's own outgoing server (`smtp` in `account.json`), signed in
    /// with the account's user name and secret ([`SendSettings::sign_in`]): an optional route
    /// for a connection that cannot deliver directly; never the default.
    Submission,
    /// Everything to a relay service ([`crate::relay::preset`]): the preset's server, signed in with the login the
    /// preset names and the key the person pasted ([`SendSettings::relay_secret`]).
    Relay {
        /// The preset's id (`resend`, `ses`, ...).
        preset: String,
        /// The service's region, for a preset that has one for each region.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        region: String,
        /// The SMTP login, for a preset that wants the person's own.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        login: String,
    },
}

/// How a sending connection is encrypted: the one policy of every mail client of the tree (TLS
/// required by default, `off` the explicit opt-out). The routes through micromail, which speaks
/// STARTTLS only, take `implicit` as required STARTTLS.
///
/// The same three words, in the same settings-file form, as azul-core's `tls::MailTls` (the crash
/// reporter's mail connects by that one); a test pins that the two cannot drift. It is defined HERE
/// and not re-exported from azul-core so that a mail client does not compile azul-core: an app that
/// links the prebuilt libazul and compiles azul-core has every `AzApp_*` C ABI symbol twice, and the
/// link stops with duplicate symbols (Linux, Windows, and the static libraries of the phones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TlsPolicy {
    /// STARTTLS that must succeed, or TLS from the first byte where the port is a TLS port (465).
    /// The default. A setting written as `opportunistic` (the default of before, which went on in
    /// plaintext when the server offered no STARTTLS) reads as this.
    #[default]
    #[serde(alias = "opportunistic")]
    Required,
    /// TLS from the first byte on any port.
    Implicit,
    /// No encryption: the explicit opt-out of an account whose server speaks no TLS (a legacy
    /// server, a test server on this computer).
    Off,
}

impl TlsPolicy {
    /// Whether the connection may go on without encryption: only when the account opted out.
    #[must_use]
    pub const fn allows_plaintext(self) -> bool {
        matches!(self, Self::Off)
    }
}

/// DKIM signing: the key's public half is published at `<selector>._domainkey.<domain>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DkimSettings {
    /// The signing domain (`d=`), normally the From address's domain.
    pub domain: String,
    /// The selector (`s=`).
    pub selector: String,
    /// A PEM file with the RSA private key (PKCS#1 or PKCS#8). `None`: the key comes from the
    /// OS keyring ([`dkim_keyring_key`]) through [`SendSettings::dkim_key`].
    pub key_file: Option<PathBuf>,
    /// The public half (base64 SubjectPublicKeyInfo, `crate::dkim`): what the DNS record
    /// publishes, kept so the Sending page can show the record without the private key.
    /// Empty for a key AzMail did not make.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub public_key: String,
}

/// For `skip_serializing_if`: a switch that is off is not written.
fn is_off(on: &bool) -> bool {
    !*on
}

/// How AzMail sends for one account. `Default` is direct delivery with TLS required, no
/// DKIM. Stored as `sending.json` in the account's folder ([`SendSettings::load`] /
/// [`SendSettings::save`]); the runtime-only DKIM key is never stored.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendSettings {
    pub route: SendRoute,
    pub tls: TlsPolicy,
    /// The name this computer gives in `EHLO`; empty: the From address's domain.
    pub helo_name: String,
    /// A PEM certificate to trust besides the trusted roots (a local test server's).
    pub extra_ca_file: Option<PathBuf>,
    /// The roots every connection trusts, PEM: the app's set, handed in by the caller
    /// (`crate::tls::TrustedRoots`; `None`: the Mozilla roots). Never saved.
    #[serde(skip)]
    pub trusted_roots: crate::tls::TrustedRoots,
    /// The key exchange group each mail host took in the last connection
    /// ([`crate::tls::TlsMemory`]): handed in by the caller, who keeps one for the life of the
    /// account object, so a second send to a host does not pay the retry of a host without the
    /// first hybrid group again. A copy of the settings shares it. Never saved.
    #[serde(skip)]
    pub tls_memory: crate::tls::TlsMemory,
    /// The port direct delivery connects to; 0 is 25. Only a test MX on this computer needs
    /// another one.
    pub direct_port: u16,
    /// Deliver directly even to domains the policy list marks as needing a relay.
    pub ignore_policy: bool,
    /// Sign with DKIM; `None`: unsigned.
    pub dkim: Option<DkimSettings>,
    /// The account's signature, plain text: put under a new message, a reply and a forward when the window
    /// opens, after `-- ` as mail programs write it. Empty: none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub signature: String,
    /// The DKIM private key (PEM) read from the OS keyring by the caller. Never saved.
    #[serde(skip)]
    pub dkim_key: Option<Secret>,
    /// The account's password, app password or OAuth token, for [`SendRoute::Submission`]:
    /// read from the OS keyring by the caller (the secret the IMAP sync signs in with). Never
    /// saved.
    #[serde(skip)]
    pub sign_in: Option<Secret>,
    /// An Azlin account that sends through its mail server's submission (mode B: the mail is read from the
    /// drive, `server_settings`). The password of that server is not the drive's session: it is the
    /// mailbox password, kept where a relay's key is kept ([`relay_keyring_key`]) and handed in as
    /// [`SendSettings::relay_secret`]. Off: an Azlin account sends from this computer.
    #[serde(skip_serializing_if = "is_off")]
    pub azlin_submission: bool,
    /// The key of the relay service, for [`SendRoute::Relay`]: read from the OS keyring by the caller
    /// ([`relay_keyring_key`]). Never saved.
    #[serde(skip)]
    pub relay_secret: Option<Secret>,
    /// Where the port-25 probe knocks (`host:port`); empty: [`PORT25_PROBE_HOSTS`]. Only a
    /// test points it somewhere else.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub port25_probe: Vec<String>,
    /// Why the file could not be read, when it is there and cannot be (a scanner holds it, a
    /// failing disk) or is no settings file this AzMail understands. Everything above is the
    /// defaults then, and the defaults are NO stand-in for the account's route, TLS policy and
    /// DKIM setting: a mail waits instead of leaving by a default route or unsigned
    /// ([`attempt`]), and the file is never written over ([`SendSettings::save`])
    /// (X-APPS2-1). Never saved.
    #[serde(skip)]
    pub unreadable: Option<String>,
    /// The HTTP client a JMAP account sends with ([`crate::jmap_submit`]): handed in by the program. Never saved.
    #[serde(skip)]
    pub jmap: Option<crate::jmap_submit::JmapLink>,
}

/// What became of a mail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendStatus {
    /// Every recipient's server took it; it is in the Sent folder. The Message-ID is without
    /// angle brackets, as `index.jsonl` has it.
    Sent { message_id: String },
    /// It waits in the outbox for another attempt (`reason`: why, for people).
    Queued { reason: String },
    /// Some or all recipients did not get it, or it could not be filed: who stands where.
    Undelivered(Delivery),
    /// Nothing could be sent at all, and nothing is in the Outbox.
    Failed { reason: String },
}

impl SendStatus {
    /// Why some or all recipients will not get it, in English (a log, a bounce); `None` when it
    /// went out or waits.
    #[must_use]
    pub fn failure(&self) -> Option<String> {
        match self {
            Self::Sent { .. } | Self::Queued { .. } => None,
            Self::Undelivered(delivery) => Some(delivery.text()),
            Self::Failed { reason } => Some(reason.clone()),
        }
    }
}

/// Where a mail stands that did not reach everyone. Its Outbox entry keeps the same on disk, so
/// a restart forgets nothing: [`send_again`] sends to the refused ones only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Delivery {
    /// The mail's entry in the Outbox.
    pub entry: String,
    /// Who got it.
    pub reached: Vec<String>,
    /// Who is still being tried: the Outbox goes on by itself.
    pub waiting: Vec<RecipientState>,
    /// Who will not get it, each with the answer of the server.
    pub refused: Vec<RecipientState>,
    /// It went out, but could not be filed in Sent: why.
    pub unfiled: Option<String>,
}

impl Delivery {
    fn of(entry: &OutboxEntry, unfiled: Option<String>) -> Delivery {
        let with = |state: RecipientProgress| {
            entry.recipients.iter().filter(move |r| r.state == state)
        };
        Delivery {
            entry: entry.id.clone(),
            reached: with(RecipientProgress::Sent).map(|r| r.address.clone()).collect(),
            waiting: with(RecipientProgress::Pending).cloned().collect(),
            refused: with(RecipientProgress::Failed).cloned().collect(),
            unfiled,
        }
    }

    /// In English, with every refused address and its server's answer.
    #[must_use]
    pub fn text(&self) -> String {
        let mut parts = Vec::new();
        if !self.refused.is_empty() {
            parts.push(format!("Not delivered to {}.", with_reasons(&self.refused)));
        }
        if !self.waiting.is_empty() {
            parts.push(format!("Still trying: {}.", with_reasons(&self.waiting)));
        } else if !self.reached.is_empty() && !self.refused.is_empty() {
            parts.push(String::from("The other recipients got it."));
        }
        if let Some(why) = &self.unfiled {
            parts.push(format!("Sent, but it could not be put into the Sent folder: {why}"));
        }
        parts.join(" ")
    }
}

/// What a mail that is sent again takes over from the Outbox entry of the first try.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Again {
    /// The entry's id.
    pub entry: String,
    /// Its refused recipients the user has seen. One that is refused later is not among them and
    /// stays with the entry.
    pub refused: Vec<String>,
}

/// `ben@example.org (550 no such user), ...`
fn with_reasons(recipients: &[RecipientState]) -> String {
    recipients
        .iter()
        .map(|r| {
            if r.reason.is_empty() {
                r.address.clone()
            } else {
                format!("{} ({})", r.address, r.reason)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Builds, stores, delivers and files `mail` for the account `account_id` under `root` (the
/// AzMail folder). Blocking (DNS and SMTP): call it from an azul `Thread`.
pub fn send_mail(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &OutgoingMail,
) -> SendStatus {
    send_again(root, account_id, settings, mail, None, &mut || {})
}

/// [`send_mail`] for a message window. `replaces`: the refused recipients of an Outbox entry this
/// mail is for. They leave that entry once this mail is in the Outbox, so nobody gets it from both;
/// the ones the entry is still trying stay in it. `kept` is called once this mail is in the Outbox
/// and before anything is sent: from there on the Outbox has it, and the draft it was must go. A
/// stop during the sending would leave that draft beside a mail that goes out by itself.
pub fn send_again(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &OutgoingMail,
    replaces: Option<&Again>,
    kept: &mut dyn FnMut(),
) -> SendStatus {
    let mut transport = Network { settings };
    send_again_with(
        root,
        account_id,
        settings,
        mail,
        replaces,
        kept,
        now_secs(),
        &mut transport,
    )
}

/// A mail another program built, as it came: the envelope and the exact bytes. The Azlin
/// Bridge's submission port takes these from a mail program (Apple Mail, Outlook,
/// Thunderbird) and hands them to [`send_prepared`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreparedMail {
    /// The envelope sender (`MAIL FROM`).
    pub from: String,
    /// The envelope recipients (`RCPT TO`): Bcc included, which the bytes do not name.
    pub recipients: Vec<String>,
    /// The RFC 5322 message, unsigned: signed per attempt like AzMail's own mail.
    pub bytes: Vec<u8>,
}

/// What became of a [`PreparedMail`]: the status, and how many recipients' servers took it,
/// refused it for good, or are still to be tried - a submission server answers by these
/// (some got it: the mail is not refused).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedOutcome {
    pub status: SendStatus,
    pub delivered: usize,
    pub failed: usize,
    pub pending: usize,
    /// The recipients that will never get it, each with the reply or problem (what a bounce
    /// to the sender lists).
    pub failures: Vec<RecipientState>,
}

/// Stores, delivers and files a mail another program built ([`PreparedMail`]) exactly as
/// [`send_mail`] does AzMail's own - the outbox of the account `account_id` under `root`, a
/// signature for each attempt, the account's route, the policy list, Sent - only without
/// building it. Blocking (DNS and SMTP).
pub fn send_prepared(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &PreparedMail,
) -> PreparedOutcome {
    let mut transport = Network { settings };
    send_prepared_with(
        root,
        account_id,
        settings,
        mail,
        now_secs(),
        &mut transport,
    )
}

/// Tries every queued outbox entry again whose time has come (all of them with `force`), and
/// returns each entry's id with its new status. Blocking, like [`send_mail`].
pub fn retry_outbox(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    force: bool,
) -> Vec<(String, SendStatus)> {
    let mut transport = Network { settings };
    retry_outbox_with(
        root,
        account_id,
        settings,
        force,
        now_secs(),
        &mut transport,
    )
}

// ==== files ====

/// The settings file in the account's folder.
pub const SETTINGS_FILE: &str = "sending.json";
/// The policy list in the account's folder.
pub const POLICY_FILE: &str = "send_policy.json";
/// The outbox folder in the account's folder.
pub const OUTBOX_DIR: &str = "outbox";
/// The `format` of an outbox entry's state file.
pub const OUTBOX_FORMAT: &str = "azmail.outbox";
/// The `format` of the policy file.
pub const POLICY_FORMAT: &str = "azmail.send-policy";
/// Messages filed locally (sent from this computer) get UIDs from here up, far above any
/// server's, so a synced folder and local messages never share a UID.
pub const LOCAL_UID_FLOOR: u32 = 0xF000_0000;
/// A queued mail is given up after this long (RFC 5321 4.5.4.1 suggests 4-5 days).
pub const GIVE_UP_AFTER_SECS: i64 = 5 * 24 * 3600;

/// The OS keyring entry of the account's DKIM private key.
pub fn dkim_keyring_key(account_id: &str) -> String {
    format!("{}/{account_id}/dkim", account::APP_DIR)
}

/// The OS keyring entry of the key of the account's relay service.
pub fn relay_keyring_key(account_id: &str) -> String {
    format!("{}/{account_id}/relay", account::APP_DIR)
}

impl SendSettings {
    /// The account's settings (`<AzMail folder>/<account>/sending.json`): the defaults when there
    /// is no such file - and ONLY then. A file that cannot be read or understood is
    /// [`SendSettings::unreadable`], never the defaults (X-APPS2-1).
    pub fn load(root: &DriveFolder, account_id: &str) -> SendSettings {
        SendSettings::from_read(
            MailStore::new(account::account_dir(root, account_id)).get(SETTINGS_FILE),
        )
    }

    /// The settings a read of the settings file gave: only a file that is not there is "the
    /// defaults". A read that failed, a file that is damaged and one a newer AzMail wrote that this
    /// one cannot take are [`SendSettings::unreadable`].
    pub fn from_read(read: std::io::Result<Vec<u8>>) -> SendSettings {
        let unreadable = |why: String| SendSettings {
            unreadable: Some(why),
            ..SendSettings::default()
        };
        match read {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .unwrap_or_else(|e| unreadable(format!("it cannot be understood: {e}"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => SendSettings::default(),
            Err(e) => unreadable(e.to_string()),
        }
    }

    /// Writes the settings file through the AzMail folder's drive and returns where it is. The
    /// DKIM key in memory is not part of it. Settings that came from a file that could not be
    /// read ([`SendSettings::unreadable`]) are not written: they would replace the real ones
    /// with the defaults.
    pub fn save(&self, root: &DriveFolder, account_id: &str) -> std::io::Result<PathBuf> {
        if let Some(why) = &self.unreadable {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "{SETTINGS_FILE} could not be read ({why}), so it is not written over: fix or remove it first"
                ),
            ));
        }
        let folder = account::account_dir(root, account_id);
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        MailStore::new(folder.clone()).put(SETTINGS_FILE, text.as_bytes())?;
        Ok(folder.path().join(SETTINGS_FILE))
    }

    /// The port direct delivery uses.
    pub fn direct_port(&self) -> u16 {
        if self.direct_port == 0 {
            25
        } else {
            self.direct_port
        }
    }
}

// ==== the policy list ====

/// How mail to a domain should leave.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DomainRoute {
    /// Direct delivery to the domain's MX works.
    Direct,
    /// The domain takes mail only from a trusted relay (SPF / DKIM / reverse DNS checks a home
    /// connection does not pass).
    Relay,
}

/// Where a policy entry came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PolicySource {
    /// Shipped with AzMail.
    #[default]
    Default,
    /// Learned from a 5xx answer.
    Learned,
    /// Set by the user: never overwritten by a learned answer.
    User,
}

/// One domain's entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomainPolicy {
    pub route: DomainRoute,
    #[serde(default)]
    pub source: PolicySource,
    /// Why (for a learned entry: the server's answer).
    #[serde(default)]
    pub reason: String,
    /// When it was learned or set; RFC 3339, UTC.
    #[serde(default)]
    pub updated: String,
    /// What the refusal a learned entry comes from was about.
    #[serde(default)]
    pub cause: RefusalCause,
}

/// What a receiver's refusal of direct delivery was about: what the later relay fallback (or
/// the user) has to fix.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RefusalCause {
    /// The answer does not say.
    #[default]
    Unknown,
    /// The sending address is on a list of home / dynamic addresses (Spamhaus PBL, a
    /// provider's own list): only a relay helps.
    HomeAddress,
    /// The sending address has no (matching) reverse DNS name, PTR: a relay, or a PTR from the
    /// Internet provider.
    NoReverseDns,
    /// SPF / DKIM / DMARC did not pass: the DNS records (`crate::dkim`) need fixing.
    NotAuthenticated,
}

/// Whether this connection reaches mail exchangers on port 25: the last probe's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Port25Check {
    pub open: bool,
    /// When it was checked, seconds since 1970.
    pub checked: i64,
    /// What the probe saw, for people.
    #[serde(default)]
    pub detail: String,
}

/// What a port-25 probe found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Port25Probe {
    /// A mail exchanger answered on port 25.
    Open,
    /// Every probed exchanger was found in DNS and none could be connected to: the connection
    /// blocks outgoing port 25.
    Blocked(String),
    /// Nothing can be said (DNS did not answer: offline).
    Unknown(String),
}

/// The per-receiver-domain policy list (`send_policy.json` in the account's folder).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PolicyList {
    pub format: String,
    pub version: u64,
    /// By domain, lower case.
    pub domains: BTreeMap<String, DomainPolicy>,
    /// Whether this connection reaches port 25 at all (the last probe), for every domain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port25: Option<Port25Check>,
    /// Why the file could not be read, when it is there and cannot be (or is another program's or a
    /// newer AzMail's): this list is the defaults, in memory, and [`PolicyList::save`] refuses to
    /// replace the real file with it - the domains the user set to relay and the learned port-25
    /// state stay where they are (X-DELTA-APPS3-7). Never saved.
    #[serde(skip)]
    pub unreadable: Option<String>,
}

impl Default for PolicyList {
    fn default() -> PolicyList {
        let relay = "rejects direct mail from home connections (SPF, DKIM and reverse DNS \
                     checks): send through a trusted relay";
        let mut domains = BTreeMap::new();
        for domain in ["gmail.com", "googlemail.com", "yahoo.com"] {
            domains.insert(
                domain.to_string(),
                DomainPolicy {
                    route: DomainRoute::Relay,
                    source: PolicySource::Default,
                    reason: relay.to_string(),
                    updated: String::new(),
                    cause: RefusalCause::Unknown,
                },
            );
        }
        for domain in ["outlook.com", "hotmail.com"] {
            domains.insert(
                domain.to_string(),
                DomainPolicy {
                    route: DomainRoute::Direct,
                    source: PolicySource::Default,
                    reason: String::new(),
                    updated: String::new(),
                    cause: RefusalCause::Unknown,
                },
            );
        }
        PolicyList {
            format: POLICY_FORMAT.to_string(),
            version: 1,
            domains,
            port25: None,
            unreadable: None,
        }
    }
}

impl PolicyList {
    /// The account's list; written with the defaults when there is none yet - and ONLY then. A file
    /// that cannot be read, is damaged or is another program's or a newer AzMail's gives the
    /// defaults in memory, marked [`PolicyList::unreadable`], and is left as it is (the first one
    /// is said once on stderr). Any failed read used to replace the file with the defaults
    /// (X-DELTA-APPS3-7).
    pub fn load(account_dir: &DriveFolder) -> PolicyList {
        let unreadable = |why: String| {
            static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !SAID.swap(true, std::sync::atomic::Ordering::SeqCst) {
                eprintln!("[azmail] {POLICY_FILE} cannot be read ({why}): the defaults serve, the file is left as it is");
            }
            PolicyList {
                unreadable: Some(why),
                ..PolicyList::default()
            }
        };
        match MailStore::new(account_dir.clone()).get(POLICY_FILE) {
            Ok(bytes) => match serde_json::from_slice::<PolicyList>(&bytes) {
                Ok(list) if list.format == POLICY_FORMAT => list,
                Ok(list) => unreadable(format!("its format is \"{}\"", list.format)),
                Err(e) => unreadable(format!("it cannot be understood: {e}")),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let list = PolicyList::default();
                // collapse-ok: a list that is not written yet is the same list at the next load.
                let _ = list.save(account_dir);
                list
            }
            Err(e) => unreadable(e.to_string()),
        }
    }

    /// Writes the list - unless it is the defaults a file that could not be read gave
    /// ([`PolicyList::unreadable`]): that would replace the real list with them.
    pub fn save(&self, account_dir: &DriveFolder) -> std::io::Result<()> {
        if let Some(why) = &self.unreadable {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("{POLICY_FILE} could not be read ({why}), so it is not written over"),
            ));
        }
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        MailStore::new(account_dir.clone()).put(POLICY_FILE, text.as_bytes())
    }

    /// The entry for `domain` or the nearest parent domain that has one.
    pub fn entry_for(&self, domain: &str) -> Option<&DomainPolicy> {
        let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        let mut rest = domain.as_str();
        loop {
            if let Some(entry) = self.domains.get(rest) {
                return Some(entry);
            }
            match rest.split_once('.') {
                Some((_, parent)) if parent.contains('.') => rest = parent,
                _ => return None,
            }
        }
    }

    /// How mail to `domain` should leave; `Direct` for a domain the list does not know.
    pub fn route_for(&self, domain: &str) -> DomainRoute {
        self.entry_for(domain)
            .map_or(DomainRoute::Direct, |entry| entry.route)
    }

    /// Records that `domain`'s server answered `reply` (5xx) to direct delivery. Returns
    /// whether the list changed: an entry the user set stays, and an answer about the address
    /// itself (5.1.x, 5.2.x, "no such user") says nothing about the route.
    pub fn learn(&mut self, domain: &str, reply: &Reply, now: i64) -> bool {
        if !says_relay_needed(reply) {
            return false;
        }
        let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        if domain.is_empty() {
            return false;
        }
        if let Some(existing) = self.domains.get(&domain) {
            if existing.source == PolicySource::User {
                return false;
            }
        }
        let cause = refusal_cause(reply);
        let reason = format!("{} ({reply})", cause.explain(&domain));
        self.domains.insert(
            domain,
            DomainPolicy {
                route: DomainRoute::Relay,
                source: PolicySource::Learned,
                reason,
                updated: message::rfc3339_utc(now),
                cause,
            },
        );
        true
    }

    /// The entry that holds mail to `domain` back from direct delivery, if one does. A
    /// DKIM-`signed` mail is held back only by what was learned or set, not by a shipped
    /// default (those were about unsigned mail from home).
    pub fn holds_back(&self, domain: &str, signed: bool) -> Option<&DomainPolicy> {
        self.entry_for(domain).filter(|entry| {
            entry.route == DomainRoute::Relay && !(signed && entry.source == PolicySource::Default)
        })
    }

    /// Whether the last probe found port 25 blocked less than [`PORT25_RECHECK_SECS`] ago.
    pub fn port25_blocked(&self, now: i64) -> bool {
        self.port25
            .as_ref()
            .is_some_and(|check| !check.open && now - check.checked < PORT25_RECHECK_SECS)
    }

    /// Records that port 25 was found open at `now`; whether the list changed (an open finding
    /// is kept with its first date).
    fn note_port25_open(&mut self, now: i64) -> bool {
        if self.port25.as_ref().is_some_and(|check| check.open) {
            return false;
        }
        self.port25 = Some(Port25Check {
            open: true,
            checked: now,
            detail: String::new(),
        });
        true
    }
}

/// How long a port-25 probe's "blocked" stands before direct delivery is tried again (a laptop
/// moves to another network).
pub const PORT25_RECHECK_SECS: i64 = 3600;
/// Where the port-25 probe knocks: big providers' exchangers, which always listen.
pub const PORT25_PROBE_HOSTS: &[&str] = &[
    "gmail-smtp-in.l.google.com:25",
    "outlook-com.olc.protection.outlook.com:25",
];
/// What a recipient waits for while the connection blocks port 25.
pub const PORT25_BLOCKED: &str = "this Internet connection blocks outgoing mail on port 25 \
     (many home providers do): the mail waits in the Outbox until it can go through a relay";

/// How long the port-25 probe waits for each host.
const PORT25_PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(6);

/// What a refusal of direct delivery was about, from the receiver's answer (its enhanced code
/// and words: Gmail's 5.7.25 / 5.7.26, Spamhaus PBL in Microsoft's, Yahoo's and many smaller
/// receivers' 5.7.1, Postfix's "cannot find your reverse hostname").
pub fn refusal_cause(reply: &Reply) -> RefusalCause {
    let text = format!(
        "{} {}",
        reply.enhanced.as_deref().unwrap_or_default(),
        reply.text
    )
    .to_ascii_lowercase();
    let any = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    if any(&[
        "5.7.25",
        "ptr",
        "reverse dns",
        "reverse hostname",
        "reverse lookup",
        "reverse-dns",
        "rdns",
        "no reverse",
    ]) {
        return RefusalCause::NoReverseDns;
    }
    if any(&[
        "5.7.20",
        "5.7.21",
        "5.7.22",
        "5.7.23",
        "5.7.26",
        "5.7.27",
        "spf",
        "dkim",
        "dmarc",
        "unauthenticated",
        "not authenticated",
    ]) {
        return RefusalCause::NotAuthenticated;
    }
    if any(&[
        "spamhaus",
        "pbl",
        "dynamic",
        "residential",
        "dial-up",
        "dialup",
        "dsl",
        "home",
        "consumer",
        "blocked using",
        "blacklist",
        "blocklist",
        "block list",
        "dnsbl",
        "rbl",
        "[bl",
        "s3150",
        "5.7.606",
    ]) {
        return RefusalCause::HomeAddress;
    }
    RefusalCause::Unknown
}

impl RefusalCause {
    /// The cause in words, for `domain`'s refusal.
    pub fn explain(self, domain: &str) -> String {
        match self {
            RefusalCause::HomeAddress => format!(
                "{domain} refuses mail sent straight from a home Internet connection (its answer \
                 names a list of home addresses such as Spamhaus PBL): it needs a relay"
            ),
            RefusalCause::NoReverseDns => format!(
                "{domain} refuses mail from an address without a matching reverse DNS name \
                 (PTR): it needs a relay, or a PTR record for this connection from the Internet \
                 provider"
            ),
            RefusalCause::NotAuthenticated => format!(
                "{domain} did not accept the mail's SPF / DKIM / DMARC: check the DKIM record \
                 under Account Settings, Sending, and the domain's SPF record"
            ),
            RefusalCause::Unknown => format!(
                "{domain} refuses mail delivered directly from this computer: it needs a relay"
            ),
        }
    }
}

/// Knocks on `hosts` (`host:port`, port 25 for the real probe): `Open` at the first that takes
/// a TCP connection, `Blocked` when DNS knew some of them and none could be connected to,
/// `Unknown` when DNS knew none (offline). Blocking, at most `timeout` per address tried (the
/// first IPv4 and the first IPv6 address of each host).
pub fn probe_port_25(hosts: &[String], timeout: std::time::Duration) -> Port25Probe {
    use std::net::{TcpStream, ToSocketAddrs};
    let mut found = false;
    let mut seen = Vec::new();
    for host in hosts {
        let addresses: Vec<std::net::SocketAddr> = match host.as_str().to_socket_addrs() {
            Ok(addresses) => addresses.collect(),
            Err(e) => {
                seen.push(format!("{host}: {e}"));
                continue;
            }
        };
        let tried = addresses
            .iter()
            .find(|a| a.is_ipv4())
            .into_iter()
            .chain(addresses.iter().find(|a| a.is_ipv6()));
        for address in tried {
            found = true;
            match TcpStream::connect_timeout(address, timeout) {
                Ok(_) => return Port25Probe::Open,
                Err(e) => seen.push(format!("{host} ({address}): {e}")),
            }
        }
    }
    if found {
        Port25Probe::Blocked(seen.join("; "))
    } else {
        Port25Probe::Unknown(seen.join("; "))
    }
}

/// Whether a 5xx answer is about the sender (its IP, its authentication, its reputation)
/// rather than about the recipient's address.
pub fn says_relay_needed(reply: &Reply) -> bool {
    if !reply.is_permanent() {
        return false;
    }
    if let Some(enhanced) = &reply.enhanced {
        return !(enhanced.starts_with("5.1.") || enhanced.starts_with("5.2."));
    }
    let text = reply.text.to_ascii_lowercase();
    let about_the_address = [
        "no such user",
        "user unknown",
        "unknown user",
        "does not exist",
        "mailbox unavailable",
        "mailbox full",
        "over quota",
        "recipient address rejected",
    ];
    !about_the_address.iter().any(|needle| text.contains(needle))
}

// ==== the message ====

/// The message for `mail`, dated `now` (seconds since 1970): what is stored and sent, before
/// DKIM. Drafts can use it too.
pub fn build_message(mail: &OutgoingMail, now: i64) -> micromail::BuiltMessage {
    builder(mail, now).build()
}

fn builder(mail: &OutgoingMail, now: i64) -> micromail::MessageBuilder {
    micromail::MessageBuilder {
        from: mail.from.clone(),
        to: mail.to.clone(),
        cc: mail.cc.clone(),
        subject: mail.subject.clone(),
        text: mail.text_body.clone(),
        html: mail
            .html_body
            .clone()
            .filter(|html| !html.trim().is_empty()),
        in_reply_to: mail.in_reply_to.clone().filter(|id| !id.trim().is_empty()),
        references: mail.references.clone(),
        attachments: mail
            .attachments
            .iter()
            .map(|a| micromail::Attachment {
                file_name: a.file_name.clone(),
                mime_type: a.mime_type.clone(),
                bytes: a.bytes.clone(),
            })
            .collect(),
        headers: vec![("User-Agent".to_string(), "AzMail".to_string())],
        date: Some(now),
        ..micromail::MessageBuilder::default()
    }
}

/// The signed message, or why it cannot be signed. The key never appears in the error.
fn sign(bytes: Vec<u8>, settings: &SendSettings, account_id: &str) -> Result<Vec<u8>, String> {
    let Some(dkim) = &settings.dkim else {
        return Ok(bytes);
    };
    // Held as a Secret: overwritten when dropped.
    let pem = match (&settings.dkim_key, &dkim.key_file) {
        (Some(secret), _) if !secret.is_empty() => secret.clone(),
        (_, Some(path)) => Secret::new(
            std::fs::read_to_string(path)
                .map_err(|e| format!("DKIM: cannot read the key file {}: {e}", path.display()))?,
        ),
        _ => {
            return Err(format!(
                "DKIM: waiting for the signing key (the system keyring's entry {} is read at \
                 the next Send / Receive; without it, create a key under Account Settings, \
                 Sending)",
                dkim_keyring_key(account_id)
            ))
        }
    };
    let config = micromail::DkimConfig::from_pem(pem.expose(), &dkim.selector, &dkim.domain)
        .map_err(|e| format!("DKIM: {e}"))?;
    micromail::sign_message(&bytes, &config).map_err(|e| format!("DKIM: {e}"))
}

// ==== the outbox ====

/// Where one recipient stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecipientProgress {
    Pending,
    Sent,
    Failed,
}

/// One recipient of an outbox entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecipientState {
    /// `local@domain`.
    pub address: String,
    pub state: RecipientProgress,
    /// The last answer or problem, for people.
    #[serde(default)]
    pub reason: String,
    /// The server's reply code, when there was one.
    #[serde(default)]
    pub code: Option<u16>,
    /// The server that took it or refused it.
    #[serde(default)]
    pub server: String,
}

/// Whether an outbox entry is still being tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutboxState {
    /// Some recipients are pending: tried again at `next_attempt`.
    Queued,
    /// Nothing is pending and somebody did not get it: it stays until the user sends it again or
    /// deletes it.
    Failed,
}

/// An outbox entry's state file, `outbox/<id>.json` next to `outbox/<id>.eml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutboxEntry {
    pub format: String,
    pub version: u64,
    pub id: String,
    /// Without angle brackets.
    pub message_id: String,
    /// The envelope sender (`local@domain`).
    pub from: String,
    pub subject: String,
    /// Seconds since 1970.
    pub created: i64,
    pub attempts: u32,
    /// Seconds since 1970; 0: never.
    pub last_attempt: i64,
    /// Seconds since 1970.
    pub next_attempt: i64,
    pub state: OutboxState,
    pub recipients: Vec<RecipientState>,
    /// Another program's mail ([`send_prepared`]): its sender hears of a refused recipient by a
    /// report, so the entry goes once the others have the mail. AzMail's own stays, for
    /// [`send_again`].
    #[serde(default, skip_serializing_if = "is_off")]
    pub reported: bool,
    /// The refused recipients of an earlier entry this mail is for ([`send_again`]), until they
    /// are out of that entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Again>,
}

impl OutboxEntry {
    /// The recipients that will not get it.
    pub fn refused(&self) -> impl Iterator<Item = &RecipientState> {
        self.recipients
            .iter()
            .filter(|r| r.state == RecipientProgress::Failed)
    }

    fn count(&self, progress: RecipientProgress) -> usize {
        self.recipients
            .iter()
            .filter(|r| r.state == progress)
            .count()
    }

    fn pending(&self) -> Vec<String> {
        self.recipients
            .iter()
            .filter(|r| r.state == RecipientProgress::Pending)
            .map(|r| r.address.clone())
            .collect()
    }
}

/// The outbox folder of an account.
pub fn outbox_dir(root: &DriveFolder, account_id: &str) -> DriveFolder {
    account::account_dir(root, account_id).child(OUTBOX_DIR)
}

/// The account's outbox entries, oldest first.
pub fn outbox_entries(root: &DriveFolder, account_id: &str) -> Vec<OutboxEntry> {
    let account = MailStore::new(account::account_dir(root, account_id));
    let mut entries: Vec<OutboxEntry> = account
        .keys(OUTBOX_DIR)
        .into_iter()
        .filter(|key| key.ends_with(".json"))
        .filter_map(|key| account.get(&key).ok())
        .filter_map(|bytes| serde_json::from_slice::<OutboxEntry>(&bytes).ok())
        .filter(|entry| entry.format == OUTBOX_FORMAT)
        .collect();
    entries.sort_by(|a, b| (a.created, &a.id).cmp(&(b.created, &b.id)));
    entries
}

/// The Outbox's mail as a folder's index lines, for the message list and the reading pane:
/// numbered from 1 in the Outbox's order, read, dated when it was written, To every
/// recipient, its message file's key in the mailbox's own folder (`outbox/<id>.eml`).
pub fn outbox_index(entries: &[OutboxEntry]) -> Vec<IndexEntry> {
    entries
        .iter()
        .enumerate()
        .map(|(i, entry)| IndexEntry {
            uid: u32::try_from(i + 1).unwrap_or(u32::MAX),
            message_id: entry.message_id.clone(),
            date: message::rfc3339_utc(entry.created),
            from: entry.from.clone(),
            to: entry
                .recipients
                .iter()
                .map(|r| r.address.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            subject: entry.subject.clone(),
            flags: vec![String::from("\\Seen")],
            size: 0,
            path: format!("{OUTBOX_DIR}/{}.eml", entry.id),
            remote: String::new(),
            on_drive_since: None,
            references: Vec::new(),
            vouch: None,
        })
        .collect()
}

/// One send or retry at a time per process: an entry, the policy file and the Sent index are
/// never written by two threads at once, and an entry is never delivered twice in parallel.
static OUTBOX_LOCK: Mutex<()> = Mutex::new(());

/// Holds the lock every writer of the spool's files takes ([`send_mail`], [`send_prepared`],
/// [`retry_outbox`]: an entry, the Sent index) until the guard is dropped. The Azlin Bridge's
/// drain takes it for the short moment it reads the spool's Sent index and writes it back without
/// the copies it moved, so a line a submission filed meanwhile is not dropped (X-DELTA-APPS3-8).
/// Never held across a drive's request.
pub fn lock_outbox() -> std::sync::MutexGuard<'static, ()> {
    OUTBOX_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// The folder in the AzMail folder with the files that say what a running AzMail holds.
pub const RUNNING_DIR: &str = "running";

/// The turn at the Outbox of one account: this process's lock, and a locked file that keeps a second AzMail
/// from delivering the same entry in the same seconds. Without the file (it cannot be made, or the system
/// has no such locks) the turn is this process's alone, as it was.
struct Turn {
    _process: std::sync::MutexGuard<'static, ()>,
    _file: Option<std::fs::File>,
}

fn turn_file(root: &DriveFolder, account_id: &str) -> Option<std::fs::File> {
    let folder = root.path().join(RUNNING_DIR);
    std::fs::create_dir_all(&folder).ok()?;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(format!("outbox-{account_id}")))
        .ok()
}

/// The longest wait for another AzMail's turn: one that is stopped or hangs must not keep this one from sending
/// for ever. A healthy one can take longer over many mails whose servers do not answer, and reads each entry again
/// before it tries it.
const TURN_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

/// Waits for the turn at the account's Outbox: of this process without a limit, of another one up to `limit`.
fn take_turn_within(root: &DriveFolder, account_id: &str, limit: std::time::Duration) -> Turn {
    let process = lock_outbox();
    let started = std::time::Instant::now();
    let file = turn_file(root, account_id).filter(|file| loop {
        match file.try_lock() {
            Ok(()) => break true,
            Err(std::fs::TryLockError::WouldBlock) if started.elapsed() < limit => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(_) => break false,
        }
    });
    Turn { _process: process, _file: file }
}

fn take_turn(root: &DriveFolder, account_id: &str) -> Turn {
    take_turn_within(root, account_id, TURN_LIMIT)
}

/// The turn at the account's Outbox if it is free now.
fn try_turn(root: &DriveFolder, account_id: &str) -> Option<Turn> {
    let process = match OUTBOX_LOCK.try_lock() {
        Ok(lock) => lock,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => return None,
    };
    let file = match turn_file(root, account_id) {
        Some(file) => match file.try_lock() {
            Ok(()) => Some(file),
            Err(std::fs::TryLockError::WouldBlock) => return None,
            Err(std::fs::TryLockError::Error(_)) => None,
        },
        None => None,
    };
    Some(Turn { _process: process, _file: file })
}

/// One delivery attempt. `relay`: `None` is the recipients' MX hosts.
pub(crate) trait Transport {
    fn deliver(
        &mut self,
        relay: Option<(&str, u16)>,
        from: &str,
        recipients: &[String],
        message: &[u8],
    ) -> Vec<RecipientOutcome>;

    /// Whether this connection reaches mail exchangers on port 25 at all.
    fn probe_port_25(&mut self) -> Port25Probe;

    /// Signs in to the submission server and hands the message over: each recipient's
    /// outcome, or why nothing was handed over.
    fn submit(
        &mut self,
        target: &SubmitTarget,
        from: &str,
        recipients: &[String],
        message: &[u8],
    ) -> Result<Vec<RecipientOutcome>, SubmitFailure>;
}

/// The real transport: micromail for direct delivery and the relay, lettre
/// (`crate::submit`) for submission.
struct Network<'a> {
    settings: &'a SendSettings,
}

impl Transport for Network<'_> {
    fn deliver(
        &mut self,
        relay: Option<(&str, u16)>,
        from: &str,
        recipients: &[String],
        message: &[u8],
    ) -> Vec<RecipientOutcome> {
        match micromail_config(self.settings, from, relay) {
            Ok(config) => micromail::Mailer::new(config).send_raw(from, recipients, message),
            Err(why) => {
                // A setting that cannot work: retrying will not help until it is changed.
                let reply = Reply::local(554, "5.3.5", &why);
                recipients
                    .iter()
                    .map(|address| RecipientOutcome {
                        address: micromail::message::address_spec(address),
                        status: RecipientStatus::Rejected {
                            reply: reply.clone(),
                            server: String::new(),
                        },
                    })
                    .collect()
            }
        }
    }

    fn probe_port_25(&mut self) -> Port25Probe {
        let hosts: Vec<String> = if self.settings.port25_probe.is_empty() {
            PORT25_PROBE_HOSTS.iter().map(|h| h.to_string()).collect()
        } else {
            self.settings.port25_probe.clone()
        };
        probe_port_25(&hosts, PORT25_PROBE_TIMEOUT)
    }

    fn submit(
        &mut self,
        target: &SubmitTarget,
        from: &str,
        recipients: &[String],
        message: &[u8],
    ) -> Result<Vec<RecipientOutcome>, SubmitFailure> {
        crate::submit::submit_remembering(
            target,
            &self.settings.tls_memory,
            from,
            recipients,
            message,
        )
    }
}

/// The name this computer gives in `EHLO`: the settings' name, else the From address's domain.
fn helo_name(settings: &SendSettings, from: &str) -> String {
    if settings.helo_name.trim().is_empty() {
        micromail::message::address_domain(from).unwrap_or_else(|| "localhost".to_string())
    } else {
        settings.helo_name.trim().to_string()
    }
}

/// The hand-over of a mail by JMAP, for a JMAP account that names no outgoing server; `None` for any other account.
fn jmap_submission(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    from: &str,
    recipients: &[String],
    message: &[u8],
) -> Option<Result<Vec<RecipientOutcome>, SubmitFailure>> {
    let account = account::load(root, account_id)?.ok()?;
    if !crate::jmap_submit::sends_by_jmap(&account) {
        return None;
    }
    Some(crate::jmap_submit::submit(
        &account,
        settings.jmap.as_ref(),
        settings.sign_in.as_ref(),
        from,
        recipients,
        message,
    ))
}

/// Where submission goes for the account: its outgoing server from `account.json`, its user
/// name and kind of secret, the secret in memory, the protection by port
/// ([`crate::submit::submission_security`]); or why the mail waits for the user.
fn submit_target(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    from: &str,
) -> Result<SubmitTarget, String> {
    let account = match account::load(root, account_id) {
        Some(Ok(account)) => account,
        Some(Err(why)) => {
            return Err(format!(
                "the account's settings ({}) cannot be read: {why}",
                account::ACCOUNT_FILE
            ))
        }
        None => {
            return Err(format!(
                "there are no account settings ({}) to sign in with",
                account::ACCOUNT_FILE
            ))
        }
    };
    let host = account.smtp.host.trim().to_string();
    let port = account.smtp.port;
    if host.is_empty() || port == 0 {
        return Err(String::from(
            "the account has no outgoing (SMTP) server: enter it under Account Settings",
        ));
    }
    let security = crate::submit::submission_security(&host, port, settings.tls)?;
    let Some(secret) = settings.sign_in.clone().filter(|s| !s.is_empty()) else {
        return Err(format!(
            "waiting for the password to sign in to {host} (the system keyring's entry {} is \
             read at the next Send / Receive)",
            account::keyring_key(account_id)
        ));
    };
    let username = if account.username.trim().is_empty() {
        account.email.clone()
    } else {
        account.username.clone()
    };
    Ok(SubmitTarget {
        host,
        port,
        security,
        username,
        auth: account.auth,
        secret,
        helo: helo_name(settings, from),
        extra_ca_file: settings.extra_ca_file.clone(),
        trusted_roots: settings.trusted_roots.clone(),
    })
}

/// The target of the settings' route: the account's own outgoing server, or the relay service.
fn target_of_route(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    from: &str,
) -> Result<SubmitTarget, String> {
    match &settings.route {
        SendRoute::Relay { preset, region, login } => {
            relay_target(account_id, settings, preset, region, login, from)
        }
        _ => submit_target(root, account_id, settings, from),
    }
}

/// Where a relay service is, how it is protected and as whom this mail signs in: the preset's, with the key in
/// memory; or why the mail waits for the person (an unknown preset, a region or a login that is missing, no key).
pub fn relay_target(
    account_id: &str,
    settings: &SendSettings,
    preset: &str,
    region: &str,
    login: &str,
    from: &str,
) -> Result<SubmitTarget, String> {
    let Some(service) = crate::relay::preset(preset) else {
        return Err(format!(
            "the relay service {preset:?} is not one this version of AzMail knows: choose it again under Account \
             Settings, Sending"
        ));
    };
    let relay = service.relay(from, region, login).map_err(|e| e.to_string())?;
    let security = match relay.protection {
        crate::relay::Protection::Implicit => crate::submit::SubmitSecurity::ImplicitTls,
        crate::relay::Protection::StartTls => crate::submit::SubmitSecurity::StartTls,
    };
    let Some(secret) = settings.relay_secret.clone().filter(|s| !s.is_empty()) else {
        return Err(format!(
            "waiting for the key of {} (the system keyring's entry {} is read at the next Send / Receive)",
            service.name,
            relay_keyring_key(account_id)
        ));
    };
    Ok(SubmitTarget {
        host: relay.server.host,
        port: relay.server.port,
        security,
        username: relay.username,
        auth: account::AuthKind::Password,
        secret,
        helo: helo_name(settings, from),
        extra_ca_file: settings.extra_ca_file.clone(),
        trusted_roots: settings.trusted_roots.clone(),
    })
}

/// micromail's configuration for these settings.
fn micromail_config(
    settings: &SendSettings,
    from: &str,
    relay: Option<(&str, u16)>,
) -> Result<micromail::Config, String> {
    let mut config = micromail::Config::new(helo_name(settings, from));
    // micromail speaks STARTTLS only: it must succeed (implicit TLS, submission's, asks for
    // encryption all the same), unless the account opted out.
    config = if settings.tls.allows_plaintext() {
        config.use_tls(false)
    } else {
        config.use_tls(true).require_tls(true)
    };
    config = match relay {
        Some((host, port)) => config.relay(host, port),
        None => config.ports(vec![settings.direct_port()]),
    };
    // A relay is a host we know; direct delivery goes to the recipient's mail server, which no
    // allowance can name before the connection (only one for every host applies to it).
    let host = relay.map_or(crate::tls::ANY_HOST, |(host, _)| host);
    let tls = crate::tls::client_config_remembering(
        host,
        settings.trusted_roots.as_deref(),
        settings.extra_ca_file.as_deref(),
        &settings.tls_memory,
    )?;
    Ok(config.tls_config(tls))
}

#[cfg(test)]
pub(crate) fn send_mail_with(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &OutgoingMail,
    now: i64,
    transport: &mut dyn Transport,
) -> SendStatus {
    send_again_with(root, account_id, settings, mail, None, &mut || {}, now, transport)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn send_again_with(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &OutgoingMail,
    replaces: Option<&Again>,
    kept: &mut dyn FnMut(),
    now: i64,
    transport: &mut dyn Transport,
) -> SendStatus {
    let _turn = take_turn(root, account_id);
    let from = micromail::message::address_spec(&mail.from);
    if !from.contains('@') {
        return SendStatus::Failed {
            reason: "There is no sender address.".to_string(),
        };
    }
    let mut recipients: Vec<RecipientState> = Vec::new();
    for address in mail.to.iter().chain(&mail.cc).chain(&mail.bcc) {
        let address = micromail::message::address_spec(address);
        if address.is_empty()
            || recipients
                .iter()
                .any(|r| r.address.eq_ignore_ascii_case(&address))
        {
            continue;
        }
        recipients.push(RecipientState {
            address,
            state: RecipientProgress::Pending,
            reason: String::new(),
            code: None,
            server: String::new(),
        });
    }
    if recipients.is_empty() {
        return SendStatus::Failed {
            reason: "There is no recipient.".to_string(),
        };
    }
    // The outbox keeps the message unsigned: each attempt signs it with the key it has then
    // (`attempt`), so a mail written before the key came from the keyring waits rather than
    // going out unsigned.
    let built = build_message(mail, now);
    let bytes = built.bytes;
    let message_id = built
        .message_id
        .trim_start_matches('<')
        .trim_end_matches('>')
        .to_string();
    let mut entry = OutboxEntry {
        format: OUTBOX_FORMAT.to_string(),
        version: 1,
        id: outbox_id(now, &message_id),
        message_id,
        from,
        subject: mail.subject.clone(),
        created: now,
        attempts: 0,
        last_attempt: 0,
        next_attempt: now,
        state: OutboxState::Queued,
        recipients,
        reported: false,
        replaces: replaces.cloned(),
    };
    let outbox = MailStore::new(outbox_dir(root, account_id));
    if let Err(e) = outbox
        .put(&format!("{}.eml", entry.id), &bytes)
        .and_then(|()| write_entry(&outbox, &entry))
    {
        return SendStatus::Failed {
            reason: format!("The outbox cannot be written: {e}"),
        };
    }
    kept();
    if let Err(e) = hand_over(root, account_id, &mut entry) {
        return first_try_busy(&e);
    }
    let attempted = attempt(
        root, account_id, settings, &mut entry, &bytes, now, transport,
    );
    let sent = attempted.sent.as_deref().unwrap_or(&bytes);
    finish(root, account_id, &mut entry, sent, now, attempted.waiting)
}

pub(crate) fn send_prepared_with(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    mail: &PreparedMail,
    now: i64,
    transport: &mut dyn Transport,
) -> PreparedOutcome {
    let refused = |reason: &str| PreparedOutcome {
        status: SendStatus::Failed {
            reason: reason.to_string(),
        },
        delivered: 0,
        failed: mail.recipients.len(),
        pending: 0,
        failures: Vec::new(),
    };
    let _turn = take_turn(root, account_id);
    let from = micromail::message::address_spec(&mail.from);
    if !from.contains('@') {
        return refused("There is no sender address.");
    }
    let mut recipients: Vec<RecipientState> = Vec::new();
    for address in &mail.recipients {
        let address = micromail::message::address_spec(address);
        if address.is_empty()
            || recipients
                .iter()
                .any(|r| r.address.eq_ignore_ascii_case(&address))
        {
            continue;
        }
        recipients.push(RecipientState {
            address,
            state: RecipientProgress::Pending,
            reason: String::new(),
            code: None,
            server: String::new(),
        });
    }
    if recipients.is_empty() {
        return refused("There is no recipient.");
    }
    // The Message-ID and the subject for the outbox's list, from the bytes as they came.
    let header = message::index_entry(0, &mail.bytes, &[], Some(now), "");
    let mut entry = OutboxEntry {
        format: OUTBOX_FORMAT.to_string(),
        version: 1,
        id: outbox_id(now, &header.message_id),
        message_id: header.message_id,
        from,
        subject: header.subject,
        created: now,
        attempts: 0,
        last_attempt: 0,
        next_attempt: now,
        state: OutboxState::Queued,
        recipients,
        reported: true,
        replaces: None,
    };
    let outbox = MailStore::new(outbox_dir(root, account_id));
    if let Err(e) = outbox
        .put(&format!("{}.eml", entry.id), &mail.bytes)
        .and_then(|()| write_entry(&outbox, &entry))
    {
        return refused(&format!("The outbox cannot be written: {e}"));
    }
    let attempted = attempt(
        root, account_id, settings, &mut entry, &mail.bytes, now, transport,
    );
    let sent = attempted.sent.as_deref().unwrap_or(&mail.bytes);
    let status = finish(root, account_id, &mut entry, sent, now, attempted.waiting);
    PreparedOutcome {
        status,
        delivered: entry.count(RecipientProgress::Sent),
        failed: entry.count(RecipientProgress::Failed),
        pending: entry.count(RecipientProgress::Pending),
        failures: entry
            .recipients
            .iter()
            .filter(|r| r.state == RecipientProgress::Failed)
            .cloned()
            .collect(),
    }
}

pub(crate) fn retry_outbox_with(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    force: bool,
    now: i64,
    transport: &mut dyn Transport,
) -> Vec<(String, SendStatus)> {
    let _turn = take_turn(root, account_id);
    let outbox = MailStore::new(outbox_dir(root, account_id));
    let mut results = Vec::new();
    // A stop came before the refused recipients of an entry that was sent again were taken out of it.
    let mut blocked = Vec::new();
    for mut entry in outbox_entries(root, account_id) {
        if let Err(e) = hand_over(root, account_id, &mut entry) {
            results.push((entry.id.clone(), first_try_busy(&e)));
            blocked.push(entry.id);
        }
    }
    for mut entry in outbox_entries(root, account_id) {
        if blocked.contains(&entry.id) {
            continue;
        }
        // As it is now: another AzMail that did not wait for this one any longer may have sent it meanwhile.
        let now_on_disk = outbox
            .get(&format!("{}.json", entry.id))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<OutboxEntry>(&bytes).ok());
        let Some(fresh) = now_on_disk else {
            continue;
        };
        entry = fresh;
        if entry.state != OutboxState::Queued || (!force && entry.next_attempt > now) {
            continue;
        }
        let bytes = match outbox.get(&format!("{}.eml", entry.id)) {
            Ok(bytes) => bytes,
            // Verifiably gone: its entry is listed and its message file is not. Nothing is left
            // to send, and nothing is removed in silence: the entry stays, failed and naming the
            // mail, until the user deletes it (X-DELTA-SYNC4-19).
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && file_is_gone(root, account_id, &entry.id) =>
            {
                results.push((entry.id.clone(), fail_for_missing_file(&outbox, &mut entry)));
                continue;
            }
            // Anything else - a permission, a file another program holds open (a virus scanner),
            // a failing disk, a folder that cannot be listed to be sure - is an unknown, not
            // "gone": the mail waits like one whose server did not answer.
            Err(e) => {
                results.push((
                    entry.id.clone(),
                    wait_for_unreadable(&outbox, &mut entry, &e, now),
                ));
                continue;
            }
        };
        let attempted = attempt(
            root, account_id, settings, &mut entry, &bytes, now, transport,
        );
        let sent = attempted.sent.as_deref().unwrap_or(&bytes);
        let status = finish(root, account_id, &mut entry, sent, now, attempted.waiting);
        results.push((entry.id.clone(), status));
    }
    results
}

/// Takes the refused recipients out of the entry that `entry` replaces: `entry` has them now
/// ([`send_again`]). Until that is done `entry` is not sent: both would offer the mail to them.
fn hand_over(root: &DriveFolder, account_id: &str, entry: &mut OutboxEntry) -> std::io::Result<()> {
    let Some(again) = &entry.replaces else {
        return Ok(());
    };
    drop_refused(root, account_id, again)?;
    entry.replaces = None;
    // collapse-ok: a second time there is nothing left to take out.
    let _ = write_entry(&MailStore::new(outbox_dir(root, account_id)), entry);
    Ok(())
}

/// A mail that waits because the entry of its first try cannot be changed now.
fn first_try_busy(why: &std::io::Error) -> SendStatus {
    SendStatus::Queued {
        reason: format!("Waiting to try again: the Outbox entry of the first try cannot be changed ({why})."),
    }
}

/// The refused recipients in `again` have the mail elsewhere now (it was saved as a draft): they
/// leave the entry, which goes when it has nobody to try any more. Waits for a running
/// Send/Receive: call it from a `Thread`.
///
/// # Errors
///
/// The entry cannot be read, or cannot be written or removed.
pub fn forget_refused(root: &DriveFolder, account_id: &str, again: &Again) -> std::io::Result<()> {
    let _turn = take_turn(root, account_id);
    drop_refused(root, account_id, again)
}

/// [`forget_refused`] with the Outbox's lock held.
fn drop_refused(root: &DriveFolder, account_id: &str, again: &Again) -> std::io::Result<()> {
    let id = &again.entry;
    let outbox = MailStore::new(outbox_dir(root, account_id));
    let text = match outbox.get(&format!("{id}.json")) {
        Ok(text) => text,
        // Deleted by the user, or taken out before.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    // A damaged entry is not listed ([`outbox_entries`]): it offers the mail to nobody.
    let Ok(mut entry) = serde_json::from_slice::<OutboxEntry>(&text) else {
        return Ok(());
    };
    let taken = |r: &RecipientState| {
        r.state == RecipientProgress::Failed
            && again.refused.iter().any(|a| a.eq_ignore_ascii_case(&r.address))
    };
    if !entry.recipients.iter().any(taken) {
        return Ok(());
    }
    let nobody_left = entry.recipients.iter().all(|r| r.state == RecipientProgress::Sent || taken(r));
    let reached = entry.count(RecipientProgress::Sent) > 0;
    // The text is in the mail that took over, and in Sent when somebody got it: nothing is held. A copy
    // that never came into Sent, or a Sent that cannot be read, keeps the entry: it may be the only one.
    let filed = || is_filed(root, account_id, &entry.message_id).unwrap_or(false);
    if nobody_left && (!reached || filed()) {
        // ARCH30-4: Why::Superseded. The entry first: an orphan message file is garbage, never a lie.
        outbox.delete(&format!("{id}.json"))?;
        sealed::drop_own_copy(&outbox, id);
        return outbox.delete(&format!("{id}.eml"));
    }
    entry.recipients.retain(|r| !taken(r));
    write_entry(&outbox, &entry)
}

/// Whether the message file of the outbox entry `id` is verifiably not there: the outbox lists,
/// the entry's own `<id>.json` is in the listing and `<id>.eml` is not. A folder that cannot be
/// listed verifies nothing (the listing is empty then, and the entry is not in it).
fn file_is_gone(root: &DriveFolder, account_id: &str, id: &str) -> bool {
    let keys = MailStore::new(account::account_dir(root, account_id)).keys(OUTBOX_DIR);
    keys.contains(&format!("{OUTBOX_DIR}/{id}.json"))
        && !keys.contains(&format!("{OUTBOX_DIR}/{id}.eml"))
}

/// A queued mail whose message file is verifiably gone ([`file_is_gone`]): every pending recipient
/// fails with the reason and the entry is kept as a failed one, so that the Outbox row says "Not
/// sent" with the mail's subject until the user deletes it, and the status names the mail.
fn fail_for_missing_file(outbox: &MailStore, entry: &mut OutboxEntry) -> SendStatus {
    const WHY: &str = "its message file is gone from the Outbox";
    let mut unsent = Vec::new();
    for recipient in entry
        .recipients
        .iter_mut()
        .filter(|r| r.state == RecipientProgress::Pending)
    {
        recipient.state = RecipientProgress::Failed;
        recipient.reason = WHY.to_string();
        unsent.push(recipient.address.clone());
    }
    entry.state = OutboxState::Failed;
    let mut reason = format!(
        "\"{}\" was not sent to {}: {WHY}.",
        entry.subject,
        unsent.join(", ")
    );
    if let Err(e) = write_entry(outbox, entry) {
        reason.push_str(&format!(" (The Outbox entry could not be updated: {e}.)"));
    }
    SendStatus::Failed { reason }
}

/// A queued mail whose message file cannot be READ now: it is not lost, not sent and not
/// forgotten. It waits for its next try like a mail whose server did not answer - one more try
/// counted, the same backoff ([`backoff_secs`], at most four hours), given up on only after the
/// same five days ([`give_up_when_due`]) - and its recipients say why. Nothing is sent from a file
/// that was not read, so nothing is filed in Sent either.
fn wait_for_unreadable(
    outbox: &MailStore,
    entry: &mut OutboxEntry,
    why: &std::io::Error,
    now: i64,
) -> SendStatus {
    let pending = entry.pending();
    let said = format!("its message file cannot be read: {why}");
    if pending.is_empty() {
        return SendStatus::Queued {
            reason: format!("Nothing is pending, and {said}."),
        };
    }
    entry.attempts = entry.attempts.saturating_add(1);
    entry.last_attempt = now;
    hold_back(entry, &pending, &said);
    give_up_when_due(entry, now);
    let given_up = entry.pending().is_empty();
    let mut status = if given_up {
        entry.state = OutboxState::Failed;
        SendStatus::Failed {
            reason: format!(
                "\"{}\" was given up on after 5 days: {said}.",
                entry.subject
            ),
        }
    } else {
        entry.state = OutboxState::Queued;
        entry.next_attempt = now + backoff_secs(entry.attempts);
        SendStatus::Queued {
            reason: format!("Waiting to try again: {said}."),
        }
    };
    if let Err(e) = write_entry(outbox, entry) {
        let note = format!(" (The Outbox entry could not be updated: {e}.)");
        match &mut status {
            SendStatus::Queued { reason } | SendStatus::Failed { reason } => reason.push_str(&note),
            SendStatus::Sent { .. } | SendStatus::Undelivered(_) => {}
        }
    }
    status
}

/// A mail whose recipients are still pending after [`GIVE_UP_AFTER_SECS`] is given up on: each
/// pending recipient fails with what was said last.
fn give_up_when_due(entry: &mut OutboxEntry, now: i64) {
    if entry.count(RecipientProgress::Pending) > 0 && now - entry.created >= GIVE_UP_AFTER_SECS {
        for recipient in entry
            .recipients
            .iter_mut()
            .filter(|r| r.state == RecipientProgress::Pending)
        {
            recipient.state = RecipientProgress::Failed;
            recipient.reason = format!("given up after 5 days ({})", recipient.reason);
        }
    }
}

/// `<yyyymmddThhmmssZ>-<8 hex digits of the Message-ID>`: sorts by time, unique enough.
fn outbox_id(now: i64, message_id: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    message_id.hash(&mut hasher);
    now.hash(&mut hasher);
    let stamp = message::rfc3339_utc(now).replace(['-', ':'], "");
    format!("{stamp}-{:08x}", hasher.finish() as u32)
}

fn write_entry(outbox: &MailStore, entry: &OutboxEntry) -> std::io::Result<()> {
    let mut text = serde_json::to_string_pretty(entry).unwrap_or_default();
    text.push('\n');
    outbox.put(&format!("{}.json", entry.id), text.as_bytes())
}

/// What one attempt did.
#[derive(Debug, Default)]
struct Attempted {
    /// The message as it went out (signed when the account signs): what Sent keeps.
    sent: Option<Vec<u8>>,
    /// Nothing was tried because the mail waits for the user (the DKIM key is not in memory
    /// yet): no attempt is counted, and the mail is due again at once.
    waiting: bool,
}

/// Signs the message for this attempt, sends to the entry's pending recipients and records
/// each outcome - on disk too, as the transport answers (X-DELTA-APPS4-8). The attempt is counted
/// into the entry on disk BEFORE anything is sent, and every domain's outcome of a direct delivery is
/// written before the next domain is tried: a process that dies inside the exchange with the second of
/// five domains - a window closed during "Sending the Outbox...", a crash, a power cut - leaves an entry
/// that says what the first domain answered and that an attempt was made, so the retry goes to the second
/// domain and the later ones and never to the first again. The domain that was being tried when the
/// process died is tried again: it may have taken the mail, and a second copy to it is what the
/// at-least-once delivery of RFC 5321 accepts - where a mail that never arrived is not. An entry that
/// cannot be written is no place to record any of this, and a mail sent from it would be sent again by
/// every retry: the attempt waits, and says why, before anything is sent.
#[allow(clippy::too_many_arguments)]
fn attempt(
    root: &DriveFolder,
    account_id: &str,
    settings: &SendSettings,
    entry: &mut OutboxEntry,
    bytes: &[u8],
    now: i64,
    transport: &mut dyn Transport,
) -> Attempted {
    let pending = entry.pending();
    if pending.is_empty() {
        return Attempted::default();
    }
    // The route, the TLS policy and the DKIM setting are in a file that cannot be read: the defaults
    // are no stand-in for them (a mail would leave by a default route, or unsigned). It waits, no
    // attempt counted and due again at once, as a mail whose DKIM key is not in memory yet does
    // (X-APPS2-1).
    if let Some(why) = &settings.unreadable {
        hold_back(
            entry,
            &pending,
            &format!("the sending settings cannot be read ({why})"),
        );
        return Attempted {
            sent: None,
            waiting: true,
        };
    }
    // AzMail's own headers (the category, the tags) never leave this computer.
    let wire = match sign(crate::categories::strip(bytes), settings, account_id) {
        Ok(wire) => wire,
        Err(why) => {
            // Never unsigned when the account signs: the mail waits for the key.
            hold_back(entry, &pending, &why);
            return Attempted {
                sent: None,
                waiting: true,
            };
        }
    };
    let before = (entry.attempts, entry.last_attempt);
    entry.attempts += 1;
    entry.last_attempt = now;
    let outbox = MailStore::new(outbox_dir(root, account_id));
    if let Err(e) = write_entry(&outbox, entry) {
        (entry.attempts, entry.last_attempt) = before;
        hold_back(
            entry,
            &pending,
            &format!("the Outbox entry cannot be written ({e}), so nothing is sent from it"),
        );
        return Attempted {
            sent: None,
            waiting: true,
        };
    }
    match &settings.route {
        SendRoute::Submission | SendRoute::Relay { .. } => {
            // A JMAP account without an SMTP server sends by JMAP (a relay is no JMAP).
            let by_jmap = match settings.route {
                SendRoute::Submission => jmap_submission(root, account_id, settings, &entry.from, &pending, &wire),
                _ => None,
            };
            let failure = match by_jmap {
                Some(Ok(outcomes)) => {
                    record(entry, &outcomes);
                    answered(&outbox, entry);
                    None
                }
                Some(Err(failure)) => Some(failure),
                None => match target_of_route(root, account_id, settings, &entry.from) {
                    Err(why) => Some(SubmitFailure::Waits(why)),
                    Ok(target) => match transport.submit(&target, &entry.from, &pending, &wire) {
                        Ok(outcomes) => {
                            record(entry, &outcomes);
                            answered(&outbox, entry);
                            None
                        }
                        Err(failure) => Some(failure),
                    },
                },
            };
            match failure {
                None => {}
                Some(SubmitFailure::Unreachable(why)) => hold_back(entry, &pending, &why),
                Some(SubmitFailure::Waits(why)) => {
                    // Waits for the user (the password, a refused sign-in, a setting): no
                    // attempt, due again at once.
                    (entry.attempts, entry.last_attempt) = before;
                    hold_back(entry, &pending, &why);
                    return Attempted {
                        sent: None,
                        waiting: true,
                    };
                }
            }
        }
        SendRoute::Smtp { host, port } => {
            let outcomes =
                transport.deliver(Some((host.as_str(), *port)), &entry.from, &pending, &wire);
            record(entry, &outcomes);
            answered(&outbox, entry);
        }
        SendRoute::Direct => {
            let signed = settings.dkim.is_some();
            deliver_direct(
                root, account_id, &outbox, settings, entry, pending, &wire, signed, now, transport,
            );
        }
    }
    Attempted {
        sent: Some(wire),
        waiting: false,
    }
}

/// Writes the entry down right after a transport's ONE answer for every pending recipient (a
/// submission, a relay): the outcomes are on disk before anything else is done, so a kill after this
/// never has the mail sent again (X-DELTA-APPS4-8). A write that fails changes nothing here: nothing
/// more is sent in this attempt, and [`finish`] writes the entry again.
fn answered(outbox: &MailStore, entry: &OutboxEntry) {
    // collapse-ok: nothing is sent after this; `finish` writes the entry again, and a disk that
    // cannot be written stops the next attempt before it sends (`attempt`).
    let _ = write_entry(outbox, entry);
    die_if_killed(Step::Answered);
}

/// Puts `why` on the pending recipients among `group` (they stay pending).
fn hold_back(entry: &mut OutboxEntry, group: &[String], why: &str) {
    for recipient in entry.recipients.iter_mut().filter(|r| {
        r.state == RecipientProgress::Pending && group.iter().any(|g| g.eq_ignore_ascii_case(&r.address))
    }) {
        recipient.reason = why.to_string();
    }
}

/// Direct delivery of `wire` to `pending`, each domain to its own mail exchangers, with the
/// policy list: a connection whose port 25 was found blocked waits (and is probed again after
/// [`PORT25_RECHECK_SECS`]); a domain that needs a relay waits; a refusal that says something
/// about this sender is learned with its cause; when no exchanger of a domain could even be
/// connected to, the port-25 probe tells a dead domain from a blocked connection. Each domain's
/// outcome is written into the entry before the next domain is tried ([`attempt`]); when that write
/// fails the domains after it wait for the next try with the reason, instead of being sent a mail
/// whose delivery to the ones before cannot be recorded.
#[allow(clippy::too_many_arguments)]
fn deliver_direct(
    root: &DriveFolder,
    account_id: &str,
    outbox: &MailStore,
    settings: &SendSettings,
    entry: &mut OutboxEntry,
    pending: Vec<String>,
    wire: &[u8],
    signed: bool,
    now: i64,
    transport: &mut dyn Transport,
) {
    let account_dir = account::account_dir(root, account_id);
    let mut policy = PolicyList::load(&account_dir);
    let mut changed = false;

    // The connection first.
    if !settings.ignore_policy {
        if policy.port25_blocked(now) {
            hold_back(entry, &pending, PORT25_BLOCKED);
            return;
        }
        if policy.port25.as_ref().is_some_and(|check| !check.open) {
            // Found blocked a while ago: this may be another network now.
            match transport.probe_port_25() {
                Port25Probe::Open => changed |= policy.note_port25_open(now),
                Port25Probe::Blocked(detail) => {
                    policy.port25 = Some(Port25Check {
                        open: false,
                        checked: now,
                        detail,
                    });
                    let _ = policy.save(&account_dir);
                    hold_back(entry, &pending, PORT25_BLOCKED);
                    return;
                }
                Port25Probe::Unknown(_) => {}
            }
        }
    }

    let mut domains: Vec<(String, Vec<String>)> = Vec::new();
    for address in pending {
        let domain = micromail::message::address_domain(&address).unwrap_or_default();
        match domains.iter_mut().find(|(d, _)| *d == domain) {
            Some((_, group)) => group.push(address),
            None => domains.push((domain, vec![address])),
        }
    }
    // Recipients whose domain's exchangers could not even be connected to.
    let mut unreached: Vec<String> = Vec::new();
    // Some exchanger answered: port 25 is open.
    let mut reached = false;
    // Set when the entry could not be written after a domain: nothing more is sent from it.
    let mut unwritten: Option<String> = None;
    for (domain, group) in domains {
        if let Some(why) = &unwritten {
            hold_back(entry, &group, why);
            continue;
        }
        if !settings.ignore_policy {
            if let Some(held) = policy.holds_back(&domain, signed) {
                let why = if held.source == PolicySource::Default {
                    format!(
                        "{domain} takes mail only from a trusted relay: choose an SMTP server \
                         under Settings, Sending"
                    )
                } else {
                    held.reason.clone()
                };
                hold_back(entry, &group, &why);
                continue;
            }
        }
        let outcomes = transport.deliver(None, &entry.from, &group, wire);
        let mut no_answer = !outcomes.is_empty();
        for outcome in &outcomes {
            let answered = match &outcome.status {
                RecipientStatus::Deferred { reply, .. } => reply.is_some(),
                RecipientStatus::Accepted { server } | RecipientStatus::Rejected { server, .. } => {
                    !server.is_empty()
                }
            };
            reached |= answered;
            if !matches!(outcome.status, RecipientStatus::Deferred { reply: None, .. }) {
                no_answer = false;
            }
        }
        record(entry, &outcomes);
        // This domain's outcome is on disk before the next domain is tried.
        if let Err(e) = write_entry(outbox, entry) {
            unwritten = Some(format!(
                "the Outbox entry cannot be written ({e}), so nothing more is sent from it"
            ));
        }
        for outcome in &outcomes {
            let RecipientStatus::Rejected { reply, server } = &outcome.status else {
                continue;
            };
            // Only the domain's own server's answer about the sender says something about the
            // route.
            if server.is_empty() || !says_relay_needed(reply) {
                continue;
            }
            changed |= policy.learn(&domain, reply, now);
            let why = format!(
                "{} ({server}: {reply})",
                refusal_cause(reply).explain(&domain)
            );
            if let Some(recipient) = entry
                .recipients
                .iter_mut()
                .find(|r| r.address.eq_ignore_ascii_case(&outcome.address))
            {
                recipient.reason = why;
            }
        }
        if no_answer {
            unreached.extend(group);
        }
    }

    if !unreached.is_empty() && !reached {
        // Is it those domains, or this connection's port 25?
        match transport.probe_port_25() {
            Port25Probe::Blocked(detail) => {
                policy.port25 = Some(Port25Check {
                    open: false,
                    checked: now,
                    detail,
                });
                changed = true;
                hold_back(entry, &unreached, PORT25_BLOCKED);
            }
            Port25Probe::Open => changed |= policy.note_port25_open(now),
            Port25Probe::Unknown(_) => {}
        }
    }
    if reached {
        changed |= policy.note_port25_open(now);
    }
    if changed {
        let _ = policy.save(&account_dir);
    }
}

fn record(entry: &mut OutboxEntry, outcomes: &[RecipientOutcome]) {
    for outcome in outcomes {
        let Some(recipient) = entry
            .recipients
            .iter_mut()
            .find(|r| r.address.eq_ignore_ascii_case(&outcome.address))
        else {
            continue;
        };
        match &outcome.status {
            RecipientStatus::Accepted { server } => {
                recipient.state = RecipientProgress::Sent;
                recipient.server = server.clone();
                recipient.code = None;
                recipient.reason = String::new();
            }
            RecipientStatus::Deferred { reply, reason } => {
                recipient.state = RecipientProgress::Pending;
                recipient.code = reply.as_ref().map(|r| r.code);
                recipient.reason = reason.clone();
            }
            RecipientStatus::Rejected { reply, server } => {
                recipient.state = RecipientProgress::Failed;
                recipient.server = server.clone();
                recipient.code = Some(reply.code);
                recipient.reason = if server.is_empty() {
                    reply.to_string()
                } else {
                    format!("{server}: {reply}")
                };
            }
        }
    }
}

/// The wait before attempt `attempts + 1`: 5 minutes, doubling, at most 4 hours.
fn backoff_secs(attempts: u32) -> i64 {
    let shift = attempts.saturating_sub(1).min(6);
    (300_i64 << shift).min(4 * 3600)
}

/// Files the entry by its recipients' states and says what became of the mail.
/// `bytes` is the message as it went out (what Sent keeps); `waiting`: the attempt waited for
/// the user, so the mail is due again at once instead of after a backoff.
fn finish(
    root: &DriveFolder,
    account_id: &str,
    entry: &mut OutboxEntry,
    bytes: &[u8],
    now: i64,
    waiting: bool,
) -> SendStatus {
    let outbox = MailStore::new(outbox_dir(root, account_id));
    give_up_when_due(entry, now);
    let sent = entry.count(RecipientProgress::Sent);
    let failed = entry.count(RecipientProgress::Failed);
    let pending = entry.count(RecipientProgress::Pending);

    if pending == 0 && sent > 0 {
        // The delivery is written down FIRST: every recipient's outcome, in the entry on disk, which
        // said "pending" until now. A kill from here on never has the mail sent a second time, and
        // the retry that follows it only finishes what is left (X-DELTA-APPS3-4). A write that
        // fails changes nothing below: the mail is filed and the entry removed all the same.
        // collapse-ok: the entry goes in a moment; this write only narrows the crash window.
        let _ = write_entry(&outbox, entry);
        if killed(Step::Recorded) {
            return stopped();
        }
        // Out of the outbox, into Sent - once: a retry after a kill finds its Message-ID there.
        // Of an encrypted mail it is the sender's own copy (`sealed`).
        let own = sealed::own_copy(&outbox, &entry.id);
        if let Err(e) = file_sent_once(root, account_id, entry, own.as_deref().unwrap_or(bytes), now) {
            // Delivered, but not filed: keep it in the outbox (not queued) rather than lose it.
            entry.state = OutboxState::Failed;
            let _ = write_entry(&outbox, entry);
            return SendStatus::Undelivered(Delivery::of(entry, Some(e.to_string())));
        }
        if killed(Step::Filed) {
            return stopped();
        }
        // Somebody did not get it: the entry stays and says who, so that Send Again reaches them
        // and nobody else, today or after a restart.
        if failed > 0 && !entry.reported {
            entry.state = OutboxState::Failed;
            let undelivered = Delivery::of(entry, None);
            // collapse-ok: the entry on disk has every outcome already (above); only its state is
            // new, and the next retry sets that again.
            let _ = write_entry(&outbox, entry);
            return SendStatus::Undelivered(undelivered);
        }
        // The ENTRY goes first and the message file after: an orphan file is garbage, an orphan
        // entry is a lie - the next retry found a `.json` without its `.eml` and said that a mail
        // that had gone out "was not sent" (X-DELTA-APPS3-4). ARCH30-4: Why::Superseded.
        if let Err(e) = outbox.delete(&format!("{}.json", entry.id)) {
            // It stays, recording that every recipient got it and that Sent has the copy: the
            // retry files nothing twice and removes it.
            eprintln!("[azmail] the Outbox entry of a sent mail could not be removed: {e}");
            return if failed == 0 {
                SendStatus::Sent {
                    message_id: entry.message_id.clone(),
                }
            } else {
                SendStatus::Undelivered(Delivery::of(entry, None))
            };
        }
        if killed(Step::EntryRemoved) {
            return stopped();
        }
        // collapse-ok: an orphan message file is garbage, never a lie; its text is in Sent.
        let _ = outbox.delete(&format!("{}.eml", entry.id));
        sealed::drop_own_copy(&outbox, &entry.id);
        if killed(Step::FileRemoved) {
            return stopped();
        }
        if failed == 0 {
            return SendStatus::Sent {
                message_id: entry.message_id.clone(),
            };
        }
        return SendStatus::Undelivered(Delivery::of(entry, None));
    }

    if pending == 0 {
        entry.state = OutboxState::Failed;
        let _ = write_entry(&outbox, entry);
        return SendStatus::Undelivered(Delivery::of(entry, None));
    }

    entry.state = OutboxState::Queued;
    entry.next_attempt = if waiting {
        now
    } else {
        now + backoff_secs(entry.attempts)
    };
    let _ = write_entry(&outbox, entry);
    let delivery = Delivery::of(entry, None);
    if failed > 0 {
        return SendStatus::Undelivered(delivery);
    }
    SendStatus::Queued {
        reason: format!("Waiting to try again: {}.", with_reasons(&delivery.waiting)),
    }
}

/// The writes a delivered mail goes through, in order: a test stops the process after one of them
/// ([`killed`]) and runs the retry - the crash table of the delivery and of the filing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// A submission's or a relay's answer is written into the entry ([`attempt`]).
    Answered,
    /// The delivery is written into the entry.
    Recorded,
    /// The message is in the Sent folder.
    Filed,
    /// The entry (`<id>.json`) is removed.
    EntryRemoved,
    /// The message file (`<id>.eml`) is removed: nothing is left.
    FileRemoved,
}

#[cfg(test)]
thread_local! {
    /// The step after which the process dies on this thread (a test's kill).
    static KILL_AFTER: std::cell::Cell<Option<Step>> = const { std::cell::Cell::new(None) };
}

/// Whether the process dies right after `step`: never, outside a test.
fn killed(step: Step) -> bool {
    #[cfg(test)]
    {
        KILL_AFTER.with(|kill| kill.get() == Some(step))
    }
    #[cfg(not(test))]
    {
        let _ = step;
        false
    }
}

/// A kill inside [`attempt`], which has no status to return: the process dies (a panic the test
/// catches) right after `step`; never outside a test.
#[cfg(test)]
fn die_if_killed(step: Step) {
    if killed(step) {
        panic!("the process died after {step:?} (a test's kill)");
    }
}

#[cfg(not(test))]
fn die_if_killed(_: Step) {}

/// What a killed [`finish`] returns where a real kill returns nothing at all.
fn stopped() -> SendStatus {
    SendStatus::Failed {
        reason: String::from("the process stopped here (a test's kill)"),
    }
}

/// Whether the account's Sent folder has the message `message_id`. A folder never filed into has none; an
/// index that cannot be read is an error.
fn is_filed(root: &DriveFolder, account_id: &str, message_id: &str) -> std::io::Result<bool> {
    let store = MailStore::new(sent_store_root(root, account_id));
    match store.get(&store::index_key(Role::Sent.key().unwrap_or("sent"))) {
        Ok(text) => Ok(store::index_from_jsonl(&String::from_utf8_lossy(&text))
            .iter()
            .any(|line| !message_id.is_empty() && line.message_id == message_id)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Files the message of the delivered `entry` in the account's Sent folder - unless Sent holds its
/// Message-ID already, filed by the run a kill cut short: a retry never files a copy twice. A read
/// of the folder's index that FAILS is the error of the filing, as [`file_message`] makes it.
fn file_sent_once(
    root: &DriveFolder,
    account_id: &str,
    entry: &OutboxEntry,
    bytes: &[u8],
    now: i64,
) -> std::io::Result<()> {
    if is_filed(root, account_id, &entry.message_id)? {
        return Ok(());
    }
    let store_root = sent_store_root(root, account_id);
    let folder = Role::Sent.key().unwrap_or("sent");
    file_message(&store_root, folder, bytes, &[String::from("\\Seen")], now).map(|_| ())
}

/// Removes the entry `id` of the account's Outbox - the user's Delete on a row that says "Not
/// sent": the entry first, the message file after (an orphan file is garbage, an orphan entry is a
/// lie). Only a FAILED entry goes; one that is still being tried is refused
/// ([`std::io::ErrorKind::InvalidInput`]), as is one that cannot be read. A message file that is
/// already gone is fine: removing the row of a mail whose file is gone is what this is for
/// (X-DELTA-APPS3-4; the retry keeps such an entry as a failed one and nothing else removed it).
///
/// The mail's text is the only copy of what the user wrote, and Delete is the key that moves every
/// other mail to Deleted Items where it can be taken back: so the entry and the message file are
/// COPIED into the holding area of `removed/` first - `removed/outbox/<stamp>/<id>.json` and
/// `<id>.eml` of the account's mail folder, where the sweep of an Azlin account deletes them after
/// 90 days like any other held copy - and only then taken out of the Outbox (X-DELTA-APPS4-7). The
/// order is every step a crash cell: after the copies nothing is gone yet (the row is still there; a
/// second Delete holds a second copy); after the entry went the row is gone and the message file is a
/// harmless orphan beside its held copy. A message file that cannot be READ is an error, never "no
/// file": nothing is removed then.
///
/// The hold is dated like every hold of `removed/` - by [`store::Clocks::hold_time`], the clock of this
/// computer (`now`, seconds since 1970) set against the account's own record of the time, the newest
/// `synced_at` of its folders - and nothing is removed when that cannot date it: a clock that is not set,
/// one a day behind the last Send/Receive or a year ahead of it, and a record that cannot be READ. It was
/// dated by the raw clock: a computer whose clock was behind (a reset RTC: 2000) held the only copy of the
/// letter under a stamp that the next Send/Receive with a right clock swept, and one far ahead kept it for
/// years (X-DELTA-APPS5-2; the pull of an Azlin account was the first writer of `removed/`).
///
/// It never waits: Send/Receive holds [`OUTBOX_LOCK`] across every SMTP session of a retry (30 to 120
/// seconds per exchanger that does not answer), and this runs in the window's click callback. A
/// lock that is taken is [`std::io::ErrorKind::WouldBlock`] - the window says to try again in a moment
/// (X-DELTA-APPS4-6).
///
/// # Errors
///
/// The Outbox is in use, the entry cannot be read, is not a failed one, the clock cannot date the
/// hold, the hold cannot be written, or a file cannot be removed.
pub fn remove_failed_entry(
    root: &DriveFolder,
    account_id: &str,
    id: &str,
    now: i64,
) -> std::io::Result<()> {
    let Some(_turn) = try_turn(root, account_id) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::WouldBlock,
            "Send/Receive is using the Outbox",
        ));
    };
    let outbox = MailStore::new(outbox_dir(root, account_id));
    let text = outbox.get(&format!("{id}.json"))?;
    let entry: OutboxEntry = serde_json::from_slice(&text)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if entry.state != OutboxState::Failed {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the mail is still being sent: only a mail that says \"Not sent\" can be removed",
        ));
    }
    hold_and_remove(root, account_id, id, &text, now)
}

/// Copies the entry `id` (`text`: its `<id>.json`) and its message file into `removed/outbox/<stamp>/`
/// and takes both out of the Outbox. The Outbox's lock is held.
fn hold_and_remove(
    root: &DriveFolder,
    account_id: &str,
    id: &str,
    text: &[u8],
    now: i64,
) -> std::io::Result<()> {
    let outbox = MailStore::new(outbox_dir(root, account_id));
    // The text first: what cannot be read is not "no file".
    let message = match outbox.get(&format!("{id}.eml")) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    // The holding area is the account's mail folder, where the pull of an Azlin account keeps its own holds
    // and its sweep deletes them: the time they are dated by is the account's record of it. No drive is
    // at hand here (a click of the window): the newest Send/Receive is the one reading.
    let held = MailStore::new(sent_store_root(root, account_id));
    let at = store::Clocks::of(&held, None)
        .hold_time(now)
        .map_err(|why| {
            std::io::Error::other(format!("{why}: nothing is removed from the Outbox"))
        })?;
    let place = at.prefix(OUTBOX_DIR);
    if let Some(bytes) = &message {
        held.put(&format!("{place}/{id}.eml"), bytes)?;
    }
    held.put(&format!("{place}/{id}.json"), text)?;
    // ARCH30-4: Why::UserChose (the user's Delete on the row; both are held first).
    outbox.delete(&format!("{id}.json"))?;
    sealed::drop_own_copy(&outbox, id);
    outbox.delete(&format!("{id}.eml"))
}

// ==== the Sent folder ====

/// Where the account's mail folders are (its `folder` in `account.json`, else its own folder).
fn sent_store_root(root: &DriveFolder, account_id: &str) -> DriveFolder {
    match account::load(root, account_id) {
        Some(Ok(account)) => account::mail_root(root, &account),
        _ => account::account_dir(root, account_id),
    }
}

/// Files a message written on this computer into the folder `folder_key` of the mail store in
/// `store_root`, as a synced message is: `mail/<folder>/<yyyy>/<mm>/<uid>.eml` (the month of
/// `now`), its line in `index.jsonl`, and a `state.json` (created for a folder never synced;
/// a synced folder's UIDVALIDITY and last UID stay as they are). The UID comes from
/// [`LOCAL_UID_FLOOR`] up. AzMail files sent mail this way; drafts can be filed the same way.
pub fn file_message(
    store_root: &DriveFolder,
    folder_key: &str,
    bytes: &[u8],
    flags: &[String],
    now: i64,
) -> std::io::Result<IndexEntry> {
    let store = MailStore::new(store_root.clone());
    let index_key = store::index_key(folder_key);
    // The folder's lines and its state are read FIRST, and a read that FAILED ends the call before
    // anything is written: an index taken for empty would be written back with this one line (the
    // others dropped) and the UID numbered from the floor again, over the file of another message
    // (X-DELTA-SYNC4-21). A file that is not there is a folder never filed into.
    let mut entries: Vec<IndexEntry> = match store.get(&index_key) {
        Ok(b) => store::index_from_jsonl(&String::from_utf8_lossy(&b)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let state_key = store::state_key(folder_key);
    let old_state = match store.get(&state_key) {
        Ok(b) => String::from_utf8(b)
            .ok()
            .and_then(|text| FolderState::from_json(&text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let uid = entries
        .iter()
        .map(|e| e.uid)
        .filter(|&uid| uid >= LOCAL_UID_FLOOR)
        .max()
        .map_or(LOCAL_UID_FLOOR, |uid| uid.saturating_add(1));
    let (year, month) = message::year_month(now);
    let path = store::message_key(folder_key, year, month, uid);
    store.put(&path, bytes)?;
    let entry = message::index_entry(uid, bytes, flags, Some(now), &path);
    entries.push(entry.clone());
    store.put(&index_key, store::index_to_jsonl(&entries).as_bytes())?;
    let mut state = old_state.unwrap_or_else(|| {
        let display = Role::of_key(folder_key).label().unwrap_or(folder_key);
        FolderState::create(display, display, 0)
    });
    state.messages = entries.len() as u64;
    store.put(&state_key, state.to_json().as_bytes())?;
    Ok(entry)
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{submit::SubmitSecurity, testutil::{MailFolder, TempDir}};

    /// 2026-10-01T08:30:00Z
    pub(super) const OCT_1: i64 = 1_790_843_400;
    pub(super) const ACCOUNT: &str = "ada@example.org";

    /// A throwaway 1024-bit RSA key, PKCS#8, made for these tests only (the PEM markers are
    /// split so no scanner takes the source for a leaked key).
    const TEST_KEY: &str = concat!(
        "-----BEGIN ",
        "PRIVATE KEY-----\n",
        "MIICdgIBADANBgkqhkiG9w0BAQEFAASCAmAwggJcAgEAAoGBAK9svAXG/GucB2/R\n",
        "OA7Fq+awV6fCCVbobJ2uNlhQIqTmJ3v/T/2SwKh9lhKDirXj9PwcqxJdOnqZDErY\n",
        "MsiDu+ix3dmW5mxcG3FFg7U/FsMJkANFkSvRrQiA5LQq/xdYWjD89JsvIHmicXlz\n",
        "aVsx657iz9PeyYtaWdxL/i12rfqvAgMBAAECgYB7oJuZTrSRebJcAQwKjRAqUVhU\n",
        "55ABaWcycJXoAwGHSJPG9RUAVS3lECx0+7MDoJUEH4gINx+BSt642Ehhu0Tu+xut\n",
        "pgiefm1SwH2NNh3teXHtvhRskK78sj8NGkvwb9mtTaUlp0aUHZNzgHGO/QnHqeyY\n",
        "GBwnvsPj6SClDubpEQJBAOKtrbgw/yJEEg9aaF6Lb0RSsZAmsjU4SJYAIxjwuhWx\n",
        "lQQFj2PRs0EsWnm46yhzNFCTZU8NZmx9qlyBFCj6SlUCQQDGHdILe2P8X2LFZZXj\n",
        "h/LJM01indeZk4baY0SKAfpEXXydbj8KZQbxEy94qG0HjF3TDVy+NFXSmka5+bBh\n",
        "d7zzAkEAjBBDClAEJfknq6LyYJEJtI7gNrEiZm4bs8vr4+pDIUp0SGLjIgueFoRA\n",
        "d3wCmiDtT2h0Le+avSi9DqGXgmZ9bQJAKZJoWPBzcqmxWCqQ4UXNtFqHioIEk71Z\n",
        "NspNv4fatC3J0F8p60x3wG5+L5toBYV2yqqrI15oA+FLpgq28Dzn8QJATS90urxx\n",
        "KtSKrA6f2G0TOmX3GHlzNdIgtMTA45wuSrK95iln2T0aue37BVtCuUq22UPobkZb\n",
        "Uvy4lwqlqL/aoA==\n",
        "-----END ",
        "PRIVATE KEY-----\n",
    );

    pub(super) fn mail() -> OutgoingMail {
        OutgoingMail {
            from: "Ada Lovelace <ada@example.org>".to_string(),
            to: vec!["ben@example.net".to_string()],
            cc: vec![],
            bcc: vec![],
            subject: "Lunch".to_string(),
            text_body: "See you at noon.\n".to_string(),
            html_body: None,
            in_reply_to: None,
            references: vec![],
            attachments: vec![],
        }
    }

    fn reply(code: u16, text: &str) -> Reply {
        let enhanced = text
            .split_whitespace()
            .next()
            .filter(|w| w.matches('.').count() == 2)
            .map(str::to_string);
        Reply {
            code,
            enhanced,
            text: text.to_string(),
        }
    }

    /// One call: the relay it went to (host and port; none for direct delivery) and its recipients.
    pub(super) type FakeCall = (Option<(String, u16)>, Vec<String>);

    /// A transport that answers every recipient with what `answer` says and records the calls,
    /// the messages and the port-25 probes (answered with `probe`). Submission (`submit`)
    /// answers the same way, or fails with `submit_failure`, and records each target.
    pub(super) struct Fake {
        answer: Box<dyn FnMut(&str) -> RecipientStatus>,
        pub(super) calls: Vec<FakeCall>,
        messages: Vec<Vec<u8>>,
        probe: Port25Probe,
        probes: usize,
        submit_failure: Option<SubmitFailure>,
        submits: Vec<(SubmitTarget, Vec<String>)>,
        /// The process DIES - a panic - inside the exchange of this call of `deliver` (counted from 1),
        /// after the call is recorded and before any outcome is returned.
        die_at_call: Option<usize>,
        /// Runs at the end of each call of `deliver`, with the number of the call, before the outcomes
        /// are returned.
        on_call: Option<Box<dyn FnMut(usize)>>,
    }

    impl Fake {
        pub(super) fn new(answer: impl FnMut(&str) -> RecipientStatus + 'static) -> Fake {
            Fake {
                answer: Box::new(answer),
                calls: Vec::new(),
                messages: Vec::new(),
                probe: Port25Probe::Unknown(String::from("this test does not probe")),
                probes: 0,
                submit_failure: None,
                submits: Vec::new(),
                die_at_call: None,
                on_call: None,
            }
        }
    }

    impl Transport for Fake {
        fn deliver(
            &mut self,
            relay: Option<(&str, u16)>,
            _from: &str,
            recipients: &[String],
            message: &[u8],
        ) -> Vec<RecipientOutcome> {
            self.calls
                .push((relay.map(|(h, p)| (h.to_string(), p)), recipients.to_vec()));
            self.messages.push(message.to_vec());
            if self.die_at_call == Some(self.calls.len()) {
                panic!("the process died inside the exchange with {recipients:?}");
            }
            let outcomes: Vec<RecipientOutcome> = recipients
                .iter()
                .map(|r| RecipientOutcome {
                    address: r.clone(),
                    status: (self.answer)(r),
                })
                .collect();
            let call = self.calls.len();
            if let Some(hook) = self.on_call.as_mut() {
                hook(call);
            }
            outcomes
        }

        fn probe_port_25(&mut self) -> Port25Probe {
            self.probes += 1;
            self.probe.clone()
        }

        fn submit(
            &mut self,
            target: &SubmitTarget,
            _from: &str,
            recipients: &[String],
            message: &[u8],
        ) -> Result<Vec<RecipientOutcome>, SubmitFailure> {
            self.submits.push((target.clone(), recipients.to_vec()));
            if let Some(failure) = &self.submit_failure {
                return Err(failure.clone());
            }
            self.messages.push(message.to_vec());
            Ok(recipients
                .iter()
                .map(|r| RecipientOutcome {
                    address: r.clone(),
                    status: (self.answer)(r),
                })
                .collect())
        }
    }

    fn take_all() -> Fake {
        Fake::new(|_| RecipientStatus::Accepted {
            server: "mx.test".to_string(),
        })
    }

    fn sent_index(root: &Path) -> Vec<IndexEntry> {
        let text = std::fs::read_to_string(root.join(ACCOUNT).join("mail/sent/index.jsonl"))
        .unwrap_or_default();
        store::index_from_jsonl(&text)
    }

    fn outbox_files(root: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root.join(ACCOUNT).join(OUTBOX_DIR))
            .map(|dir| {
                dir.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    // ---- the message ----

    #[test]
    fn a_mail_is_built_as_rfc_5322_with_crlf_and_bcc_only_in_the_envelope() {
        let mut mail = mail();
        mail.cc = vec!["Cy <cy@example.com>".to_string()];
        mail.bcc = vec!["secret@example.com".to_string()];
        mail.in_reply_to = Some("<m0@example.net>".to_string());
        mail.references = vec!["<m0@example.net>".to_string()];
        let mut builder = builder(&mail, OCT_1);
        builder.message_id = Some("m1@example.org".to_string());
        let built = builder.build();
        assert_eq!(
            String::from_utf8(built.bytes).unwrap(),
            "Date: Thu, 01 Oct 2026 08:30:00 +0000\r\n\
             From: Ada Lovelace <ada@example.org>\r\n\
             To: ben@example.net\r\n\
             Cc: Cy <cy@example.com>\r\n\
             Subject: Lunch\r\n\
             Message-ID: <m1@example.org>\r\n\
             In-Reply-To: <m0@example.net>\r\n\
             References: <m0@example.net>\r\n\
             User-Agent: AzMail\r\n\
             MIME-Version: 1.0\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\
             Content-Transfer-Encoding: 7bit\r\n\
             \r\n\
             See you at noon.\r\n"
        );
    }

    #[test]
    fn html_and_attachments_nest_alternative_inside_mixed_and_parse_back() {
        let mut mail = mail();
        mail.subject = "Grüße aus Köln".to_string();
        mail.text_body = "Hallo Ben,\n\nder Plan hängt an.".to_string();
        mail.html_body = Some("<p>Hallo Ben,</p><p>der Plan h&auml;ngt an.</p>".to_string());
        mail.attachments = vec![Attachment {
            file_name: "Plan für Montag.pdf".to_string(),
            mime_type: "application/pdf".to_string(),
            bytes: b"%PDF-1.4 tiny".to_vec(),
        }];
        let built = build_message(&mail, OCT_1);
        let text = String::from_utf8(built.bytes.clone()).unwrap();
        assert!(
            text.contains("Subject: =?utf-8?B?R3LDvMOfZSBhdXMgS8O2bG4=?=\r\n"),
            "{text}"
        );
        assert!(text.contains("Content-Type: multipart/mixed;"), "{text}");
        assert!(
            text.contains("Content-Type: multipart/alternative;"),
            "{text}"
        );
        assert!(
            text.contains("filename*=utf-8''Plan%20f%C3%BCr%20Montag.pdf"),
            "{text}"
        );
        // What a reader sees: mail-parser (the parser AzMail reads synced mail with).
        let parsed = mail_parser::MessageParser::default()
            .parse(&built.bytes[..])
            .expect("the message parses");
        assert_eq!(parsed.subject(), Some("Grüße aus Köln"));
        assert_eq!(
            parsed
                .body_text(0)
                .map(|text| text.replace("\r\n", "\n").trim_end().to_string()),
            Some("Hallo Ben,\n\nder Plan hängt an.".to_string())
        );
        assert!(parsed.body_html(0).unwrap().contains("Hallo Ben"));
        let attachment = parsed.attachment(0).expect("one attachment");
        use mail_parser::MimeHeaders;
        assert_eq!(attachment.attachment_name(), Some("Plan für Montag.pdf"));
        assert_eq!(attachment.contents(), b"%PDF-1.4 tiny");
    }

    #[test]
    fn a_line_that_starts_with_a_dot_is_doubled_on_the_wire_only() {
        let mut mail = mail();
        mail.text_body = "steps:\n.config was missing\n.\nend".to_string();
        let built = build_message(&mail, OCT_1);
        let text = String::from_utf8(built.bytes.clone()).unwrap();
        assert!(
            text.contains("\r\n.config was missing\r\n.\r\nend\r\n"),
            "{text}"
        );
        let wire = String::from_utf8(micromail::message::wire_data(&built.bytes)).unwrap();
        assert!(
            wire.contains("\r\n..config was missing\r\n..\r\nend\r\n.\r\n"),
            "{wire}"
        );
        assert!(wire.ends_with("end\r\n.\r\n"), "{wire}");
    }

    #[test]
    fn a_dkim_signature_goes_in_front_and_the_key_never_into_a_file() {
        let dir = TempDir::new("send");
        let key_file = dir.0.join("dkim.pem");
        std::fs::write(&key_file, TEST_KEY).unwrap();
        let settings = SendSettings {
            dkim: Some(DkimSettings {
                domain: "example.org".to_string(),
                selector: "azmail".to_string(),
                key_file: Some(key_file),
                public_key: String::new(),
            }),
            ..SendSettings::default()
        };
        let signed = sign(build_message(&mail(), OCT_1).bytes, &settings, ACCOUNT).unwrap();
        let text = String::from_utf8(signed).unwrap();
        assert!(
            text.starts_with("DKIM-Signature: v=1; a=rsa-sha256; s=azmail; d=example.org;"),
            "{text}"
        );
        // From the keyring (in memory) instead of a file.
        let from_keyring = SendSettings {
            dkim: Some(DkimSettings {
                domain: "example.org".to_string(),
                selector: "azmail".to_string(),
                key_file: None,
                public_key: String::new(),
            }),
            dkim_key: Some(Secret::new(TEST_KEY.to_string())),
            ..SendSettings::default()
        };
        assert!(sign(
            b"From: a@example.org\r\n\r\nx\r\n".to_vec(),
            &from_keyring,
            ACCOUNT
        )
        .unwrap()
        .starts_with(b"DKIM-Signature:"));
        let saved = from_keyring.save(&dir.folder(), ACCOUNT).unwrap();
        let json = std::fs::read_to_string(saved).unwrap();
        assert!(
            !json.contains("PRIVATE KEY") && !json.contains("MIIC"),
            "{json}"
        );
        assert_eq!(
            SendSettings::load(&dir.folder(), ACCOUNT),
            SendSettings {
                dkim_key: None,
                ..from_keyring.clone()
            }
        );
        // No key at all: an error that names where the key was looked for, not a panic.
        let missing = SendSettings {
            dkim_key: None,
            ..from_keyring
        };
        let err = sign(b"x".to_vec(), &missing, ACCOUNT).unwrap_err();
        assert!(err.contains("AzMail/ada@example.org/dkim"), "{err}");
    }

    #[test]
    fn the_settings_default_to_direct_delivery_and_round_trip_through_json() {
        let settings = SendSettings::default();
        assert_eq!(settings.route, SendRoute::Direct);
        assert_eq!(settings.tls, TlsPolicy::Required, "TLS is required by default");
        assert_eq!(settings.direct_port(), 25);
        let smtp = SendSettings {
            route: SendRoute::Smtp {
                host: "127.0.0.1".to_string(),
                port: 2525,
            },
            tls: TlsPolicy::Off,
            ..SendSettings::default()
        };
        let json = serde_json::to_string(&smtp).unwrap();
        assert!(json.contains("\"kind\":\"smtp\""), "{json}");
        assert!(json.contains("\"tls\":\"off\""), "{json}");
        assert_eq!(serde_json::from_str::<SendSettings>(&json).unwrap(), smtp);
        // Old or partial files read with defaults for what they lack.
        assert_eq!(
            serde_json::from_str::<SendSettings>("{}").unwrap(),
            SendSettings::default()
        );
        assert_eq!(
            SendSettings::load(
                &DriveFolder::outside(PathBuf::from("/nonexistent/azmail")),
                ACCOUNT
            ),
            SendSettings::default()
        );
    }

    // ---- the policy list ----

    #[test]
    fn the_policy_list_ships_with_defaults_in_the_account_folder() {
        let dir = TempDir::new("send");
        let list = PolicyList::load(&dir.folder());
        assert_eq!(list.route_for("gmail.com"), DomainRoute::Relay);
        assert_eq!(list.route_for("GoogleMail.com."), DomainRoute::Relay);
        assert_eq!(list.route_for("yahoo.com"), DomainRoute::Relay);
        assert_eq!(list.route_for("outlook.com"), DomainRoute::Direct);
        assert_eq!(list.route_for("hotmail.com"), DomainRoute::Direct);
        assert_eq!(list.route_for("example.org"), DomainRoute::Direct);
        // A subdomain follows its parent.
        assert_eq!(list.route_for("eu.yahoo.com"), DomainRoute::Relay);
        let json = std::fs::read_to_string(dir.0.join(POLICY_FILE)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["format"], "azmail.send-policy");
        assert_eq!(value["domains"]["gmail.com"]["route"], "relay");
        assert_eq!(value["domains"]["outlook.com"]["route"], "direct");
        assert_eq!(PolicyList::load(&dir.folder()), list);
    }

    #[test]
    fn a_5xx_about_the_sender_teaches_the_list_and_one_about_the_address_does_not() {
        let mut list = PolicyList::default();
        assert!(!list.learn("example.org", &reply(550, "5.1.1 no such user"), OCT_1));
        assert!(!list.learn("example.org", &reply(552, "5.2.2 mailbox full"), OCT_1));
        assert!(!list.learn(
            "example.org",
            &reply(550, "Requested action not taken: mailbox unavailable"),
            OCT_1
        ));
        assert!(!list.learn("example.org", &reply(451, "4.7.1 greylisted"), OCT_1));
        assert_eq!(list.route_for("example.org"), DomainRoute::Direct);
        assert!(list.learn(
            "Example.org",
            &reply(
                550,
                "5.7.1 Client host [203.0.113.7] blocked using Spamhaus"
            ),
            OCT_1
        ));
        let entry = list.entry_for("example.org").unwrap();
        assert_eq!(entry.route, DomainRoute::Relay);
        assert_eq!(entry.source, PolicySource::Learned);
        assert!(entry.reason.contains("Spamhaus"), "{}", entry.reason);
        assert_eq!(entry.updated, "2026-10-01T08:30:00Z");
        // A choice the user made stays.
        list.domains.insert(
            "mine.example".to_string(),
            DomainPolicy {
                route: DomainRoute::Direct,
                source: PolicySource::User,
                reason: String::new(),
                updated: String::new(),
                cause: RefusalCause::Unknown,
            },
        );
        assert!(!list.learn("mine.example", &reply(554, "5.7.1 no"), OCT_1));
        assert_eq!(list.route_for("mine.example"), DomainRoute::Direct);
    }

    // ---- the outbox state machine ----

    #[test]
    fn a_mail_every_server_takes_moves_from_the_outbox_into_sent() {
        let dir = TempDir::new("send");
        let mut fake = take_all();
        let mut mail = mail();
        mail.cc = vec!["cy@example.com".to_string()];
        mail.bcc = vec![
            "Ben <BEN@example.net>".to_string(),
            "dee@example.com".to_string(),
        ];
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1,
            &mut fake,
        );
        let SendStatus::Sent { message_id } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(message_id.ends_with("@example.org") && !message_id.starts_with('<'));
        // One attempt per domain, the duplicate Bcc folded into the To.
        assert_eq!(fake.calls.len(), 2);
        assert_eq!(fake.calls[0], (None, vec!["ben@example.net".to_string()]));
        assert_eq!(
            fake.calls[1],
            (
                None,
                vec!["cy@example.com".to_string(), "dee@example.com".to_string()]
            )
        );
        assert!(
            outbox_files(&dir.0).is_empty(),
            "{:?}",
            outbox_files(&dir.0)
        );
        let index = sent_index(&dir.0);
        assert_eq!(index.len(), 1);
        assert_eq!(index[0].uid, LOCAL_UID_FLOOR);
        assert_eq!(index[0].message_id, message_id);
        assert_eq!(index[0].subject, "Lunch");
        assert_eq!(index[0].flags, vec!["\\Seen".to_string()]);
        assert_eq!(
            index[0].path,
            format!("mail/sent/2026/10/{LOCAL_UID_FLOOR}.eml")
        );
        let eml =
            std::fs::read(dir.0.join(ACCOUNT).join(&index[0].path)).unwrap();
        assert!(
            !String::from_utf8_lossy(&eml).contains("dee@example.com"),
            "Bcc leaked"
        );
        let state = std::fs::read_to_string(
            dir.0.join(ACCOUNT).join("mail/sent/state.json"),
        )
        .unwrap();
        let state = FolderState::from_json(&state).expect("a state file MAIL1 reads");
        assert_eq!(state.messages, 1);
        assert_eq!(state.display, "Sent");
        // A second mail gets the next local UID.
        send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1 + 60,
            &mut take_all(),
        );
        let uids: Vec<u32> = sent_index(&dir.0).iter().map(|e| e.uid).collect();
        assert_eq!(uids, vec![LOCAL_UID_FLOOR, LOCAL_UID_FLOOR + 1]);
    }

    #[test]
    fn a_temporary_failure_queues_the_mail_and_a_retry_sends_only_to_who_is_left() {
        let dir = TempDir::new("send");
        let mut mail = mail();
        mail.to.push("cy@example.com".to_string());
        let mut first = Fake::new(|address| {
            if address.ends_with("example.com") {
                RecipientStatus::Deferred {
                    reply: Some(Reply {
                        code: 451,
                        enhanced: Some("4.7.1".to_string()),
                        text: "4.7.1 greylisted, try again in 5 minutes".to_string(),
                    }),
                    reason: "mx.example.com: 451 4.7.1 greylisted".to_string(),
                }
            } else {
                RecipientStatus::Accepted {
                    server: "mx.example.net".to_string(),
                }
            }
        });
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1,
            &mut first,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(
            reason.contains("cy@example.com") && reason.contains("greylisted"),
            "{reason}"
        );
        let files = outbox_files(&dir.0);
        assert_eq!(files.len(), 2, "{files:?}");
        assert!(files[0].ends_with(".eml") && files[1].ends_with(".json"));
        let entries = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.state, OutboxState::Queued);
        assert_eq!(entry.attempts, 1);
        assert_eq!(entry.next_attempt, OCT_1 + 300);
        assert_eq!(entry.recipients[0].state, RecipientProgress::Sent);
        assert_eq!(entry.recipients[1].state, RecipientProgress::Pending);
        assert_eq!(entry.recipients[1].code, Some(451));
        assert!(sent_index(&dir.0).is_empty());

        // Not due yet: nothing happens.
        let mut second = take_all();
        assert!(retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            false,
            OCT_1 + 60,
            &mut second
        )
        .is_empty());
        assert!(second.calls.is_empty());
        // Due: only the one still pending is sent to, and the mail lands in Sent.
        let results = retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            false,
            OCT_1 + 300,
            &mut second,
        );
        assert_eq!(results.len(), 1);
        assert!(
            matches!(results[0].1, SendStatus::Sent { .. }),
            "{results:?}"
        );
        assert_eq!(
            second.calls,
            vec![(None, vec!["cy@example.com".to_string()])]
        );
        assert!(outbox_files(&dir.0).is_empty());
        assert_eq!(sent_index(&dir.0).len(), 1);
    }

    /// Mail written without an account waits in Local Folders' Outbox (`local/outbox/`), lists
    /// like a folder's mail, and goes into Local Folders' Sent Items once it is out.
    #[test]
    fn mail_without_an_account_waits_in_local_folders_and_is_filed_there() {
        let dir = TempDir::new("send-local");
        let root = dir.folder();
        let mut busy = Fake::new(|_| RecipientStatus::Deferred {
            reply: None,
            reason: "could not connect to 127.0.0.1 port 9".to_string(),
        });
        let status = send_mail_with(
            &root,
            account::LOCAL_ID,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut busy,
        );
        assert!(matches!(status, SendStatus::Queued { .. }), "{status:?}");
        let entries = outbox_entries(&root, account::LOCAL_ID);
        assert_eq!(entries.len(), 1);
        let index = outbox_index(&entries);
        assert_eq!(index.len(), 1);
        let line = &index[0];
        assert_eq!(line.uid, 1);
        assert_eq!(line.subject, "Lunch");
        assert_eq!(line.from, "ada@example.org");
        assert_eq!(line.to, "ben@example.net");
        assert_eq!(line.date, message::rfc3339_utc(OCT_1));
        assert_eq!(line.flags, vec![String::from("\\Seen")], "the Outbox has nothing unread");
        let local = MailStore::new(account::account_dir(&root, account::LOCAL_ID));
        assert!(
            local.get(&line.path).is_ok(),
            "{} is the message file in local/",
            line.path
        );
        // Send / Receive: out, into Local Folders' Sent Items.
        let mut take = take_all();
        let results = retry_outbox_with(
            &root,
            account::LOCAL_ID,
            &SendSettings::default(),
            true,
            OCT_1 + 60,
            &mut take,
        );
        assert!(matches!(results[0].1, SendStatus::Sent { .. }), "{results:?}");
        assert!(outbox_entries(&root, account::LOCAL_ID).is_empty());
        let sent = std::fs::read_to_string(
            dir.0.join(account::LOCAL_ID).join("mail/sent/index.jsonl"),
        )
        .unwrap_or_default();
        assert_eq!(store::index_from_jsonl(&sent).len(), 1, "{sent}");
    }

    #[test]
    fn a_5xx_in_direct_mode_fails_and_puts_the_domain_into_the_policy_list() {
        let dir = TempDir::new("send");
        let mut fake = Fake::new(|_| RecipientStatus::Rejected {
            reply: Reply {
                code: 550,
                enhanced: Some("5.7.26".to_string()),
                text: "5.7.26 Unauthenticated email is not accepted from this domain".to_string(),
            },
            server: "mx.example.net".to_string(),
        });
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut fake,
        );
        let Some(reason) = status.failure() else {
            panic!("{status:?}");
        };
        assert!(
            reason.contains("ben@example.net") && reason.contains("5.7.26"),
            "{reason}"
        );
        let policy = PolicyList::load(&account::account_dir(&dir.folder(), ACCOUNT));
        assert_eq!(policy.route_for("example.net"), DomainRoute::Relay);
        // Nobody got it: it stays in the outbox, failed, for the user to fix or delete.
        let entries = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].state, OutboxState::Failed);
        assert!(sent_index(&dir.0).is_empty());
        // A failed entry is not retried.
        let mut again = take_all();
        assert!(retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            true,
            OCT_1 + 9999,
            &mut again
        )
        .is_empty());
        assert!(again.calls.is_empty());
    }

    #[test]
    fn a_mail_some_got_is_filed_in_sent_and_reported_as_failed_for_the_rest() {
        let dir = TempDir::new("send");
        let mut mail = mail();
        mail.to.push("nobody@example.net".to_string());
        let mut fake = Fake::new(|address| {
            if address.starts_with("nobody") {
                RecipientStatus::Rejected {
                    reply: Reply {
                        code: 550,
                        enhanced: Some("5.1.1".to_string()),
                        text: "5.1.1 no such user".to_string(),
                    },
                    server: "mx.example.net".to_string(),
                }
            } else {
                RecipientStatus::Accepted {
                    server: "mx.example.net".to_string(),
                }
            }
        });
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1,
            &mut fake,
        );
        let Some(reason) = status.failure() else {
            panic!("{status:?}");
        };
        assert!(
            reason.contains("nobody@example.net") && reason.contains("other recipients got it"),
            "{reason}"
        );
        assert_eq!(sent_index(&dir.0).len(), 1);
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT)[0].state,
            OutboxState::Failed,
            "it stays for Send Again"
        );
        // "no such user" says nothing about the route.
        assert_eq!(
            PolicyList::load(&account::account_dir(&dir.folder(), ACCOUNT)).route_for("example.net"),
            DomainRoute::Direct
        );
    }

    #[test]
    fn a_domain_that_needs_a_relay_waits_in_direct_mode_unless_the_policy_is_ignored() {
        let dir = TempDir::new("send");
        let mut mail = mail();
        mail.to = vec!["someone@gmail.com".to_string()];
        let mut fake = take_all();
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1,
            &mut fake,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(
            reason.contains("gmail.com takes mail only from a trusted relay"),
            "{reason}"
        );
        assert!(fake.calls.is_empty(), "{:?}", fake.calls);
        // Nerd mode: try anyway.
        let nerd = SendSettings {
            ignore_policy: true,
            ..SendSettings::default()
        };
        let results = retry_outbox_with(&dir.folder(), ACCOUNT, &nerd, true, OCT_1 + 1, &mut fake);
        assert!(
            matches!(results[0].1, SendStatus::Sent { .. }),
            "{results:?}"
        );
        assert_eq!(fake.calls.len(), 1);
    }

    #[test]
    fn the_smtp_route_sends_everyone_through_one_server_and_learns_nothing() {
        let dir = TempDir::new("send");
        let mut mail = mail();
        mail.to.push("someone@gmail.com".to_string());
        let settings = SendSettings {
            route: SendRoute::Smtp {
                host: "127.0.0.1".to_string(),
                port: 2525,
            },
            ..SendSettings::default()
        };
        let mut fake = Fake::new(|address| {
            if address.starts_with("ben") {
                RecipientStatus::Rejected {
                    reply: Reply {
                        code: 554,
                        enhanced: Some("5.7.1".to_string()),
                        text: "5.7.1 relay denied".to_string(),
                    },
                    server: "127.0.0.1".to_string(),
                }
            } else {
                RecipientStatus::Accepted {
                    server: "127.0.0.1".to_string(),
                }
            }
        });
        let status = send_mail_with(&dir.folder(), ACCOUNT, &settings, &mail, OCT_1, &mut fake);
        assert!(status.failure().is_some(), "{status:?}");
        assert_eq!(
            fake.calls,
            vec![(
                Some(("127.0.0.1".to_string(), 2525)),
                vec![
                    "ben@example.net".to_string(),
                    "someone@gmail.com".to_string()
                ]
            )]
        );
        // The relay's 5xx says nothing about example.net.
        assert_eq!(
            PolicyList::load(&account::account_dir(&dir.folder(), ACCOUNT)).route_for("example.net"),
            DomainRoute::Direct
        );
    }

    #[test]
    fn a_mail_still_queued_after_five_days_is_given_up() {
        let dir = TempDir::new("send");
        let mut fake = Fake::new(|_| RecipientStatus::Deferred {
            reply: None,
            reason: "could not connect to mx.example.net port 25".to_string(),
        });
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut fake,
        );
        assert!(matches!(status, SendStatus::Queued { .. }), "{status:?}");
        let results = retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            false,
            OCT_1 + GIVE_UP_AFTER_SECS,
            &mut fake,
        );
        let Some(reason) = results[0].1.failure() else {
            panic!("{results:?}");
        };
        assert!(reason.contains("given up after 5 days"), "{reason}");
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT)[0].state,
            OutboxState::Failed
        );
    }

    #[test]
    fn no_sender_or_no_recipient_fails_before_anything_is_written() {
        let dir = TempDir::new("send");
        let mut fake = take_all();
        let mut no_from = mail();
        no_from.from = String::new();
        assert!(matches!(
            send_mail_with(
                &dir.folder(),
                ACCOUNT,
                &SendSettings::default(),
                &no_from,
                OCT_1,
                &mut fake
            ),
            SendStatus::Failed { .. }
        ));
        let mut no_to = mail();
        no_to.to.clear();
        assert!(matches!(
            send_mail_with(
                &dir.folder(),
                ACCOUNT,
                &SendSettings::default(),
                &no_to,
                OCT_1,
                &mut fake
            ),
            SendStatus::Failed { .. }
        ));
        assert!(fake.calls.is_empty());
        assert!(outbox_files(&dir.0).is_empty());
    }

    #[test]
    fn the_backoff_doubles_from_five_minutes_to_four_hours() {
        assert_eq!(backoff_secs(1), 300);
        assert_eq!(backoff_secs(2), 600);
        assert_eq!(backoff_secs(3), 1200);
        assert_eq!(backoff_secs(7), 4 * 3600);
        assert_eq!(backoff_secs(40), 4 * 3600);
    }

    // ---- client-side DKIM and direct delivery ----

    /// Settings that sign as example.org, with the test key in memory (as the keyring hands it
    /// over) or without it (`None`: not read yet).
    fn signing(key: Option<&str>) -> SendSettings {
        SendSettings {
            dkim: Some(DkimSettings {
                domain: "example.org".to_string(),
                selector: "azmail202610".to_string(),
                key_file: None,
                public_key: String::new(),
            }),
            dkim_key: key.map(|k| Secret::new(k.to_string())),
            ..SendSettings::default()
        }
    }

    /// The bytes of the first mail in Sent.
    fn sent_bytes(root: &Path) -> Vec<u8> {
        let index = sent_index(root);
        std::fs::read(root.join(ACCOUNT).join(&index[0].path)).unwrap()
    }

    fn unreachable(_: &str) -> RecipientStatus {
        RecipientStatus::Deferred {
            reply: None,
            reason: "could not connect to mx.example.net port 25".to_string(),
        }
    }

    #[test]
    fn a_signed_mail_is_tried_directly_where_only_a_shipped_default_asks_for_a_relay() {
        let dir = TempDir::new("send");
        let mut mail = mail();
        mail.to = vec!["someone@gmail.com".to_string()];
        let mut fake = take_all();
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            &mail,
            OCT_1,
            &mut fake,
        );
        assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
        assert_eq!(
            fake.calls,
            vec![(None, vec!["someone@gmail.com".to_string()])]
        );
        // What went out is signed, and the Sent copy is what went out.
        let wire = String::from_utf8_lossy(&fake.messages[0]).into_owned();
        assert!(wire.starts_with("DKIM-Signature: v=1; a=rsa-sha256;"), "{wire}");
        assert!(wire.contains("s=azmail202610; d=example.org;"), "{wire}");
        assert_eq!(sent_bytes(&dir.0), fake.messages[0]);
        // The shipped defaults hold back unsigned mail only.
        let defaults = PolicyList::default();
        assert!(defaults.holds_back("gmail.com", false).is_some());
        assert!(defaults.holds_back("gmail.com", true).is_none());
        assert!(defaults.holds_back("example.org", false).is_none());
        // A domain that refused before still waits for a relay, signed or not.
        let account_dir = account::account_dir(&dir.folder(), ACCOUNT);
        let mut policy = PolicyList::load(&account_dir);
        assert!(policy.learn(
            "gmail.com",
            &reply(
                550,
                "5.7.25 [203.0.113.7] The IP address sending this message does not have a PTR \
                 record setup"
            ),
            OCT_1
        ));
        policy.save(&account_dir).unwrap();
        let mut again = take_all();
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            &mail,
            OCT_1 + 60,
            &mut again,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("PTR"), "{reason}");
        assert!(again.calls.is_empty(), "{:?}", again.calls);
    }

    #[test]
    fn the_outbox_keeps_the_mail_unsigned_until_the_key_is_there_and_then_signs_it() {
        let dir = TempDir::new("send");
        let mut fake = take_all();
        // DKIM is on, but the key has not come from the keyring yet.
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &signing(None),
            &mail(),
            OCT_1,
            &mut fake,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("AzMail/ada@example.org/dkim"), "{reason}");
        assert!(fake.calls.is_empty(), "nothing goes out unsigned");
        let entries = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(entries[0].attempts, 0, "waiting for the key is no attempt");
        assert_eq!(entries[0].next_attempt, OCT_1, "due as soon as the key is there");
        let eml = std::fs::read(
            dir.0
                .join(ACCOUNT)
                .join(OUTBOX_DIR)
                .join(format!("{}.eml", entries[0].id)),
        )
        .unwrap();
        assert!(eml.starts_with(b"Date: "), "the outbox keeps the unsigned message");
        // The next Send / Receive has the key: signed, sent, filed as it went out.
        let results = retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            false,
            OCT_1,
            &mut fake,
        );
        assert!(
            matches!(results[0].1, SendStatus::Sent { .. }),
            "{results:?}"
        );
        assert!(fake.messages[0].starts_with(b"DKIM-Signature: "));
        assert_eq!(sent_bytes(&dir.0), fake.messages[0]);
        // An account that does not sign sends the message as it is.
        let plain_dir = TempDir::new("send");
        let mut plain = take_all();
        send_mail_with(
            &plain_dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut plain,
        );
        assert!(plain.messages[0].starts_with(b"Date: "));
    }

    #[test]
    fn a_refusal_of_direct_mail_is_recorded_with_what_it_was_about() {
        let cases = [
            (
                550,
                "5.7.1 Service unavailable, Client host [203.0.113.7] blocked using Spamhaus. \
                 To request removal from this list see https://www.spamhaus.org/query/ip/203.0.113.7",
                RefusalCause::HomeAddress,
            ),
            (
                553,
                "5.7.1 [BL21] Connections not accepted from IP addresses on Spamhaus PBL",
                RefusalCause::HomeAddress,
            ),
            (
                554,
                "5.7.1 Dynamic IP addresses may not send mail directly",
                RefusalCause::HomeAddress,
            ),
            (
                550,
                "5.7.25 [203.0.113.7] The IP address sending this message does not have a PTR \
                 record setup",
                RefusalCause::NoReverseDns,
            ),
            (
                554,
                "5.7.1 Client host rejected: cannot find your reverse hostname, [203.0.113.7]",
                RefusalCause::NoReverseDns,
            ),
            (
                550,
                "5.7.26 This mail has been blocked because the sender is unauthenticated",
                RefusalCause::NotAuthenticated,
            ),
            (550, "5.7.1 SPF check failed", RefusalCause::NotAuthenticated),
            (554, "5.7.1 rejected", RefusalCause::Unknown),
        ];
        for (code, text, cause) in cases {
            assert_eq!(refusal_cause(&reply(code, text)), cause, "{text}");
        }
        // Direct delivery refused for the home address: failed, recorded with its cause and
        // explained in words.
        let dir = TempDir::new("send");
        let mut fake = Fake::new(|_| RecipientStatus::Rejected {
            reply: Reply {
                code: 550,
                enhanced: Some("5.7.1".to_string()),
                text: "5.7.1 Client host [203.0.113.7] blocked using Spamhaus PBL".to_string(),
            },
            server: "mx.example.net".to_string(),
        });
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            &mail(),
            OCT_1,
            &mut fake,
        );
        let Some(reason) = status.failure() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("home"), "{reason}");
        assert!(reason.contains("Spamhaus"), "{reason}");
        let policy = PolicyList::load(&account::account_dir(&dir.folder(), ACCOUNT));
        let entry = policy.entry_for("example.net").unwrap();
        assert_eq!(entry.cause, RefusalCause::HomeAddress);
        assert_eq!(entry.source, PolicySource::Learned);
        assert!(entry.reason.contains("relay"), "{}", entry.reason);
        assert!(entry.reason.contains("Spamhaus"), "{}", entry.reason);
        let json = std::fs::read_to_string(dir.0.join(ACCOUNT).join(POLICY_FILE)).unwrap();
        assert!(json.contains("\"cause\": \"home_address\""), "{json}");
    }

    #[test]
    fn when_no_exchanger_answers_the_port_25_probe_decides_and_the_connection_is_remembered() {
        let dir = TempDir::new("send");
        let mut fake = Fake::new(unreachable);
        fake.probe = Port25Probe::Blocked(String::from(
            "gmail-smtp-in.l.google.com:25: timed out",
        ));
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            &mail(),
            OCT_1,
            &mut fake,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("port 25"), "{reason}");
        assert_eq!(fake.probes, 1);
        let account_dir = account::account_dir(&dir.folder(), ACCOUNT);
        let policy = PolicyList::load(&account_dir);
        let check = policy.port25.clone().expect("the probe is recorded");
        assert!(!check.open);
        assert_eq!(check.checked, OCT_1);
        assert!(check.detail.contains("timed out"), "{}", check.detail);
        assert!(policy.port25_blocked(OCT_1 + 60));
        assert!(!policy.port25_blocked(OCT_1 + PORT25_RECHECK_SECS));
        // Within the hour another mail waits without knocking anywhere.
        let mut second = take_all();
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            &mail(),
            OCT_1 + 60,
            &mut second,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("port 25"), "{reason}");
        assert!(second.calls.is_empty());
        assert_eq!(second.probes, 0);
        // An hour later (another network?): probed again; open, so both mails go out.
        let mut later = take_all();
        later.probe = Port25Probe::Open;
        let results = retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            true,
            OCT_1 + PORT25_RECHECK_SECS,
            &mut later,
        );
        assert_eq!(later.probes, 1);
        assert_eq!(results.len(), 2);
        assert!(
            results
                .iter()
                .all(|(_, s)| matches!(s, SendStatus::Sent { .. })),
            "{results:?}"
        );
        assert!(PolicyList::load(&account_dir).port25.unwrap().open);
    }

    #[test]
    fn one_unreachable_exchanger_on_an_open_connection_is_only_a_temporary_failure() {
        let dir = TempDir::new("send");
        let mut fake = Fake::new(unreachable);
        fake.probe = Port25Probe::Open;
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut fake,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("could not connect to mx.example.net"), "{reason}");
        assert!(!reason.contains("blocks"), "{reason}");
        assert_eq!(fake.probes, 1);
        let policy = PolicyList::load(&account::account_dir(&dir.folder(), ACCOUNT));
        assert!(policy.port25.as_ref().is_some_and(|c| c.open));
        assert_eq!(policy.route_for("example.net"), DomainRoute::Direct);
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT)[0].next_attempt,
            OCT_1 + 300,
            "an ordinary backoff"
        );
        // Offline (the probe's DNS does not answer either): nothing is recorded.
        let offline_dir = TempDir::new("send");
        let mut offline = Fake::new(unreachable);
        offline.probe = Port25Probe::Unknown(String::from("no DNS"));
        send_mail_with(
            &offline_dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut offline,
        );
        assert!(PolicyList::load(&account::account_dir(&offline_dir.folder(), ACCOUNT))
            .port25
            .is_none());
        // A server that answers at all shows port 25 is open.
        let open_dir = TempDir::new("send");
        send_mail_with(
            &open_dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut take_all(),
        );
        assert!(PolicyList::load(&account::account_dir(&open_dir.folder(), ACCOUNT))
            .port25
            .is_some_and(|c| c.open));
    }

    // ---- submission: the account's own outgoing server, signed in (optional route) ----

    /// Saves the account file with `host:port` as its outgoing server, user name `ada`.
    fn submission_account(root: &DriveFolder, host: &str, port: u16, auth: account::AuthKind) {
        account::save(
            root,
            &account::Account {
                id: ACCOUNT.to_string(),
                email: ACCOUNT.to_string(),
                name: "Ada Lovelace".to_string(),
                username: "ada".to_string(),
                imap: account::Server {
                    host: "imap.example.org".to_string(),
                    port: 993,
                },
                smtp: account::Server {
                    host: host.to_string(),
                    port,
                },
                security: account::Security::Tls,
                auth,
                folder: None,
                azlin: None,
                protocol: account::Protocol::Imap,
            },
        )
        .unwrap();
    }

    /// Settings that submit through the account's server, with the sign-in secret in memory
    /// (as the keyring hands it over) or without it (`None`: not read yet).
    fn submission(secret: Option<&str>) -> SendSettings {
        SendSettings {
            route: SendRoute::Submission,
            sign_in: secret.map(|s| Secret::new(s.to_string())),
            ..SendSettings::default()
        }
    }

    #[test]
    fn submission_is_a_route_of_its_own_and_direct_stays_the_default() {
        assert_eq!(SendSettings::default().route, SendRoute::Direct);
        let settings = submission(Some("app-password-1234"));
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains("\"route\":{\"kind\":\"submission\"}"), "{json}");
        assert!(!json.contains("app-password-1234"), "the secret is never saved: {json}");
        assert_eq!(
            serde_json::from_str::<SendSettings>(&json).unwrap(),
            SendSettings {
                sign_in: None,
                ..settings.clone()
            }
        );
        let implicit = SendSettings {
            tls: TlsPolicy::Implicit,
            ..settings
        };
        let json = serde_json::to_string(&implicit).unwrap();
        assert!(json.contains("\"tls\":\"implicit\""), "{json}");
    }

    #[test]
    fn submission_signs_in_to_the_accounts_own_server_with_its_user_name_and_secret() {
        let dir = TempDir::new("send");
        submission_account(&dir.folder(), "smtp.example.org", 465, account::AuthKind::Password);
        let mut fake = take_all();
        let mut mail = mail();
        mail.cc = vec!["cy@example.com".to_string()];
        mail.bcc = vec!["dee@gmail.com".to_string()];
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &submission(Some("app-password-1234")),
            &mail,
            OCT_1,
            &mut fake,
        );
        assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
        // One submission for everyone, no MX delivery, no port-25 probe.
        assert!(fake.calls.is_empty(), "{:?}", fake.calls);
        assert_eq!(fake.probes, 0);
        assert_eq!(fake.submits.len(), 1);
        let (target, recipients) = &fake.submits[0];
        assert_eq!(target.host, "smtp.example.org");
        assert_eq!(target.port, 465);
        assert_eq!(target.security, SubmitSecurity::ImplicitTls);
        assert_eq!(target.username, "ada");
        assert_eq!(target.auth, account::AuthKind::Password);
        assert_eq!(target.secret.expose(), "app-password-1234");
        assert_eq!(target.helo, "example.org");
        assert_eq!(
            recipients,
            &vec![
                "ben@example.net".to_string(),
                "cy@example.com".to_string(),
                "dee@gmail.com".to_string()
            ]
        );
        // gmail.com's shipped "needs a relay" is about direct delivery: submission is one.
        assert_eq!(sent_bytes(&dir.0), fake.messages[0]);
        // A token account signs in with its token, the same way.
        let oauth_dir = TempDir::new("send");
        submission_account(&oauth_dir.folder(), "smtp.office365.com", 587, account::AuthKind::Xoauth2);
        let mut oauth = take_all();
        send_mail_with(
            &oauth_dir.folder(),
            ACCOUNT,
            &submission(Some("ya29.token")),
            &mail,
            OCT_1,
            &mut oauth,
        );
        let (target, _) = &oauth.submits[0];
        assert_eq!(target.security, SubmitSecurity::StartTls);
        assert_eq!(target.auth, account::AuthKind::Xoauth2);
        assert_eq!(target.secret.expose(), "ya29.token");
    }

    #[test]
    fn submission_without_the_password_in_memory_waits_and_is_no_attempt() {
        let dir = TempDir::new("send");
        submission_account(&dir.folder(), "smtp.example.org", 587, account::AuthKind::Password);
        let mut fake = take_all();
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &submission(None),
            &mail(),
            OCT_1,
            &mut fake,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("AzMail/ada@example.org/imap"), "{reason}");
        assert!(fake.submits.is_empty(), "no sign-in without a secret");
        let entries = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(entries[0].attempts, 0, "waiting for the password is no attempt");
        assert_eq!(entries[0].next_attempt, OCT_1, "due as soon as the password is there");
        // The next Send / Receive has the password: sent.
        let results = retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &submission(Some("app-password-1234")),
            false,
            OCT_1,
            &mut fake,
        );
        assert!(matches!(results[0].1, SendStatus::Sent { .. }), "{results:?}");
        // No account file: waits too, and says so.
        let lost = TempDir::new("send");
        let status = send_mail_with(
            &lost.folder(),
            ACCOUNT,
            &submission(Some("app-password-1234")),
            &mail(),
            OCT_1,
            &mut take_all(),
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("account.json"), "{reason}");
    }

    #[test]
    fn a_refused_sign_in_waits_for_the_user_and_an_unreachable_server_is_tried_again_later() {
        let dir = TempDir::new("send");
        submission_account(&dir.folder(), "smtp.example.org", 587, account::AuthKind::Password);
        let mut refused = take_all();
        refused.submit_failure = Some(SubmitFailure::Waits(String::from(
            "smtp.example.org refused the sign-in (535 5.7.8 Username and Password not accepted)",
        )));
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &submission(Some("wrong")),
            &mail(),
            OCT_1,
            &mut refused,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("535 5.7.8"), "{reason}");
        let entries = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(entries[0].attempts, 0, "a refused sign-in is no attempt");
        assert_eq!(entries[0].next_attempt, OCT_1, "due again once the password is new");
        // The server cannot be reached: an ordinary attempt with its backoff.
        let other = TempDir::new("send");
        submission_account(&other.folder(), "smtp.example.org", 587, account::AuthKind::Password);
        let mut down = take_all();
        down.submit_failure = Some(SubmitFailure::Unreachable(String::from(
            "could not connect to smtp.example.org port 587",
        )));
        let status = send_mail_with(
            &other.folder(),
            ACCOUNT,
            &submission(Some("app-password-1234")),
            &mail(),
            OCT_1,
            &mut down,
        );
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("could not connect to smtp.example.org"), "{reason}");
        let entries = outbox_entries(&other.folder(), ACCOUNT);
        assert_eq!(entries[0].attempts, 1);
        assert_eq!(entries[0].next_attempt, OCT_1 + 300, "an ordinary backoff");
    }

    #[test]
    fn the_submission_servers_answer_per_recipient_counts_and_teaches_the_policy_list_nothing() {
        let dir = TempDir::new("send");
        submission_account(&dir.folder(), "smtp.example.org", 587, account::AuthKind::Password);
        let mut fake = Fake::new(|address| {
            if address.starts_with("cy@") {
                RecipientStatus::Rejected {
                    reply: Reply {
                        code: 550,
                        enhanced: Some("5.7.1".to_string()),
                        text: "5.7.1 Client host [203.0.113.7] blocked using Spamhaus".to_string(),
                    },
                    server: "smtp.example.org".to_string(),
                }
            } else {
                RecipientStatus::Accepted {
                    server: "smtp.example.org".to_string(),
                }
            }
        });
        let mut mail = mail();
        mail.cc = vec!["cy@example.com".to_string()];
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &submission(Some("app-password-1234")),
            &mail,
            OCT_1,
            &mut fake,
        );
        let Some(reason) = status.failure() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("cy@example.com"), "{reason}");
        assert!(reason.contains("other recipients got it"), "{reason}");
        // The provider's server answered, not example.com's exchanger: nothing is learned.
        let policy = PolicyList::load(&account::account_dir(&dir.folder(), ACCOUNT));
        assert_eq!(policy.route_for("example.com"), DomainRoute::Direct);
        assert!(policy.port25.is_none());
    }

    #[test]
    fn submission_never_sends_a_password_unencrypted_to_another_computer() {
        let dir = TempDir::new("send");
        submission_account(&dir.folder(), "smtp.example.org", 587, account::AuthKind::Password);
        let mut fake = take_all();
        let plain = SendSettings {
            tls: TlsPolicy::Off,
            ..submission(Some("app-password-1234"))
        };
        let status = send_mail_with(&dir.folder(), ACCOUNT, &plain, &mail(), OCT_1, &mut fake);
        let SendStatus::Queued { reason } = status.clone() else {
            panic!("{status:?}");
        };
        assert!(reason.contains("encrypt"), "{reason}");
        assert!(fake.submits.is_empty(), "nothing went out");
        assert_eq!(outbox_entries(&dir.folder(), ACCOUNT)[0].attempts, 0);
        // To a test server on this computer it may.
        let local = TempDir::new("send");
        submission_account(&local.folder(), "127.0.0.1", 2525, account::AuthKind::Password);
        let mut fake = take_all();
        let status = send_mail_with(&local.folder(), ACCOUNT, &plain, &mail(), OCT_1, &mut fake);
        assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
        assert_eq!(fake.submits[0].0.security, SubmitSecurity::Plain);
    }

    // ---- the real client against a sink on this computer ----

    /// Every mail client of the tree connects by the one policy: the crash reporter's mail (azul-core's
    /// `MailTls`) and AzMail's sending (`TlsPolicy`, defined here so that the app does not compile
    /// azul-core) are the same three words in the same settings form.
    #[test]
    fn the_sending_policy_is_the_one_every_mail_client_connects_by() {
        use azul_core::tls::MailTls;
        for (ours, theirs) in [
            (TlsPolicy::Required, MailTls::Required),
            (TlsPolicy::Implicit, MailTls::Implicit),
            (TlsPolicy::Off, MailTls::Off),
        ] {
            assert_eq!(serde_json::to_string(&ours).unwrap(), serde_json::to_string(&theirs).unwrap());
            assert_eq!(ours.allows_plaintext(), theirs.allows_plaintext());
        }
        assert_eq!(
            serde_json::to_string(&TlsPolicy::default()).unwrap(),
            serde_json::to_string(&MailTls::default()).unwrap()
        );
        assert_eq!(serde_json::from_str::<MailTls>(r#""opportunistic""#).unwrap(), MailTls::Required);
        // a file written when STARTTLS was opportunistic by default asks for TLS now
        let old: SendSettings = serde_json::from_str(r#"{"tls": "opportunistic"}"#).unwrap();
        assert_eq!(old.tls, TlsPolicy::Required);
    }

    /// TLS is required by default: a server that offers no STARTTLS gets no mail in
    /// plaintext, the mail stays in the outbox. Only an account that opts out (`off`) sends
    /// without encryption.
    #[test]
    fn a_mail_is_never_sent_in_plaintext_to_a_server_without_starttls() {
        let dir = TempDir::new("send");
        let (port, rx) = crate::testutil::spawn_smtp_sink(crate::testutil::SinkScript::default());
        let settings = SendSettings {
            route: SendRoute::Smtp {
                host: "127.0.0.1".to_string(),
                port,
            },
            ..SendSettings::default()
        };
        let status = send_mail(&dir.folder(), ACCOUNT, &settings, &mail());
        assert!(!matches!(status, SendStatus::Sent { .. }), "{status:?}");
        if let Ok(session) = rx.recv_timeout(std::time::Duration::from_secs(30)) {
            assert!(
                !session.commands.iter().any(|c| c.starts_with("MAIL FROM")),
                "no mail went out in plaintext: {:?}",
                session.commands
            );
        }
    }

    #[test]
    fn send_mail_delivers_through_a_local_smtp_server_and_files_the_mail_in_sent() {
        let dir = TempDir::new("send");
        let (port, rx) = crate::testutil::spawn_smtp_sink(crate::testutil::SinkScript {
            ehlo: vec![String::from("8BITMIME")],
            ..crate::testutil::SinkScript::default()
        });
        let settings = SendSettings {
            route: SendRoute::Smtp {
                host: "127.0.0.1".to_string(),
                port,
            },
            tls: TlsPolicy::Off,
            ..SendSettings::default()
        };
        let mut mail = mail();
        mail.bcc = vec!["hidden@example.com".to_string()];
        mail.text_body = "line one\n.dotted\nline three".to_string();
        let status = send_mail(&dir.folder(), ACCOUNT, &settings, &mail);
        assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
        let session = rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("the sink saw a session");
        assert!(session
            .commands
            .iter()
            .any(|c| c == "MAIL FROM:<ada@example.org>"));
        assert!(session
            .commands
            .iter()
            .any(|c| c == "RCPT TO:<ben@example.net>"));
        assert!(session
            .commands
            .iter()
            .any(|c| c == "RCPT TO:<hidden@example.com>"));
        assert!(!session.message.contains("hidden@example.com"));
        assert!(
            session.message.contains("\r\n.dotted\r\n"),
            "{}",
            session.message
        );
        assert!(session.message.contains("MIME-Version: 1.0\r\n"));
        let index = sent_index(&dir.0);
        assert_eq!(index.len(), 1);
        let filed =
            std::fs::read(dir.0.join(ACCOUNT).join(&index[0].path)).unwrap();
        assert_eq!(String::from_utf8(filed).unwrap(), session.message);
    }

    // ---- a mail another program built (the Azlin Bridge's submission port) ----

    /// A mail program's message as it reaches the submission port: its own headers, no Bcc.
    fn prepared(recipients: &[&str]) -> PreparedMail {
        PreparedMail {
            from: "ada@example.org".to_string(),
            recipients: recipients.iter().map(|r| r.to_string()).collect(),
            bytes: b"From: Ada Lovelace <ada@example.org>\r\n\
                     To: ben@example.net\r\n\
                     Subject: From Apple Mail\r\n\
                     Message-ID: <m7@example.org>\r\n\
                     Date: Thu, 01 Oct 2026 08:30:00 +0000\r\n\
                     \r\n\
                     As it came.\r\n"
                .to_vec(),
        }
    }

    #[test]
    fn a_prepared_mail_goes_out_byte_for_byte_to_every_envelope_recipient_and_into_sent() {
        let dir = TempDir::new("send");
        let mut fake = take_all();
        let mail = prepared(&["ben@example.net", "Hidden <secret@example.com>", "BEN@example.net"]);
        let outcome = send_prepared_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1,
            &mut fake,
        );
        assert_eq!(
            outcome.status,
            SendStatus::Sent {
                message_id: "m7@example.org".to_string()
            }
        );
        assert_eq!((outcome.delivered, outcome.failed, outcome.pending), (2, 0, 0));
        // One attempt per domain, the duplicate folded, the bytes untouched (no DKIM here).
        assert_eq!(fake.calls.len(), 2);
        assert_eq!(fake.calls[0], (None, vec!["ben@example.net".to_string()]));
        assert_eq!(fake.calls[1], (None, vec!["secret@example.com".to_string()]));
        assert!(fake.messages.iter().all(|m| *m == mail.bytes));
        assert!(outbox_files(&dir.0).is_empty(), "{:?}", outbox_files(&dir.0));
        let index = sent_index(&dir.0);
        assert_eq!(index.len(), 1);
        assert_eq!(index[0].message_id, "m7@example.org");
        assert_eq!(index[0].subject, "From Apple Mail");
        assert_eq!(sent_bytes(&dir.0), mail.bytes);
    }

    #[test]
    fn a_prepared_mail_is_signed_for_each_attempt_like_azmails_own() {
        let dir = TempDir::new("send");
        let mut fake = take_all();
        let mail = prepared(&["ben@example.net"]);
        let outcome = send_prepared_with(
            &dir.folder(),
            ACCOUNT,
            &signing(Some(TEST_KEY)),
            &mail,
            OCT_1,
            &mut fake,
        );
        assert!(matches!(outcome.status, SendStatus::Sent { .. }), "{outcome:?}");
        assert!(fake.messages[0].starts_with(b"DKIM-Signature:"));
        assert!(fake.messages[0].ends_with(&mail.bytes));
        // Sent keeps the message as it went out: signed.
        assert_eq!(sent_bytes(&dir.0), fake.messages[0]);
    }

    #[test]
    fn a_prepared_mail_some_got_counts_them_and_one_nobody_took_is_refused() {
        fn refuse_ben(address: &str) -> RecipientStatus {
            if address.starts_with("ben") {
                RecipientStatus::Rejected {
                    reply: Reply {
                        code: 550,
                        enhanced: Some("5.1.1".to_string()),
                        text: "5.1.1 no such user".to_string(),
                    },
                    server: "mx.example.net".to_string(),
                }
            } else {
                RecipientStatus::Accepted {
                    server: "mx.example.com".to_string(),
                }
            }
        }
        let dir = TempDir::new("send");
        let mut fake = Fake::new(refuse_ben);
        let outcome = send_prepared_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &prepared(&["ben@example.net", "cy@example.com"]),
            OCT_1,
            &mut fake,
        );
        assert!(outcome.status.failure().is_some(), "{outcome:?}");
        assert_eq!((outcome.delivered, outcome.failed, outcome.pending), (1, 1, 0));
        assert_eq!(outcome.failures.len(), 1);
        assert_eq!(outcome.failures[0].address, "ben@example.net");
        assert_eq!(outcome.failures[0].code, Some(550));
        assert!(outcome.failures[0].reason.contains("5.1.1"), "{:?}", outcome.failures[0]);
        assert_eq!(sent_index(&dir.0).len(), 1, "cy got it: it is in Sent");

        let dir = TempDir::new("send");
        let mut fake = Fake::new(refuse_ben);
        let outcome = send_prepared_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &prepared(&["ben@example.net"]),
            OCT_1,
            &mut fake,
        );
        assert_eq!((outcome.delivered, outcome.failed, outcome.pending), (0, 1, 0));
        assert!(sent_index(&dir.0).is_empty());
    }

    #[test]
    fn a_prepared_mail_without_a_sender_or_a_recipient_writes_nothing() {
        let dir = TempDir::new("send");
        let mut fake = take_all();
        let mut mail = prepared(&[]);
        let outcome = send_prepared_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1,
            &mut fake,
        );
        assert!(outcome.status.failure().is_some(), "{outcome:?}");
        mail.recipients = vec!["ben@example.net".to_string()];
        mail.from = "nobody".to_string();
        let outcome = send_prepared_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail,
            OCT_1,
            &mut fake,
        );
        assert!(outcome.status.failure().is_some(), "{outcome:?}");
        assert!(fake.calls.is_empty());
        assert!(outbox_files(&dir.0).is_empty());
    }

    // ==== X-DELTA-SYNC4-19: a queued mail's file that cannot be read is not a file that is gone ====

    /// A mail waiting in the outbox: its one recipient did not answer.
    fn queued(dir: &TempDir) -> OutboxEntry {
        let mut busy = Fake::new(|_| RecipientStatus::Deferred {
            reply: None,
            reason: "could not connect".to_string(),
        });
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &mail(),
            OCT_1,
            &mut busy,
        );
        assert!(matches!(status, SendStatus::Queued { .. }), "{status:?}");
        outbox_entries(&dir.folder(), ACCOUNT).remove(0)
    }

    fn eml_of(dir: &TempDir, entry: &OutboxEntry) -> PathBuf {
        dir.0
            .join(ACCOUNT)
            .join(OUTBOX_DIR)
            .join(format!("{}.eml", entry.id))
    }

    /// Takes the permission to read the entry's message file away (a virus scanner that holds it, a
    /// failing disk): the read fails and is no "not found" - asserted; where that cannot be done the
    /// test fails ([`crate::testutil::make_unreadable`]). The file's bytes.
    fn make_unreadable(dir: &TempDir, entry: &OutboxEntry) -> Vec<u8> {
        let file = eml_of(dir, entry);
        let bytes = std::fs::read(&file).unwrap();
        crate::testutil::make_unreadable(&file);
        let outbox = MailStore::new(outbox_dir(&dir.folder(), ACCOUNT));
        let failure = outbox
            .get(&format!("{}.eml", entry.id))
            .expect_err("no permission to read it");
        assert_ne!(
            failure.kind(),
            std::io::ErrorKind::NotFound,
            "the premise of the test: {failure}"
        );
        bytes
    }

    fn retry_at(
        dir: &TempDir,
        force: bool,
        now: i64,
        fake: &mut Fake,
    ) -> Vec<(String, SendStatus)> {
        retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            force,
            now,
            fake,
        )
    }

    /// RED on the code before: the read error deleted the entry (`outbox_entries` was empty), so
    /// the mail was never sent and nothing said so.
    #[test]
    fn x_delta_sync4_19_an_unreadable_eml_keeps_its_entry_and_a_later_read_sends_it() {
        let dir = TempDir::new("send-unreadable");
        let entry = queued(&dir);
        let bytes = make_unreadable(&dir, &entry);
        let mut fake = take_all();
        let now = OCT_1 + 400;
        let results = retry_at(&dir, true, now, &mut fake);
        assert!(
            fake.calls.is_empty() && fake.messages.is_empty(),
            "nothing is sent from a file that was not read"
        );
        assert_eq!(results.len(), 1);
        let SendStatus::Queued { reason } = &results[0].1 else {
            panic!("{results:?}");
        };
        assert!(reason.contains("cannot be read"), "{reason}");
        let kept = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(kept.len(), 1, "the entry stays");
        assert_eq!(kept[0].state, OutboxState::Queued);
        assert_eq!(kept[0].attempts, 2, "the read counts as a try");
        assert_eq!(kept[0].next_attempt, now + backoff_secs(2));
        assert!(
            kept[0].recipients[0].reason.contains("cannot be read"),
            "{:?}",
            kept[0].recipients
        );
        // The file can be read again: the next try sends it.
        let file = eml_of(&dir, &entry);
        crate::testutil::make_readable(&file);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        let results = retry_at(&dir, false, kept[0].next_attempt, &mut fake);
        assert!(
            matches!(results[0].1, SendStatus::Sent { .. }),
            "{results:?}"
        );
        assert!(outbox_files(&dir.0).is_empty());
        assert_eq!(sent_index(&dir.0).len(), 1);
    }

    /// RED on the code before: the entry of a file that is gone was deleted without a word.
    #[test]
    fn x_delta_sync4_19_a_missing_eml_keeps_a_failed_entry_that_names_the_mail() {
        let dir = TempDir::new("send-missing");
        let entry = queued(&dir);
        std::fs::remove_file(eml_of(&dir, &entry)).unwrap();
        let mut fake = take_all();
        let results = retry_at(&dir, true, OCT_1 + 400, &mut fake);
        assert!(fake.calls.is_empty());
        assert_eq!(results.len(), 1, "the notice");
        let Some(reason) = results[0].1.failure() else {
            panic!("{results:?}");
        };
        assert!(
            reason.contains("Lunch")
                && reason.contains("ben@example.net")
                && reason.contains("gone"),
            "{reason}"
        );
        let kept = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(kept.len(), 1, "never removed in silence");
        assert_eq!(kept[0].state, OutboxState::Failed);
        assert_eq!(kept[0].recipients[0].state, RecipientProgress::Failed);
        assert!(
            kept[0].recipients[0].reason.contains("gone"),
            "{:?}",
            kept[0].recipients
        );
        // A failed entry is not tried again, and says nothing twice.
        assert!(retry_at(&dir, true, OCT_1 + 9999, &mut fake).is_empty());
    }

    #[test]
    fn x_delta_sync4_19_an_eml_that_stays_unreadable_is_given_up_after_five_days_and_says_so() {
        let dir = TempDir::new("send-giveup");
        let entry = queued(&dir);
        make_unreadable(&dir, &entry);
        let mut fake = take_all();
        let results = retry_at(&dir, true, OCT_1 + GIVE_UP_AFTER_SECS + 1, &mut fake);
        let Some(reason) = results[0].1.failure() else {
            panic!("{results:?}");
        };
        assert!(
            reason.contains("Lunch") && reason.contains("given up"),
            "{reason}"
        );
        let kept = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!((kept.len(), kept[0].state), (1, OutboxState::Failed));
        let said = &kept[0].recipients[0].reason;
        assert!(
            said.contains("given up after 5 days") && said.contains("cannot be read"),
            "{said}"
        );
        assert!(eml_of(&dir, &entry).exists(), "nothing was deleted");
        assert!(fake.calls.is_empty());
    }

    #[test]
    fn x_delta_sync4_19_the_backoff_of_an_unreadable_eml_grows_and_stops_at_four_hours() {
        let dir = TempDir::new("send-backoff");
        let entry = queued(&dir);
        make_unreadable(&dir, &entry);
        let mut fake = take_all();
        let mut waits = Vec::new();
        for n in 0..10 {
            let now = OCT_1 + 400 + n;
            let results = retry_at(&dir, true, now, &mut fake);
            assert!(
                matches!(results[0].1, SendStatus::Queued { .. }),
                "{results:?}"
            );
            let kept = outbox_entries(&dir.folder(), ACCOUNT).remove(0);
            assert_eq!(kept.attempts, 2 + u32::try_from(n).unwrap());
            waits.push(kept.next_attempt - now);
        }
        assert!(waits.windows(2).all(|pair| pair[0] <= pair[1]), "{waits:?}");
        assert_eq!(waits.last().copied(), Some(4 * 3600), "{waits:?}");
        assert!(waits.iter().all(|wait| *wait <= 4 * 3600), "{waits:?}");
    }

    // ==== X-DELTA-SYNC4-21: filing a message over an index that cannot be read ====

    /// RED on the code before: an index that could not be READ was an empty one - the next mail was
    /// numbered from the floor again, over the file of the first, and the index written back with its
    /// one line.
    #[test]
    fn x_delta_sync4_21_a_message_is_not_filed_when_the_folders_index_cannot_be_read() {
        let dir = TempDir::new("send-file-unreadable");
        let flags = [String::from("\\Seen")];
        let first = file_message(&dir.folder(), "sent", b"one", &flags, OCT_1).unwrap();
        let index = dir.0.join("mail/sent/index.jsonl");
        let before = std::fs::read(&index).unwrap();
        crate::testutil::make_unreadable(&index);
        let failed = file_message(&dir.folder(), "sent", b"two", &flags, OCT_1 + 1);
        crate::testutil::make_readable(&index);
        assert!(failed.is_err(), "{failed:?}");
        assert_eq!(
            std::fs::read(&index).unwrap(),
            before,
            "the index was not rewritten from nothing"
        );
        assert_eq!(
            MailStore::new(dir.folder()).get(&first.path).unwrap(),
            b"one",
            "the first message's file is whole"
        );
    }

    #[test]
    fn x_delta_sync4_21_a_message_is_not_filed_when_the_folders_state_cannot_be_read() {
        let dir = TempDir::new("send-file-state");
        let flags = [String::from("\\Seen")];
        file_message(&dir.folder(), "sent", b"one", &flags, OCT_1).unwrap();
        let state = dir.0.join("mail/sent/state.json");
        let before = std::fs::read(&state).unwrap();
        let index_before = std::fs::read(dir.0.join("mail/sent/index.jsonl")).unwrap();
        crate::testutil::make_unreadable(&state);
        let failed = file_message(&dir.folder(), "sent", b"two", &flags, OCT_1 + 1);
        crate::testutil::make_readable(&state);
        assert!(failed.is_err(), "{failed:?}");
        assert_eq!(
            std::fs::read(&state).unwrap(),
            before,
            "the state was not started anew"
        );
        assert_eq!(
            std::fs::read(dir.0.join("mail/sent/index.jsonl")).unwrap(),
            index_before,
            "nothing was written before the failed read"
        );
    }

    #[test]
    fn x_delta_sync4_19_a_file_is_gone_only_when_the_outbox_lists_the_entry_without_it() {
        let dir = TempDir::new("send-gone");
        let entry = queued(&dir);
        assert!(
            !file_is_gone(&dir.folder(), ACCOUNT, &entry.id),
            "the file is there"
        );
        std::fs::remove_file(eml_of(&dir, &entry)).unwrap();
        assert!(file_is_gone(&dir.folder(), ACCOUNT, &entry.id));
        assert!(
            !file_is_gone(&dir.folder(), ACCOUNT, "no-such-entry"),
            "an entry nobody listed verifies nothing"
        );
        std::fs::remove_dir_all(dir.0.join(ACCOUNT).join(OUTBOX_DIR)).unwrap();
        assert!(
            !file_is_gone(&dir.folder(), ACCOUNT, &entry.id),
            "a folder that does not list verifies nothing"
        );
    }

    // ==== X-DELTA-APPS3-4: the filing of a delivered mail ====

    /// The crash table of `finish` for a mail that was delivered, every row by stopping the process
    /// after a write (the kill) and running the retry. RED on the code before, row `EntryRemoved`
    /// being the first the old order cut: it deleted the message file FIRST and the entry second,
    /// so a kill between the two left a `.json` without its `.eml` - and the retry said that a mail
    /// that was in the recipient's inbox and in Sent "was not sent: its message file is gone".
    /// Every row: delivered once, never sent twice, no failed entry for a mail that went out, one
    /// copy in Sent, no entry left (an orphan message file is garbage, nothing more).
    #[test]
    fn x_delta_apps3_4_a_kill_after_any_write_of_the_filing_leaves_no_false_not_sent_and_no_second_delivery(
    ) {
        for step in [
            Step::Recorded,
            Step::Filed,
            Step::EntryRemoved,
            Step::FileRemoved,
        ] {
            let dir = TempDir::new("send-kill");
            queued(&dir);
            let mut fake = take_all();
            KILL_AFTER.with(|kill| kill.set(Some(step)));
            retry_at(&dir, true, OCT_1 + 400, &mut fake);
            KILL_AFTER.with(|kill| kill.set(None));
            assert_eq!(
                fake.messages.len(),
                1,
                "{step:?}: delivered once before the kill"
            );
            // The process starts again.
            let mut again = take_all();
            let results = retry_at(&dir, true, OCT_1 + 800, &mut again);
            assert!(
                again.calls.is_empty() && again.messages.is_empty(),
                "{step:?}: never sent twice"
            );
            assert!(
                results
                    .iter()
                    .all(|(_, status)| status.failure().is_none()),
                "{step:?}: no 'not sent' for a mail that went out: {results:?}"
            );
            assert_eq!(sent_index(&dir.0).len(), 1, "{step:?}: one copy in Sent");
            let left = outbox_entries(&dir.folder(), ACCOUNT);
            assert!(left.is_empty(), "{step:?}: no entry is left: {left:?}");
            let files = outbox_files(&dir.0);
            assert!(
                files.iter().all(|name| name.ends_with(".eml")),
                "{step:?}: {files:?}"
            );
        }
    }

    /// A delivered mail goes as it did: the entry and the file are gone, one copy in Sent.
    #[test]
    fn x_delta_apps3_4_a_delivered_mail_leaves_the_outbox_and_is_filed_once() {
        let dir = TempDir::new("send-delivered");
        queued(&dir);
        let mut fake = take_all();
        let results = retry_at(&dir, true, OCT_1 + 400, &mut fake);
        assert!(
            matches!(results[0].1, SendStatus::Sent { .. }),
            "{results:?}"
        );
        assert!(outbox_files(&dir.0).is_empty());
        assert_eq!(sent_index(&dir.0).len(), 1);
    }

    /// [`remove_failed_entry`] for the tests that do not test its lock. The lock is the process's and the
    /// tests of this file run side by side: another test's send or retry may hold it for a moment, and
    /// the call never waits for it (a lock that is taken is `WouldBlock` and nothing was done), so it is
    /// asked again until the lock is free.
    fn remove(dir: &TempDir, id: &str) -> std::io::Result<()> {
        remove_at(dir, id, OCT_1 + 1000)
    }

    /// [`remove`] at the clock `now`.
    pub(super) fn remove_at(dir: &TempDir, id: &str, now: i64) -> std::io::Result<()> {
        let started = std::time::Instant::now();
        loop {
            match remove_failed_entry(&dir.folder(), ACCOUNT, id, now) {
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        && started.elapsed() < std::time::Duration::from_secs(60) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                other => return other,
            }
        }
    }

    /// The Delete of the Outbox's row that says "Not sent": a failed entry whose message file is
    /// gone can be removed (nothing else did), a failed one with its file takes the file too, and a
    /// mail that is still being tried is refused and untouched.
    #[test]
    fn x_delta_apps3_4_a_failed_entry_can_be_removed_and_a_queued_one_cannot() {
        let dir = TempDir::new("send-remove");
        let entry = queued(&dir);
        let refused = remove(&dir, &entry.id).unwrap_err();
        assert_eq!(
            refused.kind(),
            std::io::ErrorKind::InvalidInput,
            "{refused}"
        );
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT).len(),
            1,
            "still queued"
        );
        // Its file is gone: the retry keeps a failed entry that names the mail.
        std::fs::remove_file(eml_of(&dir, &entry)).unwrap();
        let mut fake = take_all();
        retry_at(&dir, true, OCT_1 + 400, &mut fake);
        let kept = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!((kept.len(), kept[0].state), (1, OutboxState::Failed));
        remove(&dir, &entry.id).unwrap();
        assert!(outbox_entries(&dir.folder(), ACCOUNT).is_empty());
        assert!(outbox_files(&dir.0).is_empty());
        // One that is not there, and a name that is no entry's.
        let missing = remove(&dir, "nobody").unwrap_err();
        assert_eq!(missing.kind(), std::io::ErrorKind::NotFound);
        assert!(remove(&dir, "../x").is_err());
        // A failed entry whose file is there goes with it.
        let dir = TempDir::new("send-remove-both");
        let entry = queued(&dir);
        let mut refusing = Fake::new(|_| RecipientStatus::Rejected {
            reply: reply(550, "5.1.1 no such user"),
            server: String::from("mx.test"),
        });
        retry_at(&dir, true, OCT_1 + 400, &mut refusing);
        let kept = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!((kept.len(), kept[0].state), (1, OutboxState::Failed));
        assert!(eml_of(&dir, &entry).exists());
        remove(&dir, &entry.id).unwrap();
        assert!(outbox_files(&dir.0).is_empty());
    }

    // ==== X-DELTA-APPS4-8: each outcome is on disk before the next domain is tried ====

    /// Five recipients at five domains: direct delivery is one exchange for each domain.
    fn five_domains() -> OutgoingMail {
        let mut mail = mail();
        mail.to = [
            "a@one.test",
            "b@two.test",
            "c@three.test",
            "d@four.test",
            "e@five.test",
        ]
        .iter()
        .map(|address| address.to_string())
        .collect();
        mail
    }

    /// Every address a transport was asked to deliver to, in the order of its calls.
    fn asked_of(fake: &Fake) -> Vec<String> {
        fake.calls
            .iter()
            .flat_map(|(_, recipients)| recipients.iter().cloned())
            .collect()
    }

    /// RED on the code before: the outcomes lived in memory until `finish`, so a process that died
    /// inside the exchange with the k-th domain left the entry on disk as it was before the attempt -
    /// every recipient pending, no attempt counted - and the retry sent the mail to ALL five again: the
    /// domains that had taken it got it twice. Now each domain's outcome is written before the next
    /// domain is tried and the attempt before the first: the kill inside ANY of the five exchanges
    /// (the table: the first domain's, which no outcome precedes, to the last) is retried at the domain
    /// it died in and the ones after it, the ones before it are never asked again, and the mail
    /// ends delivered once to each of them, filed once in Sent, with no entry left.
    #[test]
    fn x_delta_apps4_8_a_kill_inside_the_exchange_with_any_domain_retries_that_domain_and_the_later_ones_only(
    ) {
        for dies_in in 1..=5_usize {
            let dir = TempDir::new("send-domains");
            let mut first = take_all();
            first.die_at_call = Some(dies_in);
            let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                send_mail_with(
                    &dir.folder(),
                    ACCOUNT,
                    &SendSettings::default(),
                    &five_domains(),
                    OCT_1,
                    &mut first,
                )
            }));
            assert!(died.is_err(), "the process died inside domain {dies_in}");
            let begun = asked_of(&first);
            assert_eq!(
                begun.len(),
                dies_in,
                "it began the domains up to the one it died in: {begun:?}"
            );
            // The entry on disk: the attempt counted, the domains before the one it died in recorded.
            let entries = outbox_entries(&dir.folder(), ACCOUNT);
            assert_eq!(entries.len(), 1, "domain {dies_in}");
            assert_eq!(
                entries[0].attempts, 1,
                "domain {dies_in}: the attempt was counted before anything was sent"
            );
            let recorded: Vec<String> = entries[0]
                .recipients
                .iter()
                .filter(|r| r.state == RecipientProgress::Sent)
                .map(|r| r.address.clone())
                .collect();
            assert_eq!(
                recorded,
                begun[..dies_in - 1].to_vec(),
                "domain {dies_in}: what the domains before it answered is on disk"
            );
            // The process starts again.
            let mut again = take_all();
            let results = retry_at(&dir, true, OCT_1 + 400, &mut again);
            assert!(
                matches!(results[0].1, SendStatus::Sent { .. }),
                "domain {dies_in}: {results:?}"
            );
            let retried = asked_of(&again);
            assert_eq!(
                retried.len(),
                5 - (dies_in - 1),
                "domain {dies_in}: only the domain it died in and the later ones: {retried:?}"
            );
            for address in &begun[..dies_in - 1] {
                assert!(
                    !retried.contains(address),
                    "domain {dies_in}: {address} took the mail before the kill and got it twice"
                );
            }
            assert!(
                retried.contains(&begun[dies_in - 1]),
                "domain {dies_in}: the domain it died in is tried again: it may not have taken the mail"
            );
            // The domains that took it before the kill saw ONE message, the others one or two.
            for address in &begun[..dies_in - 1] {
                let times = asked_of(&first)
                    .iter()
                    .chain(retried.iter())
                    .filter(|asked| *asked == address)
                    .count();
                assert_eq!(times, 1, "domain {dies_in}: {address}");
            }
            assert_eq!(
                sent_index(&dir.0).len(),
                1,
                "domain {dies_in}: one copy in Sent"
            );
            assert!(
                outbox_entries(&dir.folder(), ACCOUNT).is_empty(),
                "domain {dies_in}: no entry is left"
            );
        }
    }

    /// The same for the routes with ONE exchange for everyone (a submission server, a relay): the
    /// answer is written into the entry before anything else is done, so a kill right after it never
    /// has the mail sent again. RED on the code before: the answer lived in memory until `finish`.
    #[test]
    fn x_delta_apps4_8_a_kill_after_a_submission_or_a_relay_answered_never_sends_the_mail_again() {
        for route in ["submission", "relay"] {
            let dir = TempDir::new("send-answered");
            let settings = if route == "submission" {
                submission_account(
                    &dir.folder(),
                    "smtp.example.org",
                    587,
                    account::AuthKind::Password,
                );
                submission(Some("app-password-1234"))
            } else {
                SendSettings {
                    route: SendRoute::Smtp {
                        host: String::from("relay.example.org"),
                        port: 587,
                    },
                    ..SendSettings::default()
                }
            };
            let mut first = take_all();
            KILL_AFTER.with(|kill| kill.set(Some(Step::Answered)));
            let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                send_mail_with(
                    &dir.folder(),
                    ACCOUNT,
                    &settings,
                    &mail(),
                    OCT_1,
                    &mut first,
                )
            }));
            KILL_AFTER.with(|kill| kill.set(None));
            assert!(died.is_err(), "{route}: the process died after the answer");
            assert_eq!(first.messages.len(), 1, "{route}: handed over once");
            let entries = outbox_entries(&dir.folder(), ACCOUNT);
            assert_eq!(entries.len(), 1, "{route}");
            assert!(
                entries[0]
                    .recipients
                    .iter()
                    .all(|r| r.state == RecipientProgress::Sent),
                "{route}: the answer is on disk: {:?}",
                entries[0].recipients
            );
            // The process starts again: the entry has nothing pending, so nothing is sent.
            let mut again = take_all();
            let results = retry_outbox_with(
                &dir.folder(),
                ACCOUNT,
                &settings,
                true,
                OCT_1 + 400,
                &mut again,
            );
            assert!(
                again.calls.is_empty() && again.submits.is_empty() && again.messages.is_empty(),
                "{route}: never sent twice"
            );
            assert!(
                results
                    .iter()
                    .all(|(_, status)| matches!(status, SendStatus::Sent { .. })),
                "{route}: {results:?}"
            );
            assert_eq!(sent_index(&dir.0).len(), 1, "{route}: one copy in Sent");
            assert!(outbox_entries(&dir.folder(), ACCOUNT).is_empty(), "{route}");
        }
    }

    /// Takes the right to write into the Outbox's folder away (a full or a read-only disk, a virus
    /// scanner): reads still work. Fails loudly where that cannot be done (root, a volume that ignores
    /// it) - a test never passes without its failure. Returns what puts it back.
    #[cfg(unix)]
    fn make_outbox_read_only(root: &Path) -> impl FnOnce() {
        use std::os::unix::fs::PermissionsExt;
        let folder = root.join(ACCOUNT).join(OUTBOX_DIR);
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        let probe = folder.join("probe");
        assert!(
            std::fs::write(&probe, b"x").is_err(),
            "the premise of the test: the Outbox cannot be written (running as root?)"
        );
        move || {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    /// An entry that cannot be written is no place to record what an attempt does: a mail sent from it
    /// would be sent again by every retry. So the attempt waits BEFORE anything is sent, says why, and
    /// the mail goes out as soon as the Outbox can be written. RED on the code before: it was sent, and
    /// the entry still said "pending".
    #[cfg(unix)]
    #[test]
    fn x_delta_apps4_8_an_outbox_entry_that_cannot_be_written_starts_no_attempt() {
        let dir = TempDir::new("send-readonly");
        queued(&dir);
        let restore = make_outbox_read_only(&dir.0);
        let mut fake = take_all();
        let results = retry_at(&dir, true, OCT_1 + 400, &mut fake);
        assert!(
            fake.calls.is_empty() && fake.messages.is_empty(),
            "nothing is sent: {:?}",
            fake.calls
        );
        let SendStatus::Queued { reason } = &results[0].1 else {
            panic!("{results:?}");
        };
        assert!(reason.contains("cannot be written"), "{reason}");
        restore();
        let entry = outbox_entries(&dir.folder(), ACCOUNT).remove(0);
        assert_eq!(
            entry.attempts, 1,
            "the attempt that was not made is not counted: {entry:?}"
        );
        // The disk can be written again: the mail goes out.
        let mut again = take_all();
        let results = retry_at(&dir, true, OCT_1 + 800, &mut again);
        assert!(
            matches!(results[0].1, SendStatus::Sent { .. }),
            "{results:?}"
        );
        assert_eq!(again.calls.len(), 1);
    }

    /// A domain whose outcome cannot be written down is the last one tried: the domains after it wait
    /// for the next try, with the reason, instead of being sent a mail whose delivery to the ones before
    /// cannot be recorded. Here the disk turns read-only while the first domain is being tried.
    #[cfg(unix)]
    #[test]
    fn x_delta_apps4_8_a_domain_whose_outcome_cannot_be_written_is_the_last_one_tried() {
        let dir = TempDir::new("send-readonly-midway");
        // The folder exists before the attempt: an earlier mail made it.
        queued(&dir);
        let restore = std::rc::Rc::new(std::cell::RefCell::new(None));
        let mut fake = take_all();
        {
            let (dir_path, restore) = (dir.0.clone(), restore.clone());
            fake.on_call = Some(Box::new(move |call| {
                if call == 1 {
                    *restore.borrow_mut() = Some(make_outbox_read_only(&dir_path));
                }
            }));
        }
        let status = send_mail_with(
            &dir.folder(),
            ACCOUNT,
            &SendSettings::default(),
            &five_domains(),
            OCT_1 + 400,
            &mut fake,
        );
        let put_back = restore
            .borrow_mut()
            .take()
            .expect("the disk turned read-only");
        put_back();
        assert_eq!(
            fake.calls.len(),
            1,
            "no domain after the unwritten one is tried: {:?}",
            fake.calls
        );
        let SendStatus::Queued { reason } = &status else {
            panic!("{status:?}");
        };
        for waiting in ["b@two.test", "c@three.test", "d@four.test", "e@five.test"] {
            assert!(reason.contains(waiting), "{waiting} waits: {reason}");
        }
        assert!(reason.contains("cannot be written"), "{reason}");
    }

    // ==== X-DELTA-APPS4-6 + X-DELTA-APPS4-7: Delete in the Outbox waits for no lock and loses nothing ====

    /// A mail whose every recipient refused it: "Not sent", still in the Outbox with its file.
    fn failed(dir: &TempDir) -> OutboxEntry {
        let entry = queued(dir);
        let mut refusing = Fake::new(|_| RecipientStatus::Rejected {
            reply: reply(550, "5.1.1 no such user"),
            server: String::from("mx.test"),
        });
        retry_at(dir, true, OCT_1 + 400, &mut refusing);
        let kept = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!((kept.len(), kept[0].state), (1, OutboxState::Failed));
        entry
    }

    /// The keys of the holding area, under the account's folder (`removed/...`).
    fn held_keys(dir: &TempDir) -> Vec<String> {
        MailStore::new(account::account_dir(&dir.folder(), ACCOUNT)).keys(store::REMOVED_PREFIX)
    }

    /// RED on the code before: Delete on a row that says "Not sent" removed the entry and then the
    /// message file at once - the only copy of what the user wrote, gone with the key that moves every
    /// other mail to Deleted Items where it can be taken back. Now both are copied into
    /// `removed/outbox/<stamp>/` first (where the sweep of an Azlin account deletes them after 90 days)
    /// and the row goes from the Outbox; a mail whose file is already gone holds its entry alone.
    #[test]
    fn x_delta_apps4_7_a_deleted_outbox_mail_is_held_and_not_gone() {
        let dir = TempDir::new("send-remove-held");
        let entry = failed(&dir);
        let text = std::fs::read(eml_of(&dir, &entry)).unwrap();
        remove(&dir, &entry.id).unwrap();
        assert!(
            outbox_entries(&dir.folder(), ACCOUNT).is_empty(),
            "the row is gone"
        );
        assert!(
            outbox_files(&dir.0).is_empty(),
            "and the Outbox holds nothing of it"
        );
        let held = held_keys(&dir);
        assert_eq!(held.len(), 2, "{held:?}");
        assert!(
            held.iter().all(|key| key.starts_with("removed/outbox/20")),
            "dated by the moment of the Delete: {held:?}"
        );
        let place = MailStore::new(account::account_dir(&dir.folder(), ACCOUNT));
        let eml = held.iter().find(|key| key.ends_with(".eml")).unwrap();
        assert_eq!(place.get(eml).unwrap(), text, "the text, byte for byte");
        let json = held.iter().find(|key| key.ends_with(".json")).unwrap();
        let record: OutboxEntry = serde_json::from_slice(&place.get(json).unwrap()).unwrap();
        assert_eq!(
            (record.id.as_str(), record.state),
            (entry.id.as_str(), OutboxState::Failed)
        );
        // A mail whose message file is gone already: its entry alone is held.
        let dir = TempDir::new("send-remove-held-gone");
        let entry = queued(&dir);
        std::fs::remove_file(eml_of(&dir, &entry)).unwrap();
        retry_at(&dir, true, OCT_1 + 400, &mut take_all());
        remove(&dir, &entry.id).unwrap();
        let held = held_keys(&dir);
        assert_eq!(held.len(), 1, "{held:?}");
        assert!(held[0].ends_with(".json"), "{held:?}");
        assert!(outbox_entries(&dir.folder(), ACCOUNT).is_empty());
    }

    /// A message file that cannot be READ is no "no file": the text is not held, so nothing is removed.
    #[test]
    fn x_delta_apps4_7_a_message_file_that_cannot_be_read_is_not_removed_unheld() {
        let dir = TempDir::new("send-remove-unreadable");
        let entry = failed(&dir);
        let bytes = make_unreadable(&dir, &entry);
        let refused = remove(&dir, &entry.id).unwrap_err();
        assert_ne!(refused.kind(), std::io::ErrorKind::NotFound, "{refused}");
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT).len(),
            1,
            "the row stays"
        );
        assert!(held_keys(&dir).is_empty(), "nothing was held");
        crate::testutil::make_readable(&eml_of(&dir, &entry));
        assert_eq!(std::fs::read(eml_of(&dir, &entry)).unwrap(), bytes);
        remove(&dir, &entry.id).unwrap();
        assert_eq!(held_keys(&dir).len(), 2);
    }

    /// RED on the code before: `remove_failed_entry` took `OUTBOX_LOCK` with `lock()`, which Send/Receive
    /// holds across every SMTP session of a retry - 30 to 120 seconds for each exchanger that does not
    /// answer - and it runs in the window's click callback: the window did not repaint until the sends
    /// ended. Now it never waits: a lock that is taken is `WouldBlock`, at once, with nothing removed.
    #[test]
    fn x_delta_apps4_6_delete_in_the_outbox_does_not_wait_for_send_receive() {
        let dir = TempDir::new("send-remove-busy");
        let entry = failed(&dir);
        // Send/Receive is in the middle of a retry.
        let guard = lock_outbox();
        let (root, id) = (dir.folder(), entry.id.clone());
        let (sender, receiver) = std::sync::mpsc::channel();
        let delete = std::thread::spawn(move || {
            let _ = sender.send(remove_failed_entry(&root, ACCOUNT, &id, OCT_1 + 1000));
        });
        let answered = receiver.recv_timeout(std::time::Duration::from_secs(5));
        // Released before anything is judged, so that a Delete that does wait can end.
        drop(guard);
        delete.join().unwrap();
        let result = answered.expect("it answered at once and did not wait for Send/Receive");
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT).len(),
            1,
            "nothing was removed"
        );
        assert!(held_keys(&dir).is_empty());
        // Send/Receive is done: the same Delete goes through.
        remove(&dir, &entry.id).unwrap();
        assert!(outbox_entries(&dir.folder(), ACCOUNT).is_empty());
    }

    // ==== X-DELTA-APPS5-2: the hold of a Delete is dated by the account's record of the time ====

    const DAY: i64 = 86_400;

    /// The account's folder of mail records a Send/Receive that ended at `at`: the `synced_at` of its Inbox's
    /// state, as the sync writes it - the floor the clock of a Delete is set against.
    fn synced_at(dir: &TempDir, at: i64) {
        put_state(dir, &message::rfc3339_utc(at));
    }

    /// The Inbox's state file of the account, with `synced_at` as given.
    fn put_state(dir: &TempDir, synced_at: &str) {
        let mut state = FolderState::create("INBOX", "Inbox", 1);
        state.synced_at = String::from(synced_at);
        MailStore::new(account::account_dir(&dir.folder(), ACCOUNT))
            .put(&store::state_key("inbox"), state.to_json().as_bytes())
            .unwrap();
    }

    /// RED on the code before: Delete dated its hold by the raw clock (`now_secs()`), so a computer whose
    /// clock was behind (a reset RTC, a virtual machine resumed before the time sync) held the only copy of
    /// the letter under a stamp that the next Send/Receive with a right clock swept - and a clock far ahead
    /// dated it years ahead. The pull of an Azlin account was set against the account's last Send/Receive
    /// (X-DELTA-APPS4-3); Delete was the second writer of `removed/` and was not. Now a clock a year back, a
    /// clock ten years ahead and a clock that is not set remove NOTHING - the row, its file and the Outbox
    /// stay - and say why in the words of the pull.
    #[test]
    fn x_delta_apps5_2_delete_on_a_clock_a_year_back_or_ten_years_ahead_removes_nothing() {
        let dir = TempDir::new("send-remove-clock");
        let entry = failed(&dir);
        synced_at(&dir, OCT_1 + 3600);
        for (what, now, said) in [
            (
                "a year back",
                OCT_1 - 365 * DAY,
                "more than a day before the last Send/Receive (2026-10-01T09:30:00Z)",
            ),
            (
                "ten years ahead",
                OCT_1 + 10 * 366 * DAY,
                "more than a year after the last Send/Receive (2026-10-01T09:30:00Z)",
            ),
            ("not set", 0, "the clock of this computer is not set"),
        ] {
            let refused = remove_at(&dir, &entry.id, now).unwrap_err();
            assert!(
                refused.to_string().contains(said)
                    && refused
                        .to_string()
                        .ends_with(": nothing is removed from the Outbox"),
                "{what}: {refused}"
            );
            assert_eq!(
                outbox_entries(&dir.folder(), ACCOUNT).len(),
                1,
                "{what}: the row stays"
            );
            assert!(eml_of(&dir, &entry).exists(), "{what}: and its file");
            assert!(held_keys(&dir).is_empty(), "{what}: nothing is held");
        }
    }

    /// The same one rule as the pull's: a clock a few hours behind dates the hold at the last Send/Receive
    /// (never before it), a right clock dates it now, and both files are held under that stamp.
    #[test]
    fn x_delta_apps5_2_delete_is_dated_like_the_pull_at_the_later_of_the_clock_and_the_last_send_receive(
    ) {
        let floor = OCT_1 + 3600;
        for (what, now, dated) in [
            ("a few hours behind", floor - 3 * 3600, floor),
            ("exactly a day behind", floor - DAY, floor),
            ("a right clock", floor + 2 * DAY, floor + 2 * DAY),
            ("a month ahead", floor + 30 * DAY, floor + 30 * DAY),
        ] {
            let dir = TempDir::new("send-remove-dated");
            let entry = failed(&dir);
            synced_at(&dir, floor);
            remove_at(&dir, &entry.id, now).unwrap();
            let held = held_keys(&dir);
            assert_eq!(held.len(), 2, "{what}: {held:?}");
            let stamp = azul_storage::time::amz_date(u64::try_from(dated).unwrap());
            assert!(
                held.iter()
                    .all(|key| key.starts_with(&format!("removed/outbox/{stamp}/"))),
                "{what}: dated {stamp}: {held:?}"
            );
            assert!(outbox_entries(&dir.folder(), ACCOUNT).is_empty(), "{what}");
        }
    }

    /// K19 for the Delete (the clock's floor is a read, and a read that failed is no "never synced"): a state
    /// file that is there and says nothing this AzMail reads, and a `synced_at` that is no date, remove
    /// nothing; the same Delete over a good state goes through, so it was the state that stopped it.
    #[test]
    fn x_delta_apps5_6_delete_removes_nothing_when_the_time_of_the_last_send_receive_cannot_be_read(
    ) {
        for what in ["a damaged state", "a stamp that is no date"] {
            let dir = TempDir::new("send-remove-floor-unreadable");
            let entry = failed(&dir);
            if what == "a damaged state" {
                MailStore::new(account::account_dir(&dir.folder(), ACCOUNT))
                    .put(&store::state_key("inbox"), b"{ this is not a state")
                    .unwrap();
            } else {
                put_state(&dir, "yesterday");
            }
            let refused = remove(&dir, &entry.id).unwrap_err();
            assert!(
                refused.to_string().starts_with(
                    "the time of the last Send/Receive cannot be read (mail/inbox/state.json "
                ) && refused
                    .to_string()
                    .ends_with(": nothing is removed from the Outbox"),
                "{what}: {refused}"
            );
            assert_eq!(outbox_entries(&dir.folder(), ACCOUNT).len(), 1, "{what}");
            assert!(held_keys(&dir).is_empty(), "{what}");
            synced_at(&dir, OCT_1);
            remove(&dir, &entry.id).unwrap();
            assert_eq!(held_keys(&dir).len(), 2, "{what}: the state was the fault");
        }
    }

    /// The hold is written BEFORE anything leaves the Outbox (the order is every step a crash cell): a hold that
    /// cannot be written - here a file is where the folder of the holding area should be - removes nothing; the row,
    /// its file and the Outbox stay, and the same Delete goes through once the fault is gone.
    #[test]
    fn x_delta_apps5_2_a_hold_that_cannot_be_written_removes_nothing_from_the_outbox() {
        let dir = TempDir::new("send-remove-unwritable");
        let entry = failed(&dir);
        let blocker = dir.0.join(ACCOUNT).join(store::REMOVED_PREFIX);
        std::fs::write(&blocker, b"a file where the holding area should be").unwrap();
        let refused = remove(&dir, &entry.id).unwrap_err();
        assert_ne!(refused.kind(), std::io::ErrorKind::WouldBlock, "{refused}");
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT).len(),
            1,
            "the row stays: {refused}"
        );
        assert!(eml_of(&dir, &entry).exists(), "and its file");
        std::fs::remove_file(&blocker).unwrap();
        remove(&dir, &entry.id).unwrap();
        assert_eq!(held_keys(&dir).len(), 2);
        assert!(outbox_entries(&dir.folder(), ACCOUNT).is_empty());
    }

    /// The kill between the hold's two writes (the cell of the order: the text first, the entry second): the copy of
    /// the text is held, the entry's copy cannot be written (a folder is where its file should be) - the process
    /// stops there: the row and its file are still in the Outbox, the text's copy is a harmless duplicate, and the
    /// Delete made again at the same moment goes through and holds both.
    #[test]
    fn x_delta_apps5_2_a_stop_between_the_two_copies_leaves_the_row_and_its_file_and_a_retry_goes_through(
    ) {
        let dir = TempDir::new("send-remove-between");
        let entry = failed(&dir);
        let place = format!(
            "removed/outbox/{}",
            azul_storage::time::amz_date(u64::try_from(OCT_1 + 1000).unwrap())
        );
        let obstacle = dir
            .0
            .join(ACCOUNT)
            .join(&place)
            .join(format!("{}.json", entry.id));
        std::fs::create_dir_all(&obstacle).unwrap();
        let refused = remove(&dir, &entry.id).unwrap_err();
        assert_ne!(refused.kind(), std::io::ErrorKind::WouldBlock, "{refused}");
        assert_eq!(
            outbox_entries(&dir.folder(), ACCOUNT).len(),
            1,
            "the row stays: {refused}"
        );
        assert!(eml_of(&dir, &entry).exists(), "and its file");
        let eml = format!("{place}/{}.eml", entry.id);
        assert!(
            held_keys(&dir).contains(&eml),
            "the text's copy was written first: {:?}",
            held_keys(&dir)
        );
        std::fs::remove_dir_all(&obstacle).unwrap();
        remove(&dir, &entry.id).unwrap();
        assert!(outbox_entries(&dir.folder(), ACCOUNT).is_empty());
        let held = held_keys(&dir);
        assert!(
            held.contains(&eml) && held.contains(&format!("{place}/{}.json", entry.id)),
            "{held:?}"
        );
    }

    // ==== X-DELTA-APPS3-7 and X-APPS2-1: a file that cannot be read is not the defaults ====

    fn account_file(dir: &TempDir, name: &str) -> PathBuf {
        let folder = dir.0.join(ACCOUNT);
        std::fs::create_dir_all(&folder).unwrap();
        folder.join(name)
    }

    /// RED on the code before: `PolicyList::load` took a policy file it could not understand for
    /// "none yet" and wrote the defaults over it, and a send that learned a refusal saved its list
    /// over it again - the domains the user set to relay and the learned port-25 state gone. Now
    /// the defaults serve in memory, marked, and the file is left as it was by the whole send.
    #[test]
    fn x_delta_apps3_7_a_policy_file_that_cannot_be_read_is_left_as_it_is_by_a_send_that_learns() {
        let another: &[u8] =
            br#"{"format": "someone.else", "version": 9, "domains": {"example.net": {"route": "direct"}}}"#;
        for (what, bytes) in [
            ("damaged", &b"{ not json"[..]),
            ("another program's", another),
        ] {
            let dir = TempDir::new("send-policy-unreadable");
            let file = account_file(&dir, POLICY_FILE);
            std::fs::write(&file, bytes).unwrap();
            let mut fake = Fake::new(|_| RecipientStatus::Rejected {
                reply: Reply {
                    code: 550,
                    enhanced: Some("5.7.1".to_string()),
                    text: "5.7.1 Client host [203.0.113.7] blocked using Spamhaus PBL".to_string(),
                },
                server: "mx.example.net".to_string(),
            });
            let status = send_mail_with(
                &dir.folder(),
                ACCOUNT,
                &signing(Some(TEST_KEY)),
                &mail(),
                OCT_1,
                &mut fake,
            );
            assert!(
                status.failure().is_some(),
                "{what}: {status:?}"
            );
            assert_eq!(
                std::fs::read(&file).unwrap(),
                bytes,
                "{what}: the file is as it was"
            );
            let account = account::account_dir(&dir.folder(), ACCOUNT);
            let loaded = PolicyList::load(&account);
            assert!(loaded.unreadable.is_some(), "{what}");
            assert_eq!(
                loaded.route_for("gmail.com"),
                DomainRoute::Relay,
                "{what}: the defaults serve"
            );
            assert!(
                loaded.save(&account).is_err(),
                "{what}: and are never written"
            );
            assert_eq!(std::fs::read(&file).unwrap(), bytes, "{what}");
        }
        // A file that is not there is the one case written with the defaults, once.
        let dir = TempDir::new("send-policy-absent");
        let account = account::account_dir(&dir.folder(), ACCOUNT);
        let list = PolicyList::load(&account);
        assert_eq!(
            (list.unreadable.as_ref(), list.format.as_str()),
            (None, POLICY_FORMAT)
        );
        let written = std::fs::read_to_string(dir.0.join(ACCOUNT).join(POLICY_FILE)).unwrap();
        assert!(written.contains(POLICY_FORMAT), "{written}");
    }

    /// RED on the code before: `SendSettings::load` read a sending file it could not read as the
    /// defaults - direct delivery, TLS required, no DKIM - so the account's mail left by a default
    /// route, or unsigned where the account signs. Now the mail waits (nothing is tried, no attempt
    /// is counted, it is due again at once) and says why, the file is not written over, and the
    /// repaired file sends it by the account's own route.
    #[test]
    fn x_apps2_1_a_send_with_a_sending_file_that_cannot_be_read_waits_and_says_why() {
        let dir = TempDir::new("send-settings-unreadable");
        let file = account_file(&dir, SETTINGS_FILE);
        std::fs::write(&file, b"{ not json").unwrap();
        let settings = SendSettings::load(&dir.folder(), ACCOUNT);
        assert!(settings.unreadable.is_some());
        let mut fake = take_all();
        let status = send_mail_with(&dir.folder(), ACCOUNT, &settings, &mail(), OCT_1, &mut fake);
        assert!(
            fake.calls.is_empty() && fake.messages.is_empty(),
            "nothing leaves by a default route: {:?}",
            fake.calls
        );
        let SendStatus::Queued { reason } = &status else {
            panic!("{status:?}");
        };
        assert!(
            reason.contains("sending settings cannot be read"),
            "{reason}"
        );
        let kept = outbox_entries(&dir.folder(), ACCOUNT);
        assert_eq!(kept.len(), 1, "it waits in the Outbox");
        assert_eq!((kept[0].attempts, kept[0].state), (0, OutboxState::Queued));
        // The settings are not written over by whoever saves them next.
        let refused = settings.save(&dir.folder(), ACCOUNT).unwrap_err();
        assert!(
            refused.to_string().contains("not written over"),
            "{refused}"
        );
        assert_eq!(std::fs::read(&file).unwrap(), b"{ not json");
        // The file is repaired: the same mail goes by the account's own route.
        let relay = SendSettings {
            route: SendRoute::Smtp {
                host: String::from("relay.example.net"),
                port: 587,
            },
            ..SendSettings::default()
        };
        std::fs::write(&file, serde_json::to_vec(&relay).unwrap()).unwrap();
        let settings = SendSettings::load(&dir.folder(), ACCOUNT);
        assert_eq!(settings.unreadable, None);
        let results = retry_outbox_with(
            &dir.folder(),
            ACCOUNT,
            &settings,
            true,
            OCT_1 + 60,
            &mut fake,
        );
        assert!(
            matches!(results[0].1, SendStatus::Sent { .. }),
            "{results:?}"
        );
        assert_eq!(
            fake.calls[0].0,
            Some((String::from("relay.example.net"), 587))
        );
    }

    /// Only a file that is not there is "the defaults": a read that failed for any other reason
    /// (a permission, a scanner holding the file) and a file of another version are unreadable.
    #[test]
    fn x_apps2_1_only_a_missing_settings_file_gives_the_defaults() {
        let absent = std::io::Error::new(std::io::ErrorKind::NotFound, "no such file");
        assert_eq!(
            SendSettings::from_read(Err(absent)),
            SendSettings::default()
        );
        for kind in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::Other,
        ] {
            let read = SendSettings::from_read(Err(std::io::Error::new(kind, "the read failed")));
            assert!(
                read.unreadable
                    .as_deref()
                    .is_some_and(|why| why.contains("the read failed")),
                "{kind:?}: {read:?}"
            );
        }
        let newer = SendSettings::from_read(Ok(br#"{"route": {"quantum": 1}}"#.to_vec()));
        assert!(newer.unreadable.is_some(), "{newer:?}");
        let good = SendSettings::from_read(Ok(br#"{"direct_port": 2525}"#.to_vec()));
        assert_eq!((good.unreadable, good.direct_port), (None, 2525));
        // An empty file is no settings file either.
        assert!(SendSettings::from_read(Ok(Vec::new())).unreadable.is_some());
    }
}

/// STARTTLS of a relay (and of direct delivery: the same configuration) trusts the roots the
/// host handed in: a server under a root outside them, or under a distrusted one the host
/// left out, is refused at the handshake; one under a trusted root is reached.
#[cfg(test)]
mod trust_roots_tests {
    use std::time::Duration;

    use azul_core::tls_testing::{pems, serve_tls_with, Protocol, TestCa};

    use super::{micromail_config, SendSettings, TlsPolicy};

    /// What the relay saw of one mail sent through it trusting `roots`.
    fn relay_saw(server: &TestCa, roots: Vec<String>) -> Result<String, String> {
        let (port, seen) = serve_tls_with(server.server_for_loopback(), Protocol::SmtpStartTls);
        let settings = SendSettings {
            tls: TlsPolicy::Required,
            trusted_roots: Some(roots),
            ..SendSettings::default()
        };
        let from = "ada@example.org";
        let config = micromail_config(&settings, from, Some(("127.0.0.1", port))).expect("config");
        let _ = micromail::Mailer::new(config).send_raw(
            from,
            &[String::from("ben@example.net")],
            b"Subject: x\r\n\r\nhi\r\n",
        );
        seen.recv_timeout(Duration::from_secs(30)).expect("the relay saw the attempt")
    }

    #[test]
    fn a_relay_outside_the_trusted_roots_is_refused_and_one_inside_reached() {
        let ours = TestCa::new("azul test root A");
        let forged = TestCa::new("azul test root B");
        assert!(relay_saw(&forged, vec![ours.cert_pem.clone()]).is_err());
        assert_eq!(relay_saw(&forged, vec![forged.cert_pem.clone()]).as_deref(), Ok("starttls"));
    }

    #[test]
    fn a_relay_under_a_root_the_set_leaves_out_is_refused_and_the_others_reached() {
        // The app's set without its distrusted root, as `TrustRoots::get_certificates_pem`
        // hands it over.
        let a = TestCa::new("azul test root A");
        let b = TestCa::new("azul test root B");
        let set = azul_core::tls::TrustRoots::pinned(pems(&[&a, &b])).with_distrusted(pems(&[&b]));
        let pems: Vec<String> = set
            .get_certificates_pem()
            .into_result()
            .expect("the set")
            .as_ref()
            .iter()
            .map(|pem| pem.as_str().to_string())
            .collect();
        assert!(relay_saw(&b, pems.clone()).is_err());
        assert_eq!(relay_saw(&a, pems).as_deref(), Ok("starttls"));
    }
}

#[cfg(test)]
#[path = "send_again_test.rs"]
mod send_again_test;

#[cfg(test)]
#[path = "send_relay_test.rs"]
mod send_relay_test;

#[cfg(test)]
#[path = "send_tls_memory_test.rs"]
mod send_tls_memory_test;
