//! Half done is allowed: everything can be written down in any order, and this says what each thing still needs.
//!
//! An address can be there before its domain, a domain before the server, a website before both. What a thing waits for is not saved, it follows
//! from the workspace each time ([`Workspace::stand`]): so it is never out of date, and a thing whose domain or server is taken away again waits
//! again, with everything a person said about it.
//!
//! ```text
//! address  ->  domain  ->  server  ->  (nothing)
//! website  ->  domain
//! website  ->  server
//! ```
//!
//! **No circle.** The setup of a mail server needs a domain and a domain needs a mail server, but never at the same time: a server waits for a
//! domain only when there is none, a domain for a server only when there is none. A thing waits for one thing at a time, and the longest chain has
//! three links. Only the last link of a chain is an open point ([`Workspace::open_points`]): what waits behind it is named beside it.
//!
//! **What goes on by itself.** [`Workspace::settle`] does what follows without a choice, and only in the workspace: the one domain goes to the
//! addresses that have none, the mail server to the domains that have an address and no server. What costs money, changes a live service or sends
//! something to somebody is a [`Press`]: it waits for a person.
//!
//! **Mail only where it is wanted.** A domain gets the records of a mail server when it has an address, or when a person says so
//! ([`Workspace::plan_mail_records`]), whatever was added first. One that only a website uses needs nothing else, and one that nobody uses is
//! [`Stand::Unused`].

use crate::{
    admin_model::{Domain, Id, MailDomain, Mailbox, Person, PersonMail, Server, ServerRole, StepStatus, Workspace},
    dns_records::{self, State},
    installs::Program,
    limits::Limits,
    mail_move::{MoveStand, Wait},
    pages::{Page, PageMode},
    words::{Outcome, Words},
};

/// The most folders that wait for a web server: a program that sends again and again fills no file.
pub const MOST_SENT: usize = 16;

/// A folder that another program sent to be put online, before there was a web server. Its path is one of this computer: no shared list has it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SentFolder {
    pub path: String,
    pub first: FirstTo,
}

/// Who gets the new version first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FirstTo {
    Everybody,
    AFew,
}

impl Workspace {
    /// Keeps a folder until there is a web server. One that waits already is there once, as it was sent last.
    ///
    /// # Errors
    ///
    /// `azworkspace-half-folders-full` when [`MOST_SENT`] wait.
    pub fn keep_sent(&mut self, folder: SentFolder) -> Outcome<()> {
        if let Some(there) = self.sent.iter_mut().find(|one| one.path == folder.path) {
            *there = folder;
            return Ok(());
        }
        if self.sent.len() >= MOST_SENT {
            return Err(Words::new("azworkspace-half-folders-full"));
        }
        self.sent.push(folder);
        Ok(())
    }

    /// Takes the folder `path` out of those that wait.
    pub fn take_sent(&mut self, path: &str) -> Option<SentFolder> {
        let at = self.sent.iter().position(|one| one.path == path)?;
        Some(self.sent.remove(at))
    }
}

/// A thing that can be written down before what it needs is there.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    /// The mail address of the person with this id.
    Address(Id),
    /// The domain with this name.
    Domain(String),
    Website(Id),
    Server(Id),
}

/// Another thing that is missing: somebody has to add it, or to choose it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Need {
    /// There is no domain.
    Domain,
    /// There is one with this name to add: it was typed, or it was taken out of the list.
    ThisDomain(String),
    /// There are several domains, and nobody said which one.
    WhichDomain,
    MailServer,
    WebServer,
}

/// One press of a person at a thing that has all it needs. It costs something, changes a live service, or only a person can know it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Press {
    /// The app has no key for the server.
    GiveKey(Id),
    /// Compare the key the server shows.
    ConfirmServer(Id),
    /// Set up the mail program on the server.
    SetUpMail(Id),
    /// Put the program for websites or for CI jobs on the server.
    PutProgram(Id, Program),
    /// Write the DNS records of the domain.
    AddRecords(String),
    /// New mail of the domain comes here from now on.
    MoveMail(String),
    /// Create the mailbox of the person.
    MakeMailbox(Id),
    /// Say which address visitors type.
    SetAddress(Id),
    /// Say which server shows the website.
    PickServer(Id),
    /// Bring a version of the website to its servers.
    Publish(Id),
    /// Paste the share link of a website that is shown by its link.
    SetLink(Id),
}

/// How a thing stands.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Stand {
    /// Another thing is missing.
    Needs(Need),
    /// The thing it needs is there and is not ready itself.
    Behind(Thing),
    /// Everything it needs is ready: one press is left.
    Asks(Press),
    /// The press was tried and did not end well. What went wrong stands with the thing.
    Failed(Press),
    /// It goes on without a person: work runs, or DNS is still to be read.
    Settling,
    /// It is there, and nothing uses it yet.
    Unused,
    Ready,
}

/// One thing to do, and everything that waits for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Point {
    pub what: What,
    /// What goes on when it is done, in the order of the workspace: the thing itself, and what waits behind it.
    pub whom: Vec<Thing>,
}

/// What there is to do.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum What {
    /// Add or choose what is missing.
    Get(Need),
    Do(Press),
    /// It failed the last time.
    Again(Press),
}

impl Need {
    /// The place in the order in which one sets things up.
    const fn place(&self) -> u8 {
        match self {
            Need::Domain => 0,
            Need::ThisDomain(_) => 1,
            Need::WhichDomain => 2,
            Need::MailServer => 3,
            Need::WebServer => 4,
        }
    }
}

impl Press {
    /// The thing it is made at.
    #[must_use]
    pub fn thing(&self) -> Thing {
        match self {
            Press::GiveKey(id) | Press::ConfirmServer(id) | Press::SetUpMail(id) | Press::PutProgram(id, _) => Thing::Server(id.clone()),
            Press::AddRecords(name) | Press::MoveMail(name) => Thing::Domain(name.clone()),
            Press::MakeMailbox(id) => Thing::Address(id.clone()),
            Press::SetAddress(id) | Press::PickServer(id) | Press::Publish(id) | Press::SetLink(id) => Thing::Website(id.clone()),
        }
    }

    const fn place(&self) -> u8 {
        match self {
            Press::GiveKey(_) => 5,
            Press::ConfirmServer(_) => 6,
            Press::SetUpMail(_) => 7,
            Press::PutProgram(..) => 8,
            Press::AddRecords(_) => 9,
            Press::MakeMailbox(_) => 10,
            Press::MoveMail(_) => 11,
            Press::SetAddress(_) => 12,
            Press::PickServer(_) => 13,
            Press::Publish(_) => 14,
            Press::SetLink(_) => 15,
        }
    }
}

impl What {
    /// The place in the order in which one sets things up. A press that failed keeps its place.
    #[must_use]
    pub const fn place(&self) -> u8 {
        match self {
            What::Get(need) => need.place(),
            What::Do(press) | What::Again(press) => press.place(),
        }
    }
}

impl Stand {
    /// The thing to do that this stand asks for; `None`: nothing, or something at another thing, which asks for it itself.
    fn asks_for(self) -> Option<What> {
        match self {
            Stand::Needs(need) => Some(What::Get(need)),
            Stand::Asks(press) => Some(What::Do(press)),
            Stand::Failed(press) => Some(What::Again(press)),
            Stand::Behind(_) | Stand::Settling | Stand::Unused | Stand::Ready => None,
        }
    }

    /// Whether the thing is shown in grey: it cannot go on by a press at the thing itself.
    #[must_use]
    pub const fn waits(&self) -> bool {
        match self {
            Stand::Needs(_) | Stand::Behind(_) => true,
            Stand::Asks(_) | Stand::Failed(_) | Stand::Settling | Stand::Unused | Stand::Ready => false,
        }
    }
}

impl Workspace {
    /// Every thing of the workspace that can be half done.
    #[must_use]
    pub fn things(&self) -> Vec<Thing> {
        let servers = self.servers.iter().map(|server| Thing::Server(server.id.clone()));
        let domains = self.domains.iter().map(|domain| Thing::Domain(domain.name.clone()));
        let addresses = self.people.iter().filter(|person| person.mail.is_some()).map(|person| Thing::Address(person.id.clone()));
        let websites = self.pages.list.iter().map(|page| Thing::Website(page.id.clone()));
        servers.chain(domains).chain(addresses).chain(websites).collect()
    }

    /// How `thing` stands. `None`: it is not there (any more).
    #[must_use]
    pub fn stand(&self, thing: &Thing) -> Option<Stand> {
        match thing {
            Thing::Address(id) => self.people.iter().find(|person| person.id == *id).and_then(|person| Some(self.address_stands(person, person.mail.as_ref()?))),
            Thing::Domain(name) => self.domain(name).map(|domain| self.domain_stands(domain)),
            Thing::Website(id) => self.page(id).map(|page| self.website_stands(page)),
            Thing::Server(id) => self.server(id).map(|server| self.server_stands(server)),
        }
    }

    /// The last link of the chain that `thing` waits in: `thing` itself when it waits behind nothing.
    #[must_use]
    pub fn last_of(&self, thing: &Thing) -> Thing {
        let mut last = thing.clone();
        // the longest chain has three links
        for _ in 0..2 {
            match self.stand(&last) {
                Some(Stand::Behind(next)) => last = next,
                Some(Stand::Needs(_) | Stand::Asks(_) | Stand::Failed(_) | Stand::Settling | Stand::Unused | Stand::Ready) | None => break,
            }
        }
        last
    }

    /// What there is to do, each thing once, in the order in which one sets things up.
    #[must_use]
    pub fn open_points(&self) -> Vec<Point> {
        let mut points: Vec<Point> = Vec::new();
        for thing in self.things() {
            let Some(what) = self.stand(&self.last_of(&thing)).and_then(Stand::asks_for) else { continue };
            match points.iter_mut().find(|point| point.what == what) {
                Some(point) => point.whom.push(thing),
                None => points.push(Point { what, whom: vec![thing] }),
            }
        }
        // the only domain goes to whoever has none: where one is named already, "a domain" is not a second thing to do
        if points.iter().any(|point| matches!(point.what, What::Get(Need::ThisDomain(_)))) {
            let any = points.iter().position(|point| point.what == What::Get(Need::Domain)).map(|at| points.remove(at));
            let named = points.iter_mut().find(|point| matches!(point.what, What::Get(Need::ThisDomain(_))));
            if let (Some(any), Some(named)) = (any, named) {
                named.whom.extend(any.whom);
            }
        }
        points.sort_by_key(|point| point.what.place());
        points
    }

    /// Whether somebody has a mailbox at `domain`: from then on its records are in use.
    #[must_use]
    pub fn has_mailboxes_at(&self, domain: &str) -> bool {
        self.people.iter().filter_map(|person| person.mail.as_ref()).any(|mail| mail.is_at(domain) && mail.mailbox == Mailbox::Yes)
    }

    /// The first server that is there for the mail.
    #[must_use]
    pub fn first_mail_server(&self) -> Option<&Server> {
        self.servers.iter().find(|server| server.roles.contains(&ServerRole::Mail))
    }

    /// Whether there is an address at `domain`, with a mailbox or before it.
    fn has_addresses_at(&self, domain: &str) -> bool {
        self.people.iter().filter_map(|person| person.mail.as_ref()).any(|mail| mail.is_at(domain))
    }

    /// The server that has the mail of `domain`: the one it names, else the first one there is when somebody has an address there.
    fn mail_server_for(&self, domain: &Domain) -> Option<&Server> {
        let named = domain.mail_server.as_deref().and_then(|id| self.server(id));
        named.or_else(|| self.first_mail_server().filter(|_| self.has_addresses_at(&domain.name)))
    }

    /// The domain that the mail server `server` is set up for: the one of the first setup, else one whose mail it has, else the only one there is.
    /// `None`: there is none, or a person has to say which one.
    #[must_use]
    pub fn domain_to_set_up(&self, server: &str) -> Option<&Domain> {
        let setup = &self.onboarding;
        let of_the_setup = if setup.server.as_deref() == Some(server) { self.domain(&setup.domain) } else { None };
        let has_its_mail = |domain: &&Domain| self.mail_server_for(domain).is_some_and(|one| one.id == server);
        of_the_setup.or_else(|| self.domains.iter().find(has_its_mail)).or(match self.domains.as_slice() {
            [only] => Some(only),
            _ => None,
        })
    }

    fn address_stands(&self, person: &Person, mail: &PersonMail) -> Stand {
        let domain = match &mail.domain {
            MailDomain::NotChosen if self.domains.is_empty() => return Stand::Needs(Need::Domain),
            MailDomain::NotChosen => return Stand::Needs(Need::WhichDomain),
            MailDomain::Of(name) => match self.domain(name) {
                Some(domain) => domain,
                None => return Stand::Needs(Need::ThisDomain(name.clone())),
            },
        };
        match &mail.mailbox {
            Mailbox::Yes => return Stand::Ready,
            Mailbox::Failed(_) => return Stand::Failed(Press::MakeMailbox(person.id.clone())),
            Mailbox::No => {}
        }
        match self.mail_server_for(domain) {
            // the domain says that a server is missing
            None => Stand::Behind(Thing::Domain(domain.name.clone())),
            Some(server) if self.server_stands(server) != Stand::Ready => Stand::Behind(Thing::Server(server.id.clone())),
            Some(_) => Stand::Asks(Press::MakeMailbox(person.id.clone())),
        }
    }

    fn domain_stands(&self, domain: &Domain) -> Stand {
        let has_addresses = self.has_addresses_at(&domain.name);
        let Some(server) = self.mail_server_for(domain) else {
            let has_website = self.pages.list.iter().any(|page| self.page_zone(&page.address).as_deref() == Some(domain.name.as_str()));
            return match (has_addresses, has_website) {
                (true, _) => Stand::Needs(Need::MailServer),
                // the records of a website are the website's
                (false, true) => Stand::Ready,
                (false, false) => Stand::Unused,
            };
        };
        if self.server_stands(server) != Stand::Ready {
            return Stand::Behind(Thing::Server(server.id.clone()));
        }
        let required = || domain.records.iter().filter(|record| record.need == dns_records::Need::Required);
        if required().any(|record| matches!(record.state, State::Missing | State::Wrong(_))) {
            return Stand::Asks(Press::AddRecords(domain.name.clone()));
        }
        // read again by itself until it is known
        let unread = required().any(|record| match record.state {
            State::Waiting | State::CouldNotAsk => true,
            State::Found | State::Missing | State::Wrong(_) => false,
        });
        if unread || domain.records.is_empty() {
            return Stand::Settling;
        }
        match self.move_stands(&domain.name) {
            MoveStand::Ready => Stand::Asks(Press::MoveMail(domain.name.clone())),
            MoveStand::Waits(Wait::Look) => Stand::Settling,
            // a mailbox is asked for by the person who gets it
            MoveStand::NoServer | MoveStand::Waits(Wait::Server | Wait::Lines | Wait::Mailbox) | MoveStand::Moved => Stand::Ready,
        }
    }

    fn server_stands(&self, server: &Server) -> Stand {
        let id = || server.id.clone();
        if server.key.is_none() && server.host_key.is_none() {
            return Stand::Asks(Press::GiveKey(id()));
        }
        if server.host_key.is_none() {
            return Stand::Asks(Press::ConfirmServer(id()));
        }
        for role in &server.roles {
            let stand = match role {
                ServerRole::Mail => self.mail_setup_stands(server),
                ServerRole::Pages => self.program_stands(server, Program::Azproxy),
                ServerRole::Runner => self.program_stands(server, Program::Azci),
            };
            if stand != Stand::Ready {
                return stand;
            }
        }
        Stand::Ready
    }

    fn mail_setup_stands(&self, server: &Server) -> Stand {
        let steps = || server.install.steps.iter().map(|(_, status)| status);
        if server.install.finished() {
            Stand::Ready
        } else if self.domains.is_empty() {
            // the program is set up for a domain: the name of the server and its certificate are of it
            Stand::Needs(Need::Domain)
        } else if self.domain_to_set_up(&server.id).is_none() {
            Stand::Needs(Need::WhichDomain)
        } else if steps().any(|status| matches!(status, StepStatus::Running)) {
            Stand::Settling
        } else if steps().any(|status| matches!(status, StepStatus::Failed(_))) {
            Stand::Failed(Press::SetUpMail(server.id.clone()))
        } else {
            Stand::Asks(Press::SetUpMail(server.id.clone()))
        }
    }

    fn program_stands(&self, server: &Server, program: Program) -> Stand {
        if self.has_program(&server.id, program) { Stand::Ready } else { Stand::Asks(Press::PutProgram(server.id.clone(), program)) }
    }

    fn website_stands(&self, page: &Page) -> Stand {
        let id = || page.id.clone();
        match page.mode {
            PageMode::Link => return if page.link.is_some() { Stand::Ready } else { Stand::Asks(Press::SetLink(id())) },
            PageMode::Proxy => {}
        }
        if page.address.is_empty() {
            return if self.domains.is_empty() { Stand::Needs(Need::Domain) } else { Stand::Asks(Press::SetAddress(id())) };
        }
        let servers: Vec<&Server> = page.vms.iter().filter_map(|vm| self.server(vm)).collect();
        if servers.is_empty() && page.networks.is_empty() {
            return if self.pages_vm_servers().is_empty() { Stand::Needs(Need::WebServer) } else { Stand::Asks(Press::PickServer(id())) };
        }
        // one server that is ready shows the website
        if let (Some(first), false) = (servers.first(), servers.iter().any(|server| self.server_stands(server) == Stand::Ready)) {
            return Stand::Behind(Thing::Server(first.id.clone()));
        }
        let is_there = page.live.is_some() || page.reports.iter().any(|report| report.live.is_some());
        if is_there { Stand::Ready } else { Stand::Asks(Press::Publish(id())) }
    }

    /// Does what follows without a choice ([the head](self)). It changes the workspace only, a second call finds nothing to do, and it does not
    /// matter in which order things were added. Answers whether something changed.
    ///
    /// Only for somebody who may change servers, domains and people: what a member's computer does by itself the others would refuse.
    pub fn settle(&mut self, limits: &Limits) -> bool {
        let mut changed = false;
        if let [only] = self.domains.as_slice() {
            let domain = only.name.clone();
            for at in 0..self.people.len() {
                let Some(local) = self.people[at].mail.as_ref().filter(|mail| mail.domain == MailDomain::NotChosen).map(|mail| mail.local_part.clone()) else { continue };
                // somebody else has this address already: it stays without a domain, and a person decides
                if let Ok(mail) = self.free_mail(Some(at), &local, &domain, limits) {
                    self.people[at].mail = Some(mail);
                    changed = true;
                }
            }
        }
        if let Some(server) = self.first_mail_server().map(|server| server.id.clone()) {
            let is_without = |domain: &&Domain| domain.mail_server.as_deref().and_then(|id| self.server(id)).is_none() && self.has_addresses_at(&domain.name);
            let without: Vec<String> = self.domains.iter().filter(is_without).map(|domain| domain.name.clone()).collect();
            for domain in without {
                changed |= self.plan_mail_records(&domain, &server).is_ok();
            }
        }
        changed
    }
}

#[cfg(test)]
#[path = "half_test.rs"]
mod half_test;
