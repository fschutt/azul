//! Who should have access, and what is taken away when that changes. Pure: no clock, no network.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    access::{
        judge::{self, Found},
        model::{AccountUse, Book, Cause, Entry, Hand, Job, Place, Ref, RefKind, Seen, Work, MAX_DECIDED},
        seam::Off,
        way::{Decided, WayIn, Whose, Word},
        work::New,
    },
    admin_model::{Action, Id, Person, Role, ServerRole, Who, Workspace},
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

/// The list of the drives that this computer has.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Drives {
    /// The file could not be read, or nobody read it yet.
    #[default]
    NotRead,
    Of(Vec<String>),
}

/// The places of a workspace.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Places {
    pub list: Vec<Place>,
    /// Whether a drive that is not in `list` is none of this computer's.
    pub knows_drives: bool,
}

/// Every place of the workspace that lets people in.
#[must_use]
pub fn places(ws: &Workspace, book: &Book, drives: &Drives) -> Places {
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
    if ws.people.iter().any(|person| person.member.is_some()) {
        out.insert(Place::Shared);
    }
    let knows_drives = match drives {
        Drives::NotRead => false,
        Drives::Of(ids) => {
            out.extend(ids.iter().map(|id| Place::Drive { id: id.clone() }));
            true
        }
    };
    let listed = Places { list: out.iter().cloned().collect(), knows_drives };
    // a place somebody is known to be at counts, except when nobody can ask it any more
    out.extend(book.holdings.iter().map(|h| h.place.clone()).filter(|place| !is_gone(ws, place, &listed)));
    Places { list: out.into_iter().collect(), knows_drives }
}

/// Whether the place left the workspace, so that nobody can ask it: a server or a page that was removed, a drive that this computer does not have any more.
#[must_use]
pub fn is_gone(ws: &Workspace, place: &Place, all: &Places) -> bool {
    match place {
        Place::Mail { server } | Place::MailAdmin { server } | Place::Shell { server } => ws.server(server).is_none(),
        Place::Site { .. } | Place::Previews { .. } | Place::DeployKeys { .. } => !all.list.contains(place),
        Place::Drive { .. } => all.knows_drives && !all.list.contains(place),
        // there is one of each, and it is asked wherever the workspace is
        Place::Mesh | Place::Pages | Place::Shared => false,
    }
}

/// The places that the removal of a person reads: all that there are now, without the ones where only somebody who ran the servers can have something.
#[must_use]
pub(crate) fn removal_places(ws: &Workspace, who: &Who, admin: bool, member: Option<&str>, all: &Places) -> Vec<Place> {
    let had_account = ws.person(&who.id).is_some_and(|person| person.account.is_some()) || ws.access.left_accounts.iter().any(|left| left.person == who.id);
    let concerns = |place: &&Place| match place {
        Place::MailAdmin { .. } | Place::Previews { .. } => admin,
        // the list of the keys names accounts: whoever never opened the workspace made none
        Place::DeployKeys { .. } => had_account,
        Place::Mail { .. } | Place::Site { .. } | Place::Shell { .. } | Place::Mesh | Place::Drive { .. } | Place::Pages | Place::Shared => true,
    };
    let mut out: Vec<Place> = all.list.iter().filter(concerns).filter(|place| !is_gone(ws, place, all)).cloned().collect();
    // they can have been the last member that this workspace has in its list
    if member.is_some() && !out.contains(&Place::Shared) {
        out.push(Place::Shared);
    }
    out
}

/// Whether the person runs the servers.
#[must_use]
pub fn is_admin(ws: &Workspace, person: &str) -> bool {
    ws.person(person).is_some_and(|found| found.role.allows(Action::ManageServers))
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
        Place::Mail { .. } | Place::Site { .. } | Place::Mesh | Place::Drive { .. } | Place::DeployKeys { .. } | Place::Shared => true,
    }
}

/// [`wanted`] for the one a piece of work was about, who may have left. A place that knows people by their mail address means whoever has it now. A
/// key, a machine or a login is the one person's it was taken from: somebody new with the address of an administrator who left does not bring back
/// the key of that administrator.
#[must_use]
pub fn wanted_who(ws: &Workspace, book: &Book, who: &Who, place: &Place, today: u32) -> bool {
    let person = match place {
        Place::Mail { .. } | Place::Site { .. } | Place::Pages | Place::Drive { .. } => ws.person_who(who),
        Place::Shell { .. } | Place::MailAdmin { .. } | Place::Previews { .. } | Place::Mesh | Place::DeployKeys { .. } | Place::Shared => ws.person(&who.id),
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
        // The place of these says how they are asked about ([`judge`]).
        RefKind::AppPassword
        | RefKind::ApiKey
        | RefKind::Passkey
        | RefKind::MailApp
        | RefKind::MailGrant
        | RefKind::MailSends
        | RefKind::MailRights
        | RefKind::AdminPassword
        | RefKind::Preview
        | RefKind::DeployKey
        | RefKind::ServerAccount
        | RefKind::Session
        | RefKind::Starts
        | RefKind::KeySource
        | RefKind::PasswordSignIn
        | RefKind::Member
        | RefKind::Computer
        | RefKind::Invitation => false,
    }
}

/// What a job will do, for the sheet: what the last looks say, by the same rules as the job ([`judge::ways_in`]).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Plan {
    /// The places that the job reads.
    pub places: Vec<Place>,
    /// What is there now, by place: what goes, and what is asked about.
    pub ways: Vec<(Place, Found)>,
    /// What a person does at systems that the workspace cannot read.
    pub tasks: Vec<Hand>,
    /// The places that gave no answer or showed only a part. They are read until they do.
    pub off: Vec<(Place, Words)>,
    /// The person ran the servers and does not any more.
    pub admin: bool,
    /// Shared accounts, such as `deploy`, that a removed key could sign in to. Everybody is signed out there. Its services keep running, unless a person says
    /// that all its programs end.
    pub shared: Vec<(Place, Ref)>,
}

impl Plan {
    /// Whether there is nothing to do.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.places.is_empty() && self.tasks.is_empty()
    }

    /// The things that a person decides about before the job begins ([`RefKind::is_asked_first`]).
    pub fn asked_first(&self) -> impl Iterator<Item = (&Place, &Found)> {
        self.ways.iter().filter(|(_, found)| found.whose == Whose::Nobodys && found.item.kind.is_asked_first()).map(|(place, found)| (place, found))
    }
}

/// What was answered on the sheet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    pub answers: Vec<(WayIn, Word)>,
}

impl Choice {
    #[must_use]
    pub fn of(&self, place: &Place, item: &Ref) -> Option<Word> {
        self.answers.iter().find(|(way, _)| way.is(place, item)).map(|(_, word)| *word)
    }

    /// The newest answer counts.
    pub fn set(&mut self, way: WayIn, word: Word) {
        self.answers.retain(|(known, _)| !known.same(&way));
        self.answers.push((way, word));
    }

    fn decided(&self, by: &str, now: u64) -> Vec<Decided> {
        self.answers.iter().take(MAX_DECIDED).map(|(way, word)| Decided { way: way.clone(), word: *word, by: by.to_string(), at: now }).collect()
    }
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

/// What the looks say about the person of `job`, which nobody has begun yet.
fn read(ws: &Workspace, job: &Job, looks: &Looks, today: u32) -> Plan {
    let mut plan = Plan { places: job.places.iter().map(|at| at.place.clone()).collect(), admin: job.admin, ..Plan::default() };
    plan.tasks.extend(job.steps.iter().filter_map(|step| if let Work::Hand(hand) = &step.work { Some(hand.clone()) } else { None }));
    for place in &plan.places.clone() {
        let seen = match looks.get(place) {
            Some(Ok(seen)) => seen,
            Some(Err(off)) => {
                plan.off.push((place.clone(), off.why.clone()));
                continue;
            }
            None => continue,
        };
        let judged = judge::ways_in(ws, job, place, seen, today);
        plan.off.extend(judged.part.into_iter().map(|why| (place.clone(), why)));
        plan.tasks.extend(judged.tasks);
        for account in seen.accounts.iter().filter(|account| account.usage == AccountUse::Shared) {
            let opens = |found: &Found| found.whose == Whose::Theirs && found.item.kind == RefKind::SshKey && account.keys.contains(&found.item.id);
            if let (true, Some(everything)) = (judged.ways.iter().any(opens), account.everything()) {
                plan.shared.push((place.clone(), everything));
            }
        }
        plan.ways.extend(judged.ways.into_iter().filter(|found| found.whose != Whose::WithAnother).map(|found| (place.clone(), found)));
    }
    plan.ways.sort_by_key(|(_, found)| found.item.kind.phase());
    plan.tasks.sort_by_key(|hand| Work::Hand(hand.clone()).phase());
    plan
}

/// What the person who leaves may know and no program can change.
fn knows(ws: &Workspace, person: &Person, all: &Places, now: u64) -> Vec<Hand> {
    let mut out = Vec::new();
    if !ws.drive.bucket.is_empty() {
        out.push(Hand::BucketKey { bucket: ws.drive.bucket.clone() });
    }
    if !ws.drive.bucket.is_empty() || all.list.iter().any(|place| matches!(place, Place::Drive { .. })) {
        out.push(Hand::FileLinks { until: now.saturating_add(FILE_LINK_SECONDS) });
    }
    out.push(Hand::Rooms);
    if person.role.allows(Action::ManageServers) {
        out.extend(admin_knows(ws));
    }
    out
}

/// What somebody who ran the servers may know and keep.
fn admin_knows(ws: &Workspace) -> Vec<Hand> {
    let mut out = Vec::new();
    if ws.pages.list.iter().any(|p| p.mode == PageMode::Proxy) {
        out.push(Hand::SigningKeys);
    }
    let mail: BTreeSet<String> = ws.domains.iter().filter_map(|domain| mail_server(ws, &domain.name)).collect();
    out.extend(mail.into_iter().map(|server| Hand::MailPasswords { server }));
    let providers: BTreeSet<&str> = ws.domains.iter().filter_map(|d| d.provider.as_deref()).filter(|p| !p.is_empty()).collect();
    out.extend(providers.into_iter().map(|name| Hand::Provider { name: name.to_string() }));
    out.extend(ws.databases.list.iter().map(|d| Hand::Database { name: d.name.clone() }));
    out.extend(ws.runners.secrets.iter().map(|secret| Hand::RunnerSecret { name: secret.name.clone() }));
    out
}

/// The job for a person who leaves, before anything was read.
pub(crate) fn removal_of(ws: &Workspace, person: &Person, choice: &Choice, all: &Places, by: &str, now: u64) -> New {
    let (who, admin) = (person.who(), person.role.allows(Action::ManageServers));
    let at_server = |server: &str| {
        let place = Place::Mail { server: server.to_string() };
        cared_for(&ws.access, &who, server).into_iter().map(move |mailbox| WayIn::new(&place, mailbox)).collect::<Vec<WayIn>>()
    };
    New {
        member: person.member.clone(),
        admin,
        about: ws.servers.iter().flat_map(|server| at_server(&server.id)).collect(),
        decided: choice.decided(by, now),
        places: removal_places(ws, &who, admin, person.member.as_deref(), all),
        works: knows(ws, person, all, now).into_iter().map(Work::Hand).collect(),
        ..New::of(Cause::Removed, who.clone(), &person.name, by)
    }
}

/// What is taken away when a person leaves.
///
/// # Errors
///
/// The person is unknown.
pub fn plan_removal(ws: &Workspace, looks: &Looks, places: &Places, person: &str, choice: &Choice, now: u64) -> Outcome<Plan> {
    let person = ws.person(person).ok_or_else(|| Words::new("azworkspace-model-unknown").arg("what", person))?;
    Ok(read(ws, &removal_of(ws, person, choice, places, "", now).job(Id::new(), now), looks, ws.access.day))
}

/// What the systems say about a lost device: the deploy keys that the person made, and their computers in the shared workspace. No list says on which device a
/// copy of a deploy key is.
#[derive(Clone, Copy)]
pub struct Sites<'a> {
    pub looks: &'a Looks,
    pub places: &'a [Place],
    pub choice: &'a Choice,
}

/// The job for a lost device: the things on that device and nothing else. The person keeps the rest.
///
/// A mail server does not say on which device a sign-in is: with a mailbox there is one step for a person.
pub(crate) fn lost_of(ws: &Workspace, person: &Person, device: &str, sites: Sites<'_>, by: &str, now: u64) -> New {
    let about: Vec<WayIn> = ws.access.held_by(&person.id).filter(|h| !device.is_empty() && h.device.eq_ignore_ascii_case(device)).map(|held| WayIn::new(&held.place, held.item.clone())).collect();
    let mut places: BTreeSet<Place> = about.iter().map(|way| way.place.clone()).collect();
    let of_them = |entry: &Entry| entry.person.as_deref().is_some_and(|named| person.is(named) || person.member.as_deref() == Some(named));
    // a place that shows nothing of the person has nothing on the device either
    let may_have = |place: &Place| match (place, sites.looks.get(place)) {
        (Place::DeployKeys { .. }, _) if person.account.is_none() => false,
        (Place::Shared, _) if person.member.is_none() => false,
        (Place::DeployKeys { .. }, Some(Ok(seen))) => seen.entries.iter().any(|entry| ws.access.owner_of(place, entry).is_some_and(|owner| person.is(&owner))),
        (Place::Shared, Some(Ok(seen))) => seen.entries.iter().any(|entry| entry.item.kind == RefKind::Computer && of_them(entry)),
        (Place::DeployKeys { .. } | Place::Shared, Some(Err(_)) | None) => true,
        _ => false,
    };
    places.extend(sites.places.iter().filter(|place| may_have(place)).cloned());
    let mailbox = person.may_have_mailbox().then(|| person.address()).flatten();
    New {
        member: person.member.clone(),
        about,
        decided: sites.choice.decided(by, now),
        places: places.into_iter().collect(),
        works: mailbox.into_iter().map(|address| Work::Hand(Hand::DeviceMail { address })).collect(),
        ..New::of(Cause::Device(device.to_string()), person.who(), &person.name, by)
    }
}

/// What is taken away when one device of a person is lost.
#[must_use]
pub fn plan_lost(ws: &Workspace, person: &str, device: &str, sites: Sites<'_>) -> Plan {
    let Some(person) = ws.person(person) else { return Plan::default() };
    read(ws, &lost_of(ws, person, device, sites, "", 0).job(Id::new(), 0), sites.looks, ws.access.day)
}

/// What a change of the lists (a group, a role, a rule) takes away: per person, the places they
/// had access to before and do not have after. Nothing for a change that only gives access. The same
/// lists on two days are a change too: a membership may end on a day.
///
/// Whoever does not run the servers any more loses what an administrator loses who leaves: the password of the mail server is made new, the preview links end,
/// and what an administrator can leave behind on other mailboxes is asked about.
#[must_use]
pub fn plan_change(before: (&Workspace, u32), after: (&Workspace, u32), looks: &Looks, places: &[Place]) -> Vec<(String, Plan)> {
    let ((before, day), (after, today)) = (before, after);
    let book = &before.access;
    let lost = |person: &str, place: &Place| wanted(before, book, person, place, day) && !wanted(after, &after.access, person, place, today);
    let mut found: BTreeMap<String, BTreeSet<Place>> = BTreeMap::new();
    for place in places {
        let mut there: BTreeSet<String> = BTreeSet::new();
        if let Some(Ok(seen)) = looks.get(place) {
            there.extend(seen.entries.iter().filter_map(|entry| book.owner_of(place, entry)).map(|owner| before.key_of(&owner)));
        } else {
            there.extend(book.holdings.iter().filter(|h| h.place == *place).map(|held| held.person.clone()));
        }
        // the look may be from before they came in: everybody who leaves the group of a place is tried there
        if let Some(group) = book.group_of(place).or_else(|| after.access.group_of(place)) {
            there.extend(before.members_of(group, Closure::Effective, day).into_iter().map(|member| member.person));
        }
        for person in there {
            // a mailbox belongs to the person, not to a group
            if !matches!(place, Place::Mail { .. }) && lost(&person, place) {
                found.entry(person).or_default().insert(place.clone());
            }
        }
    }
    let was_admin: BTreeSet<String> = before.people.iter().map(|p| p.id.clone()).filter(|p| is_admin(before, p) && !is_admin(after, p)).collect();
    for person in &was_admin {
        let theirs = found.entry(person.clone()).or_default();
        // on the mailboxes of others and at the servers they can have left something that no list names
        theirs.extend(places.iter().filter(|place| matches!(place, Place::Mail { .. }) || lost(person, place)).cloned());
    }
    let mut tasks: BTreeMap<String, Vec<Hand>> = BTreeMap::new();
    for person in &was_admin {
        tasks.entry(person.clone()).or_default().extend(admin_knows(before));
    }
    for (person, hand) in stricter_rules((before, day), (after, today), looks) {
        tasks.entry(person).or_default().push(hand);
    }
    let people: BTreeSet<String> = found.keys().chain(tasks.keys()).cloned().collect();
    let plan_of = |person: String| {
        let who = before.person(&person).map_or_else(|| Who { id: person.clone(), address: None }, Person::who);
        let new = New {
            admin: was_admin.contains(&person),
            places: found.get(&person).into_iter().flatten().cloned().collect(),
            works: tasks.get(&person).into_iter().flatten().cloned().map(Work::Hand).collect(),
            ..New::of(Cause::Changed, who, "", "")
        };
        let plan = read(after, &new.job(Id::new(), 0), looks, today);
        (person, plan)
    };
    people.into_iter().map(plan_of).filter(|(_, plan)| !plan.is_empty()).collect()
}

/// The rules that come to something at a system today: the length of a sign-in is set at the sites, the
/// other two ask a person. The rest is kept and shown, and no system reads it.
pub static RULES_AT_WORK: [PolicyField; 3] = [PolicyField::CredentialHours, PolicyField::MaxDevices, PolicyField::SsoRequired];

/// What stricter rules ask of the people they newly hold for. No system can do these by itself: which of
/// the devices goes is the person's choice, and the company's login is set up at the site. Only a rule or
/// the tree of the groups that changed asks: a person who joins a group is not asked about.
fn stricter_rules((before, day): (&Workspace, u32), (after, today): (&Workspace, u32), looks: &Looks) -> Vec<(String, Hand)> {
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
            out.push((person, Hand::Devices { count, max: is.max_devices }));
        }
    }
    for (place, look) in looks {
        let (Place::Site { host, .. }, Ok(seen)) = (place, look) else { continue };
        let members: BTreeSet<String> = seen.entries.iter().filter_map(|e| book.owner_of(place, e)).map(|p| before.key_of(&p)).collect();
        for person in members.into_iter().filter(|p| here(p)) {
            let (was, is) = rules(&person);
            if is.sso_required && !was.sso_required {
                out.push((person, Hand::CompanyLogin { host: host.clone() }));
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
pub fn strangers(ws: &Workspace, book: &Book, looks: &Looks, today: u32) -> Vec<(String, Place)> {
    let mut out = Vec::new();
    for (place, look) in looks {
        let (Some(_), Ok(seen)) = (book.group_of(place).filter(|g| ws.groups.get(g).is_some()), look) else { continue };
        let is_stranger = |owner: &String| ws.person(owner).is_some() && !wanted(ws, book, owner, place, today);
        let there: BTreeSet<String> = seen.entries.iter().filter_map(|entry| book.owner_of(place, entry)).filter(is_stranger).map(|owner| ws.key_of(&owner)).collect();
        out.extend(there.into_iter().map(|person| (person, place.clone())));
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
