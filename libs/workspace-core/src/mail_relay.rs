//! Sending the mail of a domain through a relay (a "smarthost"), as an option.
//!
//! The default of every domain stays "send directly". A domain can choose "Send through a relay":
//! one of eight services, or the relay of the user's own organisation. The relay is the user's own
//! account at the service: the signup, the sending domain and the credentials are the user's own
//! steps. The app shows what to copy and where. It never signs up for anybody.
//!
//! What this module does:
//!
//! - [`RELAY_PRESETS`]: the host, the ports, the user name rule and the SPF include of each service,
//!   with the page every fact came from and whether it was read there ([`Fact`]).
//! - [`RelayEntry`] and [`RelaySettings`]: the choice per domain, with the caps of every field. The
//!   settings hold no secret.
//! - [`RelaySecret`]: the secret of one relay, in the key store as a versioned record.
//! - [`relay_plan`]: the plan for Stalwart. One `MtaRoute` of type `Relay` per domain, the `route`
//!   expression of the outbound strategy by `sender_domain`, and a TLS strategy that requires
//!   STARTTLS for the relay. The DKIM signing is not touched: the mail is signed by the server's
//!   own key before it goes to the relay.
//! - [`relay_checks`] and [`with_relay_spf`]: the SPF include of the relay as a row of the check
//!   list with a value to copy, and the reverse-name check marked "not needed" on this path.
//!
//! The words never say that nothing leaves the server on this path: the relay sees every outgoing
//! message in transit ([`PLAIN_TRUTH`]).
//!
//! Where the plan may differ from the real server: the fields of `MtaRoute` and `MtaTlsStrategy`
//! come from the reference pages of Stalwart (read 2026-12-09, in the brief, section 10.2). The JSON
//! of an upsert of a route and whether the `mx` variable holds the relay host are not on those
//! pages. The local-VM test applies this plan to a real Stalwart (ledger row WS-29d).

use std::net::IpAddr;

use azul_storage::keyring::KeyringStore;
use serde::{Deserialize, Serialize};

use crate::{
    checks::{Check, Fix, Level},
    dns::normalize_name,
    dns_records::{Expected, Role},
    limits::Limits,
    mail_settings::Security,
    record::{Header, Kind as RecordKind, SUITE_PLAIN},
    stalwart_plan::Secret,
    words::{Outcome, Words},
};

/// The layout of the settings and of the secret record.
pub const RELAY_FMT: u8 = 1;
/// The most characters of a user name at a relay.
pub const MAX_USER_CHARS: usize = 256;
/// The most characters of a secret at a relay (an API key or a password).
pub const MAX_SECRET_CHARS: usize = 512;
/// The most relays (one per domain).
pub const MAX_RELAYS: usize = 64;
/// The ports "My own relay" may use: 587 (STARTTLS), 465 (TLS from the first byte) and 2525
/// (STARTTLS). Port 25 is not offered: it is the port the hosting company blocks.
pub static OWN_PORTS: [u16; 3] = [587, 465, 2525];
/// The words that say what a relay is, shown above every relay choice. They never say that
/// nothing leaves the server.
pub const PLAIN_TRUTH: &str = "azworkspace-relay-plain-truth";

/// One fact about a service and where it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fact {
    /// What the fact is (`host`, `ports`, `login`, `spf`).
    pub what: &'static str,
    /// The page it came from (a search page when `verified` is false and the page was not read).
    pub url: &'static str,
    /// Read on the page itself on 2026-12-09. False: from memory or from a summary of a search.
    pub verified: bool,
}

/// A host a service has (a region, a data centre).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Host {
    /// A short stable id (`eu`, `us-east-1`).
    pub id: &'static str,
    /// What the list shows. A proper noun: it is not translated.
    pub label: &'static str,
    pub host: &'static str,
}

/// A port of a service and how the connection is protected there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortOffer {
    pub port: u16,
    pub security: Security,
}

/// How the user name is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UserIs {
    /// The service says what it is (`apikey`, `resend`).
    Fixed(&'static str),
    /// The user copies it from the service.
    Typed,
}

/// One relay service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RelayPreset {
    /// A short stable id, saved in the settings.
    pub id: &'static str,
    /// The name as the service writes it. A proper noun: it is not translated.
    pub name: &'static str,
    pub hosts: &'static [Host],
    pub ports: &'static [PortOffer],
    pub user: UserIs,
    /// What goes into the SPF record of the domain (`mailgun.org` in `include:mailgun.org`), if the
    /// service wants one at the domain itself.
    pub spf_include: Option<&'static str>,
    /// Where to find the credentials, in plain words (key of the resources).
    pub get_key: &'static str,
    /// The service's page for a new account. The user opens it: the signup is theirs.
    pub signup_url: &'static str,
    /// The service's page about its SMTP settings.
    pub docs_url: &'static str,
    /// Every fact above and the page it came from.
    pub facts: &'static [Fact],
}

impl RelayPreset {
    /// The facts nobody read on the page: the screen says so next to them.
    #[must_use]
    pub fn unverified(&self) -> Vec<&'static str> {
        self.facts.iter().filter(|f| !f.verified).map(|f| f.what).collect()
    }
}

const fn starttls(port: u16) -> PortOffer {
    PortOffer { port, security: Security::Starttls }
}

const fn tls(port: u16) -> PortOffer {
    PortOffer { port, security: Security::Tls }
}

const fn host(id: &'static str, label: &'static str, host: &'static str) -> Host {
    Host { id, label, host }
}

/// The regions of Amazon SES that have an SMTP endpoint (the list of the page of 2026-12-09).
static SES_HOSTS: [Host; 19] = [
    host("us-east-1", "US East (N. Virginia)", "email-smtp.us-east-1.amazonaws.com"),
    host("us-east-2", "US East (Ohio)", "email-smtp.us-east-2.amazonaws.com"),
    host("us-west-1", "US West (N. California)", "email-smtp.us-west-1.amazonaws.com"),
    host("us-west-2", "US West (Oregon)", "email-smtp.us-west-2.amazonaws.com"),
    host("ap-south-1", "Asia Pacific (Mumbai)", "email-smtp.ap-south-1.amazonaws.com"),
    host("ap-northeast-3", "Asia Pacific (Osaka)", "email-smtp.ap-northeast-3.amazonaws.com"),
    host("ap-northeast-2", "Asia Pacific (Seoul)", "email-smtp.ap-northeast-2.amazonaws.com"),
    host("ap-southeast-1", "Asia Pacific (Singapore)", "email-smtp.ap-southeast-1.amazonaws.com"),
    host("ap-southeast-2", "Asia Pacific (Sydney)", "email-smtp.ap-southeast-2.amazonaws.com"),
    host("ap-northeast-1", "Asia Pacific (Tokyo)", "email-smtp.ap-northeast-1.amazonaws.com"),
    host("ca-central-1", "Canada (Central)", "email-smtp.ca-central-1.amazonaws.com"),
    host("eu-central-1", "Europe (Frankfurt)", "email-smtp.eu-central-1.amazonaws.com"),
    host("eu-west-1", "Europe (Ireland)", "email-smtp.eu-west-1.amazonaws.com"),
    host("eu-west-2", "Europe (London)", "email-smtp.eu-west-2.amazonaws.com"),
    host("eu-west-3", "Europe (Paris)", "email-smtp.eu-west-3.amazonaws.com"),
    host("eu-north-1", "Europe (Stockholm)", "email-smtp.eu-north-1.amazonaws.com"),
    host("sa-east-1", "South America (Sao Paulo)", "email-smtp.sa-east-1.amazonaws.com"),
    host("us-gov-west-1", "AWS GovCloud (US-West)", "email-smtp.us-gov-west-1.amazonaws.com"),
    host("us-gov-east-1", "AWS GovCloud (US-East)", "email-smtp.us-gov-east-1.amazonaws.com"),
];

static MAILGUN_HOSTS: [Host; 2] = [host("us", "United States", "smtp.mailgun.org"), host("eu", "Europe", "smtp.eu.mailgun.org")];

/// The eight services, in the order the page shows them.
pub static RELAY_PRESETS: [RelayPreset; 8] = [
    RelayPreset {
        id: "ses",
        name: "Amazon SES",
        hosts: &SES_HOSTS,
        ports: &[starttls(587), tls(465), starttls(2587), tls(2465)],
        user: UserIs::Typed,
        spf_include: None,
        get_key: "azworkspace-relay-get-ses",
        signup_url: "https://aws.amazon.com/ses/",
        docs_url: "https://docs.aws.amazon.com/ses/latest/dg/smtp-credentials.html",
        facts: &[
            Fact { what: "regions", url: "https://docs.aws.amazon.com/ses/latest/dg/smtp-credentials.html", verified: true },
            Fact { what: "ports", url: "https://docs.aws.amazon.com/ses/latest/dg/smtp-credentials.html", verified: true },
            Fact { what: "login", url: "https://docs.aws.amazon.com/ses/latest/dg/smtp-credentials.html", verified: true },
            Fact { what: "host", url: "https://docs.aws.amazon.com/general/latest/gr/ses.html#ses_smtp_endpoints", verified: false },
            Fact { what: "spf", url: "https://docs.aws.amazon.com/ses/latest/dg/mail-from.html", verified: false },
        ],
    },
    RelayPreset {
        id: "mailgun",
        name: "Mailgun",
        hosts: &MAILGUN_HOSTS,
        ports: &[starttls(587), tls(465), starttls(2525)],
        user: UserIs::Typed,
        spf_include: Some("mailgun.org"),
        get_key: "azworkspace-relay-get-mailgun",
        signup_url: "https://www.mailgun.com/",
        docs_url: "https://documentation.mailgun.com/docs/mailgun/user-manual/sending-messages/send-smtp",
        facts: &[
            Fact { what: "host", url: "https://documentation.mailgun.com/docs/mailgun/user-manual/sending-messages/send-smtp", verified: true },
            Fact { what: "ports", url: "https://documentation.mailgun.com/docs/mailgun/user-manual/sending-messages/send-smtp", verified: true },
            Fact { what: "login", url: "https://documentation.mailgun.com/docs/mailgun/user-manual/sending-messages/send-smtp", verified: true },
            Fact { what: "spf", url: "https://documentation.mailgun.com/docs/mailgun/user-manual/domains/domains-verify", verified: true },
            Fact { what: "eu-host", url: "https://documentation.mailgun.com/docs/mailgun/user-manual/sending-messages/send-smtp", verified: false },
        ],
    },
    RelayPreset {
        id: "postmark",
        name: "Postmark",
        hosts: &[host("main", "Transactional", "smtp.postmarkapp.com")],
        ports: &[starttls(587), starttls(2525)],
        user: UserIs::Typed,
        spf_include: None,
        get_key: "azworkspace-relay-get-postmark",
        signup_url: "https://postmarkapp.com/",
        docs_url: "https://postmarkapp.com/developer/user-guide/send-email-with-smtp",
        facts: &[
            Fact { what: "host", url: "https://postmarkapp.com/developer/user-guide/send-email-with-smtp", verified: true },
            Fact { what: "ports", url: "https://postmarkapp.com/developer/user-guide/send-email-with-smtp", verified: true },
            Fact { what: "login", url: "https://postmarkapp.com/developer/user-guide/send-email-with-smtp", verified: true },
            Fact { what: "spf", url: "https://postmarkapp.com/support/article/how-do-i-set-up-spf-for-postmark", verified: true },
        ],
    },
    RelayPreset {
        id: "sendgrid",
        name: "SendGrid",
        hosts: &[host("main", "SendGrid", "smtp.sendgrid.net")],
        ports: &[starttls(587), tls(465), starttls(2525)],
        user: UserIs::Fixed("apikey"),
        spf_include: Some("sendgrid.net"),
        get_key: "azworkspace-relay-get-sendgrid",
        signup_url: "https://sendgrid.com/",
        docs_url: "https://www.twilio.com/docs/sendgrid/for-developers/sending-email/getting-started-smtp",
        facts: &[
            Fact { what: "host", url: "https://www.twilio.com/docs/sendgrid/for-developers/sending-email/getting-started-smtp", verified: true },
            Fact { what: "login", url: "https://www.twilio.com/docs/sendgrid/for-developers/sending-email/getting-started-smtp", verified: true },
            Fact { what: "spf", url: "https://www.twilio.com/docs/sendgrid/ui/account-and-settings/how-to-set-up-domain-authentication", verified: true },
            Fact { what: "port-587", url: "https://www.twilio.com/docs/sendgrid/for-developers/sending-email/getting-started-smtp", verified: true },
            Fact { what: "ports-465-2525", url: "https://www.twilio.com/docs/sendgrid/for-developers/sending-email/getting-started-smtp", verified: false },
        ],
    },
    RelayPreset {
        id: "brevo",
        name: "Brevo",
        hosts: &[host("main", "Brevo", "smtp-relay.brevo.com")],
        ports: &[starttls(587), tls(465), starttls(2525)],
        user: UserIs::Typed,
        spf_include: None,
        get_key: "azworkspace-relay-get-brevo",
        signup_url: "https://www.brevo.com/",
        docs_url: "https://developers.brevo.com/docs/smtp-integration",
        facts: &[
            Fact { what: "host", url: "https://developers.brevo.com/docs/smtp-integration", verified: true },
            Fact { what: "ports", url: "https://developers.brevo.com/docs/smtp-integration", verified: true },
            Fact { what: "login", url: "https://developers.brevo.com/docs/smtp-integration", verified: true },
            Fact { what: "spf", url: "https://help.brevo.com/hc/en-us/articles/12163873383186", verified: false },
        ],
    },
    RelayPreset {
        id: "mailjet",
        name: "Mailjet",
        hosts: &[host("main", "Mailjet", "in-v3.mailjet.com")],
        ports: &[starttls(587), tls(465), starttls(2525)],
        user: UserIs::Typed,
        spf_include: Some("spf.mailjet.com"),
        get_key: "azworkspace-relay-get-mailjet",
        signup_url: "https://www.mailjet.com/",
        docs_url: "https://dev.mailjet.com/smtp-relay/configuration/",
        facts: &[
            Fact { what: "host", url: "https://dev.mailjet.com/smtp-relay/configuration/", verified: true },
            Fact { what: "ports", url: "https://dev.mailjet.com/smtp-relay/configuration/", verified: true },
            Fact { what: "spf", url: "https://documentation.mailjet.com/hc/en-us/articles/360049641733", verified: true },
            Fact { what: "login", url: "https://dev.mailjet.com/smtp-relay/configuration/", verified: false },
        ],
    },
    RelayPreset {
        id: "smtp2go",
        name: "SMTP2GO",
        hosts: &[host("main", "SMTP2GO", "mail.smtp2go.com")],
        ports: &[starttls(2525), starttls(587), tls(465)],
        user: UserIs::Typed,
        spf_include: Some("spf.smtp2go.com"),
        get_key: "azworkspace-relay-get-smtp2go",
        signup_url: "https://www.smtp2go.com/",
        docs_url: "https://support.smtp2go.com/hc/en-gb/articles/223087627-SMTP-Settings",
        facts: &[
            Fact { what: "host", url: "https://support.smtp2go.com/hc/en-gb/articles/223087627-SMTP-Settings", verified: false },
            Fact { what: "ports", url: "https://support.smtp2go.com/hc/en-gb/articles/223087627-SMTP-Settings", verified: false },
            Fact { what: "login", url: "https://support.smtp2go.com/hc/en-gb/articles/223087627-SMTP-Settings", verified: false },
            Fact { what: "spf", url: "https://support.smtp2go.com/hc/en-gb/articles/223087627-SMTP-Settings", verified: false },
        ],
    },
    RelayPreset {
        id: "resend",
        name: "Resend",
        hosts: &[host("main", "Resend", "smtp.resend.com")],
        ports: &[starttls(587), tls(465), starttls(2587), tls(2465)],
        user: UserIs::Fixed("resend"),
        spf_include: None,
        get_key: "azworkspace-relay-get-resend",
        signup_url: "https://resend.com/",
        docs_url: "https://resend.com/docs/send-with-smtp",
        facts: &[
            Fact { what: "host", url: "https://resend.com/docs/send-with-smtp", verified: true },
            Fact { what: "ports", url: "https://resend.com/docs/send-with-smtp", verified: true },
            Fact { what: "login", url: "https://resend.com/docs/send-with-smtp", verified: true },
            Fact { what: "spf", url: "https://resend.com/docs/dashboard/domains/introduction", verified: false },
        ],
    },
];

/// The preset with this id.
#[must_use]
pub fn preset(id: &str) -> Option<&'static RelayPreset> {
    RELAY_PRESETS.iter().find(|p| p.id == id)
}

/// How a port protects the connection: the ports that start with TLS are the ones the services
/// list as TLS wrapper or SSL (465, 2465, 8465); every other port starts in the clear and the
/// server must upgrade it.
#[must_use]
pub fn security_of(port: u16) -> Security {
    if matches!(port, 465 | 2465 | 8465) {
        Security::Tls
    } else {
        Security::Starttls
    }
}

/// A host the relay may be: a domain name with a dot in it, or an address that is not this
/// computer, nothing, a multicast address or a link-local one.
fn valid_host(text: &str, limits: &Limits) -> Outcome<String> {
    let bad = || Words::new("azworkspace-relay-setup-invalid").arg("field", "host");
    let text = text.trim().trim_matches(['[', ']']);
    if text.is_empty() || text.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(bad());
    }
    if let Ok(ip) = text.parse::<IpAddr>() {
        let refused = ip.is_loopback() || ip.is_unspecified() || ip.is_multicast();
        let link_local = match ip {
            IpAddr::V4(v4) => v4.is_link_local(),
            IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
        return if refused || link_local { Err(bad()) } else { Ok(ip.to_string()) };
    }
    let name = normalize_name(text, limits).map_err(|_| bad())?;
    if name.contains('.') && !name.contains('_') {
        Ok(name)
    } else {
        Err(bad())
    }
}

/// Text that holds no control character and no line break.
fn plain(text: &str) -> bool {
    !text.chars().any(char::is_control)
}

/// The choice of one domain: through which relay its mail goes. No secret is in it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayEntry {
    /// The domain whose mail goes through the relay (the domain of the sender).
    pub domain: String,
    /// The id of the preset, or `None` for the user's own relay.
    pub preset: Option<String>,
    pub host: String,
    pub port: u16,
    /// How the connection is protected: it follows from the port.
    pub security: Security,
    pub username: String,
}

impl RelayEntry {
    /// The choice as the user made it. The words say which field is not fine.
    ///
    /// # Errors
    ///
    /// `azworkspace-relay-setup-invalid` with the field (`domain`, `host`, `port`, `username`):
    /// the host is not one of the preset's, the port is not one the service or "My own relay"
    /// offers, the user name is not the one the service fixes, or a value is too long or holds a
    /// control character.
    pub fn new(domain: &str, preset_id: Option<&str>, host: &str, port: u16, username: &str, limits: &Limits) -> Outcome<RelayEntry> {
        let invalid = |field: &str| Words::new("azworkspace-relay-setup-invalid").arg("field", field);
        let domain = normalize_name(domain, limits).map_err(|_| invalid("domain"))?;
        let username = username.trim();
        if username.chars().count() > MAX_USER_CHARS || !plain(username) {
            return Err(invalid("username"));
        }
        let (host, username) = match preset_id {
            Some(id) => {
                let preset = preset(id).ok_or_else(|| invalid("preset"))?;
                let chosen = host.trim().to_ascii_lowercase();
                let known = preset.hosts.iter().find(|h| h.host == chosen).ok_or_else(|| invalid("host"))?;
                if !preset.ports.iter().any(|p| p.port == port) {
                    return Err(invalid("port"));
                }
                let user = match preset.user {
                    UserIs::Fixed(fixed) => fixed.to_string(),
                    UserIs::Typed => username.to_string(),
                };
                (known.host.to_string(), user)
            }
            None => {
                if !OWN_PORTS.contains(&port) {
                    return Err(invalid("port"));
                }
                (valid_host(host, limits)?, username.to_string())
            }
        };
        if username.is_empty() {
            return Err(invalid("username"));
        }
        Ok(RelayEntry { domain, preset: preset_id.map(str::to_string), host, port, security: security_of(port), username })
    }

    /// The name of the route in Stalwart: `relay-` and the domain with its dots made hyphens.
    #[must_use]
    pub fn route_name(&self) -> String {
        format!("relay-{}", self.domain.replace(['.', '_'], "-"))
    }

    /// The service this entry uses, if it is one of the eight.
    #[must_use]
    pub fn preset(&self) -> Option<&'static RelayPreset> {
        self.preset.as_deref().and_then(preset)
    }
}

/// The relays of the workspace: at most one per domain. A domain not in the list sends directly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelaySettings {
    pub fmt_ver: u8,
    pub entries: Vec<RelayEntry>,
}

impl Default for RelaySettings {
    fn default() -> RelaySettings {
        RelaySettings { fmt_ver: RELAY_FMT, entries: Vec::new() }
    }
}

impl RelaySettings {
    /// The relay of `domain`, if it has one.
    #[must_use]
    pub fn for_domain(&self, domain: &str) -> Option<&RelayEntry> {
        let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        self.entries.iter().find(|e| e.domain == domain)
    }

    /// Sets the relay of the entry's domain, replacing the one it had.
    ///
    /// # Errors
    ///
    /// `azworkspace-relay-too-many` when the list is full.
    pub fn set(&mut self, entry: RelayEntry) -> Outcome<()> {
        if let Some(at) = self.entries.iter().position(|e| e.domain == entry.domain) {
            self.entries[at] = entry;
            return Ok(());
        }
        if self.entries.len() >= MAX_RELAYS {
            return Err(Words::new("azworkspace-relay-too-many").arg("max", MAX_RELAYS));
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Back to sending directly. Whether there was a relay.
    pub fn remove(&mut self, domain: &str) -> bool {
        let before = self.entries.len();
        let domain = domain.trim().trim_end_matches('.').to_ascii_lowercase();
        self.entries.retain(|e| e.domain != domain);
        self.entries.len() != before
    }

    /// The settings as text.
    #[must_use]
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// The settings from text, with every entry checked again as a new one is.
    ///
    /// # Errors
    ///
    /// `azworkspace-relay-settings-unreadable` for text that is not settings of this layout (a newer
    /// layout is refused, not guessed at) or an entry that does not pass the checks.
    pub fn from_json(text: &str, limits: &Limits) -> Outcome<RelaySettings> {
        let unreadable = || Words::new("azworkspace-relay-settings-unreadable");
        let read: RelaySettings = serde_json::from_str(text).map_err(|_| unreadable())?;
        if read.fmt_ver == 0 || read.fmt_ver > RELAY_FMT || read.entries.len() > MAX_RELAYS {
            return Err(unreadable());
        }
        let mut checked = RelaySettings::default();
        for e in &read.entries {
            let again = RelayEntry::new(&e.domain, e.preset.as_deref(), &e.host, e.port, &e.username, limits).map_err(|_| unreadable())?;
            if again != *e {
                return Err(unreadable());
            }
            checked.set(again)?;
        }
        Ok(checked)
    }
}

/// The secret of one relay as the key store keeps it. `Debug` hides it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelaySecret {
    pub header: Header,
    pub domain: String,
    secret: String,
}

impl std::fmt::Debug for RelaySecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelaySecret").field("domain", &self.domain).field("secret", &"***").finish()
    }
}

/// The name of the entry in the key store.
#[must_use]
pub fn secret_entry(domain: &str) -> String {
    format!("azworkspace.relay.{domain}")
}

impl RelaySecret {
    /// Keeps `secret` as the secret of the relay of `domain`.
    ///
    /// # Errors
    ///
    /// `azworkspace-relay-secret-invalid` for an empty secret, one that is too long or holds a
    /// control character; `azworkspace-relay-keyring` when the store does not take it.
    pub fn save(keyring: &dyn KeyringStore, domain: &str, secret: &Secret) -> Outcome<()> {
        let text = secret.expose();
        if text.trim().is_empty() || text.chars().count() > MAX_SECRET_CHARS || !plain(text) {
            return Err(Words::new("azworkspace-relay-secret-invalid"));
        }
        let record = RelaySecret { header: Header::plain(RecordKind::Token, RELAY_FMT), domain: domain.to_string(), secret: text.to_string() };
        let json = serde_json::to_string(&record).map_err(|_| Words::new("azworkspace-relay-keyring"))?;
        keyring.set(&secret_entry(domain), &json).map_err(|_| Words::new("azworkspace-relay-keyring"))
    }

    /// The secret of the relay of `domain`, or `None` when there is none.
    ///
    /// # Errors
    ///
    /// `azworkspace-relay-keyring` when the store cannot be read, `azworkspace-relay-secret-unreadable`
    /// when what it holds is not a record of this layout for this domain.
    pub fn load(keyring: &dyn KeyringStore, domain: &str) -> Outcome<Option<Secret>> {
        let Some(json) = keyring.get(&secret_entry(domain)).map_err(|_| Words::new("azworkspace-relay-keyring"))? else { return Ok(None) };
        let unreadable = || Words::new("azworkspace-relay-secret-unreadable");
        let record: RelaySecret = serde_json::from_str(&json).map_err(|_| unreadable())?;
        record.header.accepted(RecordKind::Token, RELAY_FMT, &[SUITE_PLAIN]).map_err(|_| unreadable())?;
        if record.domain != domain {
            return Err(unreadable());
        }
        Ok(Some(Secret::from_string(record.secret.clone())))
    }

    /// Takes the secret out of the key store.
    ///
    /// # Errors
    ///
    /// `azworkspace-relay-keyring` when the store does not remove it.
    pub fn forget(keyring: &dyn KeyringStore, domain: &str) -> Outcome<()> {
        keyring.delete(&secret_entry(domain)).map_err(|_| Words::new("azworkspace-relay-keyring"))
    }
}

/// One relay and its secret, for the plan.
pub struct RelayPair<'a> {
    pub entry: &'a RelayEntry,
    pub secret: &'a Secret,
}

/// The plan for Stalwart: the real text, and the same text with `***` where a secret is, for the
/// screen and for the log.
#[derive(Clone, PartialEq, Eq)]
pub struct RelayPlan {
    /// One JSON object per line: what `cli apply` takes. Holds the secrets.
    pub text: String,
    /// The same plan with the secrets hidden.
    pub shown: String,
}

impl std::fmt::Debug for RelayPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayPlan").field("lines", &self.shown.lines().count()).finish()
    }
}

/// The names of the two TLS strategies of a relay.
pub const TLS_STARTTLS: &str = "relay-tls";
pub const TLS_IMPLICIT: &str = "relay-implicit";

fn push(text: &mut String, value: &serde_json::Value) {
    text.push_str(&value.to_string());
    text.push('\n');
}

/// The plan that sends the mail of each domain in `pairs` through its relay, and everything else
/// directly. With no pair it puts the default route back: every domain sends directly again (the
/// routes stay in the server, unused).
#[must_use]
pub fn relay_plan(pairs: &[RelayPair<'_>]) -> RelayPlan {
    let build = |hide: bool| {
        let mut text = String::new();
        if !pairs.is_empty() {
            for (name, start_tls) in [(TLS_STARTTLS, "require"), (TLS_IMPLICIT, "optional")] {
                push(
                    &mut text,
                    &serde_json::json!({
                        "@type": "upsert", "object": "MtaTlsStrategy", "matchOn": ["name"],
                        "value": { name: { "name": name, "startTls": start_tls, "allowInvalidCerts": false } },
                    }),
                );
            }
        }
        for pair in pairs {
            let route = pair.entry.route_name();
            let secret = if hide { "***" } else { pair.secret.expose() };
            push(
                &mut text,
                &serde_json::json!({
                    "@type": "upsert", "object": "MtaRoute", "matchOn": ["name"],
                    "value": { route.clone(): {
                        "@type": "Relay", "name": route,
                        "description": format!("Azlin Workspace: the mail of {} through {}", pair.entry.domain, pair.entry.host),
                        "host": pair.entry.host, "port": pair.entry.port, "protocol": "smtp",
                        "implicitTls": pair.entry.security == Security::Tls,
                        "allowInvalidCerts": false,
                        "auth": { "@type": "Basic", "username": pair.entry.username, "secret": { "@type": "Value", "secret": secret } },
                    } },
                }),
            );
        }
        push(&mut text, &serde_json::json!({ "@type": "update", "object": "MtaOutboundStrategy", "value": strategy(pairs) }));
        text
    };
    RelayPlan { text: build(false), shown: build(true) }
}

/// The `route` and `tls` expressions of the outbound strategy. A domain is a name of letters,
/// digits, hyphens and underscores, so it cannot close the quote it sits in. The rules exclude one
/// another, so the order of the keys of the object does not matter.
fn strategy(pairs: &[RelayPair<'_>]) -> serde_json::Value {
    let mut route = serde_json::Map::new();
    route.insert("0".to_string(), serde_json::json!({ "if": "is_local_domain(rcpt_domain)", "then": "'local'" }));
    let mut tls = serde_json::Map::new();
    let mut not_relayed = String::from("retry_num > 0 && last_error == 'tls'");
    for (n, pair) in pairs.iter().enumerate() {
        let domain = &pair.entry.domain;
        route.insert(
            (n + 1).to_string(),
            serde_json::json!({ "if": format!("!is_local_domain(rcpt_domain) && sender_domain == '{domain}'"), "then": format!("'{}'", pair.entry.route_name()) }),
        );
        let strategy = if pair.entry.security == Security::Tls { TLS_IMPLICIT } else { TLS_STARTTLS };
        tls.insert(n.to_string(), serde_json::json!({ "if": format!("sender_domain == '{domain}'"), "then": format!("'{strategy}'") }));
        not_relayed.push_str(&format!(" && sender_domain != '{domain}'"));
    }
    // a failed TLS handshake is tried again without checking the certificate, except for a relay
    tls.insert(pairs.len().to_string(), serde_json::json!({ "if": not_relayed, "then": "'invalid-tls'" }));
    serde_json::json!({
        "route": { "match": route, "else": "'mx'" },
        "tls": { "match": tls, "else": "'default'" },
    })
}

/// The SPF value with the includes of the relays in it: `v=spf1 mx include:a include:b ~all`.
#[must_use]
pub fn spf_value(includes: &[&str]) -> String {
    let mut value = "v=spf1 mx".to_string();
    for include in includes {
        value.push_str(" include:");
        value.push_str(include);
    }
    value.push_str(" ~all");
    value
}

/// Puts the includes of the relays into the SPF row of `records`, so that the DNS flow writes and
/// checks the merged record. Nothing changes when there is no include.
pub fn with_relay_spf(records: &mut [Expected], includes: &[&str]) {
    if includes.is_empty() {
        return;
    }
    for record in records.iter_mut().filter(|r| r.role == Role::Spf) {
        record.value = spf_value(includes);
    }
}

/// What the check list says about a domain that sends through `entry`. `spf` is the SPF record
/// found at the domain, if one was read.
///
/// - The reverse-name check does not apply: the relay's own addresses send the mail.
/// - A service that wants an include at the domain gets a row that says whether the include is
///   there. The include is the value to copy; the row has the fix "put the records into DNS" only
///   when the include is missing.
/// - A service that wants none gets a row that says so, in place of a missing include.
#[must_use]
pub fn relay_checks(entry: &RelayEntry, spf: Option<&str>) -> Vec<Check> {
    let mut checks = vec![Check::new("reverse-dns", Level::Ok, Words::new("azworkspace-relay-check-rdns-not-needed").arg("host", &entry.host))];
    let name = entry.preset().map_or(entry.host.as_str(), |p| p.name);
    match entry.preset().and_then(|p| p.spf_include) {
        Some(include) => {
            let wanted = format!("include:{include}");
            let has = spf.is_some_and(|s| s.split_whitespace().any(|t| t.trim_start_matches(['+', '~', '-', '?']).eq_ignore_ascii_case(&wanted)));
            if has {
                checks.push(Check::new("relay-spf", Level::Ok, Words::new("azworkspace-relay-check-spf-ok").arg("name", name).arg("include", &wanted)));
            } else {
                checks.push(Check::new("relay-spf", Level::Warn, Words::new("azworkspace-relay-check-spf-missing").arg("name", name).arg("include", &wanted)).fixed_by(Fix::AddDnsRecords));
            }
        }
        None if entry.preset.is_some() => checks.push(Check::new("relay-spf", Level::Ok, Words::new("azworkspace-relay-check-spf-none").arg("name", name))),
        None => checks.push(Check::new("relay-spf", Level::Warn, Words::new("azworkspace-relay-check-spf-own").arg("name", name))),
    }
    checks
}

/// The include of `entry`'s service, for the Copy button (`include:mailgun.org`), if it has one.
#[must_use]
pub fn include_to_copy(entry: &RelayEntry) -> Option<String> {
    entry.preset().and_then(|p| p.spf_include).map(|i| format!("include:{i}"))
}

#[cfg(test)]
#[path = "mail_relay_test.rs"]
mod mail_relay_test;
