//! The words of the network of this machine: `azci network create NAME`, `azci network`, `azci network remove MACHINE`,
//! `azci join NAME` and `azci leave`. A machine is in one network at most. Joining a network while in another moves the machine:
//! the block that `join` shows says so and asks once.

use std::{
    io::{BufRead, IsTerminal, Write},
    net::{SocketAddr, ToSocketAddrs},
    time::Duration,
};

use serde_json::{json, Value};

use crate::{
    args::take_flag,
    clock::now_s,
    job::Store,
    mesh::{firewall, listener, settings},
    node::{parse_target, Node},
    textfmt::id12,
};

use azlin_mesh::{
    answer::{Answer, Answers, End, Net, Reason},
    kept::Left,
};

use super::{
    cli::{runtime, take_value},
    client::{self, Announced, Caller, Direct, JoinWant, Out},
    endpoint::{self, Lan},
    keys::{self, Gone, Identity},
    link::Why,
    members::{self, clean_name, InFile, Role, View, ANEW},
    names, pair,
    talk::ListNews,
    util::Home,
};

/// The network of this machine as its list says.
pub struct Summary {
    pub name: String,
    /// The short id.
    pub id: String,
    /// The machine of the list that holds the owner key: its name and its id.
    pub keeper_name: String,
    pub keeper_id: String,
    /// Whether this machine holds the owner key.
    pub owner_here: bool,
    pub machines: usize,
    pub epoch: u64,
    pub fingerprint: String,
    pub this_name: String,
    pub this_id: String,
    /// Where iroh dials this machine: the ID of `--at ID@IP:PORT`.
    pub this_dial: String,
}

/// The network that this machine is in, as far as its files say it.
pub enum Current {
    Listed(Summary),
    /// Its list of members is gone or cannot be read. The file of the network still has the name, and the key that makes the short id.
    NoList { name: String, id: String, why: String },
}

impl Current {
    pub fn name(&self) -> &str {
        match self {
            Current::Listed(have) => &have.name,
            Current::NoList { name, .. } => name,
        }
    }

    /// The short id.
    pub fn id(&self) -> &str {
        match self {
            Current::Listed(have) => &have.id,
            Current::NoList { id, .. } => id,
        }
    }
}

/// What a machine has that has no file with the name of its network.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unnamed {
    /// Nothing: it is in no network.
    Nothing,
    /// Other files of a network: the one with the name was lost, and no job runs here or goes out until the machine joins or leaves.
    Rest,
}

impl Unnamed {
    /// Asked when [`current`] found no network.
    pub fn of(home: &Home) -> Result<Unnamed, String> {
        Ok(if super::rights::has_rest(home).map_err(|why| why.to_string())? { Unnamed::Rest } else { Unnamed::Nothing })
    }
}

/// What `azci join NAME` has to do on this machine.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Joining {
    /// It is in NAME already.
    Already,
    /// It is in a network, leaves it, and asks NAME with new keys.
    Moves,
    /// It is in none, and asks NAME.
    Asks,
}

fn joining(home: &Home, current: Option<&Current>, network: &str, typed_id: Option<&str>) -> Result<Joining, String> {
    match current {
        Some(Current::Listed(have)) if have.name == network && typed_id.is_none_or(|id| id == have.id) => match (have.in_list(), have.owner_here) {
            (true, _) => Ok(Joining::Already),
            // nobody else can let it in
            (false, true) => Err(format!("{}: {ANEW}", members::not_in_own_list(home, network))),
            // its keys are gone: the machine with the owner key lets it in with new ones
            (false, false) => Ok(Joining::Moves),
        },
        // one that has no list any more joins its own network like another one: it gets a new list and new keys
        Some(Current::Listed(_) | Current::NoList { .. }) => Ok(Joining::Moves),
        None if home.owner_key_file().is_file() => named_again(home, network, typed_id).map(|()| Joining::Already),
        None => Ok(Joining::Asks),
    }
}

/// A machine that lost the name of its network and still holds the owner key is in it again when a person types the name: its key signed the list that is
/// here, and nobody else has to let it in. A key that does not fit the list stops the joining: with it in its place the machine would count as an owner.
fn named_again(home: &Home, network: &str, typed_id: Option<&str>) -> Result<(), String> {
    let path = home.owner_key_file();
    if !home.members_file().is_file() {
        return Err(match Unnamed::of(home)? {
            Unnamed::Nothing => format!("{} holds the owner key of an earlier network; move the file away to join {network}", path.display()),
            Unnamed::Rest => name_lost(home),
        });
    }
    // the list is here, so the person can also have typed another name
    let not_it = |why: String| format!("this machine holds the owner key of a network ({}), and it cannot be {network} again: {why}. A network of another name is joined by that name; {ANEW}", path.display());
    let owner = keys::load_owner(home)?.ok_or_else(|| format!("{} is gone", path.display()))?;
    let id = members::network_id(&owner.verify);
    if typed_id.is_some_and(|typed| !id.starts_with(typed) || typed.len() < members::SHORT_ID) {
        return Err(not_it(format!("its id is {}", id.chars().take(members::SHORT_ID).collect::<String>())));
    }
    match members::name_again(home, &owner, network).map_err(not_it)? {
        members::NamedAgain::Yes => Ok(()),
        members::NamedAgain::OtherKeys => Err(format!("{}: {ANEW}", members::not_in_own_list(home, network))),
    }
}

/// The sentence for [`Unnamed::Rest`].
pub(super) fn name_lost(home: &Home) -> String {
    format!(
        "the file that names the network is gone ({}), and other files of the network are here, so no job runs here: {}",
        home.network_file().display(),
        members::way_out(home, "azci join NAME joins it again, azci leave takes them away")
    )
}

/// The line for a machine that lost the name of its network and joins `view`: when the list that is left is not of that network, others still have it in theirs.
/// Asked before the files of the new network take the place of the old ones.
fn left_unnamed(home: &Home, view: &View) -> Result<Option<String>, String> {
    match Unnamed::of(home)? {
        Unnamed::Nothing => return Ok(None),
        Unnamed::Rest => {}
    }
    let same = std::fs::read_to_string(home.members_file()).is_ok_and(|text| members::read_first(&view.name, &view.owner, &text).is_ok());
    Ok((!same).then(|| {
        format!(
            "this machine had files of a network without its name, and they are gone now; if that was another network than {}, nobody there was told: on the machine that holds its owner key, azci network remove takes this one out",
            view.name
        )
    }))
}

/// The network that this machine is in, also when its list of members cannot be read: such a machine can still leave and join. `None`: no file names one
/// ([`Unnamed`]).
pub fn current(home: &Home) -> Result<Option<Current>, String> {
    let Some(network) = members::Network::open(home)? else { return Ok(None) };
    match network.now() {
        Ok(_) => Ok(summary(home)?.map(Current::Listed)),
        Err(why) => Ok(Some(Current::NoList { name: network.name.clone(), id: network.short_id(), why })),
    }
}

impl Summary {
    /// Whether the list names this machine, with the keys that it has.
    pub fn in_list(&self) -> bool {
        !self.this_name.is_empty()
    }

    /// `home (id a1b2c3), 3 machines`
    pub fn line(&self) -> String {
        format!("{} (id {}), {} machine{}", self.name, self.id, self.machines, if self.machines == 1 { "" } else { "s" })
    }
}

/// The network of this machine, read from its list; `None` when the machine is in no network.
pub fn summary(home: &Home) -> Result<Option<Summary>, String> {
    let Some((_, view)) = members::load(home)? else { return Ok(None) };
    let this_id = members::own_id(home, &view)?;
    let keeper = view.founder();
    Ok(Some(Summary {
        id: view.short_id(),
        keeper_name: keeper.map_or(String::new(), |member| member.name.clone()),
        keeper_id: keeper.map_or(String::new(), |member| member.id_text()),
        owner_here: home.owner_key_file().is_file(),
        machines: view.members.len(),
        epoch: view.serial,
        fingerprint: pair::owner_fingerprint(&view.owner),
        this_name: view.find(&this_id).map_or(String::new(), |member| member.name.clone()),
        this_id: this_id.to_string(),
        this_dial: keys::own_dial(home)?.unwrap_or_default(),
        name: view.name,
    }))
}

/// The line `azci status` shows under the listener line; `None` for a machine in no network.
pub fn status_line() -> Option<String> {
    status_line_in(&Home::open().ok()?)
}

fn status_line_in(home: &Home) -> Option<String> {
    let have = match current(home) {
        Ok(Some(Current::Listed(have))) => have,
        Ok(Some(Current::NoList { name, id, why })) => return Some(format!("network: {name} (id {id}), and no job runs here: {why}")),
        Ok(None) => {
            return match Unnamed::of(home) {
                Ok(Unnamed::Nothing) => None,
                Ok(Unnamed::Rest) => Some(format!("network: {}", name_lost(home))),
                Err(why) => Some(format!("network: {why}")),
            }
        }
        Err(why) => return Some(format!("network: no job runs here. {why}")),
    };
    let mut lines = vec![format!("network: {}", have.line())];
    // a machine that never saw settings has nothing to tell about them
    let told = if matches!(super::rights::load(home), Ok(None)) && !home.rights_state_file().exists() { Vec::new() } else { super::rights::status_lines(home) };
    lines.extend(told.into_iter().map(|line| format!("settings of this machine: {line}")));
    Some(lines.join("\n"))
}

/// The name and the short id of the network of this machine, read from the file; no question goes out on the network.
pub fn own_network() -> Option<(String, String)> {
    let home = Home::open().ok()?;
    let (_, view) = members::load(&home).ok().flatten()?;
    let id = view.short_id();
    Some((view.name, id))
}

/// What `-n NAME` and `--network NAME` accept: the name of the network of this machine (the job runs as it would without -n) and the hosted network
/// of Azlin (a line says it opens later). Every other name is answered with one line.
pub fn check_selected(asked: &str) -> Result<(), String> {
    if names::is_hosted(asked) {
        return Err(names::HOSTED_LINE.to_string());
    }
    let home = Home::open()?;
    match (members::load(&home)?, Unnamed::of(&home)?) {
        (Some((_, view)), Unnamed::Nothing | Unnamed::Rest) => check_selected_in(asked, Some((view.name.clone(), view.short_id()))),
        (None, Unnamed::Nothing) => check_selected_in(asked, None),
        (None, Unnamed::Rest) => Err(name_lost(&home)),
    }
}

/// [`check_selected`] for a machine whose network is `own` (its name and short id).
pub fn check_selected_in(asked: &str, own: Option<(String, String)>) -> Result<(), String> {
    if names::is_hosted(asked) {
        return Err(names::HOSTED_LINE.to_string());
    }
    match own {
        Some((name, _)) if name == asked.to_lowercase() => Ok(()),
        Some((name, _)) => Err(format!("This machine is in {name}; -n takes {name} or {}", names::HOSTED)),
        None => Err(format!("This machine is in no network; azci network create NAME creates one, azci join NAME joins one (-n takes the name of the network of this machine or {})", names::HOSTED)),
    }
}

fn json_line(value: &Value) {
    crate::say(&value.to_string());
}

// ---------------------------------------------------------------------------------------------------------------
// network create

/// `azci network create NAME [--name MACHINE] [--json] [--firewall ask|yes|no]`: this machine makes the network and installs its
/// listener service.
pub fn create_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let mode = firewall::take_mode(&mut args)?;
    let machine = take_value(&mut args, "--name")?;
    let usage = "usage: azci network create NAME [--name MACHINE] [--json] [--firewall ask|yes|no]";
    let [asked] = args.as_slice() else { return Err(format!("{usage}; NAME is the name of the new network, for example home or office")) };
    let network = names::check(asked)?;
    let home = Home::open()?;
    if let Some(have) = summary(&home)? {
        return Err(format!("This machine is in {} (id {}) already; azci leave takes it out first", have.name, have.id));
    }
    // First, because the owner key that is here can be the one of the list that is left, and before a key is made: that list makes the founding fail, and the
    // next try would find the owner key of a network that never was.
    match Unnamed::of(&home)? {
        Unnamed::Nothing => {}
        Unnamed::Rest => return Err(name_lost(&home)),
    }
    if home.owner_key_file().is_file() {
        return Err(format!("{} holds the owner key of an earlier network; move the file away to found a new one", home.owner_key_file().display()));
    }
    let identity = keys::load_or_create(&home)?;
    let wanted = clean_name(&machine.unwrap_or_else(client::hostname));
    let owner = keys::create_owner(&home)?;
    members::found(&home, &owner, &identity, &wanted, &network)?;
    let have = summary(&home)?.ok_or("the list of the new network is not there")?;
    let installed = listener::install_here(store, mode);
    if json_out {
        let listener_json = installed.as_ref().ok().map(|(done, manager, unit)| serde_json::from_str::<Value>(&done.json(*manager, unit)).unwrap_or(Value::Null));
        json_line(&json!({
            "v": 1, "ok": installed.is_ok(), "name": have.this_name, "network": have.name, "id": have.id, "epoch": have.epoch,
            "owner_fingerprint": have.fingerprint, "listener": listener_json, "listener_error": installed.as_ref().err(),
            "error": installed.as_ref().err().map(|why| not_installed(why)),
        }));
        return Ok(code_of(&installed));
    }
    crate::say(&format!(
        "created the network {} (id {}): this machine (\"{}\") holds the owner key ({}); owner fingerprint {}.",
        have.name,
        have.id,
        have.this_name,
        home.owner_key_file().display(),
        have.fingerprint
    ));
    say_installed(&installed);
    Ok(code_of(&installed))
}

/// The listener service that a command installs last.
type Installed = Result<(listener::Installed, crate::service::Manager, crate::service::Unit), String>;

fn not_installed(why: &str) -> String {
    format!("the listener service was not installed: {why}")
}

/// A machine whose listener is not installed takes no jobs, so the command did not do all of its work.
fn code_of(installed: &Installed) -> u8 {
    u8::from(installed.is_err())
}

fn say_installed(installed: &Installed) {
    match installed {
        Ok((done, _, _)) => {
            crate::say(&done.line);
            for line in &done.next {
                crate::say(line);
            }
        }
        Err(why) => eprintln!("AzCI: {}\nNext: azci mesh serve runs the listener in this terminal", not_installed(why)),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// network

/// `azci network [--json]`: the name, the short id and the machines of the network of this machine.
pub fn show_command(rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("usage: azci network [--json]; azci network create NAME makes a network, azci network remove MACHINE takes a machine out; not {extra:?}"));
    }
    let home = Home::open()?;
    let Some(have) = summary(&home)? else {
        match Unnamed::of(&home)? {
            Unnamed::Nothing => {}
            Unnamed::Rest => return Err(name_lost(&home)),
        }
        if json_out {
            json_line(&json!({"v": 1, "ok": true, "network": Value::Null}));
        } else {
            crate::say("This machine is in no network yet: azci network create NAME makes one, azci join NAME joins one.");
        }
        return Ok(0);
    };
    let view = client::my_view(&home)?;
    let port = listener::running_port(&home, now_s());
    if json_out {
        let machines: Vec<Value> = view.members.iter().map(member_json).collect();
        json_line(&json!({
            "v": 1, "ok": true,
            "network": {
                "name": have.name, "id": have.id, "machines": have.machines, "epoch": have.epoch,
                "owner_fingerprint": have.fingerprint, "machine_list": machines, "kept_out": view.kept_out, "list_trouble": view.in_file.trouble(), "removals_left": view.removals_left,
            },
            "this_machine": {"name": have.this_name, "id": have.this_id, "dial": have.this_dial, "owner_key": have.owner_here, "port": port},
        }));
        return Ok(0);
    }
    crate::say(&format!("network: {}", have.line()));
    crate::say(&format!("list of members at epoch {} (owner fingerprint {})", have.epoch, have.fingerprint));
    for member in &view.members {
        let here = if member.id_text() == have.this_id { "  (this machine)" } else { "" };
        let key = match member.role {
            Role::Founder => "holds the owner key",
            Role::Agent => "agent",
            Role::Member => "member",
            Role::NotKnown => "a role that this azci does not know",
        };
        crate::say(&format!("  {:<20}  {key}{here}", member.name));
    }
    if !view.kept_out.is_empty() {
        crate::say(&format!("  out all the same, because another list took them out: {}. The next change of the members says it in the list", view.kept_out.join(", ")));
    }
    if let Some(why) = view.in_file.trouble() {
        crate::say(&format!("  the list is not safe on the disk: {why}"));
    }
    if let Some(line) = few_removals(view.removals_left) {
        crate::say(&line);
    }
    Ok(0)
}

fn member_json(member: &members::Member) -> Value {
    json!({"name": member.name, "id": member.id_text(), "role": member.role.word(), "dial": member.dial.map(|dial| dial.to_string())})
}

// ---------------------------------------------------------------------------------------------------------------
// network remove

/// Who got a list that was made on this machine.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handed {
    /// The network has no other machine.
    Nobody,
    /// One row for each other machine.
    Asked(Answers<ListNews, Why>),
}

impl Handed {
    /// [`End::Done`] when every other machine has the list. One that does not still believes the old one.
    pub fn end(&self) -> End {
        match self {
            Handed::Nobody => End::Done,
            Handed::Asked(answers) => answers.end(),
        }
    }

    /// The machines that do not have the new list.
    pub fn not_yet_at(&self) -> Vec<String> {
        match self {
            Handed::Nobody => Vec::new(),
            Handed::Asked(answers) => answers.split().others.into_iter().map(|name| name.to_string()).collect(),
        }
    }

    fn json(&self) -> Value {
        match self {
            Handed::Nobody => json!({"end": "done", "exit": 0, "servers": []}),
            Handed::Asked(answers) => serde_json::from_str(&answers.to_json(|news| json!(news).to_string())).unwrap_or(Value::Null),
        }
    }

    /// What is not done, for the `error` of a command in JSON.
    fn error(&self) -> Option<String> {
        let others = self.not_yet_at();
        (!others.is_empty()).then(|| format!("these machines do not have the new list yet: {}", others.join(", ")))
    }

    fn say(&self) {
        let Handed::Asked(answers) = self else { return };
        for (name, answer) in answers.rows() {
            let line = match answer {
                Answer::Done(ListNews::LostChange) => "has the new list; it had one with another change that was made at the same time, so look at the members".to_string(),
                Answer::Done(ListNews::NewerNotKnown) => "has the new list; the one it had is too old to say whether a change made there is lost, so look at the members".to_string(),
                Answer::Done(ListNews::Same | ListNews::Newer | ListNews::Removal | ListNews::Conflict | ListNews::NotKnown) => "has the new list".to_string(),
                Answer::Partly { .. } | Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_) => {
                    format!("believes the old list until it talks to a machine that has the new one ({})", answer.trouble().unwrap_or_default())
                }
            };
            crate::say(&format!("  {name} {line}"));
        }
    }
}

/// The list keeps the id of every machine that was taken out, and it has places for so many: the person hears it while there are some left.
fn few_removals(left: usize) -> Option<String> {
    (left < 100).then(|| format!("{left} more machines can be taken out of this network. After that, found a new one: azci leave, then azci network create NAME"))
}

/// The exit code for an [`End`].
fn code(end: End) -> u8 {
    u8::try_from(end.code()).unwrap_or(1)
}

/// What a change of the list did: the member, the new epoch, and who has the new list.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListChange {
    pub name: String,
    pub id: String,
    pub network: String,
    pub epoch: u64,
    pub in_file: InFile,
    pub handed_to: Handed,
    /// How many machines can still be taken out in the life of this network.
    pub removals_left: usize,
}

impl ListChange {
    fn of(member: members::Member, view: View, handed_to: Handed) -> ListChange {
        ListChange { id: member.id_text(), name: member.name, network: view.name, epoch: view.serial, in_file: view.in_file, handed_to, removals_left: view.removals_left }
    }

    /// [`End::Done`] when the list is safe here and every other machine has it.
    pub fn end(&self) -> End {
        match self.in_file {
            InFile::Yes | InFile::NotKept => self.handed_to.end(),
            InFile::No(_) => End::NotDone,
        }
    }

    /// What is not done, for the `error` of a command in JSON.
    pub fn error(&self) -> Option<String> {
        let parts: Vec<String> = self.in_file.trouble().map(|why| format!("the new list is not safe on the disk: {why}")).into_iter().chain(self.handed_to.error()).collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    fn say(&self) {
        if let Some(why) = self.in_file.trouble() {
            eprintln!("AzCI: the new list is not safe on the disk: {why}");
        }
        self.handed_to.say();
        if let Some(line) = few_removals(self.removals_left) {
            crate::say(&line);
        }
    }
}

/// Takes a member out of the list using the owner key in `home`, and hands the new list to the remaining members without printing. When only the
/// founder remains, no key is created and no endpoint is bound.
pub fn remove_member(store: &Store, home: &Home, key: &str) -> Result<ListChange, String> {
    let owner = keys::load_owner(home)?.ok_or("only the machine with the owner key takes a machine out of the list")?;
    let (network, _) = members::load(home)?.ok_or_else(|| client::no_network(home))?;
    let (gone, view) = network.remove(&owner, key)?;
    // the member is out from here on: what fails now is told for each machine that still has the old list, never as a removal that failed
    let handed_to = hand_to_others(store, home, &view);
    Ok(ListChange::of(gone, view, handed_to))
}

/// Makes a member an agent, whose machine sends runs and takes none, or an agent a member again.
pub fn change_role(store: &Store, home: &Home, key: &str, role: Role) -> Result<ListChange, String> {
    let owner = keys::load_owner(home)?.ok_or("only the machine with the owner key says who is an agent")?;
    let (network, _) = members::load(home)?.ok_or_else(|| client::no_network(home))?;
    // Also when it had the role already: whoever asks again may do so because a machine did not get the list the first time.
    let (member, view, members::RoleChange::Changed | members::RoleChange::WasSo) = network.set_role(&owner, key, role)?;
    let handed_to = hand_to_others(store, home, &view);
    Ok(ListChange::of(member, view, handed_to))
}

/// Hands the list that is kept here to the other machines. The change is made already, so a machine that cannot be reached is told for itself.
fn hand_to_others(store: &Store, home: &Home, view: &View) -> Handed {
    let others: Vec<String> = view.members.iter().filter(|member| member.role != Role::Founder).map(|member| member.name.clone()).collect();
    if others.is_empty() {
        return Handed::Nobody;
    }
    Handed::Asked(push_to_others(store, home).unwrap_or_else(|why| Answers::ask(&others, |_| Answer::NotAsked(Reason::new(Net::NoLink.into(), why.clone())))))
}

/// Hands the list to every other member. `Err` when this machine cannot open a connection at all.
fn push_to_others(store: &Store, home: &Home) -> Result<Answers<ListNews, Why>, String> {
    let relay = settings::load(store).relay;
    let identity = keys::load_or_create(home)?;
    runtime()?.block_on(async {
        let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
        let pushed = Caller::new(&bound.endpoint, home, &identity)?.push_list(&[]).await;
        bound.endpoint.close().await;
        pushed
    })
}

/// `azci network remove MACHINE [--json]`: the machine that holds the owner key takes a machine out of the list and hands the new list to the others.
pub fn remove_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let [key] = args.as_slice() else { return Err("usage: azci network remove MACHINE [--json]".to_string()) };
    let home = Home::open()?;
    let removed = remove_member(store, &home, key)?;
    if json_out {
        let error = removed.error();
        json_line(&json!({"v": 1, "ok": error.is_none(), "error": error, "kind": "network", "removed": removed.name, "id": removed.id, "epoch": removed.epoch, "handed_to": removed.handed_to.json()}));
        return Ok(code(removed.end()));
    }
    crate::say(&format!(
        "removed \"{}\" ({}) from {}; the list of members is at epoch {}. Every machine that has this list refuses it from now on.",
        removed.name,
        id12(&removed.id),
        removed.network,
        removed.epoch
    ));
    removed.say();
    Ok(code(removed.end()))
}

/// `azci network role MACHINE agent|member [--json]`: on the machine that holds the owner key.
pub fn role_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let [key, role] = args.as_slice() else { return Err("usage: azci network role MACHINE agent|member [--json]".to_string()) };
    let role = match role.as_str() {
        "agent" => Role::Agent,
        "member" => Role::Member,
        other => return Err(format!("{other:?} is not a role that a machine can get: member or agent")),
    };
    let changed = change_role(store, &Home::open()?, key, role)?;
    if json_out {
        let error = changed.error();
        json_line(&json!({"v": 1, "ok": error.is_none(), "error": error, "kind": "network", "machine": changed.name, "role": role.word(), "epoch": changed.epoch, "handed_to": changed.handed_to.json()}));
        return Ok(code(changed.end()));
    }
    crate::say(&format!("\"{}\" is {} of the network; the list of members is at epoch {}.", changed.name, if role == Role::Agent { "an agent" } else { "a member" }, changed.epoch));
    changed.say();
    Ok(code(changed.end()))
}

/// `azci network defaults [--json]`: on the machine that holds the owner key, every machine works by the defaults again.
pub fn defaults_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if !args.is_empty() {
        return Err("usage: azci network defaults [--json]".to_string());
    }
    let seen = super::rights_net::start_anew(store, &Home::open()?)?;
    if json_out {
        let machines: Vec<Value> = seen.rows.iter().map(|row| json!({"name": row.name, "id": row.id, "follows": row.follows.to_json()})).collect();
        json_line(&json!({"v": 1, "ok": true, "kind": "network", "version": seen.epoch, "machines": machines}));
        return Ok(0);
    }
    crate::say(&format!("Every machine of the network works by the defaults again (version {}).", seen.epoch));
    for row in &seen.rows {
        crate::say(&format!("  {}: {}", row.name, row.follows));
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// leave

/// Takes the settings of the machines, the list, and the file that names the network away from this machine's folder. That file goes last, so that a leave
/// that broke off is done again.
pub(super) fn forget_rest(home: &Home) -> Result<(), String> {
    let away = |file: std::path::PathBuf| if file.is_file() { std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display())) } else { Ok(()) };
    for file in [home.rights_file(), home.rights_state_file(), home.member_keys_file()] {
        away(file)?;
    }
    match members::leave(home)? {
        // a service that still has a list in its memory starts again after this
        Left::Now | Left::Before => {}
    }
    away(home.network_file())
}

/// [`forget_rest`], and the keys that this machine had in the network; an owner key is kept under the name of its network.
pub(super) fn forget_files(home: &Home, name: &str, id: &str) -> Result<Gone, String> {
    // the keys go first: a machine that stops here is not in its own list, and does nothing for the network any more
    let gone = keys::forget(home)?;
    forget_rest(home)?;
    let owner = home.owner_key_file();
    if owner.is_file() {
        let kept = home.dir.join(format!("owner-{name}-{id}.key"));
        std::fs::rename(&owner, &kept).map_err(|e| format!("{}: {e}", owner.display()))?;
    }
    Ok(gone)
}

/// Who knows that this machine left its network.
#[derive(Debug, PartialEq, Eq)]
#[must_use]
pub enum Told {
    /// This machine holds the owner key itself.
    NobodyToTell,
    /// The machine with the owner key has it out of its list.
    Out { keeper: String, out: Out },
    /// That machine has not said so: this one may be in its list until a person takes it out there.
    NotTold { why: String, end: End },
}

impl Told {
    pub fn end(&self) -> End {
        match self {
            Told::NobodyToTell | Told::Out { .. } => End::Done,
            Told::NotTold { end, .. } => *end,
        }
    }

    fn json(&self) -> Value {
        match self {
            Told::NobodyToTell => json!({"end": "nobody-to-tell"}),
            Told::Out { keeper, out: Out::Now } => json!({"end": "taken-out", "machine": keeper}),
            Told::Out { keeper, out: Out::Before } => json!({"end": "was-out", "machine": keeper}),
            Told::NotTold { why, .. } => json!({"end": "not-told", "why": why}),
        }
    }
}

/// Asks the machine with the owner key to take this one out of the list.
fn tell_keeper(relay: Option<&str>, home: &Home) -> Result<Answer<Out, Why>, String> {
    let identity = keys::load_or_create(home)?;
    runtime()?.block_on(async {
        let bound = endpoint::bind(&identity, relay, Lan::Look).await?;
        let caller = Caller::new(&bound.endpoint, home, &identity);
        let told = match &caller {
            Ok(caller) => Ok(caller.send_leave(&identity).await),
            Err(why) => Err(why.clone()),
        };
        bound.endpoint.close().await;
        told
    })
}

/// Takes this machine out of its network. A machine without the owner key tells the machine that holds it first; one that cannot tell it leaves all the
/// same, and the lines to say name who has to take it out. The last machine ends the network.
fn leave_here(relay: Option<&str>, home: &Home, have: &Current) -> Result<(Vec<String>, Told), String> {
    let (name, id) = (have.name(), have.id());
    let (told, line) = if home.owner_key_file().is_file() {
        let kept = home.dir.join(format!("owner-{name}-{id}.key"));
        let is_last = matches!(have, Current::Listed(have) if have.machines == 1);
        (
            Told::NobodyToTell,
            if is_last {
                format!("{name} ends with its last machine; the owner key is kept in {}", kept.display())
            } else {
                format!("the owner key of {name} is kept in {}; the other machines keep their list", kept.display())
            },
        )
    } else {
        match have {
            Current::Listed(have) => {
                let keeper = have.keeper_name.clone();
                match tell_keeper(relay, home).unwrap_or_else(|why| Answer::NotAsked(Reason::new(Why::NotMade, why))) {
                    Answer::Done(out) => {
                        let line = match out {
                            Out::Now => format!("{keeper} was told and took this machine out of {name}"),
                            Out::Before => format!("{keeper} was told: this machine was out of {name} already"),
                        };
                        (Told::Out { keeper, out }, line)
                    }
                    other @ (Answer::Partly { .. } | Answer::Refused(_) | Answer::Failed(_) | Answer::NoAnswer { .. } | Answer::NotKnown(_) | Answer::NotAsked(_)) => {
                        let why = other.trouble().unwrap_or_else(|| other.word().to_string());
                        let line = if have.in_list() {
                            format!("{keeper} has not taken this machine out ({why}); on the machine that holds the owner key, azci network remove {} takes it out of {name}", have.this_name)
                        } else {
                            // it may join the same network now, under a new name beside the old one
                            format!("the keys that this machine had in {name} are gone, so it could tell nobody: if its OLDER entry is still there, azci network remove takes it out on the machine that holds the owner key")
                        };
                        (Told::NotTold { why, end: other.end() }, line)
                    }
                }
            }
            // without the list nobody knows here which machine holds the owner key
            Current::NoList { why, .. } => (
                Told::NotTold { why: why.clone(), end: End::NotDone },
                format!("nobody was told that this machine left ({why}); on the machine that holds the owner key, azci network shows it, and azci network remove takes it out of {name}"),
            ),
        }
    };
    let mut lines = vec![line];
    lines.extend(forget_files(home, name, id)?.line());
    Ok((lines, told))
}

/// Takes away a network whose name this machine cannot say, and the keys that it had in it. Nobody can be told: only the file with the name says who the owner
/// is. `why`: it is gone, or this azci does not read it. An owner key is kept under another name: with the one it has, this machine would count as the owner
/// of the network that it joins next.
fn leave_rest(home: &Home, why: String) -> Result<(Vec<String>, Told), String> {
    let owner = home.owner_key_file();
    // The keys go first and the owner key last: a leave that broke off is done again, and knows that this is the machine with that key.
    let gone = keys::forget(home)?;
    forget_rest(home)?;
    let (told, line) = if owner.is_file() {
        let (kept, unread) = match keys::load_owner(home).and_then(|key| key.ok_or_else(|| "it is gone".to_string())) {
            Ok(key) => (format!("owner-{}.key", members::network_id(&key.verify).chars().take(members::SHORT_ID).collect::<String>()), String::new()),
            // it is kept all the same: a keyring that is closed now may open later
            Err(why) => (format!("{}{}.key", keys::UNREAD_OWNER, now_s()), format!(" (it could not be read: {why})")),
        };
        let kept = home.dir.join(kept);
        std::fs::rename(&owner, &kept).map_err(|e| format!("{}: {e}", owner.display()))?;
        (Told::NobodyToTell, format!("the owner key of the network is kept in {}{unread}; the other machines keep their list", kept.display()))
    } else {
        let line = format!("nobody was told that this machine left ({why}); on the machine that holds the owner key, azci network shows it, and azci network remove takes it out");
        (Told::NotTold { why, end: End::NotDone }, line)
    };
    let mut lines = vec![line];
    lines.extend(gone.line());
    Ok((lines, told))
}

/// What `azci leave` did.
struct Leaving {
    lines: Vec<String>,
    told: Told,
    /// The name and the short id of the network, when the files say them.
    network: Option<(String, String)>,
}

/// Takes this machine out of its network, whatever is left of it here. `None`: it is in none.
fn leave_any(relay: Option<&str>, home: &Home) -> Result<Option<Leaving>, String> {
    let unnamed = |why: &str| leave_rest(home, format!("{} {why}", home.network_file().display())).map(|(lines, told)| Some(Leaving { lines, told, network: None }));
    let have = match members::Network::open(home) {
        // a damaged file: this is the word that every message about it names, so it has to work with one
        Err(_) => return unnamed("cannot be read"),
        Ok(None) => None,
        // keys of this machine that cannot be read do not hold it in its network
        Ok(Some(network)) => current(home).unwrap_or_else(|why| Some(Current::NoList { name: network.name.clone(), id: network.short_id(), why })),
    };
    if let Some(have) = have {
        let (lines, told) = leave_here(relay, home, &have)?;
        return Ok(Some(Leaving { lines, told, network: Some((have.name().to_string(), have.id().to_string())) }));
    }
    match Unnamed::of(home)? {
        Unnamed::Rest => unnamed("is gone"),
        // a leave that broke off before its last step, or a network that was never made whole
        Unnamed::Nothing if home.owner_key_file().is_file() => unnamed("is gone"),
        Unnamed::Nothing => {
            // the public keys of the members alone are no network
            forget_rest(home)?;
            Ok(None)
        }
    }
}

/// `azci leave [--json]`.
pub fn leave_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("usage: azci leave [--json]; not {extra:?}"));
    }
    let home = Home::open()?;
    let Some(Leaving { lines, told, network }) = leave_any(settings::load(store).relay.as_deref(), &home)? else {
        if json_out {
            json_line(&json!({"v": 1, "ok": true, "left": Value::Null}));
        } else {
            crate::say("This machine is in no network.");
        }
        return Ok(0);
    };
    let end = told.end();
    let restarted = listener::restart_if_installed(store, None);
    if json_out {
        let error = (end != End::Done).then(|| lines.join("; "));
        json_line(&json!({"v": 1, "ok": error.is_none(), "error": error, "left": network.as_ref().map(|(name, _)| name), "id": network.as_ref().map(|(_, id)| id), "told": told.json(), "lines": lines, "listener": restarted}));
        return Ok(code(end));
    }
    for line in &lines {
        crate::say(line);
    }
    crate::say(&network.map_or_else(|| "This machine left its network.".to_string(), |(name, id)| format!("This machine left {name} (id {id}).")));
    if let Some(line) = restarted {
        crate::say(&line);
    }
    Ok(code(end))
}

// ---------------------------------------------------------------------------------------------------------------
// join

/// Where the network is: on the local network, on a machine reached over ssh, or at an address.
enum Where {
    Lan,
    Ssh { login: String, port: u16, key: Option<String> },
    At(Direct),
}

/// The key of the person in the folder of ssh, as the program looks for it.
fn default_key() -> Result<std::path::PathBuf, String> {
    let home = crate::nodehome::home_folder().ok_or("the folder of the person is unknown; name the key with --key FILE")?;
    crate::node::usual_key(&home)
}

/// `azci join NAME` on a machine of NAME: there is nothing to join, and a listener that had stopped, or that lets nobody in, starts again.
fn already_in(store: &Store, mode: firewall::Mode, have: &Summary, json_out: bool) -> Result<u8, String> {
    let installed = listener::install_here(store, mode);
    if json_out {
        let listener_json = installed.as_ref().ok().map(|(done, manager, unit)| serde_json::from_str::<Value>(&done.json(*manager, unit)).unwrap_or(Value::Null));
        json_line(&json!({
            "v": 1, "ok": installed.is_ok(), "already": true, "name": have.this_name, "network": have.name, "id": have.id, "epoch": have.epoch,
            "owner_fingerprint": have.fingerprint, "listener": listener_json, "listener_error": installed.as_ref().err(),
            "error": installed.as_ref().err().map(|why| not_installed(why)),
        }));
        return Ok(code_of(&installed));
    }
    crate::say(&format!("This machine is in {} (id {}) already.", have.name, have.id));
    say_installed(&installed);
    Ok(code_of(&installed))
}

/// A machine that ssh reached joins the network of this machine in one step: the machine asks (`azci join NAME --at ...` runs there),
/// this machine compares the code that the machine prints with the code of the request it holds and accepts. The lines that
/// the machine printed.
pub fn bring_over_ssh(_store: &Store, node: &Node) -> Result<Vec<String>, String> {
    node.check_cli_key()?;
    use std::{
        io::Read,
        process::Stdio,
        sync::mpsc::{self, RecvTimeoutError},
        time::Instant,
    };
    let home = Home::open()?;
    let Some(have) = summary(&home)? else {
        return Err(format!("{}; azci install --ssh then adds the machine to it", client::no_network(&home)));
    };
    if !have.owner_here {
        return Err(format!("{} accepts new machines into {}: run azci install --ssh there", have.keeper_name, have.name));
    }
    let port = listener::running_port(&home, now_s()).ok_or("the listener of this machine is not running: azci network create NAME or azci join NAME starts it")?;
    // the address of this machine as the other machine sees it
    let said = node.ssh("echo \"${SSH_CONNECTION%% *}\"").stdin(Stdio::null()).output().map_err(|e| format!("ssh: {e}"))?;
    let seen = String::from_utf8_lossy(&said.stdout).trim().to_string();
    let ip: std::net::IpAddr = seen.parse().map_err(|_| format!("{} did not tell the address of this machine ({seen:?})", node.login))?;
    let args: Vec<String> = [
        "join",
        have.name.as_str(),
        "--at",
        &format!("{}@{}", have.this_dial, SocketAddr::new(ip, port)),
        "--id",
        have.id.as_str(),
        "--name",
        node.name.as_str(),
    ]
    .iter()
    .map(|a| (*a).to_string())
    .collect();
    let mut child = node.azci(&args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("ssh: {e}"))?;
    let out = child.stdout.take().ok_or("ssh gave no output")?;
    let mut err = child.stderr.take().ok_or("ssh gave no error output")?;
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let errors = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = err.read_to_string(&mut text);
        text
    });
    let squash = |text: &str| text.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let handle = clean_name(&node.name).replace('.', "-");
    let (mut lines, mut code, mut accepted) = (Vec::new(), None::<String>, false);
    let began = Instant::now();
    loop {
        match rx.recv_timeout(Duration::from_millis(300)) {
            Ok(line) => {
                if let Some(text) = line.trim().strip_prefix("code:") {
                    code = Some(squash(text));
                }
                lines.push(line);
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if accepted {
            continue;
        }
        if let Some(code) = &code {
            let same = |r: &Value| r.get("handle").and_then(Value::as_str) == Some(handle.as_str()) && r.get("code").and_then(Value::as_str).is_some_and(|c| squash(c) == *code);
            if super::cli::open_requests_now().iter().any(same) {
                super::cli::decide_now(&handle, "accept")?;
                accepted = true;
            }
        }
        if !accepted && began.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            return Err(format!("this machine did not see the request of {} within 2 minutes; the listener of this machine must be running", node.name));
        }
    }
    let status = child.wait().map_err(|e| format!("ssh: {e}"))?;
    let errors = errors.join().unwrap_or_default();
    if !status.success() {
        let why = errors.lines().next().or_else(|| lines.last().map(String::as_str)).unwrap_or("it failed");
        return Err(why.to_string());
    }
    Ok(lines)
}

/// The id and the address of the listener of a machine that ssh reaches: `azci network --json` there says its id and its port.
fn direct_over_ssh(login: &str, port: u16, key: Option<&str>) -> Result<(Direct, Option<Value>), String> {
    let key = match key {
        Some(key) => std::path::absolute(key).map_err(|e| e.to_string())?,
        None => default_key()?,
    };
    if !key.is_file() {
        return Err(format!("there is no key file {}", key.display()));
    }
    let host = login.split_once('@').map_or(login, |(_, host)| host).to_string();
    let pins = Store::default_root().ok().and_then(|root| crate::node::pins_for(&root, login, port));
    let node = Node { name: host.clone(), login: login.to_string(), port, key, control: None, pins, kex: crate::ssh_kex::Kex::of_this_computer(false)? };
    let out = node.azci(&["network".to_string(), "--json".to_string()]).stdin(std::process::Stdio::null()).output().map_err(|e| format!("ssh: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("azci on {login} did not answer: {}", why.lines().next().unwrap_or("it failed")));
    }
    let said: Value = serde_json::from_slice(&out.stdout).map_err(|e| format!("azci on {login} answered something other than JSON: {e}"))?;
    let machine = said.get("this_machine").ok_or_else(|| format!("{login} is in no network"))?;
    let id = machine.get("dial").and_then(Value::as_str).ok_or("the answer does not say where the machine is dialed; its azci is older than this one")?;
    let udp = machine.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).ok_or_else(|| format!("the listener of {login} is not running; azci join NAME starts it there"))?;
    let addr = (host.as_str(), udp).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.find(SocketAddr::is_ipv4).ok_or_else(|| format!("{host} has no IPv4 address"))?;
    Ok((Direct { id: id.parse().map_err(|e| format!("the id of the machine at {login} is none: {e}"))?, addr }, said.get("network").cloned()))
}

/// Reads `ID@IP:PORT`.
fn parse_at(text: &str) -> Result<Direct, String> {
    let (id, addr) = text.split_once('@').ok_or_else(|| format!("--at takes ID@IP:PORT, for example --at {}@192.168.1.5:7477; azci network --json on the machine prints it as \"dial\"", "9c8a62b5".repeat(8)))?;
    Ok(Direct {
        id: id.parse().map_err(|e| format!("--at {text:?}: {id:?} is not an id: {e}"))?,
        addr: addr.parse().map_err(|e| format!("--at {text:?}: {addr:?} is not an address like 192.168.1.5:7477: {e}"))?,
    })
}

/// What the person is asked: the block says which network and, for a machine that is in a network, that joining
/// moves it. A terminal is asked once for the short id; without one the short id that was typed with --id is the answer.
fn confirmation<'a>(typed_id: Option<&'a str>, current: Option<(String, String)>, json_out: bool) -> impl FnMut(&Announced) -> Result<(), String> + Send + 'a {
    move |about: &Announced| {
        let mut lines = Vec::new();
        if let Some((name, _)) = &current {
            lines.push(format!("This machine is in {name}; joining {} moves it out of {name}", about.name));
        }
        lines.push(about.joining_line());
        for line in &lines {
            if json_out {
                eprintln!("{line}");
            } else {
                crate::say(line);
            }
        }
        if typed_id == Some(about.id.as_str()) {
            return Ok(());
        }
        if !std::io::stdin().is_terminal() {
            return Err(format!("Without a terminal --id {} is the answer: azci join {} --id {}", about.id, about.name, about.id));
        }
        eprint!("Type the id that the serving machine shows for {} to join it: ", about.name);
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        std::io::stdin().lock().read_line(&mut answer).map_err(|e| e.to_string())?;
        if answered_with_the_id(&answer, &about.id) {
            Ok(())
        } else {
            Err(format!("Not joined: {} stays as it is", current.as_ref().map_or("this machine".to_string(), |(name, _)| name.clone())))
        }
    }
}

/// A person joins by typing the id of the network: a yes joins whatever machine answered first.
fn answered_with_the_id(answer: &str, id: &str) -> bool {
    answer.trim().eq_ignore_ascii_case(id)
}

/// The network that this machine is in, for [`joining`]. A damaged file with its name counts as a lost one on a machine that has the owner key and the list:
/// they make it again (`named_again`), or say why not.
fn before_joining(home: &Home) -> Result<Option<Current>, String> {
    match members::Network::open(home) {
        Err(_) if home.owner_key_file().is_file() && home.members_file().is_file() => Ok(None),
        // also the error of a key that cannot be read: that one is not mended by naming the network again
        Ok(_) | Err(_) => current(home),
    }
}

/// `azci join NAME [--lan | --ssh USER@HOST [--key FILE] | --at ID@IP:PORT] [--id SHORT] [--name MACHINE] [--json]
/// [--firewall ask|yes|no]`.
pub fn join_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let mode = firewall::take_mode(&mut args)?;
    let machine = take_value(&mut args, "--name")?;
    let typed_id = take_value(&mut args, "--id")?.map(|id| id.to_lowercase());
    let key = take_value(&mut args, "--key")?;
    let ssh = take_value(&mut args, "--ssh")?;
    let at = take_value(&mut args, "--at")?;
    let lan = take_flag(&mut args, "--lan");
    let usage = "usage: azci join NAME [--lan | --ssh USER@HOST [--key FILE] | --at ID@IP:PORT] [--id SHORT] [--name MACHINE] [--json] [--firewall ask|yes|no]";
    let [asked] = args.as_slice() else { return Err(format!("{usage}; NAME is the name of the network to join, for example home")) };
    let network = names::check(asked)?;
    if let Some(id) = &typed_id {
        if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("--id takes the short id that the other machine shows, for example a1b2c3d4e5f6; {id:?} is none"));
        }
    }
    if usize::from(lan) + usize::from(ssh.is_some()) + usize::from(at.is_some()) > 1 {
        return Err(format!("name where the network is once: --lan, --ssh or --at; {usage}"));
    }
    let place = match (ssh, at) {
        (Some(target), None) => {
            let (login, port) = parse_target(&target)?;
            Where::Ssh { login, port, key }
        }
        (None, Some(at)) => Where::At(parse_at(&at)?),
        _ => Where::Lan,
    };
    let home = Home::open()?;
    let current = before_joining(&home)?;
    let identity = match joining(&home, current.as_ref(), &network, typed_id.as_deref())? {
        Joining::Already => return already_in(store, mode, &summary(&home)?.ok_or_else(|| client::no_network(&home))?, json_out),
        // a machine that moves gets new keys: the network that it leaves names the ones of now as taken out for ever, and so may the other one
        Joining::Moves => Identity::generate()?,
        Joining::Asks => keys::load_or_create(&home)?,
    };
    let conf = settings::load(store);
    let wait = Duration::from_secs(conf.request_minutes() * 60);
    let direct = match place {
        Where::Lan => None,
        Where::At(direct) => Some(direct),
        Where::Ssh { login, port, key } => Some(direct_over_ssh(&login, port, key.as_deref())?.0),
    };
    // with --json the lines of waiting go to stderr and the one line of the result to stdout
    let mut say = |line: &str| {
        if json_out {
            eprintln!("{line}");
        } else {
            crate::say(line);
        }
    };
    let want = JoinWant { network: Some(&network), id: typed_id.as_deref(), listen: Some(conf.listener_port()) };
    let mut confirm = confirmation(typed_id.as_deref(), current.as_ref().map(|have| (have.name().to_string(), have.id().to_string())), json_out);
    let rt = runtime()?;
    let accepted = rt.block_on(client::join_with(&home, &identity, &want, machine.as_deref(), direct, conf.relay.as_deref(), wait, &mut confirm, &mut say))?;
    // a machine that is in a network leaves it, and the files of the new network take their place
    let mut left_lines = Vec::new();
    let me = accepted.view.find(&identity.id()).map_or("this machine".to_string(), |member| member.name.clone());
    let view = match &current {
        None => {
            left_lines.extend(left_unnamed(&home, &accepted.view)?);
            accepted.keep(&home).map_err(|why| {
                // the files of the network before may be gone now, and the next try finds nothing to say about it
                let before: String = left_lines.iter().map(|line| format!(". {line}")).collect();
                format!("{why}. {} has this machine in its list as \"{me}\" already: azci join {} once more{before}", accepted.view.name, accepted.view.name)
            })?
        }
        Some(have) => {
            // whether the network before took it out is told below, and does not decide whether this machine joins
            (left_lines, _) = leave_here(conf.relay.as_deref(), &home, have)?;
            let kept = keys::keep(&home, &identity).and_then(|()| accepted.keep(&home));
            kept.map_err(|why| format!("{why}. This machine left {} and is in no network now; {} has it in its list as \"{me}\": azci network remove {me} there, then join once more", have.name(), accepted.view.name))?
        }
    };
    // the machine that joined takes jobs, too: its listener service is installed (or started again) in the same step
    let installed = listener::install_here(store, mode);
    if json_out {
        let members: Vec<Value> = view.members.iter().map(member_json).collect();
        let listener_json = installed.as_ref().ok().map(|(done, manager, unit)| serde_json::from_str::<Value>(&done.json(*manager, unit)).unwrap_or(Value::Null));
        json_line(&json!({
            "v": 1, "ok": installed.is_ok(), "name": me, "network": view.name, "id": view.short_id(), "epoch": view.serial,
            "owner_fingerprint": pair::owner_fingerprint(&view.owner), "members": members, "left": current.as_ref().map(|have| have.name().to_string()),
            "left_lines": left_lines, "listener": listener_json, "listener_error": installed.as_ref().err(),
            "error": installed.as_ref().err().map(|why| not_installed(why)),
        }));
        return Ok(code_of(&installed));
    }
    for line in &left_lines {
        crate::say(line);
    }
    crate::say(&format!(
        "Joined: \"{me}\" is a member of {} (id {}), epoch {}, owner fingerprint {}.",
        view.name,
        view.short_id(),
        view.serial,
        pair::owner_fingerprint(&view.owner)
    ));
    crate::say("Members:");
    for member in &view.members {
        crate::say(&format!("  {:<20} {}", member.name, super::cli::role_word(member.role)));
    }
    say_installed(&installed);
    Ok(code_of(&installed))
}

#[cfg(test)]
#[path = "network_test.rs"]
mod tests;
