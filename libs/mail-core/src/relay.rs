//! Relays for sending: the services a mail account can hand its outgoing mail to (Cloudflare's outgoing mail,
//! Resend, Amazon SES, Brevo, Postmark, Mailgun, SendGrid, Mailchimp Transactional), with the settings each needs.
//!
//! A relay is an SMTP server that takes mail with a login and sends it from addresses that are known to receivers.
//! A preset fills in the server, the port and how it is protected, says what the user name is (a fixed word for
//! most of them), and says what has to be pasted as the secret. Everything else is the person's: the sender's domain
//! must be verified at the service, and the service's limits (recipients, size, a day's mail) are the service's.
//!
//! The facts are those of the services' own pages as read on 2026-12-07 (`briefs/mail_selfhost_research_2026-12-07.md`,
//! part D); prices and limits change, so only what a connection needs is here.
//!
//! No azul types, no network.

use serde::{Deserialize, Serialize};

use crate::account::Server;

/// How the connection to the relay is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Protection {
    /// TLS from the first byte (port 465 and the like).
    Implicit,
    /// Encrypted by STARTTLS before the sign-in (port 587 and the like).
    StartTls,
}

/// What the user name of a preset is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Login {
    /// This word, for every user (`apikey`).
    Fixed(&'static str),
    /// What the user types (the service's SMTP login).
    Typed,
    /// The account's own address.
    Address,
    /// Not used by the service: any word does (Mailchimp Transactional takes the API key as the password).
    Ignored(&'static str),
}

/// A relay service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    /// The host, with `{region}` where the service has one for each region.
    pub host: &'static str,
    pub port: u16,
    pub protection: Protection,
    pub login: Login,
    /// What the user pastes as the password.
    pub secret: &'static str,
    /// Where the service's own help for SMTP is.
    pub docs: &'static str,
    /// Whether the host holds a `{region}` the user names (`eu-west-1`).
    pub regional: bool,
}

/// The presets, the services we know first.
pub const PRESETS: &[Preset] = &[
    Preset {
        id: "cloudflare",
        name: "Cloudflare Email Service",
        host: "smtp.mx.cloudflare.net",
        port: 465,
        protection: Protection::Implicit,
        login: Login::Fixed("api_token"),
        secret: "A Cloudflare API token with the permission Email Sending: Edit",
        docs: "https://developers.cloudflare.com/email-service/api/send-emails/smtp/",
        regional: false,
    },
    Preset {
        id: "resend",
        name: "Resend",
        host: "smtp.resend.com",
        port: 465,
        protection: Protection::Implicit,
        login: Login::Fixed("resend"),
        secret: "A Resend API key",
        docs: "https://resend.com/docs/send-with-smtp",
        regional: false,
    },
    Preset {
        id: "ses",
        name: "Amazon SES",
        host: "email-smtp.{region}.amazonaws.com",
        port: 587,
        protection: Protection::StartTls,
        login: Login::Typed,
        secret: "The SMTP password made for the SMTP user (not the IAM secret key itself)",
        docs: "https://docs.aws.amazon.com/ses/latest/dg/send-email-smtp.html",
        regional: true,
    },
    Preset {
        id: "brevo",
        name: "Brevo",
        host: "smtp-relay.brevo.com",
        port: 587,
        protection: Protection::StartTls,
        login: Login::Typed,
        secret: "A Brevo SMTP key (not an API key)",
        docs: "https://developers.brevo.com/docs/smtp-integration",
        regional: false,
    },
    Preset {
        id: "postmark",
        name: "Postmark",
        host: "smtp.postmarkapp.com",
        port: 587,
        protection: Protection::StartTls,
        login: Login::Typed,
        secret: "The server token (it is the user name and the password)",
        docs: "https://postmarkapp.com/developer/user-guide/send-email-with-smtp",
        regional: false,
    },
    Preset {
        id: "mailgun",
        name: "Mailgun",
        host: "smtp.mailgun.org",
        port: 465,
        protection: Protection::Implicit,
        login: Login::Typed,
        secret: "The SMTP password of the sending domain",
        docs: "https://documentation.mailgun.com/docs/mailgun/user-manual/sending-messages/send-smtp",
        regional: false,
    },
    Preset {
        id: "sendgrid",
        name: "SendGrid",
        host: "smtp.sendgrid.net",
        port: 465,
        protection: Protection::Implicit,
        login: Login::Fixed("apikey"),
        secret: "A SendGrid API key with the Mail Send permission",
        docs: "https://www.twilio.com/docs/sendgrid/for-developers/sending-email/integrating-with-the-smtp-api",
        regional: false,
    },
    Preset {
        id: "mandrill",
        name: "Mailchimp Transactional",
        host: "smtp.mandrillapp.com",
        port: 587,
        protection: Protection::StartTls,
        login: Login::Ignored("azlin"),
        secret: "An active Mailchimp Transactional API key",
        docs: "https://mailchimp.com/developer/transactional/docs/smtp-integration/",
        regional: false,
    },
];

/// The preset with this id.
pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// A relay as an account uses it: where to connect, how, and as whom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relay {
    pub server: Server,
    pub protection: Protection,
    pub username: String,
}

/// Why a preset cannot be filled in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelayError {
    /// The service has a host for each region and none was named.
    NoRegion,
    /// A region that is no region name (letters, digits and hyphens).
    BadRegion(String),
    /// The service wants the user's own login and none was typed.
    NoLogin,
}

impl std::fmt::Display for RelayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RelayError::NoRegion => write!(f, "Enter the region of the service (for example eu-west-1)."),
            RelayError::BadRegion(r) => write!(f, "{r:?} is no region name (letters, digits and hyphens)."),
            RelayError::NoLogin => write!(f, "Enter the SMTP login of the service."),
        }
    }
}

impl Preset {
    /// The relay this preset makes for the account `address`, with the `region` and the `login` the person typed
    /// when the preset needs them.
    ///
    /// # Errors
    ///
    /// A region or a login that is needed and not there.
    pub fn relay(&self, address: &str, region: &str, login: &str) -> Result<Relay, RelayError> {
        let host = if self.regional {
            let region = region.trim().to_ascii_lowercase();
            if region.is_empty() {
                return Err(RelayError::NoRegion);
            }
            if !region.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                return Err(RelayError::BadRegion(region));
            }
            self.host.replace("{region}", &region)
        } else {
            self.host.to_string()
        };
        let username = match self.login {
            Login::Fixed(word) | Login::Ignored(word) => word.to_string(),
            Login::Address => address.trim().to_string(),
            Login::Typed => {
                let login = login.trim();
                if login.is_empty() {
                    return Err(RelayError::NoLogin);
                }
                login.to_string()
            }
        };
        Ok(Relay {
            server: Server { host, port: self.port },
            protection: self.protection,
            username,
        })
    }
}

/// What a relay's answer means in plain words, for the answers the services give most: `None` for any other.
pub fn explain(reply_code: u16, enhanced: &str) -> Option<&'static str> {
    match (reply_code, enhanced) {
        (451, "4.7.1") => Some("The service's limit for today is reached: the mail is tried again later."),
        (535, _) => Some("The service refused the login: check the user name and the token or key."),
        (550, "5.7.1") => Some("The service does not take this sender or recipient: the sending domain may not be verified there, or the plan sends only to verified addresses."),
        _ => None,
    }
}

#[cfg(test)]
#[path = "relay_test.rs"]
mod relay_test;
