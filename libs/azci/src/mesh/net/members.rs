//! The members of the network of this machine: who may talk to whom.
//!
//! The list is the one of `azlin-mesh`, the same for azci, azproxy and the storage server: signed by the owner, numbered, and changed under a
//! lock of the folder, so that two programs of one machine that change it at the same moment both keep their change. This module says where azci
//! keeps it, what azci notes about a machine in it, and the rules of azci for a change.
//!
//! ```text
//! network.json       {"v":2,"name":"home","owner":"<hex of the public keys of the owner>"}
//! members.list       the signed list; the note of a machine is `<role> <id of its endpoint>`, and the one of the founder goes on with ` <number>`
//! member-keys.json   {"<id of a member>":"<hex of its public keys>"}
//! ```
//!
//! The list names a machine by the digest of its public keys ([`Id`]), so whoever has the keys can check them against it, and the list needs no more.
//! A machine that was taken out never comes back under the same id: `azci leave` takes its keys away, and the next `azci join` makes new ones.
//! `network.json` holds what the list does not say of itself: whose signature counts. It is written once, when the machine founds a network or a person
//! compared the two screens (`pair.rs`), and no list that comes later changes it.
//!
//! The number of the founder is the one of the settings of the runners (`rights.rs`) that every member has to have at least: a machine that has just
//! joined takes no older ones.
//!
//! The id of the endpoint is where iroh dials. It proves nothing here: who a machine is says the proof of `link.rs`.

use std::{collections::BTreeMap, fmt, sync::Arc};

use azlin_mesh::{
    kept::{Held, Kept, Left, NotChanged, Offered, Stored, Trouble},
    list::{judge, Known, List, News, Refused, Server, TakenOut, MOST_BYTES},
    Id, Member as Membership, NetworkKind,
};
use azlin_mesh_requests::MACHINE_NAME_MAX;
use azul_crypto::{
    hash::{hash_role, HashRole},
    rng::OsRng,
    sig::VerifyKeys,
};
use iroh::EndpointId;
use serde_json::{json, Value};

use super::{
    keys::{self, Identity, Owner, MAX_KEYS_BYTES},
    limits::MAX_DEVICES,
    names, rights,
    util::{hex, s, Home},
};
use crate::{
    clock::now_s,
    fsio::{read_capped, write_private},
};

/// What a machine is in its network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// It holds the owner key.
    Founder,
    /// It joined.
    Member,
    /// A member that sends jobs and runs none.
    Agent,
    /// The list says a role that this azci has no name for. Such a machine is shown and may do nothing here.
    NotKnown,
}

impl Role {
    pub const fn word(self) -> &'static str {
        match self {
            Role::Founder => "founder",
            Role::Member => "member",
            Role::Agent => "agent",
            Role::NotKnown => "not known",
        }
    }

    pub fn parse(word: &str) -> Role {
        match word {
            "founder" => Role::Founder,
            "member" => Role::Member,
            "agent" => Role::Agent,
            _ => Role::NotKnown,
        }
    }

    /// Whether a machine of this role may send jobs.
    pub const fn sends_jobs(self) -> bool {
        match self {
            Role::Founder | Role::Member | Role::Agent => true,
            Role::NotKnown => false,
        }
    }
}

impl fmt::Display for Role {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(self.word())
    }
}

/// A machine of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: Id,
    pub name: String,
    pub role: Role,
    /// Where iroh dials it. `None` when the note of the list has none that can be read: the machine cannot be called then, and may still call.
    pub dial: Option<EndpointId>,
}

impl Member {
    /// This machine as a member with `role`.
    pub fn of(identity: &Identity, name: &str, role: Role) -> Member {
        Member { id: identity.id(), name: clean_name(name), role, dial: Some(identity.dial()) }
    }

    pub fn id_text(&self) -> String {
        self.id.to_string()
    }

    /// Whether `key` names it: its name or its whole id.
    pub fn is(&self, key: &str) -> bool {
        self.name == key || self.id_text() == key
    }

    pub fn read(server: &Server) -> Member {
        let mut words = server.note.split(' ');
        let role = words.next().map_or(Role::NotKnown, Role::parse);
        let dial = words.next().and_then(|word| word.parse().ok());
        Member { id: server.id, name: server.name.clone(), role, dial }
    }

    fn server(&self) -> Server {
        let note = self.dial.map_or_else(|| self.role.word().to_string(), |dial| format!("{} {dial}", self.role.word()));
        Server { name: self.name.clone(), id: self.id, addresses: Vec::new(), note }
    }
}

/// What azci calls the machine it runs on, and the word for the machine that the scheduler picks: a member with such a name would be taken for it (its
/// jobs, its secrets).
pub static OWN_WORDS: [&str; 3] = ["here", "local", crate::nodes::ANY];

/// A name that is safe to print and to use in a file name: letters, digits, `-`, `_` and `.`, at most [`MACHINE_NAME_MAX`].
pub fn clean_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).take(MACHINE_NAME_MAX).collect();
    // the list takes a name that starts with a letter or a digit
    let cleaned = cleaned.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_string();
    if cleaned.is_empty() {
        "machine".to_string()
    } else if OWN_WORDS.contains(&cleaned.as_str()) {
        format!("{cleaned}-machine")
    } else {
        cleaned
    }
}

/// The digits of a short id: 48 bits of the id of the network: a look-alike owner key takes long to grind.
pub const SHORT_ID: usize = 12;

/// The id of a network: a hash of the public keys of its owner, 64 hex digits or more.
pub fn network_id(owner: &VerifyKeys) -> String {
    let mut data = b"azci-network-id-v1\0".to_vec();
    data.extend_from_slice(&hash_role(HashRole::Id, &owner.to_bytes()).bytes);
    hex(&hash_role(HashRole::Id, &data).bytes)
}

/// The third word in the note of the founder. A list without one asks for no settings.
fn settings_in(list: &List) -> u64 {
    list.servers.iter().find(|server| Member::read(server).role == Role::Founder).and_then(|server| server.note.split(' ').nth(2)?.parse().ok()).unwrap_or(0)
}

/// Writes the number `settings` into the note of the founder, unless a higher one is there.
fn number_settings(list: &mut List, settings: u64) {
    let settings = settings.max(settings_in(list));
    for server in &mut list.servers {
        let member = Member::read(server);
        if let (Role::Founder, Some(dial)) = (member.role, member.dial) {
            server.note = format!("{} {dial} {settings}", member.role.word());
        }
    }
}

/// Whether the list that holds is in its file as well.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InFile {
    Yes,
    /// It holds in this program. Why it is not in the file, or may be gone after a power cut.
    No(String),
    /// It is in the file, which was damaged before. The sentence says where the damaged one is now.
    InPlaceOfDamaged(String),
    /// It was read from a message, and nobody kept it.
    NotKept,
}

impl InFile {
    /// What a person has to hear, when there is something.
    pub fn trouble(&self) -> Option<&str> {
        match self {
            InFile::Yes | InFile::NotKept => None,
            InFile::No(why) | InFile::InPlaceOfDamaged(why) => Some(why),
        }
    }
}

impl From<Stored> for InFile {
    fn from(stored: Stored) -> InFile {
        match stored {
            Stored::Safe => InFile::Yes,
            Stored::InPlaceOfDamaged(aside) => InFile::InPlaceOfDamaged(format!("the file of the list was damaged and is written anew; what was in it is in {}", aside.display())),
            Stored::Not(why) => InFile::No(why.to_string()),
        }
    }
}

/// The network as its list says at one moment.
#[derive(Clone, Debug)]
pub struct View {
    /// The name of the network, in lower case.
    pub name: String,
    pub owner: VerifyKeys,
    /// The number of the list: every change has a higher one.
    pub serial: u64,
    /// The number of the settings of the runners that a member has to have at least.
    pub settings: u64,
    /// In the order of their names.
    pub members: Vec<Member>,
    /// The machines that the newest list names and that are out all the same: an older list took them out, and whoever made the newest did not know of it.
    pub kept_out: Vec<String>,
    pub in_file: InFile,
    /// How many machines can still be taken out in the life of this network: the list names each of them for ever.
    pub removals_left: usize,
}

impl View {
    fn of(known: &Known, owner: &VerifyKeys, in_file: InFile) -> View {
        let list = known.list();
        View {
            name: list.network.clone(),
            owner: owner.clone(),
            serial: list.serial,
            settings: settings_in(list),
            members: list.servers.iter().map(Member::read).collect(),
            kept_out: known.kept_out().iter().map(|server| server.name.clone()).collect(),
            in_file,
            removals_left: list.removals_left(),
        }
    }

    pub fn id(&self) -> String {
        network_id(&self.owner)
    }

    /// The first twelve digits of the id: what a person reads and types.
    pub fn short_id(&self) -> String {
        self.id().chars().take(SHORT_ID).collect()
    }

    pub fn find(&self, id: &Id) -> Option<&Member> {
        self.members.iter().find(|member| member.id == *id)
    }

    /// The member that `key` names, by its name or its whole id.
    pub fn named(&self, key: &str) -> Option<&Member> {
        self.members.iter().find(|member| member.is(key))
    }

    /// The machine that holds the owner key.
    pub fn founder(&self) -> Option<&Member> {
        self.members.iter().find(|member| member.role == Role::Founder)
    }

    /// The other machines, for the machine `own`.
    pub fn others<'a>(&'a self, own: &'a Id) -> impl Iterator<Item = &'a Member> {
        self.members.iter().filter(move |member| member.id != *own)
    }
}

/// What a change of the role of a machine did.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoleChange {
    Changed,
    /// It had the role already, and no new list was signed.
    WasSo,
}

/// What came of a list that a machine handed over.
#[must_use]
#[derive(Clone, Debug)]
pub struct Took {
    /// The list that holds now.
    pub view: View,
    pub news: News,
}

/// The network of this machine: whose signature counts, and the list.
pub struct Network {
    pub name: String,
    pub owner: VerifyKeys,
    home: Home,
    kept: Arc<Kept>,
}

impl fmt::Debug for Network {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.debug_struct("Network").field("name", &self.name).field("kept", &self.kept).finish_non_exhaustive()
    }
}

/// Why the role of a machine was not changed.
enum Stays {
    /// It has the role already, and no new number is given for nothing.
    WasSo,
    No(String),
}

impl fmt::Display for Stays {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Stays::WasSo => out.write_str("it has the role already"),
            Stays::No(why) => out.write_str(why),
        }
    }
}

impl Network {
    /// The network of this machine. `None`: it is in none.
    pub fn open(home: &Home) -> Result<Option<Network>, String> {
        let path = home.network_file();
        if !path.is_file() {
            return Ok(None);
        }
        let failed = |why: String| format!("{}: {why}. {}", path.display(), way_out(home, "azci leave takes the network away from this machine, then azci join NAME joins it again"));
        let value: Value = serde_json::from_slice(&read_capped(&path, MAX_KEYS_BYTES * 3)?).map_err(|e| failed(e.to_string()))?;
        if value.get("v").and_then(Value::as_u64) != Some(2) {
            return Err(failed("it is of a version that this azci does not read".to_string()));
        }
        let name = value.get("name").and_then(Value::as_str).ok_or_else(|| failed("it names no network".to_string()))?;
        if names::check(name).as_deref() != Ok(name) {
            return Err(failed(format!("{name:?} is no name of a network")));
        }
        let owner = value.get("owner").and_then(Value::as_str).ok_or_else(|| failed("it names no owner".to_string()))?;
        let owner = keys::verify_keys_of(owner).map_err(failed)?;
        Ok(Some(Network::at(home, name, owner)))
    }

    fn at(home: &Home, name: &str, owner: VerifyKeys) -> Network {
        Network { name: name.to_string(), kept: Arc::new(Kept::new(&home.members_file(), NetworkKind::Ci, name, owner.clone())), home: home.clone(), owner }
    }

    /// Writes down whose signature counts from now on.
    fn write(&self) -> Result<(), String> {
        self.home.ensure()?;
        let text = json!({"v": 2, "name": self.name, "owner": hex(&self.owner.to_bytes())}).to_string();
        write_private(&self.home.network_file(), text)
    }

    /// The members as the file has them now. It costs a look at the file, and a read when somebody has changed it.
    ///
    /// # Errors
    ///
    /// There is no list, or it cannot be read and never could be since this program runs.
    pub fn now(&self) -> Result<View, String> {
        match self.kept.held() {
            Held::List(known) => Ok(View::of(&known, &self.owner, InFile::Yes)),
            Held::NotStored(known, why) | Held::Before(known, why) => Ok(View::of(&known, &self.owner, InFile::No(why.to_string()))),
            Held::NoFile => Err(format!("the list of the members of {} is gone: `azci leave`, then `azci join {}`", self.name, self.name)),
            Held::NotRead(trouble) => Err(format!("the list of the members of {} cannot be read: {trouble}", self.name)),
            again @ Held::FoundedAgain => Err(again.to_string()),
        }
    }

    /// The first twelve digits of the id of the network, as [`View::short_id`] has them, for a machine whose list is gone.
    pub fn short_id(&self) -> String {
        network_id(&self.owner).chars().take(SHORT_ID).collect()
    }

    /// Whether `id` is a member of this network now: what a link asks for every record on it.
    pub fn member(&self, network: &str, id: &Id) -> Membership {
        self.kept.member(network, id)
    }

    /// The signed list, to hand it on as it is: the newest one, and the older ones that take somebody out whom it still names, as far as they fit into a message.
    pub fn text(&self) -> Option<String> {
        self.kept.held().known().map(|known| known.text_within(MOST_BYTES))
    }

    /// The question which list another machine holds, the answer to it, and what to do with the answer: they are the ones of `azlin-mesh`.
    pub const fn kept(&self) -> &Arc<Kept> {
        &self.kept
    }

    /// Takes a list that a machine handed over, when the owner signed it and it is newer or takes somebody out who is in here. What the news are is to be said to
    /// the person (`client::news_line`).
    ///
    /// An older list than the one that is here changes nothing and is no error: the view is the one that holds. A list that was on its way does not bring a
    /// machine back into the network that it left.
    pub fn offer(&self, text: &str) -> Result<Took, String> {
        self.home.ensure()?;
        self.took(self.kept.offer_from_server(text))
    }

    fn took(&self, offered: Result<Offered, Refused>) -> Result<Took, String> {
        match offered {
            Ok(offered) => Ok(Took { view: View::of(&offered.taken.held, &self.owner, offered.stored.into()), news: offered.taken.news }),
            Err(Refused::Older { .. }) => Ok(Took { view: self.now()?, news: News::Same }),
            Err(refused) => Err(refused.to_string()),
        }
    }

    /// Changes the list on the machine that holds the owner key. `change` gets it as it is in the file at that moment, under the lock of the
    /// folder: a change that another program of this machine made just before is in it. The number of the settings goes into every list.
    fn change<E>(&self, owner: &Owner, change: impl FnOnce(&mut List) -> Result<(), E>) -> Result<View, NotChanged<E>> {
        let settings = rights::seen(&self.home);
        let changed = self.kept.change(&owner.signing, now_s(), &mut OsRng, |list| {
            change(list)?;
            number_settings(list, settings);
            Ok(())
        })?;
        Ok(View::of(&changed.known, &self.owner, changed.stored.into()))
    }

    /// Signs the list again with the number of the newest settings of the runners, unless it has that number: whoever has the list knows then that older ones do
    /// not count any more.
    pub fn note_settings(&self, owner: &Owner, settings: u64) -> Result<(), String> {
        if self.now()?.settings >= settings {
            return Ok(());
        }
        let numbered = self.change(owner, |list| {
            number_settings(list, settings);
            Ok::<_, String>(())
        });
        let view = numbered.map_err(s)?;
        match (view.settings >= settings, view.in_file) {
            (false, _) => Err(format!("the list of the members names version {} of the settings, not {settings}", view.settings)),
            (true, InFile::No(why)) => Err(why),
            (true, InFile::Yes | InFile::InPlaceOfDamaged(_) | InFile::NotKept) => Ok(()),
        }
    }

    /// Adds a member. The names stay distinct: a second `mac` is `mac-2`. The member as the list has it.
    ///
    /// A machine that is in the list already, and never heard that it was accepted, gets the name that it says now and keeps its role. One that was taken out is
    /// refused: whoever stole its keys has the same ones.
    pub fn add(&self, owner: &Owner, member: &Member) -> Result<(Member, View), String> {
        let mut added = Member { role: Role::Member, ..member.clone() };
        let view = self.change(owner, |list| {
            if list.is_removed(&added.id) {
                return Err(format!(
                    "{:?} was taken out of this network, and its keys never get in again: take the file node.key out of its azci folder and join once more, so that it makes new ones",
                    added.name
                ));
            }
            if let Some(have) = list.server(&added.id).map(Member::read) {
                match have.role {
                    Role::Founder => return Err("the machine that holds the owner key is in the list already".to_string()),
                    Role::NotKnown => return Err(format!("{:?} is in the list with a role that this azci does not know (azci update)", have.name)),
                    Role::Member | Role::Agent => added.role = have.role,
                }
                let (TakenOut::Server(_) | TakenOut::NotThere) = list.take_out(&have.name);
            }
            if list.servers.len() >= MAX_DEVICES {
                return Err(format!("the list has {MAX_DEVICES} members already, which is the most; take one out first"));
            }
            let (base, mut number) = (added.name.clone(), 2);
            while list.servers.iter().any(|have| have.name == added.name) {
                added.name = format!("{base}-{number}");
                number += 1;
            }
            list.put(added.server());
            Ok(())
        });
        Ok((added, view.map_err(s)?))
    }

    /// Whether the machine `id` was taken out: its keys never get in again.
    pub fn is_removed(&self, id: &Id) -> Result<bool, String> {
        match self.kept.held() {
            Held::List(known) | Held::NotStored(known, _) | Held::Before(known, _) => Ok(known.list().is_removed(id)),
            Held::NoFile | Held::NotRead(_) | Held::FoundedAgain => self.now().map(|_| false),
        }
    }

    /// Takes a member out, by its name or its id. The machine that holds the owner key stays.
    pub fn remove(&self, owner: &Owner, key: &str) -> Result<(Member, View), String> {
        let mut gone = None;
        let view = self.change(owner, |list| {
            let member = list.servers.iter().map(Member::read).find(|member| member.is(key)).ok_or_else(|| format!("no member {key:?} in the list"))?;
            if member.role == Role::Founder {
                return Err("the machine that holds the owner key stays in the list; azci leave on it ends the network".to_string());
            }
            match list.take_out(&member.name) {
                TakenOut::Server(_) => gone = Some(member),
                TakenOut::NotThere => return Err(format!("no member {key:?} in the list")),
            }
            Ok(())
        });
        let view = view.map_err(s)?;
        Ok((gone.ok_or("no member was taken out")?, view))
    }

    /// Makes a member an agent, or an agent a member. The machine and the list that holds then.
    pub fn set_role(&self, owner: &Owner, key: &str, role: Role) -> Result<(Member, View, RoleChange), String> {
        match role {
            Role::Member | Role::Agent => {}
            Role::Founder | Role::NotKnown => return Err(format!("{:?} is not a role that a machine can get: member or agent", role.word())),
        }
        let mut found = None;
        let changed = self.change(owner, |list| {
            let member = list.servers.iter().map(Member::read).find(|member| member.is(key)).ok_or_else(|| Stays::No(format!("no member {key:?} in the list")))?;
            let member = found.insert(member);
            if member.role == Role::Founder {
                return Err(Stays::No("the machine that holds the owner key keeps its role".to_string()));
            }
            if member.role == role {
                return Err(Stays::WasSo);
            }
            member.role = role;
            list.put(member.server());
            Ok(())
        });
        match (changed, found) {
            (Ok(view), Some(member)) => Ok((member, view, RoleChange::Changed)),
            (Err(NotChanged::Stopped(Stays::WasSo)), Some(member)) => Ok((member, self.now()?, RoleChange::WasSo)),
            (Err(why), _) => Err(why.to_string()),
            (Ok(_), None) => Err(format!("no member {key:?} in the list")),
        }
    }
}

/// Creates a network of this name: the list with the first machine alone, signed by `owner`, kept.
pub fn found(home: &Home, owner: &Owner, founder: &Identity, machine: &str, network: &str) -> Result<(Network, View), String> {
    if home.members_file().exists() {
        return Err(format!("{} is there from an earlier network: take the file away", home.members_file().display()));
    }
    home.ensure()?;
    let made = Network::at(home, network, owner.verify.clone());
    let founded = made.kept.found(&owner.signing, now_s(), &mut OsRng, |list| {
        list.put(Member::of(founder, machine, Role::Founder).server());
        number_settings(list, rights::seen(home));
        Ok::<_, String>(())
    });
    let founded = founded.map_err(s)?;
    let view = View::of(&founded.known, &made.owner, founded.stored.into());
    if let InFile::No(why) = &view.in_file {
        return Err(format!("the list of the members cannot be kept: {why}"));
    }
    // The list goes first: a machine that stops between the two takes no job, and says that the file with the name is gone.
    made.write()?;
    Ok((made, view))
}

/// A list that a machine got when it joined, read against the owner that it came with. Nothing is kept: the caller compares the network with the one
/// that the person confirmed first.
pub fn read_first(network: &str, owner: &VerifyKeys, text: &str) -> Result<View, String> {
    let known = match judge(None, text, NetworkKind::Ci, network, owner) {
        Ok(taken) => taken.held,
        Err(Refused::OtherNetwork(other)) => return Err(format!("the list that came back is of {other}, not of {network}")),
        Err(refused) => return Err(refused.to_string()),
    };
    let view = View::of(&known, owner, InFile::NotKept);
    if view.members.iter().filter(|member| member.role == Role::Founder).count() != 1 {
        return Err("the list has not exactly one machine that holds the owner key".to_string());
    }
    Ok(view)
}

/// Makes the network of `text` the one of this machine, after a person compared the screens. A machine that is in one leaves it first.
pub fn accept_first(home: &Home, network: &str, owner: &VerifyKeys, text: &str) -> Result<(Network, View), String> {
    if home.network_file().is_file() {
        return Err("this machine is in a network already: `azci leave` first".to_string());
    }
    let first = read_first(network, owner, text)?;
    let made = Network::at(home, network, owner.clone());
    home.ensure()?;
    // What is left of a network without its name is of no use, and its notes would refuse the settings of this one as older.
    super::network::forget_rest(home)?;
    // The list goes first: a machine that stops between the two takes no job, and joins again.
    // a person said yes to this one
    let Took { view, .. } = made.took(made.kept.offer(text))?;
    if let InFile::No(why) = &view.in_file {
        return Err(format!("the list of the members cannot be kept: {why}"));
    }
    if view.serial != first.serial {
        return Err(format!("{} holds another list of this network, version {}: take the file away and join again", home.members_file().display(), view.serial));
    }
    made.write()?;
    Ok((made, view))
}

/// The way out of a network that nobody can let this machine into.
pub static ANEW: &str = "azci leave takes that network away from this machine and keeps its owner key, then azci network create NAME makes a new one or azci join NAME joins another";

/// What a person can do about a network whose file with the name is gone or damaged. `member`: the words for a machine without the owner key, which the one that
/// holds it lets in again. The machine with the owner key needs its list for that (`name_again`).
pub fn way_out(home: &Home, member: &'static str) -> &'static str {
    match (home.owner_key_file().is_file(), home.members_file().is_file()) {
        (true, true) => "azci join with the name of the network makes that file again, azci leave gives the network up",
        (true, false) => ANEW,
        (false, true | false) => member,
    }
}

/// What came of naming a network again.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NamedAgain {
    Yes,
    /// The list names this machine with other keys than the ones that it has ([`not_in_own_list`]). Nothing was written: the machine would count as one of the
    /// network, and nobody could let it in.
    OtherKeys,
}

/// Writes the file that names the network again, on the machine that holds the owner key.
///
/// # Errors
///
/// The list that is here is not of `network`, or not signed with that key.
pub fn name_again(home: &Home, owner: &Owner, network: &str) -> Result<NamedAgain, String> {
    let made = Network::at(home, network, owner.verify.clone());
    let view = made.now()?;
    if own(home, &view)?.is_none() {
        return Ok(NamedAgain::OtherKeys);
    }
    made.write().map(|()| NamedAgain::Yes)
}

/// The list names the machine with the owner key by other keys than the ones that it has now. Nobody else can let it in again.
pub fn not_in_own_list(home: &Home, network: &str) -> String {
    format!("the list of {network} names this machine with other keys than the ones in {}", home.key_file().display())
}

/// Takes the list of the members away from this machine. Another program of it that is about to write a newer one does not bring it back.
pub fn leave(home: &Home) -> Result<Left, String> {
    // Without the file that names the network the folder has no lock of it. A listener that still runs knows the name and may write the list once more: the
    // machine takes no job then either, and says so.
    let Ok(Some(network)) = Network::open(home) else {
        return match std::fs::remove_file(home.members_file()) {
            Ok(()) => Ok(Left::Now),
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => Ok(Left::Before),
            Err(why) => Err(format!("{}: {why}", home.members_file().display())),
        };
    };
    match network.kept.leave() {
        Ok(left) => Ok(left),
        // it is gone; a list that is there again after a power cut finds no key of this machine
        Err(Trouble::NotSafe(..)) => Ok(Left::Now),
        Err(why @ (Trouble::Io(..) | Trouble::Locked(_) | Trouble::OpenFolder(_) | Trouble::OldFile(_) | Trouble::OtherFile(_) | Trouble::Refused(_))) => Err(why.to_string()),
    }
}

/// The network and its members now. `None`: this machine is in no network.
pub fn load(home: &Home) -> Result<Option<(Network, View)>, String> {
    let Some(network) = Network::open(home)? else { return Ok(None) };
    let view = network.now()?;
    Ok(Some((network, view)))
}

/// This machine in the list, found without its key: the keyring is not asked. `None` when it has no key, or is not in the list.
pub fn own<'a>(home: &Home, view: &'a View) -> Result<Option<&'a Member>, String> {
    let Some(dial) = keys::own_dial(home)? else { return Ok(None) };
    Ok(view.members.iter().find(|member| member.dial.is_some_and(|have| have.to_string() == dial)))
}

/// The id of this machine: from the list without its key, else from the key itself.
pub fn own_id(home: &Home, view: &View) -> Result<Id, String> {
    match own(home, view)? {
        Some(member) => Ok(member.id),
        None => Ok(keys::load_or_create(home)?.id()),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the public keys of the members

fn read_keys(home: &Home) -> BTreeMap<String, String> {
    // drop: a file that cannot be read costs a question to the member, nothing else: every key is checked against the list when it is used
    read_capped(&home.member_keys_file(), MAX_DEVICES * MAX_KEYS_BYTES * 3).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// Keeps the public keys that the member `id` said are its own, when they are: the id is their digest.
pub fn learn(home: &Home, view: &View, id: &Id, keys_hex: &str) -> Result<VerifyKeys, String> {
    let keys = keys::keys_of_id(id, keys_hex)?;
    let mut all = read_keys(home);
    if all.get(&id.to_string()).map(String::as_str) != Some(keys_hex) {
        all.insert(id.to_string(), keys_hex.to_string());
        // machines that left take their keys with them
        all.retain(|have, _| Id::parse(have).is_some_and(|have| view.find(&have).is_some()));
        write_private(&home.member_keys_file(), json!(all).to_string())?;
    }
    Ok(keys)
}

/// The public keys of the members of now, as far as this machine has heard them: whose signatures the cache of the steps believes. A member that never
/// talked to this machine is missing, and what it signed is not believed until it does.
pub fn member_verify_keys(home: &Home) -> Result<Vec<VerifyKeys>, String> {
    let Some((_, view)) = load(home)? else { return Ok(Vec::new()) };
    let all = read_keys(home);
    Ok(view.members.iter().filter_map(|member| keys::keys_of_id(&member.id, all.get(&member.id_text())?).ok()).collect())
}

#[cfg(test)]
#[path = "members_test.rs"]
mod tests;
