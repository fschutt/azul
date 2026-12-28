//! The mail of a domain moves last.
//!
//! A domain may have its mail at another company today. The mail server is set up beside it: the DNS records that leave the present mail alone (the
//! address of the new server and its keys) are written first, the mailboxes are made, and only then, by a press of its own, come the lines that
//! bring new mail here. Which lines a domain has to have follows from that ([`lines_now`]), so no way of writing them (a key of the company, the
//! company's own page, copying) can bring the mail over early.
//!
//! What stays behind until the press, beside `MX`: `SPF` and `DMARC`, because they judge what the other company sends, and the names under
//! which mail programs look for their settings, because they would lead people away from the mailboxes they have.

use serde::{Deserialize, Serialize};

use crate::{
    admin_model::{Domain, Mailbox, Workspace},
    dns_records::{mail_records, Expected, MailSpec, Need, Role, State},
    words::{Outcome, Words},
};

/// Whether a person has said that the mail of a domain comes here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MailMove {
    /// The server is made ready; the mail goes where it went before.
    #[default]
    Ahead,
    /// New mail belongs here.
    Moved,
}

/// Where new mail of a domain goes, as DNS says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Holder {
    /// Not asked, or no answer.
    #[default]
    Unknown,
    /// No server is named: the domain has no mail.
    Nobody,
    /// To the mail server of the workspace.
    Us,
    /// To another server: its `MX` lines.
    Other(String),
    /// To another server that has the very name ours would get (`mail.example.org`): its address. The address is part of the move then.
    OtherAtOurName(String),
}

/// The two lines that say who has the mail: the exchanger, and the address of the name it gives.
#[must_use]
pub fn holder_lines(spec: &MailSpec) -> Vec<Expected> {
    mail_records(spec).into_iter().filter(|line| matches!(line.role, Role::Address | Role::MailExchanger)).collect()
}

/// Who has the mail, from a look at the [`holder_lines`].
#[must_use]
pub fn holder_of(looked: &[Expected]) -> Holder {
    let state = |role: Role| looked.iter().find(|line| line.role == role).map(|line| &line.state);
    match state(Role::MailExchanger) {
        None | Some(State::Waiting | State::CouldNotAsk) => Holder::Unknown,
        Some(State::Missing) => Holder::Nobody,
        Some(State::Wrong(found)) => {
            // an old line beside ours names our host too
            let ours = looked.iter().find(|line| line.role == Role::Address).map(|line| line.fqdn.clone()).unwrap_or_default();
            let named = !ours.is_empty() && found.split([' ', ',']).any(|word| word.trim_end_matches('.').eq_ignore_ascii_case(&ours));
            match state(Role::Address) {
                Some(State::Wrong(address)) if named => Holder::OtherAtOurName(address.clone()),
                _ => Holder::Other(found.clone()),
            }
        }
        Some(State::Found) => match state(Role::Address) {
            Some(State::Found) => Holder::Us,
            Some(State::Wrong(address)) => Holder::OtherAtOurName(address.clone()),
            // the MX record names a host without an address, so mail to this domain bounces
            Some(State::Missing) => Holder::Nobody,
            None | Some(State::Waiting | State::CouldNotAsk) => Holder::Unknown,
        },
    }
}

/// Whether a DNS record can be written before the move. Example: a DKIM key for the new server can, the MX record has to wait.
const fn is_ahead(role: Role, holder: &Holder) -> bool {
    match role {
        Role::Address => !matches!(holder, Holder::OtherAtOurName(_)),
        Role::Dkim => true,
        Role::MailExchanger | Role::Spf | Role::Dmarc | Role::TlsReport | Role::Alias | Role::Service => false,
    }
}

/// The lines a domain has to have now.
#[must_use]
pub fn lines_now(all: Vec<Expected>, moved: MailMove, holder: &Holder) -> Vec<Expected> {
    match moved {
        MailMove::Moved => all,
        MailMove::Ahead => all.into_iter().filter(|line| is_ahead(line.role, holder)).collect(),
    }
}

/// The groups of the provider's template that are written now (`None`: all). `Err` when the provider's page must not be used yet: a company
/// that passes over the groups would bring the mail over, and somebody else has it.
///
/// # Errors
///
/// `azworkspace-mailmove-lines-by-hand`.
pub fn template_groups(domain: &Domain) -> Outcome<Option<&'static str>> {
    match (domain.mail_move, &domain.holder) {
        (MailMove::Moved, _) => Ok(None),
        (MailMove::Ahead, Holder::Nobody | Holder::Us) => Ok(Some("server,dkim")),
        (MailMove::Ahead, Holder::Unknown | Holder::Other(_) | Holder::OtherAtOurName(_)) => Err(Words::new("azworkspace-mailmove-lines-by-hand")),
    }
}

/// What the move of a domain waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// The mail server is not set up.
    Server,
    /// The lines that go ahead are not in DNS yet.
    Lines,
    /// The domain has no mailbox yet.
    Mailbox,
    /// DNS did not say who has the mail today.
    Look,
}

/// How the move of a domain stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum MoveStand {
    /// The domain has no mail server here.
    NoServer,
    Waits(Wait),
    /// One press is left.
    Ready,
    Moved,
}

impl Domain {
    /// Whether every line that mail needs now is there.
    #[must_use]
    pub fn lines_ready(&self) -> bool {
        let mut required = self.records.iter().filter(|line| line.need == Need::Required).peekable();
        // without the address of the server there is no line for it, unless the other company has the name
        let is_known = required.peek().is_some() || matches!(self.holder, Holder::OtherAtOurName(_));
        is_known && !self.records.is_empty() && required.all(|line| line.state == State::Found)
    }
}

impl Workspace {
    /// How the move of the mail of `domain` stands.
    pub fn move_stands(&self, domain: &str) -> MoveStand {
        let Some(entry) = self.domain(domain) else { return MoveStand::NoServer };
        let Some(server) = entry.mail_server.as_deref().and_then(|id| self.server(id)) else { return MoveStand::NoServer };
        match entry.mail_move {
            MailMove::Moved => MoveStand::Moved,
            MailMove::Ahead if !server.install.finished() => MoveStand::Waits(Wait::Server),
            MailMove::Ahead if !entry.lines_ready() => MoveStand::Waits(Wait::Lines),
            MailMove::Ahead if !self.has_mailboxes_at(domain) => MoveStand::Waits(Wait::Mailbox),
            MailMove::Ahead if entry.holder == Holder::Unknown => MoveStand::Waits(Wait::Look),
            MailMove::Ahead => MoveStand::Ready,
        }
    }

    /// The addresses at `domain` that are written down and have no mailbox: they get no mail after the move.
    #[must_use]
    pub fn without_mailbox_at(&self, domain: &str) -> Vec<String> {
        self.people.iter().filter(|person| person.mail.as_ref().is_some_and(|mail| mail.is_at(domain) && mail.mailbox != Mailbox::Yes)).filter_map(|person| person.address()).collect()
    }

    /// A person has said that the mail of `domain` comes here: from now on the domain has to have every line.
    ///
    /// # Errors
    ///
    /// What the move still waits for.
    pub fn move_mail(&mut self, domain: &str) -> Outcome<()> {
        match self.move_stands(domain) {
            MoveStand::Ready => self.moved(domain),
            MoveStand::Moved => Ok(()),
            MoveStand::NoServer => Err(Words::new("azworkspace-mailbox-needs-server")),
            MoveStand::Waits(wait) => Err(Words::new(wait.key())),
        }
    }

    fn moved(&mut self, domain: &str) -> Outcome<()> {
        let unknown = || Words::new("azworkspace-model-unknown").arg("what", domain);
        let entry = self.domain_mut(domain).ok_or_else(unknown)?;
        entry.mail_move = MailMove::Moved;
        let server = entry.mail_server.clone().ok_or_else(unknown)?;
        self.plan_mail_records(domain, &server)
    }

    /// Saves who receives the mail of `domain`. When that is this server already, the move counts as done. Returns true when the domain needs
    /// other DNS records than before.
    pub fn note_holder(&mut self, domain: &str, holder: Holder) -> bool {
        // when DNS gave no answer, the last known one stays
        let Some(entry) = self.domain_mut(domain).filter(|entry| holder != Holder::Unknown && entry.holder != holder) else { return false };
        entry.holder = holder;
        let Some(server) = entry.mail_server.clone() else { return false };
        if entry.holder == Holder::Us {
            entry.mail_move = MailMove::Moved;
        }
        let before = entry.records.len();
        let _planned = self.plan_mail_records(domain, &server); // drop: the domain and its server are there
        self.domain(domain).is_some_and(|entry| entry.records.len() != before)
    }
}

impl Wait {
    /// The key of the words that say it.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Wait::Server => "azworkspace-mailmove-wait-server",
            Wait::Lines => "azworkspace-mailmove-wait-lines",
            Wait::Mailbox => "azworkspace-mailmove-wait-mailbox",
            Wait::Look => "azworkspace-mailmove-wait-look",
        }
    }
}

#[cfg(test)]
#[path = "mail_move_test.rs"]
mod mail_move_test;
