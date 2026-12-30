//! Who should have access, and what is taken away when that changes. Pure: no clock, no network.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    access::{
        model::{AccountUse, Book, Cause, Entry, Hand, Job, Passwords, Place, Ref, RefKind, Seen, Sessions, Work, MAX_STEPS},
        seam::Off,
    },
    admin_model::{Action, Mailbox, Person, Role, ServerRole, Who, Workspace},
    group_policy::PolicyField,
    groups::{Closure, GroupRole},
    networks::NetworkKind,
    pages::PageMode,
    words::{Outcome, Words},
};

/// How long a link to a file may live, in seconds: the longest the storage signs one for.
pub const FILE_LINK_SECONDS: u64 = 7 * 86_400;

/// What the looks found, per place. A place that is missing was not looked at.
pub type Looks = BTreeMap<Place, Result<Seen, Off>>;

/// The server that keeps the mail of a domain: the one the domain names, else the one of the first
/// setup, else the first mail server.
#[must_use]
pub fn mail_server(ws: &Workspace, domain: &str) -> Option<String> {
    let named = ws.domain(domain).and_then(|d| d.mail_server.clone()).or_else(|| ws.onboarding.server.clone());
    named.filter(|id| ws.server(id).is_some()).or_else(|| ws.servers.iter().find(|s| s.roles.contains(&ServerRole::Mail)).map(|s| s.id.clone()))
}

/// Every place of the workspace that lets people in. `drives` are the drives this computer has.
#[must_use]
pub fn places(ws: &Workspace, book: &Book, drives: &[String]) -> Vec<Place> {
    let mut out: BTreeSet<Place> = BTreeSet::new();
    let mail: BTreeSet<String> = ws.domains.iter().filter_map(|d| mail_server(ws, &d.name)).collect();
    for server in &ws.servers {
        out.insert(Place::Shell { server: server.id.clone() });
        if mail.contains(&server.id) || server.roles.contains(&ServerRole::Mail) {
            out.insert(Place::Mail { server: server.id.clone() });
            out.insert(Place::MailAdmin { server: server.id.clone() });
        }
    }
    for page in ws.pages.list.iter().filter(|p| p.mode == PageMode::Proxy && !p.address.is_empty()) {
        for network in ws.networks_of_page(page) {
            out.insert(Place::Site { host: page.address.clone(), network: network.name.clone() });
            out.insert(Place::Previews { host: page.address.clone(), network: network.name.clone() });
            out.insert(Place::DeployKeys { host: page.address.clone(), network: network.name.clone() });
        }
    }
    // a site that was set up in a terminal is in no list, and on the same servers
    if ws.pages.list.iter().any(|p| p.mode == PageMode::Proxy) || ws.networks_of_kind(NetworkKind::Pages).iter().any(|n| !n.members.is_empty()) {
        out.insert(Place::Pages);
    }
    if ws.servers.iter().any(|s| s.roles.contains(&ServerRole::Runner)) {
        out.insert(Place::Mesh);
    }
    out.extend(drives.iter().map(|id| Place::Drive { id: id.clone() }));
    // a place somebody is known to be at counts even when nothing else names it any more
    out.extend(book.holdings.iter().map(|h| h.place.clone()));
    out.into_iter().collect()
}

/// Whether the person should have access at the place, by the lists alone.
#[must_use]
pub fn wanted(ws: &Workspace, book: &Book, person: &str, place: &Place, today: u32) -> bool {
    let Some(found) = ws.person(person) else { return false };
    if let Some(group) = book.group_of(place).filter(|g| ws.groups.get(g).is_some()) {
        return ws.is_member(person, group, today);
    }
    match place {
        Place::Shell { .. } | Place::MailAdmin { .. } | Place::Previews { .. } => found.role.allows(Action::ManageServers),
        // a page is sent through the shared drive
        Place::Pages => found.role.allows(Action::Write),
        // a key belongs to its CI job and not to a role: who made it is asked when the person leaves
        Place::Mail { .. } | Place::Site { .. } | Place::Mesh | Place::Drive { .. } | Place::DeployKeys { .. } => true,
    }
}

/// [`wanted`] for the one a piece of work was about, who may have left. A place that knows people by their mail address means whoever has it now. A
/// key, a machine or a login is the one person's it was taken from: somebody new with the address of an administrator who left does not bring back
/// the key of that administrator.
#[must_use]
pub fn wanted_who(ws: &Workspace, book: &Book, who: &Who, place: &Place, today: u32) -> bool {
    let person = match place {
        Place::Mail { .. } | Place::Site { .. } | Place::Pages | Place::Drive { .. } => ws.person_who(who),
        Place::Shell { .. } | Place::MailAdmin { .. } | Place::Previews { .. } | Place::Mesh | Place::DeployKeys { .. } => ws.person(&who.id),
    };
    person.is_some_and(|person| wanted(ws, book, &person.id, place, today))
}

/// The address of the system mailbox of a domain: no person, and no way in for one.
const POSTMASTER: &str = "postmaster@";

/// Whether a thing at a place belongs to nobody the workspace knows, so that somebody has to say whose
/// it is: a key, a machine or a device without a note, a member of a site or a mailbox under an address
/// that is no person's. A second mailbox is as good a way in as a second key.
#[must_use]
pub fn is_nobodys(ws: &Workspace, book: &Book, place: &Place, entry: &Entry) -> bool {
    let owner = book.owner_of(place, entry);
    match entry.item.kind {
        RefKind::SshKey | RefKind::OrderKey | RefKind::Machine | RefKind::DriveMember | RefKind::PageSender => owner.is_none(),
        RefKind::SiteMember => owner.is_none_or(|o| ws.person(&o).is_none()),
        RefKind::Mailbox => !entry.item.id.starts_with(POSTMASTER) && book.kept(&entry.item.id).is_none() && owner.is_none_or(|o| ws.person(&o).is_none()),
        RefKind::AppPassword | RefKind::ApiKey | RefKind::MailApp | RefKind::MailGrant | RefKind::AdminPassword | RefKind::PreviewLinks | RefKind::DeployKey | RefKind::ServerAccount => false,
    }
}

/// What a job will do, for the sheet and for the job.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Plan {
    /// In the order of the work.
    pub steps: Vec<Work>,
    /// Keys and apps on other people's mailboxes that a leaving admin may have made. The mail server does not
    /// say who made them. Sign-ins of apps are not listed: a new administrator's password ends them all. They are in the steps too, unless they were spared.
    pub foreign: Vec<(Place, Entry)>,
    /// The places that gave no answer: their steps are tried again until they do.
    pub off: Vec<(Place, Words)>,
    /// Shared accounts, such as `deploy`, that a removed key could sign in to. The sessions of the key are ended there. Accounts that are also in
    /// [`Choice::everything`] have all their programs ended.
    pub shared: Vec<(Place, Ref)>,
}

/// What was chosen on the sheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// Things of [`Plan::foreign`] that stay.
    pub spare: Vec<Ref>,
    /// Accounts of [`Plan::shared`] for which "Ends all programs" was chosen.
    pub everything: Vec<(Place, Ref)>,
}

fn is_foreign(entry: &Entry) -> bool {
    matches!(entry.item.kind, RefKind::AppPassword | RefKind::ApiKey | RefKind::MailApp)
}

/// Everything about a person who leaves that the plan of a place needs. The person may be out of the lists
/// already, when a place answers later.
#[derive(Clone, Copy)]
pub struct Leaver<'a> {
    pub who: &'a Who,
    /// They ran the servers.
    pub admin: bool,
}

/// The mailboxes a person takes care of besides their own: shared ones that were assigned to them, and those
/// kept for them from somebody who left before.
#[must_use]
pub fn cared_for(book: &Book, who: &Who, server: &str) -> Vec<Ref> {
    let place = Place::Mail { server: server.to_string() };
    let shared = book.held_by(&who.id).filter(|h| h.place == place && h.item.kind == RefKind::Mailbox).map(|h| h.item.id.clone());
    let kept = book.kept.iter().filter(|k| k.server == server && k.successor == who.id).map(|k| k.address.clone());
    let all: BTreeSet<String> = shared.chain(kept).collect();
    all.into_iter().filter(|a| !who.is(a)).map(|a| Ref::new(RefKind::Mailbox, a, "")).collect()
}

/// What is to be done at one place that said what is there. `known` is known to be theirs already. The second
/// list is what a leaving admin may have made for others there.
#[must_use]
pub fn at_place(ws: &Workspace, book: &Book, place: &Place, seen: &Seen, leaver: Leaver<'_>, known: &[Ref]) -> (Vec<Work>, Vec<Entry>) {
    let Leaver { who, admin } = leaver;
    if let Place::DeployKeys { .. } = place {
        // a CI job goes on with it: whether a new key takes its place is decided by a person, never by this list
        let theirs = |e: &&Entry| book.owner_of(place, e).is_some_and(|o| who.is(&o));
        return (Vec::new(), seen.entries.iter().filter(theirs).cloned().collect());
    }
    let mut out = Vec::new();
    let mut items: Vec<Ref> = known.to_vec();
    let owned = seen.entries.iter().filter(|e| book.owner_of(place, e).is_some_and(|o| who.is(&o))).map(|e| e.item.clone());
    let cared = if let Place::Mail { server } = place { cared_for(book, who, server) } else { Vec::new() };
    for item in owned.chain(cared) {
        if !items.iter().any(|i| i.same(&item)) {
            items.push(item);
        }
    }
    let foreign: Vec<Entry> = if admin && matches!(place, Place::Mail { .. }) { seen.entries.iter().filter(|e| is_foreign(e) && !items.iter().any(|i| i.same(&e.item))).cloned().collect() } else { Vec::new() };
    // a list that was cut may hide more
    if !items.is_empty() || seen.cut {
        out.push(Work::Take { place: place.clone(), items, whole: true });
        if let Place::Drive { id } = place {
            out.push(Work::Hand(Hand::DriveKey { id: id.clone() }));
        }
    }
    // a member makes no mailboxes: only somebody who ran the server may have a second one
    if admin || !matches!(place, Place::Mail { .. }) {
        let count = seen.entries.iter().filter(|e| is_nobodys(ws, book, place, e) && !matches!(&out[..], [Work::Take { items, .. }, ..] if items.iter().any(|i| i.same(&e.item)))).count();
        if count > 0 {
            out.push(Work::Hand(Hand::Unassigned { place: place.clone(), count }));
        }
    }
    match place {
        Place::Site { host, .. } => out.extend(seen.open_mode.iter().map(|mode| Work::Hand(Hand::SiteSignIn { host: host.clone(), mode: mode.clone() }))),
        Place::Mail { server } if admin => out.push(Work::Hand(Hand::MailForwarding { server: server.clone(), found: seen.outside.clone() })),
        Place::Shell { server } if admin => {
            match seen.passwords {
                Passwords::Taken => out.push(Work::Hand(Hand::ServerPassword { server: server.clone() })),
                Passwords::NotKnown => out.push(Work::Hand(Hand::ServerSettings { server: server.clone() })),
                Passwords::KeysOnly | Passwords::NotAsked => {}
            }
            if seen.partial {
                out.push(Work::Hand(Hand::ServerPartial { server: server.clone() }));
            }
            if !seen.outside.is_empty() {
                out.push(Work::Hand(Hand::ServerWays { server: server.clone(), found: seen.outside.clone() }));
            }
        }
        _ => {}
    }
    (out, foreign)
}

/// Whether the place is at a server that is not in the workspace any more: nobody can ask it.
#[must_use]
pub fn is_server_gone(ws: &Workspace, place: &Place) -> bool {
    match place {
        Place::Mail { server } | Place::MailAdmin { server } | Place::Shell { server } => ws.server(server).is_none(),
        Place::Site { .. } | Place::Previews { .. } | Place::Mesh | Place::Drive { .. } | Place::Pages | Place::DeployKeys { .. } => false,
    }
}

/// The places that the last reading of a job reads: every place of the workspace when the person left, otherwise the ones where the job took something
/// away. `places` are all of the workspace ([`places`]).
#[must_use]
pub fn reading_places(ws: &Workspace, job: &Job, places: &[Place], today: u32) -> Vec<Place> {
    let who = job.who();
    let taken = job.steps.iter().filter_map(|step| match &step.work {
        Work::Take { place, .. } | Work::Look { place, .. } => Some(place),
        Work::Hours { .. } | Work::Hand(_) => None,
    });
    let all: BTreeSet<&Place> = match job.cause {
        Cause::Removed => taken.chain(places).collect(),
        Cause::Device(_) | Cause::CameBack => taken.collect(),
        // whoever is in the group again may be there
        Cause::Changed => taken.filter(|place| !wanted_who(ws, &ws.access, &who, place, today)).collect(),
    };
    // the password of an administrator and the links of a preview are in no list: they are closed by a new one
    let is_listed = |place: &&Place| !matches!(place, Place::MailAdmin { .. } | Place::Previews { .. });
    all.into_iter().filter(is_listed).filter(|place| !is_server_gone(ws, place)).cloned().collect()
}

/// Whether the mailbox has the mark that the last lock wrote into it. The mark of a kept mailbox counts first: its next owner may have left too, and then
/// it was locked again.
fn is_locked(book: &Book, job: &Job, mailbox: &Ref) -> bool {
    let kept = book.kept(&mailbox.id).map(|kept| kept.mark.as_str());
    let mark = kept.or_else(|| job.locked.iter().rev().find(|(address, _)| address.eq_ignore_ascii_case(&mailbox.id)).map(|(_, mark)| mark.as_str()));
    mark.is_some_and(|mark| !mark.is_empty() && mark == mailbox.label)
}

/// What a place still has of the person of `job`, by a look that began after everything was taken away. For example the key of somebody who left, which a
/// backup put back into the file of the server.
#[must_use]
pub fn still_there(ws: &Workspace, job: &Job, place: &Place, seen: &Seen, today: u32) -> Vec<Ref> {
    let (book, who) = (&ws.access, job.who());
    let is_wanted = wanted_who(ws, book, &who, place, today);
    // with a lost device only its own things went: the person has the rest
    let everything = !is_wanted && matches!(job.cause, Cause::Removed | Cause::Changed);
    let asked: Vec<&Ref> = job.steps.iter().filter_map(|step| if let Work::Take { place: at, items, .. } = &step.work { (at == place).then_some(items) } else { None }).flatten().collect();
    let was_taken = |item: &Ref, owner: Option<&String>| {
        let is_his = |owner: &String| who.is(owner);
        book.gone.iter().any(|gone| gone.place == *place && gone.item.same(item) && gone.person == job.person && owner.is_none_or(is_his) && (gone.lost || !is_wanted))
    };
    // the successor got a password for the mailbox: what is new in it is the successor's, unless the whole server is an old copy
    let is_handed_over = |address: &str| {
        let mailbox = seen.entries.iter().find(|entry| entry.item.kind == RefKind::Mailbox && entry.item.id.eq_ignore_ascii_case(address));
        book.kept(address).is_some_and(|kept| kept.is_handed_over) && mailbox.is_some_and(|entry| is_locked(book, job, &entry.item))
    };
    let is_left = |entry: &Entry| {
        let (item, owner) = (&entry.item, book.owner_of(place, entry));
        let is_theirs = everything && owner.as_ref().is_some_and(|owner| who.is(owner));
        match item.kind {
            // it stays where it is, locked
            RefKind::Mailbox => (is_theirs || asked.iter().any(|one| one.same(item))) && !is_locked(book, job, item),
            // somebody decided for each key whether it goes
            RefKind::DeployKey => asked.iter().any(|one| one.same(item)),
            // a mail server gives the number of one that went to a new one, which has another name
            RefKind::AppPassword | RefKind::ApiKey | RefKind::MailApp | RefKind::MailGrant => {
                (is_theirs && !entry.person.as_deref().is_some_and(is_handed_over)) || asked.contains(&item)
            }
            RefKind::SshKey | RefKind::OrderKey | RefKind::SiteMember | RefKind::Machine | RefKind::DriveMember | RefKind::PageSender => is_theirs || was_taken(item, owner.as_ref()),
            // no place lists these
            RefKind::AdminPassword | RefKind::PreviewLinks | RefKind::ServerAccount => false,
        }
    };
    let mut left: Vec<Ref> = seen.entries.iter().filter(|entry| is_left(entry)).map(|entry| entry.item.clone()).collect();
    // a key that is in no file any more can still have a session that it opened
    if let Sessions::Of(open) = &seen.sessions {
        let of_theirs = book.gone.iter().filter(|gone| gone.place == *place && gone.item.kind == RefKind::SshKey && open.contains(&gone.item.id) && was_taken(&gone.item, None));
        for gone in of_theirs {
            if !left.iter().any(|item| item.same(&gone.item)) {
                left.push(gone.item.clone());
            }
        }
    }
    left
}

struct Builder<'a> {
    ws: &'a Workspace,
    book: &'a Book,
    looks: &'a Looks,
    person: &'a Person,
    who: Who,
    plan: Plan,
}

impl Builder<'_> {
    /// What is known to be theirs at a place that did not answer.
    fn known_at(&self, place: &Place) -> Vec<Ref> {
        let mut items: Vec<Ref> = self.book.held_by(&self.who.id).filter(|h| h.place == *place).map(|h| h.item.clone()).collect();
        if let Place::Mail { server } = place {
            items.extend(cared_for(self.book, &self.who, server).into_iter().filter(|c| !items.iter().any(|i| i.same(c))).collect::<Vec<_>>());
        }
        items
    }

    /// Whether the person could be at a place that did not answer.
    fn may_be_at(&self, place: &Place) -> bool {
        match place {
            // whoever ran the server may have left something at any mailbox of it
            Place::Mail { server } => self.person.role.allows(Action::ManageServers) || self.person.mail.as_ref().is_some_and(|mail| mail.mailbox != Mailbox::No && mail.domain.name().and_then(|domain| mail_server(self.ws, domain)).as_deref() == Some(server)),
            // the list of the keys names accounts: whoever never opened the workspace made none
            Place::DeployKeys { .. } => self.person.account.is_some(),
            _ => true,
        }
    }

    fn place(&mut self, place: &Place, choice: &Choice) {
        let admin = self.person.role.allows(Action::ManageServers);
        // these two name nobody: whoever ran the servers may know them
        let item = match place {
            Place::MailAdmin { .. } => Some(Ref::new(RefKind::AdminPassword, "", "")),
            Place::Previews { .. } => Some(Ref::new(RefKind::PreviewLinks, "", "")),
            _ => None,
        };
        if let Some(item) = item {
            if admin {
                self.plan.steps.push(Work::Take { place: place.clone(), items: vec![item], whole: false });
            }
            return;
        }
        let seen = match self.looks.get(place) {
            Some(Ok(seen)) => seen,
            other => {
                let known = self.known_at(place);
                if self.may_be_at(place) || !known.is_empty() {
                    self.plan.steps.push(Work::Look { place: place.clone(), items: known });
                    if let Some(Err(off)) = other {
                        self.plan.off.push((place.clone(), off.why.clone()));
                    }
                }
                return;
            }
        };
        let (mut works, foreign) = at_place(self.ws, self.book, place, seen, Leaver { who: &self.who, admin }, &[]);
        let goes: Vec<Ref> = foreign.iter().filter(|e| !choice.spare.iter().any(|s| s.same(&e.item))).map(|e| e.item.clone()).collect();
        if !goes.is_empty() {
            match works.first_mut() {
                Some(Work::Take { items, .. }) => items.extend(goes),
                _ => works.insert(0, Work::Take { place: place.clone(), items: goes, whole: true }),
            }
        }
        self.plan.foreign.extend(foreign.into_iter().map(|e| (place.clone(), e)));
        if let Some(Work::Take { items, .. }) = works.first_mut() {
            self.accounts(place, seen, choice, items);
        }
        self.plan.steps.extend(works);
    }

    /// Decides what happens to each account the person's keys can sign in to. An account used only by this person has all its programs ended.
    /// A shared account goes into [`Plan::shared`], and its services keep running unless ending everything was chosen.
    fn accounts(&mut self, place: &Place, seen: &Seen, choice: &Choice, items: &mut Vec<Ref>) {
        for account in &seen.accounts {
            let theirs = account.keys.iter().any(|key| items.iter().any(|i| i.kind == RefKind::SshKey && i.id == *key));
            let Some(everything) = account.everything().filter(|_| theirs) else { continue };
            match account.usage {
                AccountUse::OnePerson => items.push(everything),
                AccountUse::Shared => {
                    if choice.everything.iter().any(|(at, one)| at == place && one.same(&everything)) {
                        items.push(everything.clone());
                    }
                    self.plan.shared.push((place.clone(), everything));
                }
                AccountUse::Ours => {}
            }
        }
    }

    /// What the person may know and no program can change.
    fn known(&mut self, now: u64) {
        let ws = self.ws;
        let shared_files = !ws.drive.bucket.is_empty() || self.looks.keys().any(|p| matches!(p, Place::Drive { .. }));
        if !ws.drive.bucket.is_empty() {
            self.plan.steps.push(Work::Hand(Hand::BucketKey { bucket: ws.drive.bucket.clone() }));
        }
        if shared_files {
            self.plan.steps.push(Work::Hand(Hand::FileLinks { until: now.saturating_add(FILE_LINK_SECONDS) }));
        }
        self.plan.steps.push(Work::Hand(Hand::Rooms));
        if self.person.member.is_some() {
            self.plan.steps.push(Work::Hand(Hand::SharedPlace));
        }
        if self.person.role.allows(Action::ManageServers) {
            self.plan.steps.extend(admin_knows(ws));
        }
    }
}

/// What somebody who ran the servers may know and keep.
fn admin_knows(ws: &Workspace) -> Vec<Work> {
    let mut out = Vec::new();
    if ws.pages.list.iter().any(|p| p.mode == PageMode::Proxy) {
        out.push(Work::Hand(Hand::SigningKeys));
    }
    let providers: BTreeSet<&str> = ws.domains.iter().filter_map(|d| d.provider.as_deref()).filter(|p| !p.is_empty()).collect();
    out.extend(providers.into_iter().map(|name| Work::Hand(Hand::Provider { name: name.to_string() })));
    out.extend(ws.databases.list.iter().map(|d| Work::Hand(Hand::Database { name: d.name.clone() })));
    out.extend(ws.runners.secrets.iter().map(|secret| Work::Hand(Hand::RunnerSecret { name: secret.name.clone() })));
    out
}

fn in_order(mut plan: Plan) -> Plan {
    plan.steps.sort_by_key(Work::phase);
    plan.steps.truncate(MAX_STEPS);
    plan
}

/// What is taken away when a person leaves.
///
/// # Errors
///
/// The person is unknown.
pub fn plan_removal(ws: &Workspace, book: &Book, looks: &Looks, places: &[Place], person: &str, choice: &Choice, now: u64) -> Outcome<Plan> {
    let person = ws.person(person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?;
    let mut builder = Builder { ws, book, looks, person, who: person.who(), plan: Plan::default() };
    for place in places {
        builder.place(place, choice);
    }
    builder.known(now);
    Ok(in_order(builder.plan))
}

/// What is taken away when one device of a person is lost: the things on that device and nothing
/// else. The person keeps the rest.
///
/// A mail server does not say on which device a sign-in is: with a mailbox there is one step for a person.
#[must_use]
pub fn plan_device(ws: &Workspace, person: &str, device: &str) -> Plan {
    let book = &ws.access;
    let mut by_place: BTreeMap<Place, Vec<Ref>> = BTreeMap::new();
    for held in book.held_by(&ws.key_of(person)).filter(|h| !device.is_empty() && h.device.eq_ignore_ascii_case(device)) {
        by_place.entry(held.place.clone()).or_default().push(held.item.clone());
    }
    let mut plan = Plan::default();
    for (place, items) in by_place {
        if let Place::Drive { id } = &place {
            plan.steps.push(Work::Hand(Hand::DriveKey { id: id.clone() }));
        }
        plan.steps.push(Work::Take { place, items, whole: false });
    }
    if let Some(address) = ws.person(person).filter(|p| p.may_have_mailbox()).and_then(Person::address) {
        plan.steps.push(Work::Hand(Hand::DeviceMail { address }));
    }
    in_order(plan)
}

/// What is at the sites and concerns a lost device: the deploy keys that the person made. No list says on which device a copy is.
#[derive(Clone, Copy)]
pub struct Sites<'a> {
    pub looks: &'a Looks,
    pub places: &'a [Place],
    pub choice: &'a Choice,
}

/// [`plan_device`], and the deploy keys that the person made: they are decided on, as when the person leaves.
#[must_use]
pub fn plan_lost(ws: &Workspace, person: &str, device: &str, sites: Sites<'_>) -> Plan {
    let mut plan = plan_device(ws, person, device);
    let Some(who) = ws.person(person).filter(|person| person.account.is_some()).map(Person::who) else {
        return plan;
    };
    for place in sites.places.iter().filter(|place| matches!(place, Place::DeployKeys { .. })) {
        let Some(Ok(seen)) = sites.looks.get(place) else {
            plan.steps.push(Work::Look { place: place.clone(), items: Vec::new() });
            continue;
        };
        let (_, theirs) = at_place(ws, &ws.access, place, seen, Leaver { who: &who, admin: false }, &[]);
        let goes: Vec<Ref> = theirs.iter().filter(|e| !sites.choice.spare.iter().any(|s| s.same(&e.item))).map(|e| e.item.clone()).collect();
        if !goes.is_empty() {
            plan.steps.push(Work::Take { place: place.clone(), items: goes, whole: false });
        }
        plan.foreign.extend(theirs.into_iter().map(|e| (place.clone(), e)));
    }
    in_order(plan)
}

/// What a change of the lists (a group, a role, a rule) takes away: per person, the places they
/// had access to before and do not have after. Nothing for a change that only gives access. The same
/// lists on two days are a change too: a membership may end on a day.
#[must_use]
pub fn plan_change(before: (&Workspace, u32), after: (&Workspace, u32), looks: &Looks, places: &[Place]) -> Vec<(String, Plan)> {
    let ((before, day), (after, today)) = (before, after);
    let book = &before.access;
    let mut found: BTreeMap<String, Plan> = BTreeMap::new();
    let lost = |person: &str, place: &Place| wanted(before, book, person, place, day) && !wanted(after, &after.access, person, place, today);
    for place in places {
        let mut items: BTreeMap<String, Vec<Ref>> = BTreeMap::new();
        if let Some(Ok(seen)) = looks.get(place) {
            for entry in &seen.entries {
                if let Some(owner) = book.owner_of(place, entry) {
                    items.entry(before.key_of(&owner)).or_default().push(entry.item.clone());
                }
            }
        } else {
            for held in book.holdings.iter().filter(|h| h.place == *place) {
                items.entry(held.person.clone()).or_default().push(held.item.clone());
            }
        }
        // the look may be from before they came in: everybody who leaves the group of a place is tried there
        if let Some(group) = book.group_of(place).or_else(|| after.access.group_of(place)) {
            for member in before.members_of(group, Closure::Effective, day) {
                items.entry(member.person).or_default();
            }
        }
        for (person, refs) in items {
            // a mailbox belongs to the person, not to a group
            if matches!(place, Place::Mail { .. }) || !lost(&person, place) {
                continue;
            }
            let plan = found.entry(person).or_default();
            plan.steps.push(if refs.is_empty() || !matches!(looks.get(place), Some(Ok(_))) { Work::Look { place: place.clone(), items: refs } } else { Work::Take { place: place.clone(), items: refs, whole: true } });
            if let Place::Drive { id } = place {
                plan.steps.push(Work::Hand(Hand::DriveKey { id: id.clone() }));
            }
            if let Some(Err(off)) = looks.get(place) {
                plan.off.push((place.clone(), off.why.clone()));
            }
        }
        // a person who may not run servers any more knows what an admin knows
        if matches!(place, Place::MailAdmin { .. } | Place::Previews { .. }) {
            let kind = if matches!(place, Place::MailAdmin { .. }) { RefKind::AdminPassword } else { RefKind::PreviewLinks };
            for person in before.people.iter().filter(|p| p.role.allows(Action::ManageServers)).map(|p| p.id.clone()) {
                if lost(&person, place) {
                    found.entry(person).or_default().steps.push(Work::Take { place: place.clone(), items: vec![Ref::new(kind, "", "")], whole: false });
                }
            }
        }
    }
    let runs = |ws: &Workspace, person: &str| ws.person(person).is_some_and(|p| p.role.allows(Action::ManageServers));
    for person in before.people.iter().map(|p| p.id.clone()).filter(|p| runs(before, p) && !runs(after, p)) {
        let knows = admin_knows(before);
        if !knows.is_empty() {
            found.entry(person).or_default().steps.extend(knows);
        }
    }
    for (person, work) in stricter_rules((before, day), (after, today), looks) {
        found.entry(person).or_default().steps.push(work);
    }
    found.into_iter().map(|(person, plan)| (person, in_order(plan))).collect()
}

/// The rules that come to something at a system today: the length of a sign-in is set at the sites, the
/// other two ask a person. The rest is kept and shown, and no system reads it.
pub static RULES_AT_WORK: [PolicyField; 3] = [PolicyField::CredentialHours, PolicyField::MaxDevices, PolicyField::SsoRequired];

/// What stricter rules ask of the people they newly hold for. No system can do these by itself: which of
/// the devices goes is the person's choice, and the company's login is set up at the site. Only a rule or
/// the tree of the groups that changed asks: a person who joins a group is not asked about.
fn stricter_rules((before, day): (&Workspace, u32), (after, today): (&Workspace, u32), looks: &Looks) -> Vec<(String, Work)> {
    let book = &after.access;
    let rules = |person: &str| (before.policy_of_person(person, day), after.policy_of_person(person, today));
    let here = |person: &str| before.person(person).is_some() && after.person(person).is_some();
    let mut out = Vec::new();
    if before.groups.groups == after.groups.groups && before.groups.account_policy == after.groups.account_policy {
        return out;
    }
    // only the people who have something are asked about, not everybody of a big company
    let holders: BTreeSet<String> = book.holdings.iter().map(|h| h.person.clone()).collect();
    for person in holders.into_iter().filter(|p| here(p)) {
        let ((was, is), count) = (rules(&person), book.devices_of(&person).len());
        if is.max_devices < was.max_devices && count > usize::from(is.max_devices) {
            out.push((person, Work::Hand(Hand::Devices { count, max: is.max_devices })));
        }
    }
    for (place, look) in looks {
        let (Place::Site { host, .. }, Ok(seen)) = (place, look) else { continue };
        let members: BTreeSet<String> = seen.entries.iter().filter_map(|e| book.owner_of(place, e)).map(|p| before.key_of(&p)).collect();
        for person in members.into_iter().filter(|p| here(p)) {
            let (was, is) = rules(&person);
            if is.sso_required && !was.sso_required {
                out.push((person, Work::Hand(Hand::CompanyLogin { host: host.clone() })));
            }
        }
    }
    out
}

/// The sites whose sign-ins last longer than the rules of the people in them allow, with the hours
/// they may last. Only a place that was looked at can say.
#[must_use]
pub fn plan_hours(ws: &Workspace, book: &Book, looks: &Looks, today: u32) -> Vec<(Place, u64)> {
    let mut out = Vec::new();
    for (place, look) in looks {
        let (Place::Site { .. }, Ok(seen)) = (place, look) else { continue };
        let Some(hours) = seen.hours else { continue };
        let allowed = seen
            .entries
            .iter()
            .filter_map(|e| book.owner_of(place, e))
            .filter(|person| wanted(ws, book, person, place, today))
            .map(|person| u64::from(ws.policy_of_person(&person, today).credential_hours))
            .min();
        if let Some(allowed) = allowed.filter(|a| *a < hours) {
            out.push((place.clone(), allowed));
        }
    }
    out
}

/// Who is at a place that is for one group and is not in that group: found by a look, whenever they came in.
/// They may be there on purpose, so nothing goes by itself: the screen names them and asks.
#[must_use]
pub fn strangers(ws: &Workspace, book: &Book, looks: &Looks, today: u32) -> Vec<(String, Vec<Work>)> {
    let mut out = Vec::new();
    for (place, look) in looks {
        let (Some(_), Ok(seen)) = (book.group_of(place).filter(|g| ws.groups.get(g).is_some()), look) else { continue };
        let mut theirs: BTreeMap<String, Vec<Ref>> = BTreeMap::new();
        for entry in &seen.entries {
            if let Some(owner) = book.owner_of(place, entry).filter(|o| ws.person(o).is_some() && !wanted(ws, book, o, place, today)) {
                theirs.entry(ws.key_of(&owner)).or_default().push(entry.item.clone());
            }
        }
        out.extend(theirs.into_iter().map(|(person, items)| {
            let key = if let Place::Drive { id } = place { Some(Work::Hand(Hand::DriveKey { id: id.clone() })) } else { None };
            (person, std::iter::once(Work::Take { place: place.clone(), items, whole: true }).chain(key).collect())
        }));
    }
    out
}

/// Whether a successor has to be named: there is a mailbox (their own, a shared one, one kept for them), or a
/// group that has nobody to take over.
#[must_use]
pub fn needs_successor(ws: &Workspace, person: &str, today: u32) -> bool {
    let mailbox = ws.person(person).is_some_and(|p| p.may_have_mailbox() || ws.servers.iter().any(|s| !cared_for(&ws.access, &p.who(), &s.id).is_empty()));
    let groups = ws.offboard_plan(person, today).is_ok_and(|p| p.handed_over.iter().any(|(_, to)| to.is_none()));
    mailbox || groups
}

/// The people who may take over from `person`.
#[must_use]
pub fn successors<'a>(ws: &'a Workspace, person: &str) -> Vec<&'a Person> {
    ws.people.iter().filter(|p| p.role != Role::Guest && !p.is(person)).collect()
}

/// The role a successor gets in a group that has no owner left.
pub(crate) const SUCCESSOR_ROLE: GroupRole = GroupRole::Owner;

/// The cause of a change of a list as the log says it.
#[must_use]
pub fn cause_words(cause: &Cause) -> Words {
    match cause {
        Cause::Device(name) => Words::new(cause.label()).arg("device", name),
        _ => Words::new(cause.label()),
    }
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod plan_test;
