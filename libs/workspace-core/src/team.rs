//! What the people of a workspace share, as signed entries: who is in it, the groups, the servers, the pages, the rules of the runners, and which
//! machine may see which secret.
//!
//! The entries are the lines of one log of a space ([`SPACE`], [`LOG`]) of `azlin-space-kit`: it has the members, their keys, the join codes and
//! the removal, and it says of each line which member signed it and that this member could write then. This module has no drive and no key. It
//! judges what a line says ([`Team::take`]), finds what somebody changed ([`Team::changes`]), and puts what the others changed into the
//! [`Workspace`] of this computer ([`Team::merge`]).
//!
//! `workspace.json` stays the private file of one computer: it also holds what only this computer knows (which key it signs in with, what it saw
//! when it looked). Nothing of that is an entry, and no entry names a key or a file of this computer.
//!
//! **Who may say what.** Each line is judged by the state that the lines before it gave, as the window judges a press:
//!
//! | entry | who |
//! |---|---|
//! | a person | an administrator or an owner; nobody gives or takes a role above the own one; the last owner stays; a person adds the own account |
//! | a group, a membership | an administrator or an owner; whoever is an admin or an owner of the group or of one above it, as [`Workspace::can`] says |
//! | everything else | an administrator or an owner |
//!
//! A line with one change that its member may not make counts for nothing, whole. It stays in the log, and [`Team::refused`] names it: a program
//! that was changed wrote it.
//!
//! **An old list.** Nobody can tell a log that lost its newest lines from one that never had them, but a computer that has read further: it
//! remembers how far ([`Team::read`]) and the mark of that line, and takes no log that ends before it or has another line there.

use std::collections::BTreeMap;

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::{
    admin_model::{ConnectPath, Domain, Id, Mailbox, Person, Role, Server, ServerRole, Workspace},
    dns_records::{DkimKey, DmarcPolicy},
    group_policy::Policy,
    groups::{day_of, Group, GroupAction, GroupCtx, GroupRole, Groups, Membership},
    limits::Limits,
    networks::Network,
    pages::{Page, PageMode},
    runners::{AgentRef, RunnerSetting, SecretRef},
    ssh::HostKeyRecord,
    words::Words,
};

/// The space of the workspace, in the account that its people have.
pub static SPACE: &str = "workspace";
/// The log in it with the entries.
pub static LOG: &str = "entries";
/// The version of the form of a line.
const VERSION: u32 = 1;
/// The most bytes of one line: below what a log takes.
const LINE_BYTES: usize = 48 * 1024;
/// The most lines that are remembered as refused.
const MOST_REFUSED: usize = 100;

/// What an entry is about. The order is the one in which they are put into a workspace: what others name comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The name of the workspace. One, with an empty id.
    About,
    /// By address.
    Person,
    /// The rules for all groups. One, with an empty id.
    GroupRules,
    Group,
    /// `GROUP|ADDRESS`.
    Membership,
    Server,
    /// By name.
    Domain,
    Network,
    Page,
    /// The name of a secret that machines may see. Never its value.
    Secret,
    Agent,
    /// What the company decided about one runner, the secrets it may see among it. By the id of the server.
    Runner,
}

/// An entry by its kind and id.
pub type Key = (Kind, String);

/// One change of a line: the entry is so from now on, or, without a value, it is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub kind: Kind,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
}

#[derive(Serialize, Deserialize)]
struct Entry {
    v: u32,
    changes: Vec<Change>,
}

/// A line as the log gives it.
#[derive(Clone, Debug)]
pub struct Said<'a> {
    /// Its number in the log, from 1.
    pub number: u64,
    /// The id of the member who signed it.
    pub member: &'a str,
    /// Seconds since 1970, by the clock of the one who wrote it.
    pub at: u64,
    pub text: &'a str,
}

/// An entry that holds, and who said it last.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub value: Value,
    /// The id of the member.
    pub by: String,
    /// The number of the line.
    pub line: u64,
    /// The member who said it first, and when: who added a person, and since when.
    pub added_by: String,
    pub added_at: u64,
}

/// A line that counts for nothing, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub line: u64,
    pub by: String,
    pub why: Words,
}

/// The state that the lines of the log give.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Team {
    /// The id of the member who made the space: the owner until the list of people says who is one.
    pub founder: String,
    /// How many lines were read.
    pub read: u64,
    /// The mark of the last of them, as the log gives it: another line in its place shows.
    pub mark: String,
    #[serde(with = "held_entries")]
    entries: BTreeMap<Key, Held>,
    pub refused: Vec<Refused>,
}

/// JSON has no key that is a pair, so the entries are a list in the file.
mod held_entries {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{Held, Key};

    pub(super) fn serialize<S: Serializer>(entries: &BTreeMap<Key, Held>, to: S) -> Result<S::Ok, S::Error> {
        entries.iter().collect::<Vec<_>>().serialize(to)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<BTreeMap<Key, Held>, D::Error> {
        Ok(Vec::<(Key, Held)>::deserialize(from)?.into_iter().collect())
    }
}

// ---- the form of what is shared: what only one computer knows is not in it ----

#[derive(Serialize, Deserialize)]
struct SharedPerson {
    name: String,
    local_part: String,
    domain: String,
    role: Role,
    mailbox: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member: Option<String>,
}

#[derive(PartialEq, Serialize, Deserialize)]
struct SharedServer {
    name: String,
    host: String,
    port: u16,
    user: String,
    roles: Vec<ServerRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host_key: Option<HostKeyRecord>,
}

#[derive(Serialize, Deserialize)]
struct SharedDomain {
    mail_server: Option<Id>,
    path: ConnectPath,
    dmarc: DmarcPolicy,
    dkim: Vec<DkimKey>,
}

#[derive(Serialize, Deserialize)]
struct SharedPage {
    name: String,
    mode: PageMode,
    address: String,
    vms: Vec<Id>,
    networks: Vec<Id>,
    paused: bool,
    follow_newest: bool,
    pin_in_memory: bool,
}

#[derive(Serialize, Deserialize)]
struct SharedRules {
    policy: Policy,
    guest_membership_goes_up: bool,
}

fn value_of<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn read<T: DeserializeOwned>(value: &Value) -> Option<T> {
    serde_json::from_value(value.clone()).ok()
}

/// Everything of `workspace` that is shared.
#[must_use]
pub fn shared(workspace: &Workspace) -> BTreeMap<Key, Value> {
    let mut all = BTreeMap::new();
    let mut put = |kind: Kind, id: String, value: Value| drop(all.insert((kind, id), value));
    put(Kind::About, String::new(), value_of(&workspace.name));
    for person in &workspace.people {
        let shared = SharedPerson {
            name: person.name.clone(),
            local_part: person.local_part.clone(),
            domain: person.domain.clone(),
            role: person.role,
            mailbox: person.mailbox == Mailbox::Yes,
            // it is his to say, and only a member says something
            account: person.member.as_ref().and(person.account.clone()),
            member: person.member.clone(),
        };
        put(Kind::Person, person.address(), value_of(&shared));
    }
    let groups = &workspace.groups;
    put(Kind::GroupRules, String::new(), value_of(&SharedRules { policy: groups.account_policy.clone(), guest_membership_goes_up: groups.guest_membership_goes_up }));
    for group in &groups.groups {
        put(Kind::Group, group.id.clone(), value_of(group));
    }
    for membership in &groups.memberships {
        put(Kind::Membership, format!("{}|{}", membership.group, membership.person), value_of(membership));
    }
    for server in &workspace.servers {
        put(Kind::Server, server.id.clone(), value_of(&shared_server(server)));
    }
    for domain in &workspace.domains {
        let shared = SharedDomain { mail_server: domain.mail_server.clone(), path: domain.path, dmarc: domain.dmarc, dkim: domain.dkim.clone() };
        put(Kind::Domain, domain.name.clone(), value_of(&shared));
    }
    for network in &workspace.networks.list {
        put(Kind::Network, network.id.clone(), value_of(network));
    }
    for page in &workspace.pages.list {
        let shared = SharedPage {
            name: page.name.clone(),
            mode: page.mode,
            address: page.address.clone(),
            vms: page.vms.clone(),
            networks: page.networks.clone(),
            paused: page.paused,
            follow_newest: page.follow_newest,
            pin_in_memory: page.pin_in_memory,
        };
        put(Kind::Page, page.id.clone(), value_of(&shared));
    }
    for secret in &workspace.runners.secrets {
        put(Kind::Secret, secret.id.clone(), value_of(secret));
    }
    for agent in &workspace.runners.agents {
        put(Kind::Agent, agent.id.clone(), value_of(agent));
    }
    for setting in &workspace.runners.settings {
        put(Kind::Runner, setting.runner.clone(), value_of(setting));
    }
    all
}

fn shared_server(server: &Server) -> SharedServer {
    SharedServer { name: server.name.clone(), host: server.host.clone(), port: server.port, user: server.user.clone(), roles: server.roles.clone(), host_key: server.host_key_record.clone() }
}

/// The lines that say `changes`: what others name is said before it, and is taken away after it. Each line holds by itself.
///
/// # Errors
///
/// `azworkspace-team-too-big` for one entry that no line takes.
pub fn lines(changes: &[Change]) -> Result<Vec<String>, Words> {
    let (mut set, mut gone): (Vec<&Change>, Vec<&Change>) = changes.iter().partition(|change| change.value.is_some());
    set.sort_by(|a, b| (a.kind, &a.id).cmp(&(b.kind, &b.id)));
    gone.sort_by(|a, b| (b.kind, &b.id).cmp(&(a.kind, &a.id)));
    let mut lines = Vec::new();
    let (mut line, mut bytes): (Vec<Change>, usize) = (Vec::new(), 0);
    let text = |changes: &[Change]| serde_json::to_string(&Entry { v: VERSION, changes: changes.to_vec() }).unwrap_or_default();
    for change in set.into_iter().chain(gone) {
        let size = text(std::slice::from_ref(change)).len();
        if size > LINE_BYTES {
            return Err(Words::new("azworkspace-team-too-big").arg("what", &change.id));
        }
        if bytes + size > LINE_BYTES {
            lines.push(text(&line));
            (line, bytes) = (Vec::new(), 0);
        }
        line.push(change.clone());
        bytes += size;
    }
    if !line.is_empty() {
        lines.push(text(&line));
    }
    Ok(lines)
}

/// What [`Team::merge`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    /// Whether the workspace is another one now.
    pub changed: bool,
    /// The servers that somebody else gave another address, login or host key. This computer's keys go there only after the person here said so.
    pub asks: Vec<Id>,
    /// What the person here and somebody else changed at the same time: the entry of the other one holds.
    pub overtaken: Vec<Key>,
}

impl Team {
    /// The state before the first line, of a space that the member `founder` made.
    #[must_use]
    pub fn new(founder: &str) -> Team {
        Team { founder: founder.to_string(), ..Team::default() }
    }

    /// The entry of this kind and id.
    #[must_use]
    pub fn entry(&self, kind: Kind, id: &str) -> Option<&Held> {
        self.entries.get(&(kind, id.to_string()))
    }

    fn people(&self) -> impl Iterator<Item = (&str, SharedPerson)> {
        self.entries.range((Kind::Person, String::new())..(Kind::GroupRules, String::new())).filter_map(|((_, address), held)| Some((address.as_str(), read(&held.value)?)))
    }

    /// The people who came in: the address, the role and the member id of each.
    #[must_use]
    pub fn members(&self) -> Vec<(String, Role, String)> {
        self.people().filter_map(|(address, person)| Some((address.to_string(), person.role, person.member?))).collect()
    }

    /// Whether the list has this person, and nobody came in as this one yet.
    #[must_use]
    pub fn expects(&self, address: &str) -> bool {
        self.people().any(|(one, person)| one == address && person.member.is_none())
    }

    /// The person who is the member `member`: the address and the role. The founder is the owner as long as no person is that member.
    #[must_use]
    pub fn person_of(&self, member: &str) -> Option<(String, Role)> {
        let found = self.people().find(|(_, person)| person.member.as_deref() == Some(member)).map(|(address, person)| (address.to_string(), person.role));
        found.or_else(|| (!member.is_empty() && self.founder == member && !self.people().any(|(_, person)| person.role == Role::Owner)).then(|| (String::new(), Role::Owner)))
    }

    /// Takes the next line. A line that does not count is remembered in [`Team::refused`].
    pub fn take(&mut self, said: &Said<'_>) {
        self.read = said.number;
        if let Err(why) = self.try_line(said) {
            self.refused.push(Refused { line: said.number, by: said.member.to_string(), why });
            let over = self.refused.len().saturating_sub(MOST_REFUSED);
            self.refused.drain(..over);
        }
    }

    fn try_line(&mut self, said: &Said<'_>) -> Result<(), Words> {
        // A line that only says that somebody was here: whoever removes a member writes one.
        if said.text.is_empty() {
            return Ok(());
        }
        let unreadable = || Words::new("azworkspace-team-line-unreadable");
        let entry: Entry = serde_json::from_str(said.text).map_err(|_| unreadable())?;
        if entry.v != VERSION {
            return Err(Words::new("azworkspace-team-line-newer").arg("version", entry.v));
        }
        let mut undo: Vec<(Key, Option<Held>)> = Vec::new();
        for change in entry.changes {
            let judged = self.judge(said, &change);
            if let Err(why) = judged {
                // The line is one: what it did before this change goes back.
                for (key, before) in undo.into_iter().rev() {
                    match before {
                        Some(held) => drop(self.entries.insert(key, held)),
                        None => drop(self.entries.remove(&key)),
                    }
                }
                return Err(why);
            }
            let key = (change.kind, change.id);
            let before = match change.value {
                Some(value) => {
                    let (added_by, added_at) = self.entries.get(&key).map_or_else(|| (said.member.to_string(), said.at), |held| (held.added_by.clone(), held.added_at));
                    self.entries.insert(key.clone(), Held { value, by: said.member.to_string(), line: said.number, added_by, added_at })
                }
                None => self.entries.remove(&key),
            };
            undo.push((key, before));
        }
        Ok(())
    }

    /// Whether the member who signed the line may make this change now.
    fn judge(&self, said: &Said<'_>, change: &Change) -> Result<(), Words> {
        let no = || Words::new("azworkspace-not-allowed");
        let (address, role) = self.person_of(said.member).ok_or_else(|| Words::new("azworkspace-team-nobody"))?;
        let before = self.entry(change.kind, &change.id).map(|held| &held.value);
        match change.kind {
            Kind::Person => self.judge_person(said.member, &address, role, change, before),
            Kind::Group | Kind::Membership => self.judge_group(said, &address, role, change, before),
            kind => {
                let is_one = match (kind, &change.value) {
                    (_, None) => !matches!(kind, Kind::About | Kind::GroupRules),
                    (Kind::About, Some(value)) => value.is_string() && change.id.is_empty(),
                    (Kind::GroupRules, Some(value)) => read::<SharedRules>(value).is_some() && change.id.is_empty(),
                    (Kind::Server, Some(value)) => read::<SharedServer>(value).is_some(),
                    (Kind::Domain, Some(value)) => read::<SharedDomain>(value).is_some(),
                    (Kind::Network, Some(value)) => read::<Network>(value).is_some_and(|network| network.id == change.id),
                    (Kind::Page, Some(value)) => read::<SharedPage>(value).is_some(),
                    (Kind::Secret, Some(value)) => read::<SecretRef>(value).is_some_and(|secret| secret.id == change.id),
                    (Kind::Agent, Some(value)) => read::<AgentRef>(value).is_some_and(|agent| agent.id == change.id),
                    (Kind::Runner, Some(value)) => read::<RunnerSetting>(value).is_some_and(|setting| setting.runner == change.id),
                    (Kind::Person | Kind::Group | Kind::Membership, Some(_)) => false,
                };
                if !is_one {
                    return Err(Words::new("azworkspace-team-line-unreadable"));
                }
                if role >= Role::Admin {
                    Ok(())
                } else {
                    Err(no())
                }
            }
        }
    }

    fn judge_person(&self, writer: &str, address: &str, role: Role, change: &Change, before: Option<&Value>) -> Result<(), Words> {
        let no = || Words::new("azworkspace-not-allowed");
        let unreadable = || Words::new("azworkspace-team-line-unreadable");
        let before: Option<SharedPerson> = before.and_then(read);
        let after: Option<SharedPerson> = change.value.as_ref().map(|value| read(value).ok_or_else(unreadable)).transpose()?;
        if after.as_ref().is_some_and(|person| format!("{}@{}", person.local_part, person.domain) != change.id) {
            return Err(unreadable());
        }
        // Somebody who joined says which account is the own one, and nothing else.
        if let (Some(before), Some(after)) = (&before, &after) {
            if change.id == address && before.member.as_deref() == Some(writer) {
                let same = SharedPerson { account: before.account.clone(), ..copy(after) };
                if value_of(&same) == value_of(before) {
                    return Ok(());
                }
            }
        }
        if role < Role::Admin {
            return Err(no());
        }
        let (had, gets) = (before.as_ref().map(|person| person.role), after.as_ref().map(|person| person.role));
        // Nobody gives a role above the own one, and nobody takes one.
        if had != gets && [had, gets].into_iter().flatten().any(|one| one > role) {
            return Err(no());
        }
        let owners = self.people().filter(|(_, person)| person.role == Role::Owner).count();
        if had == Some(Role::Owner) && gets != Some(Role::Owner) && owners <= 1 {
            return Err(Words::new("azworkspace-model-last-owner"));
        }
        let member = after.as_ref().and_then(|person| person.member.clone());
        let was = before.as_ref().and_then(|person| person.member.clone());
        if after.is_some() && member != was {
            // Else an administrator would put a member of his own in the place of an owner. A person who is a member stays this one, but for
            // somebody with a higher role.
            let top = had.max(gets);
            if top > Some(role) || (was.is_some() && top >= Some(role)) {
                return Err(no());
            }
        }
        // Which account somebody has he says himself: whoever could say it for him would act as him on his computer.
        let account = |person: &Option<SharedPerson>| person.as_ref().and_then(|person| person.account.clone());
        if after.is_some() && account(&after).is_some() && account(&after) != account(&before) && member.as_deref() != Some(writer) {
            return Err(no());
        }
        if member.is_some() && self.people().any(|(other, person)| other != change.id && person.member == member) {
            return Err(Words::new("azworkspace-team-member-twice"));
        }
        // The first owner in the list is the founder: before that nobody else has the right to write it.
        if self.founder == writer && address.is_empty() && gets == Some(Role::Owner) && member.as_deref() != Some(writer) {
            return Err(no());
        }
        Ok(())
    }

    fn judge_group(&self, said: &Said<'_>, address: &str, role: Role, change: &Change, before: Option<&Value>) -> Result<(), Words> {
        let unreadable = || Words::new("azworkspace-team-line-unreadable");
        let no = || Words::new("azworkspace-groups-not-allowed");
        let mut asked: Vec<(GroupAction, Option<String>)> = Vec::new();
        if change.kind == Kind::Membership {
            let was: Option<Membership> = before.and_then(read);
            let is: Option<Membership> = change.value.as_ref().map(|value| read(value).ok_or_else(unreadable)).transpose()?;
            if is.as_ref().is_some_and(|one| format!("{}|{}", one.group, one.person) != change.id) {
                return Err(unreadable());
            }
            let group = change.id.split_once('|').map(|(group, _)| group.to_string()).ok_or_else(unreadable)?;
            let plain = |one: &Option<Membership>| one.as_ref().is_none_or(|one| one.role == GroupRole::Member);
            let action = match (&was, &is) {
                _ if !plain(&was) || !plain(&is) => GroupAction::SetMemberRole,
                (_, None) => GroupAction::RemoveMember,
                _ => GroupAction::AddMember,
            };
            asked.push((action, Some(group)));
        } else {
            let was: Option<Group> = before.and_then(read);
            let is: Option<Group> = change.value.as_ref().map(|value| read(value).ok_or_else(unreadable)).transpose()?;
            let itself = Some(change.id.clone());
            match (was, is) {
                (_, Some(is)) if is.id != change.id => return Err(unreadable()),
                (None, Some(is)) => asked.push((GroupAction::CreateGroup, is.parent)),
                (Some(_), None) => asked.push((GroupAction::DeleteGroup, itself)),
                (None, None) => {}
                (Some(was), Some(is)) => {
                    if was.parent != is.parent {
                        asked.extend([(GroupAction::MoveGroup, itself.clone()), (GroupAction::CreateGroup, is.parent.clone())]);
                    }
                    if was.state != is.state {
                        asked.push((GroupAction::ArchiveGroup, itself.clone()));
                    }
                    if was.name != is.name || was.kind != is.kind {
                        asked.push((GroupAction::RenameGroup, itself.clone()));
                    }
                    if was.policy != is.policy || was.ends_on != is.ends_on {
                        asked.push((GroupAction::SetPolicy, itself));
                    }
                }
            }
        }
        if role >= Role::Admin {
            return Ok(());
        }
        if role == Role::Guest {
            return Err(no());
        }
        // The groups as the lines before this one gave them.
        let workspace = Workspace { people: self.people().filter_map(|(address, _)| self.person(address)).collect(), groups: self.groups(), ..Workspace::default() };
        let (limits, today) = (Limits::default(), day_of(said.at));
        let c = GroupCtx { actor: address, today, limits: &limits };
        asked.into_iter().try_for_each(|(action, target)| workspace.can(&c, action, target.as_deref()))
    }

    fn person(&self, address: &str) -> Option<Person> {
        let shared: SharedPerson = read(&self.entry(Kind::Person, address)?.value)?;
        Some(Person { name: shared.name, local_part: shared.local_part, domain: shared.domain, role: shared.role, mailbox: if shared.mailbox { Mailbox::Yes } else { Mailbox::No }, account: shared.account, member: shared.member })
    }

    fn of_kind<T: DeserializeOwned>(&self, kind: Kind) -> Vec<(String, T)> {
        self.entries.iter().filter(|((one, _), _)| *one == kind).filter_map(|((_, id), held)| Some((id.clone(), read(&held.value)?))).collect()
    }

    fn groups(&self) -> Groups {
        let mut groups = Groups::default();
        let all: Vec<Group> = self.of_kind::<Group>(Kind::Group).into_iter().map(|(_, group)| group).collect();
        if !all.is_empty() {
            groups.groups = all;
        }
        groups.memberships = self.of_kind::<Membership>(Kind::Membership).into_iter().map(|(_, one)| one).collect();
        if let Some(rules) = self.entry(Kind::GroupRules, "").and_then(|held| read::<SharedRules>(&held.value)) {
            (groups.account_policy, groups.guest_membership_goes_up) = (rules.policy, rules.guest_membership_goes_up);
        }
        groups
    }

    /// What the person here changed since this state was put into `workspace`.
    #[must_use]
    pub fn changes(&self, workspace: &Workspace) -> Vec<Change> {
        let now = shared(workspace);
        let gone = self.entries.keys().filter(|key| !now.contains_key(*key)).map(|(kind, id)| Change { kind: *kind, id: id.clone(), value: None });
        let set = now.iter().filter(|(key, value)| self.entries.get(*key).is_none_or(|held| held.value != **value)).map(|((kind, id), value)| Change { kind: *kind, id: id.clone(), value: Some(value.clone()) });
        set.chain(gone).collect()
    }

    /// Puts what `newer` says into `workspace`, which has the state of `self` and what the person here changed since. What both changed, and not to
    /// the same thing, is as `newer` says.
    pub fn merge(&self, newer: &Team, workspace: &mut Workspace) -> Merged {
        let mut merged = Merged::default();
        let mine: BTreeMap<Key, Option<Value>> = self.changes(workspace).into_iter().map(|change| ((change.kind, change.id), change.value)).collect();
        let keys: std::collections::BTreeSet<&Key> = self.entries.keys().chain(newer.entries.keys()).collect();
        let mut wanted = shared(workspace);
        for key in keys {
            let (old, new) = (self.entries.get(key).map(|held| &held.value), newer.entries.get(key).map(|held| &held.value));
            if old == new {
                continue;
            }
            if mine.get(key).is_some_and(|here| here.as_ref() != new) {
                merged.overtaken.push(key.clone());
            }
            match new {
                Some(value) => drop(wanted.insert(key.clone(), value.clone())),
                None => drop(wanted.remove(key)),
            }
            merged.changed = true;
        }
        if merged.changed {
            merged.asks = put(&wanted, workspace);
        }
        merged
    }

    /// Puts the entries `keys` of `workspace` back to what this state says: what the person here changed there does not count.
    pub fn undo(&self, keys: &[Key], workspace: &mut Workspace) {
        let mut wanted = shared(workspace);
        for key in keys {
            match self.entries.get(key) {
                Some(held) => drop(wanted.insert(key.clone(), held.value.clone())),
                None => drop(wanted.remove(key)),
            }
        }
        put(&wanted, workspace);
    }

    /// Makes everything of `workspace` that is shared what this state says.
    pub fn put_all(&self, workspace: &mut Workspace) {
        put(&self.entries.iter().map(|(key, held)| (key.clone(), held.value.clone())).collect(), workspace);
    }

    /// Whether `workspace` says the same of this entry as the signed list.
    #[must_use]
    pub fn agrees(&self, kind: Kind, id: &str, workspace: &Workspace) -> bool {
        let key = (kind, id.to_string());
        self.entries.get(&key).map(|held| &held.value) == shared(workspace).get(&key)
    }
}

/// The numbers of the things that this computer makes from now on (`srv-7`), away from those of the other computers: `random` of each is another one.
pub fn own_numbers(workspace: &mut Workspace, random: u32) {
    let from = (1 << 20) + u64::from(random);
    let counters = [
        &mut workspace.counter,
        &mut workspace.groups.counter,
        &mut workspace.runners.counter,
        &mut workspace.pages.counter,
        &mut workspace.networks.counter,
    ];
    for counter in counters {
        *counter = (*counter).max(from);
    }
}

fn copy(person: &SharedPerson) -> SharedPerson {
    SharedPerson { name: person.name.clone(), local_part: person.local_part.clone(), domain: person.domain.clone(), role: person.role, mailbox: person.mailbox, account: person.account.clone(), member: person.member.clone() }
}

/// Makes `workspace` have exactly the shared entries `wanted`. What only this computer knows of a server, a domain or a page stays with it.
/// Answers the servers whose address, login or host key is another one now.
fn put(wanted: &BTreeMap<Key, Value>, workspace: &mut Workspace) -> Vec<Id> {
    let of = |kind: Kind| wanted.iter().filter(move |((one, _), _)| *one == kind).map(|((_, id), value)| (id.clone(), value));
    if let Some(name) = wanted.get(&(Kind::About, String::new())).and_then(Value::as_str) {
        workspace.name = name.to_string();
    }
    let whole = Team { entries: wanted.iter().map(|(key, value)| (key.clone(), Held { value: value.clone(), by: String::new(), line: 0, added_by: String::new(), added_at: 0 })).collect(), ..Team::default() };
    // The order of the lists is the one of this computer; what is new comes at the end.
    let mut people: Vec<Person> = workspace.people.iter().filter_map(|person| Some(Person { mailbox: person.mailbox.clone(), ..whole.person(&person.address())? })).collect();
    let known: Vec<String> = people.iter().map(Person::address).collect();
    people.extend(of(Kind::Person).filter(|(address, _)| !known.contains(address)).filter_map(|(address, _)| whole.person(&address)));
    workspace.people = people;
    let (counter, rev) = (workspace.groups.counter, workspace.groups.rev);
    let mut groups = whole.groups();
    (groups.counter, groups.rev) = (counter, rev);
    if groups != workspace.groups {
        groups.rev = rev.saturating_add(1);
        workspace.groups = groups;
    }
    let mut asks = Vec::new();
    let servers: BTreeMap<String, SharedServer> = of(Kind::Server).filter_map(|(id, value)| Some((id, read(value)?))).collect();
    workspace.servers.retain(|server| servers.contains_key(&server.id));
    for (id, shared) in servers {
        let at = workspace.servers.iter().position(|server| server.id == id).unwrap_or_else(|| {
            workspace.servers.push(Server::named(&id, &shared.name, &shared.host, shared.port, &shared.user));
            workspace.servers.len() - 1
        });
        let Some(server) = workspace.servers.get_mut(at) else { continue };
        let before = shared_server(server);
        let same_place = (&before.host, before.port, &before.user) == (&shared.host, shared.port, &shared.user);
        if !same_place || (before.host_key.is_some() && before.host_key != shared.host_key) {
            asks.push(id);
        }
        if !same_place {
            // What was confirmed and seen is about the place that it was.
            (server.host_key, server.checks, server.checked_at) = (None, Vec::new(), 0);
        }
        (server.name, server.host, server.port, server.user, server.roles) = (shared.name, shared.host, shared.port, shared.user, shared.roles);
        server.host_key_record = shared.host_key;
    }
    let domains: BTreeMap<String, SharedDomain> = of(Kind::Domain).filter_map(|(name, value)| Some((name, read(value)?))).collect();
    workspace.domains.retain(|domain| domains.contains_key(&domain.name));
    for (name, shared) in domains {
        let at = workspace.domains.iter().position(|domain| domain.name == name).unwrap_or_else(|| {
            workspace.domains.push(Domain::named(&name));
            workspace.domains.len() - 1
        });
        let Some(domain) = workspace.domains.get_mut(at) else { continue };
        (domain.mail_server, domain.path, domain.dmarc, domain.dkim) = (shared.mail_server, shared.path, shared.dmarc, shared.dkim);
    }
    workspace.networks.list = in_order(workspace.networks.list.iter().map(|network| network.id.clone()).collect(), whole.of_kind::<Network>(Kind::Network));
    let pages: BTreeMap<String, SharedPage> = of(Kind::Page).filter_map(|(id, value)| Some((id, read(value)?))).collect();
    workspace.pages.list.retain(|page| pages.contains_key(&page.id));
    for (id, shared) in pages {
        let at = workspace.pages.list.iter().position(|page| page.id == id).unwrap_or_else(|| {
            workspace.pages.list.push(Page::named(&id, &shared.name, shared.mode));
            workspace.pages.list.len() - 1
        });
        let Some(page) = workspace.pages.list.get_mut(at) else { continue };
        (page.name, page.mode, page.address, page.vms) = (shared.name, shared.mode, shared.address, shared.vms);
        (page.networks, page.paused, page.follow_newest, page.pin_in_memory) = (shared.networks, shared.paused, shared.follow_newest, shared.pin_in_memory);
    }
    let runners = &mut workspace.runners;
    runners.secrets = in_order(runners.secrets.iter().map(|one| one.id.clone()).collect(), whole.of_kind::<SecretRef>(Kind::Secret));
    runners.agents = in_order(runners.agents.iter().map(|one| one.id.clone()).collect(), whole.of_kind::<AgentRef>(Kind::Agent));
    runners.settings = in_order(runners.settings.iter().map(|one| one.runner.clone()).collect(), whole.of_kind::<RunnerSetting>(Kind::Runner));
    asks
}

/// The entries in the order that this computer has them in; what it does not have yet comes at the end.
fn in_order<T>(order: Vec<String>, entries: Vec<(String, T)>) -> Vec<T> {
    let place = |id: &String| order.iter().position(|one| one == id).unwrap_or(order.len());
    let mut entries = entries;
    entries.sort_by_key(|(id, _)| place(id));
    entries.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
#[path = "team_test.rs"]
mod tests;
