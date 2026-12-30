//! What the people of a workspace share, as signed entries: who is in it, the groups, the servers, the pages, and the names of the secrets. What a
//! runner may do is no entry: the owner of its network signs that, and azci holds it.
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
//! | a person | an administrator or an owner; nobody gives or takes a role above the own one; the last owner stays; an owner is taken out, or gets a lower role, 48 hours after another owner asked for it ([`crate::leaving`]); a person adds the own account |
//! | a group, a membership | an administrator or an owner; whoever is an admin or an owner of the group or of one above it, as [`Workspace::can`] says; within the limits that the window has |
//! | everything else | an administrator or an owner |
//!
//! A line with one change that its member may not make counts for nothing, whole. It stays in the log, and [`Team::refused`] names it: a program
//! that was changed wrote it.
//!
//! **Which day it is.** Some rights in groups end on a day, their own or the one of the project, and the clock of whoever writes says what he likes. A line is judged by the later one of its
//! own time and the time of the newest line of an administrator or an owner before it. When a right has ended, the computer of an administrator writes
//! a line that says nothing but the time ([`Team::is_behind`]).
//!
//! **Two changes at once.** Of an entry that two people changed, each field that only one of them changed is as he says. A list of ids has what either
//! added and not what either took away. Whoever takes something away or gives a lower role is right in any case. The rest is as the first line says, and
//! the other person is told ([`Merged::overtaken`]). What gives a right only together is one thing, so that nobody gets one that neither gave: the role
//! in a group and its end (the lower one and the earlier one hold).
//!
//! **What cannot be any more.** Before a line is signed each change is judged as the others will judge it ([`Team::sort_out`]): one that somebody else
//! made impossible meanwhile does not take the others with it.
//!
//! **Another history.** `azlin-space-kit` keeps a log from losing lines. A computer remembers the last line that it judged ([`Team::read`]) and its mark:
//! when another one lies there, everything is judged again from the first line.

use std::collections::{BTreeMap, BTreeSet};

use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;

use crate::{
    admin_model::{ConnectPath, Domain, Id, MailDomain, Mailbox, Person, PersonMail, Role, Server, ServerRole, TakesOrders, Workspace},
    dns_records::{DkimKey, DmarcPolicy},
    group_policy::Policy,
    groups::{day_of, Group, GroupAction, GroupCtx, GroupKind, GroupRole, Groups, Membership, EVERYONE_ID},
    leaving::OWNER_WAIT_SECS,
    limits::Limits,
    networks::Network,
    pages::{Page, PageMode},
    runners::SecretRef,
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
/// The longest id of an account that a member may say.
const ACCOUNT_CHARS: usize = 200;
/// The most lines that are remembered as refused.
const MOST_REFUSED: usize = 100;

/// What an entry is about. The order is the one in which they are put into a workspace: what others name comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The name of the workspace. One, with an empty id.
    About,
    /// By the id of the person.
    Person,
    /// The rules for all groups. One, with an empty id.
    GroupRules,
    Group,
    /// `GROUP|PERSON`.
    Membership,
    Server,
    /// By name.
    Domain,
    Network,
    Page,
    /// The name of a secret. Never its value.
    Secret,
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
    /// Who changed a piece of it after that ([`pieces`]): the member of the last change of each.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub said_by: BTreeMap<String, String>,
}

impl Held {
    /// What `member` makes of [`Held::said_by`] with a line that says `value`.
    fn said_by_after(&self, value: &Value, member: &str) -> BTreeMap<String, String> {
        let mut said_by = self.said_by.clone();
        said_by.extend(differing(Some(&self.value), value).into_iter().map(|piece| (piece, member.to_string())));
        said_by
    }

    /// The pieces that are not as in `base` because of somebody else than `me`.
    fn of_others(&self, base: Option<&Value>, me: &str) -> BTreeSet<String> {
        let is_of_another = |piece: &String| self.said_by.get(piece).unwrap_or(&self.added_by) != me;
        differing(base, &self.value).into_iter().filter(is_of_another).collect()
    }
}

/// The pieces of an entry that somebody can change alone: its fields, and the fields of a field (`policy.max_days`). A value without fields is one
/// piece without a name.
fn pieces(value: &Value) -> BTreeMap<String, &Value> {
    let Value::Object(fields) = value else { return BTreeMap::from([(String::new(), value)]) };
    let mut out = BTreeMap::new();
    for (name, value) in fields {
        match value {
            Value::Object(inner) if !inner.is_empty() => {
                for (below, value) in inner {
                    out.insert(format!("{name}.{below}"), value);
                }
            }
            _ => drop(out.insert(name.clone(), value)),
        }
    }
    out
}

/// The pieces in which `now` is not what `before` was.
fn differing(before: Option<&Value>, now: &Value) -> BTreeSet<String> {
    let (before, now) = (before.map(pieces).unwrap_or_default(), pieces(now));
    before.keys().chain(now.keys()).filter(|piece| before.get(*piece) != now.get(*piece)).cloned().collect()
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
    /// The number of the last line that was judged.
    pub read: u64,
    /// Its mark, as the log gives it: another line in its place shows.
    pub mark: String,
    /// The time that the newest line of an administrator or an owner says.
    pub said_at: u64,
    #[serde(with = "held_entries")]
    entries: BTreeMap<Key, Held>,
    pub refused: Vec<Refused>,
    /// The members who were in the list and are not any more.
    gone: BTreeSet<String>,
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

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct SharedMail {
    local_part: String,
    /// `null` while the address waits for a domain.
    domain: MailDomain,
    /// The mailbox was made.
    is_made: bool,
}

impl SharedMail {
    fn of(mail: &PersonMail) -> SharedMail {
        SharedMail { local_part: mail.local_part.clone(), domain: mail.domain.clone(), is_made: mail.mailbox == Mailbox::Yes }
    }

    /// The whole address, once it has a domain. Two people who wait for one with the same first part have no address in common.
    fn address(&self) -> Option<String> {
        self.domain.name().map(|domain| format!("{}@{domain}", self.local_part).to_ascii_lowercase())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct SharedPerson {
    name: String,
    role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mail: Option<SharedMail>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    member: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    leaves_at: Option<u64>,
}

impl SharedPerson {
    fn is_owner(&self) -> bool {
        self.role == Role::Owner
    }

    /// Whether this is an owner whom somebody came in as, and somebody could say no.
    fn is_owner_who_is_in(&self) -> bool {
        self.is_owner() && self.member.is_some()
    }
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
    spf_include: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct SharedPage {
    name: String,
    mode: PageMode,
    address: String,
    vms: Vec<Id>,
    networks: Vec<Id>,
    follow_newest: bool,
    pin_in_memory: bool,
    /// So that each of them can give its admin a new password.
    app: Option<crate::new_site::PageApp>,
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

/// The same of a value that has nothing but what this form has.
fn exact<T: Serialize + DeserializeOwned>(value: &Value) -> Option<T> {
    read(value).filter(|one| value_of(one) == *value)
}

/// What a workspace says in which nobody has said anything: no change of anybody.
fn unsaid() -> BTreeMap<Key, Value> {
    shared(&Workspace::default())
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
            role: person.role,
            mail: person.mail.as_ref().map(SharedMail::of),
            // it is his to say, and only a member says something
            account: person.member.as_ref().and(person.account.clone()),
            member: person.member.clone(),
            leaves_at: person.leaves_at.filter(|_| person.role == Role::Owner && person.member.is_some()),
        };
        put(Kind::Person, person.id.clone(), value_of(&shared));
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
        let shared = SharedDomain { mail_server: domain.mail_server.clone(), path: domain.path, dmarc: domain.dmarc, dkim: domain.dkim.clone(), spf_include: domain.spf_include.clone() };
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
            follow_newest: page.follow_newest,
            pin_in_memory: page.pin_in_memory,
            app: page.app.clone(),
        };
        put(Kind::Page, page.id.clone(), value_of(&shared));
    }
    for secret in &workspace.runners.secrets {
        put(Kind::Secret, secret.id.clone(), value_of(secret));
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
    let mut lines = Vec::new();
    let (mut line, mut bytes): (Vec<Change>, usize) = (Vec::new(), 0);
    for change in in_order_of_a_line(changes) {
        let size = line_of(std::slice::from_ref(change)).len();
        if size > LINE_BYTES {
            return Err(Words::new("azworkspace-team-too-big").arg("what", &change.id));
        }
        if bytes + size > LINE_BYTES {
            lines.push(line_of(&line));
            (line, bytes) = (Vec::new(), 0);
        }
        line.push(change.clone());
        bytes += size;
    }
    if !line.is_empty() {
        lines.push(line_of(&line));
    }
    Ok(lines)
}

fn line_of(changes: &[Change]) -> String {
    serde_json::to_string(&Entry { v: VERSION, changes: changes.to_vec() }).unwrap_or_default()
}

/// What a line that [`lines`] made is about.
#[must_use]
pub fn keys_of(line: &str) -> Vec<Key> {
    let entry = serde_json::from_str::<Entry>(line);
    entry.map(|entry| entry.changes.into_iter().map(|change| (change.kind, change.id)).collect()).unwrap_or_default()
}

fn in_order_of_a_line(changes: &[Change]) -> impl Iterator<Item = &Change> {
    let (mut set, mut gone): (Vec<&Change>, Vec<&Change>) = changes.iter().partition(|change| change.value.is_some());
    // A group comes after the one that it is in.
    let above: BTreeMap<&str, &str> = set.iter().filter(|change| change.kind == Kind::Group).filter_map(|change| Some((change.id.as_str(), change.value.as_ref()?.get("parent")?.as_str()?))).collect();
    let depth = |change: &Change| match change.kind {
        Kind::Group => std::iter::successors(above.get(change.id.as_str()), |up| above.get(**up)).take(above.len()).count(),
        _ => 0,
    };
    set.sort_by_cached_key(|change| (change.kind, depth(change), change.id.clone()));
    gone.sort_by(|a, b| (b.kind, &b.id).cmp(&(a.kind, &a.id)));
    set.into_iter().chain(gone)
}

/// What a person changed, as the others will judge it ([`Team::sort_out`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sorted {
    /// These count.
    pub fit: Vec<Change>,
    /// These do not, each with the reason.
    pub refused: Vec<(Key, Words)>,
}

/// What [`Team::merge`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    /// Whether the workspace is another one now.
    pub changed: bool,
    /// The servers that somebody else gave another address or login. This computer's keys go there only after the person here said so.
    pub asks: Vec<Id>,
    /// The servers at the same place for which somebody else confirmed another key than this computer has.
    pub other_keys: Vec<Id>,
    /// What the person here and somebody else changed at the same time, and not to the same: what the other one said holds.
    pub overtaken: Vec<Key>,
}

/// What comes out when the person here changed an entry and somebody else changed it, too.
struct Met {
    value: Option<Value>,
    /// Something that the person here said does not hold.
    is_lost: bool,
}

/// Who made the other change.
enum Whose {
    /// Somebody else, as far as is known.
    Others,
    /// These pieces ([`pieces`]) somebody else; the rest the same person, on another computer or in a look whose end was not saved.
    OthersOf(BTreeSet<String>),
}

impl Whose {
    fn is_all_own(&self) -> bool {
        match self {
            Whose::Others => false,
            Whose::OthersOf(pieces) => pieces.is_empty(),
        }
    }

    /// Whether nobody else changed the field `name`. `inside`: the field that it is a field of, with the dot; or nothing.
    fn is_own(&self, inside: &str, name: &str) -> bool {
        let is_in = |piece: &String| piece.strip_prefix(inside).and_then(|rest| rest.strip_prefix(name)).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
        match self {
            Whose::Others => false,
            Whose::OthersOf(pieces) => !pieces.iter().any(is_in),
        }
    }
}

/// See [the head of the module](self).
fn meet(kind: Kind, base: Option<&Value>, mine: Option<&Value>, theirs: Option<&Value>, whose: &Whose) -> Met {
    let met = |value: Option<&Value>, is_lost: bool| Met { value: value.cloned(), is_lost };
    if theirs == base || theirs == mine {
        return met(mine, false);
    }
    if mine == base {
        return met(theirs, false);
    }
    match (base, mine, theirs) {
        // Whoever takes it away is right.
        (_, None, _) => met(None, false),
        (Some(_), Some(_), None) => met(None, true),
        (Some(Value::Object(base)), Some(Value::Object(mine)), Some(Value::Object(theirs))) => {
            let (value, is_lost) = meet_fields(kind, base, mine, theirs, whose, "");
            Met { value: Some(Value::Object(value)), is_lost }
        }
        _ if whose.is_all_own() => met(mine, false),
        _ => met(theirs, true),
    }
}

type Fields = serde_json::Map<String, Value>;

/// The fields of an entry that say something only together.
fn together(kind: Kind) -> &'static [&'static str] {
    match kind {
        // Where a server is, and which key it has there.
        Kind::Server => &["host", "port", "user", "host_key"],
        // An administrator until a day, and somebody without an end, are not an administrator without an end.
        Kind::Membership => &["role", "expires_on"],
        Kind::About | Kind::Person | Kind::GroupRules | Kind::Group | Kind::Domain | Kind::Network | Kind::Page | Kind::Secret => &[],
    }
}

/// `inside`: as [`Whose::is_own`] has it.
fn meet_fields(kind: Kind, base: &Fields, mine: &Fields, theirs: &Fields, whose: &Whose, inside: &str) -> (Fields, bool) {
    let place = together(kind);
    let names: BTreeSet<&str> = [base, mine, theirs].into_iter().flat_map(|fields| fields.keys().map(String::as_str)).filter(|name| !place.contains(name)).collect();
    let mut units: Vec<Vec<&str>> = names.into_iter().map(|name| vec![name]).collect();
    if !place.is_empty() {
        units.push(place.to_vec());
    }
    let (mut out, mut is_lost) = (theirs.clone(), false);
    for unit in units {
        let of = |fields: &Fields| unit.iter().map(|name| fields.get(*name).cloned()).collect::<Vec<Option<Value>>>();
        let (was, here, there) = (of(base), of(mine), of(theirs));
        let holds = if there == was || there == here {
            here
        } else if here == was {
            there
        } else if let Some(both) = meet_field(kind, unit[0], [&was[0], &here[0], &there[0]], whose).filter(|_| unit.len() == 1) {
            is_lost |= both.is_lost;
            vec![both.value]
        } else if unit.iter().all(|name| whose.is_own(inside, name)) {
            here
        } else if let Some(less) = less_of(&here, &there).filter(|_| kind == Kind::Membership && unit.len() == 2) {
            is_lost |= less != here;
            less
        } else {
            is_lost = true;
            there
        };
        for (name, value) in unit.iter().zip(holds) {
            match value {
                Some(value) => drop(out.insert((*name).to_string(), value)),
                None => drop(out.remove(*name)),
            }
        }
    }
    if kind == Kind::Person && (is_let_in_for_less(base, mine, theirs) || is_let_in_for_less(base, theirs, mine) || are_two_let_in(base, mine, theirs)) {
        for name in ["role", "member"] {
            match theirs.get(name) {
                Some(value) => drop(out.insert(name.to_string(), value.clone())),
                None => drop(out.remove(name)),
            }
        }
        is_lost = true;
    }
    // Nobody waits for somebody to go who is no owner any more.
    if kind == Kind::Person && out.get("role").and_then(read::<Role>) != Some(Role::Owner) {
        drop(out.remove("leaves_at"));
    }
    (out, is_lost)
}

/// `lets_in` says who a person is that nobody was yet, and `raises` gives the same person a higher role at the same time. Whoever said the one did not
/// know the other, and both together would give a stranger a right that nobody gave: the one that the list has holds, and the other is said again.
fn is_let_in_for_less(base: &Fields, lets_in: &Fields, raises: &Fields) -> bool {
    let role = |of: &Fields| of.get("role").and_then(read::<Role>);
    !is_somebody(base) && is_somebody(lets_in) && !is_somebody(raises) && role(raises) > role(lets_in)
}

/// Two different ones were let in for one person at the same time: the role of the one is not for the other, also when one and the same owner said both on
/// two computers.
fn are_two_let_in(base: &Fields, mine: &Fields, theirs: &Fields) -> bool {
    !is_somebody(base) && is_somebody(mine) && is_somebody(theirs) && mine.get("member") != theirs.get("member")
}

/// Whether the entry of a person says which member it is.
fn is_somebody(person: &Fields) -> bool {
    person.get("member").is_some_and(|member| !member.is_null())
}

/// The lower role and the earlier end of two memberships that say `[role, expires_on]`.
fn less_of(mine: &[Option<Value>], theirs: &[Option<Value>]) -> Option<Vec<Option<Value>>> {
    let role = |of: &[Option<Value>]| read::<GroupRole>(of.first()?.as_ref()?);
    // Without an end comes after every end.
    let end = |of: &[Option<Value>]| of.get(1).and_then(Option::as_ref).and_then(Value::as_u64).unwrap_or(u64::MAX);
    let lower = if role(mine)? <= role(theirs)? { mine } else { theirs };
    let earlier = if end(mine) <= end(theirs) { mine } else { theirs };
    Some(vec![lower.first()?.clone(), earlier.get(1)?.clone()])
}

/// One field that both changed, when there is more to say than that one of them holds.
fn meet_field(kind: Kind, name: &str, [base, mine, theirs]: [&Option<Value>; 3], whose: &Whose) -> Option<Met> {
    let (base, mine, theirs) = (base.as_ref()?, mine.as_ref()?, theirs.as_ref()?);
    let lower = |mine_is_lower: bool| Met { value: Some(if mine_is_lower { mine } else { theirs }.clone()), is_lost: !mine_is_lower };
    match (name, base, mine, theirs) {
        ("role", ..) if kind == Kind::Person => Some(lower(read::<Role>(mine)? <= read::<Role>(theirs)?)),
        ("policy", Value::Object(base), Value::Object(mine), Value::Object(theirs)) => {
            let (value, is_lost) = meet_fields(Kind::GroupRules, base, mine, theirs, whose, "policy.");
            Some(Met { value: Some(Value::Object(value)), is_lost })
        }
        (_, Value::Array(base), Value::Array(mine), Value::Array(theirs)) if [base, mine, theirs].into_iter().flatten().all(Value::is_string) => {
            let stays = theirs.iter().filter(|one| !base.contains(one) || mine.contains(one));
            let comes = mine.iter().filter(|one| !base.contains(one) && !theirs.contains(one));
            Some(Met { value: Some(Value::Array(stays.chain(comes).cloned().collect())), is_lost: false })
        }
        _ => None,
    }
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
        self.entries.range((Kind::Person, String::new())..(Kind::GroupRules, String::new())).filter_map(|((_, id), held)| Some((id.as_str(), read(&held.value)?)))
    }

    /// The people who came in: the id, the role and the member id of each.
    #[must_use]
    pub fn members(&self) -> Vec<(String, Role, String)> {
        self.people().filter_map(|(id, person)| Some((id.to_string(), person.role, person.member?))).collect()
    }

    /// Whether the list has this person, and nobody came in as this one yet.
    #[must_use]
    pub fn expects(&self, person: &str) -> bool {
        self.expected_role(person).is_some()
    }

    /// The owners whom somebody asked to go ([`crate::leaving`]): the person, the member who asked, and from when on it can be done.
    #[must_use]
    pub fn asked_to_leave(&self) -> Vec<(String, String, u64)> {
        let people = self.entries.range((Kind::Person, String::new())..(Kind::GroupRules, String::new()));
        let asked = people.filter_map(|((_, id), held)| Some((id, held, read::<SharedPerson>(&held.value)?.leaves_at?)));
        asked.map(|(id, held, at)| (id.clone(), held.said_by.get("leaves_at").unwrap_or(&held.by).clone(), at)).collect()
    }

    /// The role of somebody whom the list has and who did not come in yet: what they get when they do.
    #[must_use]
    pub fn expected_role(&self, person: &str) -> Option<Role> {
        self.people().find(|(id, one)| *id == person && one.member.is_none()).map(|(_, one)| one.role)
    }

    /// Whether this person has more in one of the groups than its members have.
    #[must_use]
    pub fn runs_a_group(&self, person: &str) -> bool {
        let mut memberships = self.entries.range((Kind::Membership, String::new())..(Kind::Server, String::new()));
        memberships.any(|(_, held)| read::<Membership>(&held.value).is_some_and(|one| one.person == person && one.role > GroupRole::Member))
    }

    /// Whether the list had this member and took him out. Whom it never had it may only not have yet: a computer that is new can be shown a list without
    /// its newest lines.
    #[must_use]
    pub fn took_out(&self, member: &str) -> bool {
        self.gone.contains(member)
    }

    /// The person who is the member `member`: the id and the role. The founder is the owner as long as no person is that member.
    #[must_use]
    pub fn person_of(&self, member: &str) -> Option<(String, Role)> {
        let found = self.people().find(|(_, person)| person.member.as_deref() == Some(member)).map(|(id, person)| (id.to_string(), person.role));
        found.or_else(|| (!member.is_empty() && self.founder == member && !self.people().any(|(_, person)| person.role == Role::Owner)).then(|| (String::new(), Role::Owner)))
    }

    /// Whether a right in a group, or a project, has ended on the day `now`, and no line of an administrator or an owner says that this day has come: until then
    /// whoever had the right can sign as of before.
    #[must_use]
    pub fn is_behind(&self, now: u64) -> bool {
        let (said, today) = (day_of(self.said_at), day_of(now));
        let ended = |end: Option<u32>| end.is_some_and(|end| end > said && end <= today);
        let day = |value: &Value| value.get("expires_on").and_then(Value::as_u64).and_then(|end| u32::try_from(end).ok());
        self.entries.range((Kind::Membership, String::new())..(Kind::Server, String::new())).any(|(_, held)| ended(day(&held.value)))
            || self.all_groups().filter_map(|id| self.group(id)).any(|group| group.kind == GroupKind::Project && ended(group.ends_on))
    }

    /// What an entry is called, for a sentence to a person. Empty for the entries that there is one of.
    #[must_use]
    pub fn name_of(&self, (kind, id): &Key) -> String {
        match kind {
            Kind::About | Kind::GroupRules => String::new(),
            Kind::Membership => id.split_once('|').map_or_else(|| id.clone(), |(_, person)| self.name_of(&(Kind::Person, person.to_string()))),
            _ => self.entry(*kind, id).and_then(|held| held.value.get("name")).and_then(Value::as_str).filter(|name| !name.is_empty()).unwrap_or(id).to_string(),
        }
    }

    /// What the thing that `change` is about is called: as the change says, and for one that takes it away as this state says.
    #[must_use]
    pub fn name_in(&self, change: &Change) -> String {
        let said = change.value.as_ref().and_then(|value| value.get("name")).and_then(Value::as_str).filter(|name| !name.is_empty());
        said.map_or_else(|| self.name_of(&(change.kind, change.id.clone())), str::to_string)
    }

    /// Takes the next line. A line that does not count is remembered in [`Team::refused`].
    pub fn take(&mut self, said: &Said<'_>) {
        self.read = said.number;
        let tells_the_time = self.person_of(said.member).is_some_and(|(_, role)| role >= Role::Admin);
        if let Err(why) = self.try_line(said) {
            self.refused.push(Refused { line: said.number, by: said.member.to_string(), why });
            let over = self.refused.len().saturating_sub(MOST_REFUSED);
            self.refused.drain(..over);
        }
        if tells_the_time {
            self.said_at = said.at;
        }
    }

    /// Judges what `member` wants to sign at the time `at`, each change after those before it: a line counts whole or not at all.
    #[must_use]
    pub fn sort_out(&self, changes: &[Change], member: &str, at: u64) -> Sorted {
        let (mut state, mut sorted) = (self.clone(), Sorted::default());
        for change in in_order_of_a_line(changes) {
            let text = line_of(std::slice::from_ref(change));
            match state.try_line(&Said { number: self.read + 1, member, at, text: &text }) {
                Ok(()) => sorted.fit.push(change.clone()),
                Err(why) => sorted.refused.push(((change.kind, change.id.clone()), why)),
            }
        }
        sorted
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
        for mut change in entry.changes {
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
            self.keep_account(said.member, &mut change);
            self.count_the_wait(said, &mut change);
            let key = (change.kind, change.id);
            let before = match change.value {
                Some(value) => {
                    let (added_by, added_at, said_by) = self.entries.get(&key).map_or_else(
                        || (said.member.to_string(), said.at, BTreeMap::new()),
                        |held| (held.added_by.clone(), held.added_at, held.said_by_after(&value, said.member)),
                    );
                    self.entries.insert(key.clone(), Held { value, by: said.member.to_string(), line: said.number, added_by, added_at, said_by })
                }
                None => self.entries.remove(&key),
            };
            undo.push((key, before));
        }
        for (_, before) in undo.into_iter().filter(|((kind, _), _)| *kind == Kind::Person) {
            let had = before.and_then(|held| read::<SharedPerson>(&held.value));
            if let Some(member) = had.and_then(|person| person.member).filter(|member| !self.people().any(|(_, person)| person.member.as_ref() == Some(member))) {
                self.gone.insert(member);
            }
        }
        Ok(())
    }

    /// Which account somebody has he says himself: whoever could say it for him would act as him on his computer. In what anybody else says of him the
    /// account stays the one of before, also when he said another one a moment ago.
    fn keep_account(&self, writer: &str, change: &mut Change) {
        if change.kind != Kind::Person {
            return;
        }
        let Some(mut person) = change.value.as_ref().and_then(read::<SharedPerson>).filter(|person| person.member.as_deref() != Some(writer)) else { return };
        let before = self.entry(Kind::Person, &change.id).and_then(|held| read::<SharedPerson>(&held.value));
        person.account = before.filter(|before| before.member == person.member).and_then(|before| before.account);
        change.value = Some(value_of(&person));
    }

    /// From when on an owner can be taken out follows from the time of the line that asked for it first: the entry cannot say an earlier one.
    fn count_the_wait(&self, said: &Said<'_>, change: &mut Change) {
        if change.kind != Kind::Person {
            return;
        }
        let Some(mut person) = change.value.as_ref().and_then(read::<SharedPerson>).filter(|person| person.leaves_at.is_some()) else { return };
        let before = self.entry(Kind::Person, &change.id).and_then(|held| read::<SharedPerson>(&held.value)).and_then(|before| before.leaves_at);
        person.leaves_at = before.or_else(|| Some(self.time_for(said).saturating_add(OWNER_WAIT_SECS)));
        change.value = Some(value_of(&person));
    }

    /// Whether `member` has to wait at the time `now` before the owner `person` is taken out or gets a lower role.
    #[must_use]
    pub fn has_to_wait(&self, person: &str, member: &str, now: u64) -> bool {
        let one = self.entry(Kind::Person, person).and_then(|held| read::<SharedPerson>(&held.value));
        let one = one.filter(|one| one.is_owner_who_is_in() && one.member.as_deref() != Some(member));
        one.is_some_and(|one| one.leaves_at.is_none_or(|at| at > now.max(self.said_at)))
    }

    /// Whether the member who signed the line may make this change now.
    fn judge(&self, said: &Said<'_>, change: &Change) -> Result<(), Words> {
        let no = || Words::new("azworkspace-not-allowed");
        let (person, role) = self.person_of(said.member).ok_or_else(|| Words::new("azworkspace-team-nobody"))?;
        let before = self.entry(change.kind, &change.id).map(|held| &held.value);
        match change.kind {
            Kind::Person => self.judge_person(said, &person, role, change, before),
            Kind::Group | Kind::Membership => self.judge_group(said, &person, role, change, before),
            kind => {
                let is_one = match (kind, &change.value) {
                    (_, None) => !matches!(kind, Kind::About | Kind::GroupRules),
                    (Kind::About, Some(value)) => value.is_string() && change.id.is_empty(),
                    (Kind::GroupRules, Some(value)) => exact::<SharedRules>(value).is_some() && change.id.is_empty(),
                    (Kind::Server, Some(value)) => exact::<SharedServer>(value).is_some(),
                    (Kind::Domain, Some(value)) => exact::<SharedDomain>(value).is_some(),
                    (Kind::Network, Some(value)) => exact::<Network>(value).is_some_and(|network| network.id == change.id),
                    (Kind::Page, Some(value)) => exact::<SharedPage>(value).is_some(),
                    (Kind::Secret, Some(value)) => exact::<SecretRef>(value).is_some_and(|secret| secret.id == change.id),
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

    fn judge_person(&self, said: &Said<'_>, own: &str, role: Role, change: &Change, before: Option<&Value>) -> Result<(), Words> {
        let writer = said.member;
        let no = || Words::new("azworkspace-not-allowed");
        let unreadable = || Words::new("azworkspace-team-line-unreadable");
        let before: Option<SharedPerson> = before.and_then(read);
        let after: Option<SharedPerson> = change.value.as_ref().map(|value| exact(value).ok_or_else(unreadable)).transpose()?;
        // What a computer that adds a person may call him: nobody is taken for a mail address or for a membership.
        if before.is_none() && after.is_some() && !is_person_id(&change.id) {
            return Err(unreadable());
        }
        // An address is the one of one person: a mail server and a site know people by it.
        if let Some(address) = after.as_ref().and_then(|person| person.mail.as_ref()).and_then(SharedMail::address) {
            if self.people().any(|(other, person)| other != change.id && person.mail.as_ref().and_then(SharedMail::address).as_ref() == Some(&address)) {
                return Err(Words::new("azworkspace-model-person-exists").arg("address", address));
            }
        }
        // An account is the one of one person.
        let said_account = after.as_ref().filter(|person| person.member.as_deref() == Some(writer)).and_then(|person| person.account.clone());
        if let Some(account) = said_account.filter(|account| before.as_ref().is_none_or(|person| person.account.as_ref() != Some(account))) {
            if account.len() > ACCOUNT_CHARS {
                return Err(unreadable());
            }
            if self.people().any(|(other, person)| other != change.id && person.account.as_ref() == Some(&account)) {
                return Err(Words::new("azworkspace-team-account-twice"));
            }
        }
        // Somebody who joined says which account is the own one, and nothing else.
        if let (Some(before), Some(after)) = (&before, &after) {
            if change.id == own && before.member.as_deref() == Some(writer) {
                let same = SharedPerson { account: before.account.clone(), ..after.clone() };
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
        // Whom somebody wants out is said of an owner who is in, and by an owner.
        let (was_asked, is_asked) = (before.as_ref().is_some_and(|person| person.leaves_at.is_some()), after.as_ref().is_some_and(|person| person.leaves_at.is_some()));
        if is_asked && !after.as_ref().is_some_and(SharedPerson::is_owner_who_is_in) {
            return Err(unreadable());
        }
        if was_asked != is_asked && role < Role::Owner {
            return Err(no());
        }
        if gets != Some(Role::Owner) && self.has_to_wait(&change.id, writer, said.at) {
            return Err(Words::new("azworkspace-owner-waits"));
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
        if member.is_some() && self.people().any(|(other, person)| other != change.id && person.member == member) {
            return Err(Words::new("azworkspace-team-member-twice"));
        }
        // The first owner in the list is the founder: before that nobody else has the right to write it.
        if self.founder == writer && own.is_empty() && gets == Some(Role::Owner) && member.as_deref() != Some(writer) {
            return Err(no());
        }
        Ok(())
    }

    fn judge_group(&self, said: &Said<'_>, own: &str, role: Role, change: &Change, before: Option<&Value>) -> Result<(), Words> {
        let unreadable = || Words::new("azworkspace-team-line-unreadable");
        let no = || Words::new("azworkspace-groups-not-allowed");
        let mut asked: Vec<(GroupAction, Option<String>)> = Vec::new();
        if change.kind == Kind::Membership {
            let was: Option<Membership> = before.and_then(read);
            let is: Option<Membership> = change.value.as_ref().map(|value| exact(value).ok_or_else(unreadable)).transpose()?;
            if is.as_ref().is_some_and(|one| format!("{}|{}", one.group, one.person) != change.id) {
                return Err(unreadable());
            }
            if let Some(one) = &is {
                self.membership_fits(one, was.is_none(), said)?;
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
            let is: Option<Group> = change.value.as_ref().map(|value| exact(value).ok_or_else(unreadable)).transpose()?;
            let itself = Some(change.id.clone());
            if change.id == EVERYONE_ID && is.is_none() {
                return Err(Words::new("azworkspace-groups-everyone-fixed"));
            }
            if let Some(group) = is.as_ref().filter(|group| group.id == change.id) {
                self.group_fits(group, was.as_ref())?;
            }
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
                    if was.name != is.name {
                        asked.push((GroupAction::RenameGroup, itself.clone()));
                    }
                    if was.policy != is.policy {
                        asked.push((GroupAction::SetPolicy, itself.clone()));
                    }
                    // Only a project ends, so one that became a team would have no end.
                    if was.ends_on != is.ends_on || was.kind != is.kind {
                        asked.push((GroupAction::EndProject, itself));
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
        let workspace = Workspace { people: self.people().filter_map(|(id, _)| self.person(id)).collect(), groups: self.groups(), ..Workspace::default() };
        let limits = Limits::default();
        let c = GroupCtx { actor: own, today: self.day_for(said), limits: &limits };
        asked.into_iter().try_for_each(|(action, target)| workspace.can(&c, action, target.as_deref()))
    }

    /// The time of a line: its own, and never before the one that the newest line of an administrator or an owner says.
    fn time_for(&self, said: &Said<'_>) -> u64 {
        said.at.max(self.said_at)
    }

    fn day_for(&self, said: &Said<'_>) -> u32 {
        day_of(self.time_for(said))
    }

    fn parent_of(&self, group: &str) -> Option<&str> {
        self.entry(Kind::Group, group)?.value.get("parent")?.as_str()
    }

    fn group(&self, id: &str) -> Option<Group> {
        read(&self.entry(Kind::Group, id)?.value)
    }

    fn all_groups(&self) -> impl Iterator<Item = &str> {
        self.entries.range((Kind::Group, String::new())..(Kind::Membership, String::new())).map(|((_, id), _)| id.as_str())
    }

    /// How many groups lie above `group`; `None` for more than the window allows, and for a loop.
    fn depth_of(&self, group: &str, limits: &Limits) -> Option<usize> {
        let depth = std::iter::successors(self.parent_of(group), |up| self.parent_of(up)).take(limits.group_depth + 1).count();
        (depth <= limits.group_depth).then_some(depth)
    }

    /// Whether the window would let anybody make this group. What it would not is dropped when a workspace is loaded, and something else with it.
    fn group_fits(&self, group: &Group, was: Option<&Group>) -> Result<(), Words> {
        let (limits, unreadable) = (Limits::default(), || Words::new("azworkspace-team-line-unreadable"));
        if (group.kind == GroupKind::Everyone) != (group.id == EVERYONE_ID) || (group.id == EVERYONE_ID && group.parent.is_some()) {
            return Err(unreadable());
        }
        if group.name.chars().count() > limits.name_chars || group.id.len() > limits.name_chars || (group.name.trim().is_empty() && group.id != EVERYONE_ID) {
            return Err(unreadable());
        }
        // "Everyone" is one of them in the window, also while nobody has said anything of it.
        if was.is_none() && group.id != EVERYONE_ID && self.all_groups().filter(|id| *id != EVERYONE_ID).count() + 1 >= limits.groups {
            return Err(Words::new("azworkspace-groups-limit-groups").arg("max", limits.groups));
        }
        let Some(parent) = group.parent.as_deref().filter(|parent| was.is_none_or(|was| was.parent.as_deref() != Some(*parent))) else { return Ok(()) };
        if parent != EVERYONE_ID && self.entry(Kind::Group, parent).is_none() {
            return Err(Words::new("azworkspace-team-gone"));
        }
        if parent == EVERYONE_ID || std::iter::successors(Some(parent), |up| self.parent_of(up)).take(limits.group_depth + 1).any(|up| up == group.id) {
            return Err(unreadable());
        }
        // What lies below it moves with it.
        let below = |one: &str| std::iter::successors(Some(one), |up| self.parent_of(up)).take(limits.group_depth + 1).position(|up| up == group.id);
        let height = if was.is_some() { self.all_groups().filter_map(below).max().unwrap_or(0) } else { 0 };
        match self.depth_of(parent, &limits) {
            Some(depth) if depth + 1 + height <= limits.group_depth => Ok(()),
            _ => Err(Words::new("azworkspace-groups-limit-depth").arg("max", limits.group_depth)),
        }
    }

    /// The same of a membership.
    fn membership_fits(&self, one: &Membership, is_new: bool, said: &Said<'_>) -> Result<(), Words> {
        let limits = Limits::default();
        if one.group == EVERYONE_ID || one.added_by.chars().count() > limits.address_chars {
            return Err(Words::new("azworkspace-team-line-unreadable"));
        }
        if self.entry(Kind::Group, &one.group).is_none() || self.entry(Kind::Person, &one.person).is_none() {
            return Err(Words::new("azworkspace-team-gone"));
        }
        if !is_new {
            return Ok(());
        }
        let today = self.day_for(said);
        // As the window has it: nobody new comes into a project that is over.
        if self.group(&one.group).is_some_and(|group| group.is_over(today)) {
            return Err(Words::new("azworkspace-groups-project-over"));
        }
        let (mut all, mut of_person) = (0, 0);
        for ((_, id), held) in self.entries.range((Kind::Membership, String::new())..(Kind::Server, String::new())) {
            all += 1;
            let is_his = id.split_once('|').is_some_and(|(_, person)| person == one.person);
            of_person += usize::from(is_his && read::<Membership>(&held.value).is_some_and(|theirs| theirs.counts_in(self.group(&theirs.group).as_ref(), today)));
        }
        if of_person >= limits.groups_per_person {
            return Err(Words::new("azworkspace-groups-limit-person").arg("max", limits.groups_per_person));
        }
        if all >= limits.memberships {
            return Err(Words::new("azworkspace-groups-limit-total").arg("max", limits.memberships));
        }
        Ok(())
    }

    fn person(&self, id: &str) -> Option<Person> {
        let shared: SharedPerson = read(&self.entry(Kind::Person, id)?.value)?;
        let mail = shared.mail.map(|mail| PersonMail { local_part: mail.local_part, domain: mail.domain, mailbox: if mail.is_made { Mailbox::Yes } else { Mailbox::No } });
        Some(Person { id: id.to_string(), name: shared.name, role: shared.role, mail, account: shared.account, member: shared.member, leaves_at: shared.leaves_at })
    }

    fn of_kind<T: DeserializeOwned>(&self, kind: Kind) -> Vec<(String, T)> {
        self.entries.iter().filter(|((one, _), _)| *one == kind).filter_map(|((_, id), held)| Some((id.clone(), read(&held.value)?))).collect()
    }

    fn groups(&self) -> Groups {
        let mut groups = Groups::default();
        let all: Vec<Group> = self.of_kind::<Group>(Kind::Group).into_iter().map(|(_, group)| group).collect();
        // "Everyone" is always there, also when nobody has said anything of it.
        groups.groups.retain(|one| all.iter().all(|group| group.id != one.id));
        groups.groups.extend(all);
        groups.memberships = self.of_kind::<Membership>(Kind::Membership).into_iter().map(|(_, one)| one).collect();
        if let Some(rules) = self.entry(Kind::GroupRules, "").and_then(|held| read::<SharedRules>(&held.value)) {
            (groups.account_policy, groups.guest_membership_goes_up) = (rules.policy, rules.guest_membership_goes_up);
        }
        groups
    }

    /// What the person here changed since this state was put into `workspace`.
    #[must_use]
    pub fn changes(&self, workspace: &Workspace) -> Vec<Change> {
        let (now, unsaid) = (shared(workspace), unsaid());
        let gone = self.entries.keys().filter(|key| !now.contains_key(*key)).map(|(kind, id)| Change { kind: *kind, id: id.clone(), value: None });
        let is_said = |(key, value): &(&Key, &Value)| match self.entries.get(*key) {
            Some(held) => held.value != **value,
            None => unsaid.get(*key) != Some(*value),
        };
        let set = now.iter().filter(is_said).map(|((kind, id), value)| Change { kind: *kind, id: id.clone(), value: Some(value.clone()) });
        set.chain(gone).collect()
    }

    /// The change that the member `me` still has to sign, when he made `change` in the state `self` and the list is `newer` by now; and whether
    /// something of it does not hold any more.
    #[must_use]
    pub fn rebase(&self, newer: &Team, change: &Change, me: &str) -> (Option<Change>, bool) {
        let (key, unsaid) = ((change.kind, change.id.clone()), unsaid());
        let value = |state: &Team| state.entries.get(&key).map(|held| held.value.clone());
        let or_unsaid = |value: Option<Value>| value.or_else(|| unsaid.get(&key).cloned());
        let (base, now) = (value(self), value(newer));
        let base = or_unsaid(base);
        // A line has the whole entry: whoever wrote the last one did not say everything in it.
        let whose = newer.entries.get(&key).map_or(Whose::Others, |held| Whose::OthersOf(held.of_others(base.as_ref(), me)));
        let met = meet(change.kind, base.as_ref(), change.value.as_ref(), or_unsaid(now.clone()).as_ref(), &whose);
        let left = (met.value != now).then(|| Change { kind: change.kind, id: change.id.clone(), value: met.value });
        (left, met.is_lost)
    }

    /// Puts what `newer` says into `workspace`, which has the state of `self`, what the person here changed and signed since (`sent`), and what he
    /// changed after that. Of an entry that he and somebody else changed both changes hold as far as they go together ([the head](self)).
    pub fn merge(&self, newer: &Team, sent: &[Change], workspace: &mut Workspace) -> Merged {
        let (mut merged, unsaid) = (Merged::default(), unsaid());
        let mut wanted = shared(workspace);
        let sent: BTreeMap<Key, Option<&Value>> = sent.iter().map(|change| ((change.kind, change.id.clone()), change.value.as_ref())).collect();
        let keys: BTreeSet<&Key> = self.entries.keys().chain(newer.entries.keys()).chain(sent.keys()).collect();
        for key in keys {
            let of = |state: &'_ Team| state.entries.get(key).map(|held| held.value.clone()).or_else(|| unsaid.get(key).cloned());
            let base = sent.get(key).map_or_else(|| of(self), |value| value.cloned());
            let mine = wanted.get(key).cloned();
            let met = meet(key.0, base.as_ref(), mine.as_ref(), of(newer).as_ref(), &Whose::Others);
            if met.is_lost {
                merged.overtaken.push(key.clone());
            }
            if met.value == mine {
                continue;
            }
            merged.changed = true;
            match met.value {
                Some(value) => drop(wanted.insert(key.clone(), value)),
                None => drop(wanted.remove(key)),
            }
        }
        if merged.changed {
            (merged.asks, merged.other_keys) = put(&wanted, workspace);
        }
        merged
    }

    /// Puts the entries `keys` of `workspace` back to what this state says: what the person here changed there does not count.
    pub fn undo(&self, keys: &[Key], workspace: &mut Workspace) {
        let (mut wanted, unsaid) = (shared(workspace), unsaid());
        for key in keys {
            match self.entries.get(key).map(|held| &held.value).or_else(|| unsaid.get(key)) {
                Some(value) => drop(wanted.insert(key.clone(), value.clone())),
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

/// Whether `workspace` has nothing that the list of others would take the place of. A name alone, and the rules for groups that are not there, are
/// nothing.
#[must_use]
pub fn has_nothing(workspace: &Workspace) -> bool {
    Team::default().changes(workspace).iter().all(|change| match change.kind {
        Kind::About | Kind::GroupRules => true,
        Kind::Person | Kind::Group | Kind::Membership | Kind::Server | Kind::Domain | Kind::Network | Kind::Page | Kind::Secret => false,
    })
}

/// The workspace belongs to this computer alone again, or is shared for the first time: nobody in it is a member of a space.
pub fn nobody_is_in(workspace: &mut Workspace) {
    workspace.people.iter_mut().for_each(|person| (person.member, person.leaves_at) = (None, None));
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

/// Whether `id` is one that [`Workspace::add_person`] gives.
fn is_person_id(id: &str) -> bool {
    id.strip_prefix("person-").is_some_and(|number| (1..=20).contains(&number.len()) && number.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Makes `workspace` have exactly the shared entries `wanted`. What only this computer knows of a server, a domain or a page stays with it.
/// Answers the servers whose address or login is another one now, and those that somebody confirmed with another key.
fn put(wanted: &BTreeMap<Key, Value>, workspace: &mut Workspace) -> (Vec<Id>, Vec<Id>) {
    let of = |kind: Kind| wanted.iter().filter(move |((one, _), _)| *one == kind).map(|((_, id), value)| (id.clone(), value));
    if let Some(name) = wanted.get(&(Kind::About, String::new())).and_then(Value::as_str) {
        workspace.name = name.to_string();
    }
    let whole = Team { entries: wanted.iter().map(|(key, value)| (key.clone(), Held { value: value.clone(), by: String::new(), line: 0, added_by: String::new(), added_at: 0, said_by: BTreeMap::new() })).collect(), ..Team::default() };
    // The order of the lists is the one of this computer; what is new comes at the end.
    let mut people: Vec<Person> = workspace.people.iter().filter_map(|person| {
        let mut said = whole.person(&person.id)?;
        // Why a mailbox could not be made only this computer knows.
        if let (Some(mail), Some(own)) = (&mut said.mail, &person.mail) {
            if mail.mailbox == Mailbox::No && own.mailbox != Mailbox::Yes && own.address() == mail.address() {
                mail.mailbox = own.mailbox.clone();
            }
        }
        Some(said)
    }).collect();
    let known: Vec<String> = people.iter().map(|person| person.id.clone()).collect();
    people.extend(of(Kind::Person).filter(|(id, _)| !known.contains(id)).filter_map(|(id, _)| whole.person(&id)));
    workspace.people = people;
    let (counter, rev) = (workspace.groups.counter, workspace.groups.rev);
    let mut groups = whole.groups();
    (groups.counter, groups.rev) = (counter, rev);
    if groups != workspace.groups {
        groups.rev = rev.saturating_add(1);
        workspace.groups = groups;
    }
    let (mut asks, mut other_keys, mut moved) = (Vec::new(), Vec::new(), Vec::new());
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
        if !same_place {
            // What was confirmed and seen is about the place that it was, as in [`Workspace::change_server`].
            (server.host_key, server.kex_rule) = (None, None);
            (server.ipv4, server.checks, server.checked_at) = (None, Vec::new(), 0);
            server.openssh.clear();
            server.orders = TakesOrders::NotYet;
            moved.push(id.clone());
            asks.push(id);
        } else if before.host_key.is_some() && before.host_key != shared.host_key {
            other_keys.push(id);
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
        let before = (domain.mail_server.clone(), domain.dmarc, domain.dkim.clone(), domain.spf_include.clone());
        (domain.mail_server, domain.path, domain.dmarc, domain.dkim, domain.spf_include) = (shared.mail_server, shared.path, shared.dmarc, shared.dkim, shared.spf_include);
        let is_as_before = before == (domain.mail_server.clone(), domain.dmarc, domain.dkim.clone(), domain.spf_include.clone());
        // The lines of the domain follow from these, and are planned on each computer.
        if let Some(server) = domain.mail_server.clone().filter(|_| !is_as_before) {
            if let Err(why) = workspace.plan_mail_records(&name, &server) {
                // drop: the server is not in the list any more, and nothing is planned for it; whoever picks another one for the mail plans anew
                drop(why);
            }
        }
    }
    for id in moved {
        workspace.plan_lines_of(&id);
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
        (page.networks, page.follow_newest, page.pin_in_memory, page.app) = (shared.networks, shared.follow_newest, shared.pin_in_memory, shared.app);
    }
    let runners = &mut workspace.runners;
    runners.secrets = in_order(runners.secrets.iter().map(|one| one.id.clone()).collect(), whole.of_kind::<SecretRef>(Kind::Secret));
    (asks, other_keys)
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
