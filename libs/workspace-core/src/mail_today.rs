//! Who has the mail of a domain today. The MX record says where new mail goes, so a domain whose record names another server is one whose
//! people read their mail somewhere else: from the moment the record is replaced, nothing new arrives there. The window says so, and asks,
//! before it replaces it.

use crate::dns_records::{Expected, Role, State};

/// What the last look at the records of a domain says about its mail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MailToday {
    /// The records have no mail server in them: they leave the mail of the domain as it is.
    LeftAlone,
    /// It was not looked at yet, or DNS could not be asked.
    NotKnown,
    /// The domain has no mail server.
    Nobody,
    /// The mail server of the workspace.
    Ours,
    /// Another one.
    Elsewhere(MailHost),
}

/// The mail server of somebody else, as the MX record names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailHost(String);

/// The companies that many domains have their mail at, by the end of the name of their servers.
static COMPANIES: [(&str, &str); 24] = [
    ("google.com", "Google"),
    ("googlemail.com", "Google"),
    ("outlook.com", "Microsoft 365"),
    ("office365.us", "Microsoft 365"),
    ("icloud.com", "iCloud"),
    ("ionos.de", "IONOS"),
    ("ionos.com", "IONOS"),
    ("kundenserver.de", "IONOS"),
    ("1and1.com", "IONOS"),
    ("rzone.de", "STRATO"),
    ("strato.de", "STRATO"),
    ("kasserver.com", "ALL-INKL"),
    ("hosteurope.de", "Host Europe"),
    ("your-server.de", "Hetzner"),
    ("ovh.net", "OVHcloud"),
    ("gandi.net", "Gandi"),
    ("secureserver.net", "GoDaddy"),
    ("mailbox.org", "mailbox.org"),
    ("protonmail.ch", "Proton"),
    ("zoho.com", "Zoho"),
    ("zoho.eu", "Zoho"),
    ("messagingengine.com", "Fastmail"),
    ("hostinger.com", "Hostinger"),
    ("registrar-servers.com", "Namecheap"),
];

impl MailHost {
    /// The name of the company, or the name of the server when it is none of the well known.
    #[must_use]
    pub fn name(&self) -> &str {
        let is_at = |end: &str| self.0 == end || self.0.strip_suffix(end).is_some_and(|rest| rest.ends_with('.'));
        COMPANIES.iter().find(|(end, _)| is_at(end)).map_or(self.0.as_str(), |(_, name)| name)
    }
}

/// What `records` (the ones that the mail of a domain needs, with what the last look found) say about its mail today.
#[must_use]
pub fn mail_today(records: &[Expected]) -> MailToday {
    let Some(record) = records.iter().find(|record| record.role == Role::MailExchanger) else { return MailToday::LeftAlone };
    match &record.state {
        State::Waiting | State::CouldNotAsk => MailToday::NotKnown,
        State::Missing => MailToday::Nobody,
        State::Found => MailToday::Ours,
        // the one that is tried first. A record with no name in it (`0 .`) says that the domain takes no mail
        State::Wrong(found) => {
            let host = found.split(',').next().and_then(|first| first.split_whitespace().nth(1)).unwrap_or_default().trim_end_matches('.').to_ascii_lowercase();
            if host.is_empty() { MailToday::Nobody } else { MailToday::Elsewhere(MailHost(host)) }
        }
    }
}

#[cfg(test)]
#[path = "mail_today_test.rs"]
mod mail_today_test;
