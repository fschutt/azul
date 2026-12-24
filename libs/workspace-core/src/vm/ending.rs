//! What is on a server before it is ended at its provider: read from the workspace, nothing is asked of a server. Everything of this list
//! is lost, or moves first.

use crate::{
    admin_model::{Mailbox, ServerRole, Workspace},
    pages::PageMode,
    words::Words,
};

/// The most names one line lists; the rest is a number.
const NAMES_SHOWN: usize = 5;

/// What the workspace knows to be on one server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnServer {
    /// The domains whose mail it takes.
    pub mail: Vec<String>,
    /// The mailboxes on it.
    pub mailboxes: usize,
    /// The addresses of the pages that no other server serves.
    pub pages_alone: Vec<String>,
    /// The addresses of the pages that other servers serve too.
    pub pages_shared: Vec<String>,
    /// It builds and tests.
    pub runner: bool,
}

/// The names of a list, at most [`NAMES_SHOWN`], and how many more there are.
fn shown(names: &[String]) -> String {
    let first = names.iter().take(NAMES_SHOWN).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(NAMES_SHOWN) {
        0 => first,
        more => format!("{first} (+{more})"),
    }
}

impl OnServer {
    /// Whether something is lost or stops with the server.
    #[must_use]
    pub fn matters(&self) -> bool {
        !self.mail.is_empty() || !self.pages_alone.is_empty()
    }

    /// One line for each thing, the ones that are lost first.
    #[must_use]
    pub fn lines(&self) -> Vec<Words> {
        let mut lines = Vec::new();
        if !self.mail.is_empty() {
            lines.push(Words::new("azworkspace-vm-on-mail").arg("domains", shown(&self.mail)).arg("count", self.mailboxes));
        }
        if !self.pages_alone.is_empty() {
            lines.push(Words::new("azworkspace-vm-on-pages").arg("pages", shown(&self.pages_alone)));
        }
        if !self.pages_shared.is_empty() {
            lines.push(Words::new("azworkspace-vm-on-pages-shared").arg("pages", shown(&self.pages_shared)));
        }
        if self.runner {
            lines.push(Words::new("azworkspace-vm-on-runner"));
        }
        lines
    }

    /// The names whose DNS lines point to the server: they have to be changed when it is gone.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        let mail = self.mail.iter().map(|domain| crate::dns_records::mail_host(domain));
        mail.chain(self.pages_alone.iter().cloned()).chain(self.pages_shared.iter().cloned()).collect()
    }

    /// The sentence about these names after the server is gone; none when no name points to it.
    #[must_use]
    pub fn names_words(&self) -> Option<Words> {
        let names = self.names();
        (!names.is_empty()).then(|| Words::new("azworkspace-vm-ended-names").arg("names", shown(&names)))
    }
}

impl Workspace {
    /// What is on the server `id`.
    #[must_use]
    pub fn on_server(&self, id: &str) -> OnServer {
        let Some(server) = self.server(id) else { return OnServer::default() };
        let mail: Vec<String> = self.domains.iter().filter(|d| d.mail_server.as_deref() == Some(id)).map(|d| d.name.clone()).collect();
        let mailboxes = self.people.iter().filter_map(|p| p.mail.as_ref()).filter(|own| own.mailbox == Mailbox::Yes && mail.iter().any(|domain| own.is_at(domain))).count();
        let mine = self.pages.list.iter().filter(|p| p.mode == PageMode::Proxy && p.vms.iter().any(|vm| vm == id));
        let (alone, shared): (Vec<_>, Vec<_>) = mine.partition(|p| p.vms.iter().all(|vm| vm == id));
        let address = |p: &&crate::pages::Page| if p.address.is_empty() { p.name.clone() } else { p.address.clone() };
        OnServer {
            mailboxes,
            mail,
            pages_alone: alone.iter().map(address).collect(),
            pages_shared: shared.iter().map(address).collect(),
            runner: server.roles.contains(&ServerRole::Runner),
        }
    }
}

#[cfg(test)]
#[path = "ending_test.rs"]
mod ending_test;
