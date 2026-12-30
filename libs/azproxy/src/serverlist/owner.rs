//! The list of a network on the computer of the owner, who signs it: `lists/NETWORK.txt` in the home of azproxy, kept by [`azlin_mesh::kept`] as on a server.
//!
//! The owner may use several computers, and none of them knows what another one did. So every command that changes a network asks its servers first
//! ([`catch_up`]) and signs the next list from the newest one ([`publish`]).

use std::{
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use azlin_mesh::{
    kept::{Kept, NotChanged, Stored, Trouble},
    list::{judge, Known, News, Refused},
    NetworkKind,
};
use azlin_sdt::network::Network;
use azul_crypto::{sig::VerifyKeys, Rng};
use azworkspace_core::ssh::SshTransport;

use super::{refusal, unread, Member, Origin, ServerList, MOST_ADDRESSES};
use crate::{
    acme_change::{self, Gone, Shown},
    fleet::Holding,
    home::{proxy_failure, Home, NetworkNotes},
    mesh::Resolve,
    records::ForServer,
};

/// Below this many the owner hears how many servers can still be taken out of a network: the list names every one of them for ever.
const FEW_REMOVALS: usize = 100;

/// The file of [`owner_file`].
const OWNER_FILE: &str = "owner.pub";

fn lists(home: &Home) -> PathBuf {
    home.dir().join("lists")
}

fn file(home: &Home, network: &str) -> PathBuf {
    lists(home).join(format!("{network}.txt"))
}

/// The public half of the key that signed the lists here. A command that only reads a list checks it with this one, so it asks the keyring for nothing.
fn owner_file(home: &Home) -> PathBuf {
    lists(home).join(OWNER_FILE)
}

/// The public key with which the lists here are read, as its file has it: the name of the file in the folder `lists`, and the text. `None` without one that is a key.
pub(crate) fn owner_text(home: &Home) -> Option<(&'static str, Vec<u8>)> {
    let bytes = perm::read_capped(&owner_file(home), crate::records::MAX_BUNDLE_BYTES as u64).ok()?;
    crate::records::public_from_text(std::str::from_utf8(&bytes).ok()?).ok()?;
    Some((OWNER_FILE, bytes))
}

fn owner_of_lists(home: &Home) -> Option<VerifyKeys> {
    let bytes = perm::read_capped(&owner_file(home), crate::records::MAX_BUNDLE_BYTES as u64).ok()?;
    crate::records::public_from_text(std::str::from_utf8(&bytes).ok()?).ok()
}

/// Keeps `owner` as the key that signs the lists here. The lists of another key count as damaged from then on.
fn note_owner(home: &Home, owner: &VerifyKeys) -> Result<(), Failure> {
    let (path, text) = (owner_file(home), crate::records::public_text(owner));
    if perm::read_capped(&path, crate::records::MAX_BUNDLE_BYTES as u64).is_ok_and(|have| have == text.as_bytes()) {
        return Ok(());
    }
    perm::make_private_dir(&lists(home))?;
    perm::write_file(&path, text.as_bytes(), 0o600, true)
}

fn kept(home: &Home, network: &str, owner: VerifyKeys) -> Kept {
    Kept::new(&file(home, network), NetworkKind::Proxy, network, owner)
}

/// What the file with the list of a network holds.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Saved {
    /// There is no such file.
    Nothing,
    List(ServerList),
    /// It is no list of the owner, and why. The next list that he signs takes its place.
    Damaged(String),
}

impl Saved {
    /// The list, for a caller to whom one that says nothing is as good as none.
    #[must_use]
    pub fn list(self) -> Option<ServerList> {
        match self {
            Saved::List(list) => Some(list),
            Saved::Nothing | Saved::Damaged(_) => None,
        }
    }
}

/// [`Saved`] with all that the list says.
enum Mine {
    Nothing,
    List(Box<Known>),
    Damaged(String),
}

/// What this computer has of `network`, with the signature checked.
fn mine(home: &Home, network: &str) -> Result<Mine, Failure> {
    let path = file(home, network);
    match std::fs::symlink_metadata(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Mine::Nothing),
        Err(error) => return Err(Failure::io(&path.display().to_string(), &error)),
        Ok(_) => {}
    }
    let Some(owner) = owner_of_lists(home) else { return Ok(Mine::Damaged(format!("{}: {} does not say whose key signed it", path.display(), owner_file(home).display()))) };
    match kept(home, network, owner).read() {
        Ok(None) => Ok(Mine::Nothing),
        Ok(Some(known)) => Ok(match ServerList::of(known.list()) {
            Ok(_) => Mine::List(Box::new(known)),
            Err(why) => Mine::Damaged(format!("{}: {why}", path.display())),
        }),
        Err(Trouble::Refused(why)) => Ok(Mine::Damaged(format!("{}: {why}", path.display()))),
        Err(trouble) => Err(unread(&path, &trouble)),
    }
}

/// What this computer signed last for `network`, or took over from a server.
///
/// # Errors
///
/// The failure of a file that cannot be read.
pub fn saved(home: &Home, network: &str) -> Result<Saved, Failure> {
    Ok(match mine(home, network)? {
        Mine::Nothing => Saved::Nothing,
        Mine::List(known) => ServerList::of(known.list()).map_or_else(Saved::Damaged, Saved::List),
        Mine::Damaged(why) => Saved::Damaged(why),
    })
}

/// The list of the network `network`, for a text that this computer signs for it: the servers take no text for a network that they are not in, and only the list
/// says which one of that name is meant ([`ServerList::origin`]).
///
/// # Errors
///
/// (78, `no-list`) without a list that can be read, with the command that brings one; the failure of a file that cannot be read.
pub fn list_of(home: &Home, network: &str) -> Result<ServerList, Failure> {
    match saved(home, network)? {
        Saved::List(list) => Ok(list),
        Saved::Nothing | Saved::Damaged(_) => Err(Failure::config("no-list", format!("this computer has no server list of the network {network} that it can read, so it signs nothing for it. Next: azproxy network move SERVER {network}, with a server that is in it"))),
    }
}

/// The id of the network `network`.
///
/// # Errors
///
/// As [`list_of`].
pub fn origin_of(home: &Home, network: &str) -> Result<Origin, Failure> {
    list_of(home, network).map(|list| list.origin)
}

/// What this computer keeps about the network that has the name `network` now; `None` for one without a list, which got no text from here yet.
///
/// # Errors
///
/// (78, `list-damaged`) for a list that does not say which network it is; the failure of a file that cannot be read.
pub fn notes(home: &Home, network: &str) -> Result<Option<NetworkNotes>, Failure> {
    match saved(home, network)? {
        Saved::Nothing => Ok(None),
        Saved::List(list) => Ok(Some(home.notes_of(&list.origin))),
        Saved::Damaged(why) => Err(Failure::config("list-damaged", format!("the notes about the network {network} are not found, because its server list on this computer cannot be read: {why}"))),
    }
}

/// The servers with the fingerprints `ids` as a signed text names them: each with the network whose list, signed by this computer, names it. One that no list names
/// and that this computer knows is in no network; one that it does not know keeps what `before`, the text that is replaced, says.
///
/// # Errors
///
/// (78) for a list that cannot be read: it could name one of them.
pub fn for_servers(home: &Home, ids: &[String], before: &[ForServer]) -> Result<Vec<ForServer>, Failure> {
    let mut lists: Vec<ServerList> = Vec::new();
    for network in home.network_names() {
        match saved(home, &network)? {
            Saved::List(list) => lists.push(list),
            Saved::Nothing => {}
            Saved::Damaged(why) => return Err(Failure::config("list-damaged", format!("the list of the network {network} on this computer cannot be read, and it could name the server that this is for: {why}"))),
        }
    }
    // The last one that was signed says where a server is that was just moved.
    lists.sort_by_key(|list| std::cmp::Reverse(list.issued));
    let known: Vec<String> = home.names().iter().filter_map(|name| home.record(name).ok()).map(|record| crate::records::fingerprint(&record.bridge_public)).collect();
    let one = |id: &String| {
        let listed = lists.iter().find(|list| list.member(id).is_some()).map(|list| ForServer::in_network(id.clone(), list.origin));
        let said = || before.iter().find(|server| server.id == *id).filter(|_| !known.contains(id)).cloned();
        listed.or_else(said).unwrap_or_else(|| ForServer::alone(id.clone()))
    };
    Ok(ids.iter().map(one).collect())
}

/// Puts a file of the list out of the way, for a person who looks for the reason. Example: `main.txt` becomes `main.txt.damaged`.
fn move_aside(home: &Home, network: &str, word: &str) -> Result<(), Failure> {
    let path = file(home, network);
    let aside = lists(home).join(format!("{network}.txt.{word}"));
    std::fs::rename(&path, &aside).map_err(|error| Failure::io(&path.display().to_string(), &error))
}

/// The file that names the servers that did not take the list signed last, one in a line. It goes when all of them have it.
fn undelivered_file(home: &Home, network: &str) -> PathBuf {
    home.dir().join("lists").join(format!("{network}.undelivered"))
}

/// The servers that did not take the list of `network` that was signed last. The next change of the network signs and gives one, and so
/// does `network move` with a server that is a member already. A server that missed two changes may know nobody that is still in, so
/// that the others cannot hand it the list.
#[must_use]
pub fn undelivered(home: &Home, network: &str) -> Vec<String> {
    std::fs::read_to_string(undelivered_file(home, network)).map(|text| text.lines().map(str::to_string).collect()).unwrap_or_default()
}

/// The servers that were taken out of `network` and are still let in by some, and the ones that did not take the last list. Only this computer knows either.
///
/// # Errors
///
/// An IO failure (74) for a note that cannot be read.
pub fn unheard(home: &Home, network: &str) -> Result<(Vec<String>, Vec<String>), Failure> {
    Ok((leaving(home, network)?, undelivered(home, network)))
}

fn save_undelivered(home: &Home, network: &str, names: &[String]) -> Result<(), Failure> {
    save_names(&undelivered_file(home, network), names)
}

/// The file that names the servers that a person took out of the network, one in a line. It goes when every server has a list without them: a list that
/// was not signed, that nobody took, or that a newer one of another computer replaces loses no removal.
fn leaving_file(home: &Home, network: &str) -> PathBuf {
    home.dir().join("lists").join(format!("{network}.leaving"))
}

fn leaving(home: &Home, network: &str) -> Result<Vec<String>, Failure> {
    let path = leaving_file(home, network);
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(text.lines().map(str::to_string).collect()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(Failure::io(&path.display().to_string(), &error)),
    }
}

/// What the servers that this computer moved into the network have from the one before: `SERVER HOST` in a line, for each site with files of its visitors or secrets
/// of its app.
fn came(notes: &NetworkNotes) -> Result<Vec<String>, Failure> {
    let path = notes.came_file();
    match std::fs::read_to_string(&path) {
        Ok(text) => Ok(text.lines().map(str::to_string).collect()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(Failure::io(&path.display().to_string(), &error)),
    }
}

/// Notes that `server` has files or secrets of the sites `hosts` from the network before, in the place of what was noted about it. A deploy goes by this when the
/// server does not answer: the site must not begin without them unsaid.
///
/// # Errors
///
/// The disk.
pub fn note_came(home: &Home, network: &str, server: &str, hosts: &[String]) -> Result<(), Failure> {
    let notes = home.notes_of(&origin_of(home, network)?);
    let mut lines = came(&notes)?;
    lines.retain(|line| line.split_once(' ').is_none_or(|(name, _)| name != server));
    lines.extend(hosts.iter().map(|host| format!("{server} {host}")));
    if lines.is_empty() {
        return save_names(&notes.came_file(), &[]);
    }
    notes.write(&notes.came_file(), (lines.join("\n") + "\n").as_bytes())
}

/// The servers that came into `network` with files or secrets of `host` ([`note_came`]).
///
/// # Errors
///
/// The disk.
pub fn came_with(home: &Home, network: &str, host: &str) -> Result<Vec<String>, Failure> {
    let Some(notes) = notes(home, network)? else { return Ok(Vec::new()) };
    Ok(came(&notes)?.iter().filter_map(|line| line.split_once(' ')).filter(|(_, of)| *of == host).map(|(server, _)| server.to_string()).collect())
}

/// Whether `server` was taken out of `network` here, and not every server has a list without it yet ([`will_leave`]).
#[must_use]
pub fn is_leaving(home: &Home, network: &str, server: &str) -> bool {
    leaving(home, network).is_ok_and(|names| names.iter().any(|name| name == server))
}

/// Notes that the servers `names` were taken out of `network`: the next lists go without them, until every server has one. [`catch_up`] for a command that
/// puts such a server in takes its note away. Their account at the certificate authority ends now, also when nobody is there to take a list without them. When
/// another computer of the owner made it, the servers are asked which keys they have, while the ones that go still have their folder of this network.
///
/// # Errors
///
/// An IO failure (74).
pub fn will_leave(ssh: &dyn SshTransport, home: &Home, network: &str, names: &[&str]) -> Result<(), Failure> {
    if !names.is_empty() {
        note_the_accounts(ssh, home, network, names)?;
    }
    let mut all = leaving(home, network)?;
    all.extend(names.iter().map(ToString::to_string));
    save_leaving(home, network, all)
}

fn note_the_accounts(ssh: &dyn SshTransport, home: &Home, network: &str, names: &[&str]) -> Result<(), Failure> {
    let known = match mine(home, network)? {
        Mine::List(known) => known,
        // Which network it is stands in the list alone. When one of a server comes in its place, [`note_members`] notes these servers.
        Mine::Nothing | Mine::Damaged(_) => return Ok(()),
    };
    let list = known.list();
    let gone: Vec<Gone> = list.servers.iter().filter(|server| names.contains(&server.name.as_str())).map(gone).collect();
    let scope = azlin_sdt::text::hex(&list.origin);
    if gone.is_empty() {
        return Ok(());
    }
    if !acme_change::accounts_of(home, &scope)?.is_empty() {
        return acme_change::went_out(home, &scope, Some(network), &gone);
    }
    match shown_by(ssh, home, &scope, list.servers.iter().map(|server| server.name.as_str())) {
        Some(shown) => acme_change::went_out_elsewhere(home, &scope, network, &gone, &shown),
        None => Ok(()),
    }
}

/// The keys of the accounts of the network `scope` that `servers` have now. `None` when all of them answered and none has one: there is no account.
fn shown_by<'a>(ssh: &dyn SshTransport, home: &Home, scope: &str, servers: impl Iterator<Item = &'a str>) -> Option<Shown> {
    let (mut keys, mut is_whole) = (Vec::new(), true);
    for server in servers {
        match crate::acme_owner::keys_on(ssh, home, server, scope) {
            Some(more) => keys.extend(more),
            None => is_whole = false,
        }
    }
    keys.sort_unstable();
    keys.dedup();
    match (keys.is_empty(), is_whole) {
        (false, true) => Some(Shown::Keys(keys)),
        (false, false) => Some(Shown::Partly(keys)),
        (true, true) => None,
        (true, false) => Some(Shown::NotKnown),
    }
}

fn gone(server: &azlin_mesh::list::Server) -> Gone {
    Gone { name: server.name.clone(), link: Some(server.id) }
}

/// Notes what the list `next` changes for the ACME accounts of the network that this computer has the key of, before the list is kept. A server that is not in it
/// any more knows the key, so the network gets a new account, and a server that is new waits for the key. Every list that this computer signs or takes over passes
/// here, so it does not matter which computer of the owner took the server out. The one without the key that did it has a note of its own ([`will_leave`]).
fn note_members(home: &Home, last: &Mine, next: &azlin_mesh::list::List) -> Result<(), Failure> {
    let scope = azlin_sdt::text::hex(&next.origin);
    if acme_change::accounts_of(home, &scope)?.is_empty() {
        return match last {
            Mine::List(_) => Ok(()),
            Mine::Nothing | Mine::Damaged(_) => note_the_unasked(home, &scope, next),
        };
    }
    let is_in = |servers: &[azlin_mesh::list::Server], id: &super::LinkId| servers.iter().any(|server| server.id == *id);
    let (before, out): (&[azlin_mesh::list::Server], Vec<Gone>) = match last {
        Mine::List(known) => {
            let before: &[azlin_mesh::list::Server] = &known.list().servers;
            (before, before.iter().filter(|server| !is_in(&next.servers, &server.id)).map(gone).collect())
        }
        // The list is damaged, or this computer let go of the network and takes it back. Nobody can say who was in it then. Each server that was ever taken out
        // counts, and the network gets one new account too many at the worst.
        Mine::Nothing | Mine::Damaged(_) => {
            let names: Vec<(String, super::LinkId)> = home.names().into_iter().filter_map(|name| home.record(&name).ok().map(|record| (name, record.link))).collect();
            let out = next.removed.iter().map(|removed| {
                let known = names.iter().find(|(_, link)| *link == removed.id).map(|(name, _)| name.clone());
                // This computer has no name for it. The first digits of its key tell it from the others.
                let name = known.unwrap_or_else(|| format!("server-{}", removed.id.to_string().chars().take(8).collect::<String>()));
                Gone { name, link: Some(removed.id) }
            });
            let nobody: &[azlin_mesh::list::Server] = &[];
            (nobody, out.collect())
        }
    };
    acme_change::went_out(home, &scope, Some(&next.network), &out)?;
    let new: Vec<String> = next.servers.iter().filter(|server| !is_in(before, &server.id)).map(|server| server.name.clone()).collect();
    acme_change::came_in(home, &scope, &new)
}

/// Notes the servers that were taken out here while this computer had no list that it could read, so that [`note_the_accounts`] could ask nobody. `next` is the
/// first list since. Whether there is an account of another computer is not known then.
fn note_the_unasked(home: &Home, scope: &str, next: &azlin_mesh::list::List) -> Result<(), Failure> {
    let link_of = |name: &String| next.servers.iter().find(|server| server.name == *name).map(|server| server.id).or_else(|| home.record(name).ok().map(|record| record.link));
    let out: Vec<Gone> = leaving(home, &next.network)?.into_iter().map(|name| Gone { link: link_of(&name), name }).filter(|gone| gone.link.is_some()).collect();
    if out.is_empty() {
        return Ok(());
    }
    acme_change::went_out_elsewhere(home, scope, &next.network, &out, &Shown::NotKnown)
}

/// [`note_members`] for the list of `network` that comes from the home `from`, which another computer of the owner had ([`crate::home_import`]).
///
/// # Errors
///
/// The disk.
pub(crate) fn note_import(home: &Home, from: &Home, network: &str) -> Result<(), Failure> {
    match mine(from, network)? {
        Mine::List(theirs) => note_members(home, &mine(home, network)?, theirs.list()),
        Mine::Nothing | Mine::Damaged(_) => Ok(()),
    }
}

/// Whether the server that `gone` names is out of the network of `list`, which is the one of this computer: the list does not have it, or a person took it out here
/// and no list says it yet.
#[must_use]
pub fn is_out(home: &Home, list: &ServerList, gone: &Gone) -> bool {
    let is_named = gone.link.is_some_and(|link| list.members.iter().any(|member| member.link == link));
    !is_named || is_leaving(home, &list.network, &gone.name)
}

/// Makes sure that `server` holds the newest signed list of `network` before it gets something that only the servers of now may know, like the key of the ACME
/// account. Example: `three` was taken out while `two` was off. By its old list, `two` still takes `three` for a member. So `two` gets the list first, and the
/// key after it.
///
/// # Errors
///
/// (75, `list-not-there`) when the server did not take the list, or when no list says yet that somebody is out; (78, `no-list`) without a list here; the failure of a
/// server that does not answer.
pub fn bring_newest(ssh: &dyn SshTransport, home: &Home, network: &str, server: &str) -> Result<(), Failure> {
    let (Mine::List(known), Some(owner)) = (mine(home, network)?, owner_of_lists(home)) else {
        return Err(Failure::config("no-list", format!("this computer has no server list of the network {network} that it can read. Next: azproxy network move SERVER {network}, with a server that is in it")));
    };
    let ours = known.list();
    let out = leaving(home, network)?;
    if let Some(name) = ours.servers.iter().map(|one| &one.name).find(|name| out.contains(name)) {
        return Err(Failure::new(exit::TRY_LATER, "list-not-there", format!("no server list of {network} says yet that {name} is out. Next: azproxy network remove {name}")));
    }
    let holds_it = || -> Result<bool, Failure> {
        Ok(match crate::fleet::read_list(ssh, home, server, network, &owner)? {
            Holding::List(theirs) => {
                let theirs = theirs.list();
                theirs.origin == ours.origin && theirs.serial >= ours.serial && !theirs.servers.iter().any(|one| ours.is_removed(&one.id) || out.contains(&one.name))
            }
            Holding::NoList | Holding::OfAnotherKey | Holding::Damaged | Holding::Elsewhere(_) => false,
        })
    };
    if holds_it()? {
        return Ok(());
    }
    let _done = crate::issue::deliver(ssh, home, server, &known.text(), false, &mut azul_crypto::rng::OsRng, &mut std::io::sink(), &mut std::io::sink())?;
    if holds_it()? {
        return Ok(());
    }
    Err(Failure::new(exit::TRY_LATER, "list-not-there", format!("it holds another server list of {network} than this computer and did not take the newest one. Next: azproxy network move {server} {network}")))
}

/// Takes the notes of [`will_leave`] away: no list names these servers.
///
/// # Errors
///
/// The disk.
pub fn will_leave_no_more(home: &Home, network: &str) -> Result<(), Failure> {
    save_leaving(home, network, Vec::new())
}

/// Where the last change of a network is.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// A server has it, and hands it on to the ones that do not; or nothing was changed.
    OnServers,
    /// On this computer only. A server that was taken out keeps its access, and one that was put in is refused.
    HereOnly,
}

/// Where the last change of `network` is, from the notes on this computer: no server is asked.
///
/// # Errors
///
/// The disk.
pub fn last_change(home: &Home, network: &str) -> Result<Change, Failure> {
    let (out, missed) = (leaving(home, network)?, undelivered(home, network));
    let stay: Vec<String> = members(home, network).into_iter().filter(|server| !out.contains(server)).collect();
    // It matters when somebody is there to hear of it.
    let somebody = !stay.is_empty() || out.iter().any(|server| home.record(server).is_ok());
    // A list that every server took ends the notes, and one that a server missed names it as undelivered: with notes and no such name none was signed.
    let nobody_has_it = if missed.is_empty() { !out.is_empty() } else { stay.iter().all(|server| missed.contains(server)) };
    Ok(if somebody && nobody_has_it { Change::HereOnly } else { Change::OnServers })
}

fn save_leaving(home: &Home, network: &str, mut names: Vec<String>) -> Result<(), Failure> {
    names.sort();
    names.dedup();
    save_names(&leaving_file(home, network), &names)
}

/// One name in a line; without names the file goes.
fn save_names(path: &Path, names: &[String]) -> Result<(), Failure> {
    if let (false, Some(parent)) = (names.is_empty(), path.parent()) {
        perm::make_private_dir(parent)?;
    }
    if !names.is_empty() {
        return perm::write_file(path, (names.join("\n") + "\n").as_bytes(), 0o600, true);
    }
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(Failure::io(&path.display().to_string(), &error)),
        _ => Ok(()),
    }
}

/// Which server a command is about, for the question to the servers of the network ([`catch_up`]).
#[derive(Clone, Copy, Debug)]
pub enum About<'a> {
    Network,
    /// These are asked as well, when this computer has a login for them, and what this computer knows of them counts: they were installed just now, or the
    /// person named them.
    Servers(&'a [&'a str]),
    /// The servers that the command takes out. They are asked as well: they may hold the newest list.
    Leaving(&'a [&'a str]),
    /// This one is not asked: the person takes it out without asking it.
    Without(&'a str),
}

/// What the servers said before a list is signed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// This computer has no key of the owner. It can neither check a list nor sign one, so it asked nobody.
    NotAsked,
    /// None of these servers, which could say who is in the network now, answered. Nothing is signed: nobody would take the list, and it would go before a
    /// newer one that the servers may hold.
    Nobody(Vec<String>),
    /// No server that answered holds a list that is newer than the one here.
    NothingNewer,
    Newer(TakenOver),
}

/// A newer list that the owner signed on another computer, or on this one before it lost its copy. It is the one here now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenOver {
    /// The server that held it.
    pub from: String,
    pub issued: u64,
    /// The servers in it that the network did not have here.
    pub joined: Vec<String>,
    /// The servers that the network had here and that are in it no more.
    pub left: Vec<String>,
    /// The servers in it for which this computer has no login, or another key. They stay in the network as the list says it.
    pub foreign: Vec<String>,
}

/// The proof that the servers of a network were asked for their lists ([`catch_up`]): without it nothing is signed.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaughtUp {
    pub found: Found,
    /// The servers that did not say which list they hold, each with the reason.
    pub silent: Vec<(String, String)>,
    pub newest: Newest,
    /// The servers that only a list names whose change was lost: two computers signed at the same time, or one signed without knowing the list of the other.
    /// Nobody has taken them out, so the next list has them again.
    pub regained: Vec<Member>,
    /// The servers that the next list goes without: the ones that were taken out here ([`will_leave`]).
    pub leaves: Vec<String>,
    /// The servers of the list that hold none, or one that nobody can read: they are alone until they are given one.
    pub bare: Vec<String>,
    /// The servers that the command is about ([`About::Servers`]): what this computer knows of them now is what the next list says.
    pub fresh: Vec<String>,
    /// Nobody else changes the network until the list is signed or this goes.
    pub turn: Turn,
}

/// The turn of a program to change a network ([`Home::turn`]).
#[derive(Clone, Debug, Default)]
pub struct Turn {
    /// Held and never read: the turn ends when the last copy goes.
    _lock: Option<std::sync::Arc<crate::lock::HomeLock>>,
}

/// What was found is the same whoever holds the turn.
impl PartialEq for Turn {
    fn eq(&self, _other: &Turn) -> bool {
        true
    }
}

impl Eq for Turn {}

/// The list with the highest number that the servers and this computer hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Newest {
    /// One, or none at all.
    One,
    /// Two computers signed at the same time, and the servers do not agree until a higher number comes.
    Several,
}

impl CaughtUp {
    /// Whether the next list says of the server `member` what the last one says. Another computer may know better where a server is, and how it is set up.
    /// Only one that answers where this computer looks for it is listed anew: one that the command names, and one with another key here.
    fn stands(&self, home: &Home, member: &Member) -> bool {
        self.silent.iter().any(|(server, _)| *server == member.name) || (!self.fresh.contains(&member.name) && is_known(home, member))
    }
}

impl TakenOver {
    fn line(&self, network: &str) -> String {
        let mut line = format!("network {network}: {} holds a newer server list than this computer had ({}), and this computer goes on from it.", self.from, crate::changes::stamp(self.issued));
        for (names, words) in [(&self.joined, "New here"), (&self.left, "No longer in it"), (&self.foreign, "In the network, without a login here or with another key")] {
            if !names.is_empty() {
                line.push_str(&format!(" {words}: {}.", names.join(", ")));
            }
        }
        line.push('\n');
        line
    }
}

/// The names of the servers in the network `name` as this computer knows it now: the ones of the list, and the ones that joined here and that no list names yet.
#[must_use]
pub fn members(home: &Home, name: &str) -> Vec<String> {
    let mut members = home.network(name).map(|network| network.members).unwrap_or_default();
    members.extend(saved(home, name).ok().and_then(Saved::list).iter().flat_map(names).cloned());
    members.sort();
    members.dedup();
    members
}

/// Whether this computer has a record of the server `member`: the name with the same keys.
fn is_known(home: &Home, member: &Member) -> bool {
    home.record(&member.name).is_ok_and(|record| crate::records::fingerprint(&record.bridge_public) == member.id && record.link == member.link)
}

/// Whether the server that this computer knows under the name of `member` is another machine: it has another key.
fn is_another_machine(home: &Home, member: &Member) -> bool {
    home.record(&member.name).is_ok_and(|record| crate::records::fingerprint(&record.bridge_public) != member.id)
}

/// The refusal to put a machine into the network `network` under the name of the server `member`, which another computer put in.
fn name_is_taken(network: &str, member: &Member) -> Failure {
    let name = &member.name;
    let at = member.addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    let at = if at.is_empty() { String::new() } else { format!(" at {at}") };
    Failure::new(exit::REFUSED, "name-taken", format!("the network {network} has another server {name}{at}, with another key. It stays in the network, and this one was not put in. Next: azproxy install USER@SERVER --name NEWNAME --network {network}   (when the other {name} is gone for good: azproxy network remove {name}, then the same command again)"))
}

/// The refusal to put the server `server` into the network `network` while it is in the network `other`.
fn is_elsewhere(server: &str, network: &str, other: &str) -> Failure {
    Failure::new(exit::REFUSED, "other-network", format!("{server} is in the network {other}, and a server is in one network. Next: azproxy network move {server} {network}"))
}

/// Why the word of a server does not count that is in a network of this name which was founded at another time.
fn founded_apart(server: &str, network: &str) -> String {
    format!("{server} is in another network with the name {network}, one from before or one that was founded on another computer. Take the file network/{network}.txt out of its folder, then the same command again")
}

/// The refusal to go on with the network `network` of this computer while the servers `servers` of it are in one that was founded again. Example: the owner took a
/// server out on a second computer, deleted `main` there and founded it again without that server. The first computer still has the old list. The next one that it
/// signs would name that server.
fn founded_elsewhere(servers: &[&str], network: &str) -> Failure {
    let (which, first) = (servers.join(", "), servers.first().copied().unwrap_or("SERVER"));
    let which = if servers.len() == 1 { format!("{which} is in the new one") } else { format!("{which} are in the new one") };
    Failure::new(exit::REFUSED, "list-founded-again", format!("the network {network} was founded again on another computer, and {which}. This computer has the network from before: it signed no list and changed nothing. Next: azproxy network delete {network} --forget, then azproxy network create {network} and azproxy network move {first} {network}   (when it is {first} that has a wrong list: azproxy network remove {first})"))
}

/// The refusal to choose between two networks of one name for a computer that has no list of its own. `foundings`: the servers that hold a list of each.
fn founded_twice(foundings: &[(Origin, Vec<&str>)], network: &str) -> Failure {
    let groups = foundings.iter().map(|(_, servers)| servers.join(", ")).collect::<Vec<_>>().join(" / ");
    Failure::new(exit::REFUSED, "list-founded-again", format!("there are two networks with the name {network}, founded at different times, and this computer has no list that says which one is meant. Their servers: {groups}. Nothing was signed. Next, for each server of the wrong one: azproxy remove NAME --forget"))
}

fn names(list: &ServerList) -> impl Iterator<Item = &String> {
    list.members.iter().map(|member| &member.name)
}

/// [`Found::Nobody`] in a sentence, with what to do.
fn nobody_says(home: &Home, name: &str, mine: &Mine, servers: &[String]) -> Failure {
    let copy = match mine {
        Mine::Damaged(_) => format!("the server list of {name} on this computer is damaged, and "),
        Mine::Nothing | Mine::List(_) => String::new(),
    };
    let which = servers.join(", ");
    let words = match servers.iter().find(|server| !is_leaving(home, name, server)) {
        // The same command again would ask nobody.
        Some(first) if !servers.iter().any(|server| home.record(server).is_ok()) => {
            format!("this computer has no login for the servers that could say who is in {name} now ({which}), so no server list was signed. Next: azproxy install USER@SERVER --name {first} --network {name}")
        }
        _ => format!("no server that could say who is in {name} now answers ({which}), so no server list was signed. Next: the same command again when one of them answers. For a server that is gone for good: azproxy remove NAME --forget"),
    };
    Failure::new(exit::TRY_LATER, "nobody-says", copy + &words)
}

/// The servers that could say who is in the network now, when none of them did. `named`: the servers that the command is about.
/// `elsewhere`: the ones that are in another network. They have answered, and they cannot say who is in this one.
fn who_was_silent(home: &Home, network: &Network, mine: &Mine, named: &[&str], skipped: Option<&str>, answered: &[String], elsewhere: &[String]) -> Option<Vec<String>> {
    let is_named = |server: &String| named.contains(&server.as_str());
    let mut all: Vec<String> = members(home, &network.name).into_iter().filter(|server| Some(server.as_str()) != skipped).collect();
    // Without a list here, the word of a server that joins now, or leaves, is none about the others.
    if matches!(mine, Mine::List(_)) || all.iter().all(is_named) {
        all.extend(named.iter().map(ToString::to_string));
    } else {
        all.retain(|server| !is_named(server));
    }
    all.retain(|server| !elsewhere.contains(server));
    all.sort();
    all.dedup();
    (!all.is_empty() && !all.iter().any(|server| answered.contains(server))).then_some(all)
}

/// The newest list, as far as the servers were asked.
struct Newer {
    known: Option<Known>,
    /// The server whose list changed the one of this computer last.
    from: Option<String>,
    /// Whether a server gave a list that the owner signed.
    heard: bool,
    newest: Newest,
    /// Every list that somebody holds.
    seen: Vec<ServerList>,
}

impl Newer {
    fn of(mine: &Mine) -> Newer {
        let known = match mine {
            Mine::List(known) => Some(Known::clone(known)),
            Mine::Nothing | Mine::Damaged(_) => None,
        };
        Newer { known, from: None, heard: false, newest: Newest::One, seen: Vec::new() }
    }

    /// Takes the list that `server` holds.
    fn hear(&mut self, server: &str, theirs: &Known, network: &str, owner: &VerifyKeys) -> Result<(), Failure> {
        let taken = match judge(self.known.as_ref(), &theirs.text(), NetworkKind::Proxy, network, owner) {
            Ok(taken) => taken,
            // The server is behind: it gets the newest list.
            Err(Refused::Older { .. }) => {
                self.heard = true;
                self.seen.extend(ServerList::of(theirs.list()));
                return Ok(());
            }
            Err(refused) => return Err(refusal(&refused)),
        };
        self.heard = true;
        self.seen.extend(ServerList::of(theirs.list()));
        match taken.news {
            News::Same => {}
            News::Conflict { .. } => self.newest = Newest::Several,
            News::Newer | News::NewerNotKnown | News::LostChange => (self.from, self.newest) = (Some(server.to_string()), Newest::One),
            News::Removal => self.from = Some(server.to_string()),
        }
        self.known = Some(taken.held);
        Ok(())
    }

    /// The servers that a list names whose change was lost, and that nobody took out. `list` is the one that holds.
    fn regained(&self, list: &ServerList) -> Vec<Member> {
        let mut found: Vec<Member> = Vec::new();
        for member in self.seen.iter().flat_map(|seen| &seen.members) {
            let is_out = self.known.as_ref().is_some_and(|known| known.list().is_removed(&member.link));
            let is_there = |list: &[Member]| list.iter().any(|have| have.name == member.name || have.id == member.id || have.link == member.link);
            if !is_out && !is_there(&list.members) && !is_there(&found) {
                found.push(member.clone());
            }
        }
        found
    }
}

/// The lists of one founding among the lists that the servers hold.
struct OneFounding {
    lists: Vec<(String, Box<Known>)>,
    /// The servers that hold a list of another founding, and that the command takes out.
    apart: Vec<String>,
}

/// Sorts out the lists of a network with this name that was founded at another time. `own`: the list of this computer. No number and no date says which of two
/// foundings counts: when both are there, the person has to say it, and nothing is signed. The word of a server that goes out does not count against the others,
/// so one that a stranger took over cannot hold up its own removal by showing an old list.
///
/// # Errors
///
/// (2, `list-founded-again`) when a server that stays holds a list of another founding than this computer, or than another server.
fn one_founding(own: Option<&ServerList>, held: Vec<(String, Box<Known>)>, network: &str, goes: &dyn Fn(&str) -> bool, is_put_in: &dyn Fn(&str) -> bool) -> Result<OneFounding, Failure> {
    let mut foundings: Vec<(Origin, Vec<&str>)> = Vec::new();
    // Without a list here, and with none on a server that stays, the ones that go are all there is.
    let only_leavers = own.is_none() && held.iter().all(|(server, _)| goes(server));
    for (server, known) in held.iter().filter(|(server, _)| only_leavers || !goes(server)) {
        let origin = known.list().origin;
        match foundings.iter_mut().find(|(have, _)| *have == origin) {
            Some((_, servers)) => servers.push(server),
            None => foundings.push((origin, vec![server.as_str()])),
        }
    }
    let origin = match (own, foundings.as_slice()) {
        (Some(own), _) => {
            let others: Vec<&str> = foundings.iter().filter(|(origin, _)| *origin != own.origin).flat_map(|(_, servers)| servers).copied().collect();
            // One that comes from another network of this name says nothing about this one.
            let (new, ours): (Vec<&str>, Vec<&str>) = others.into_iter().partition(|server| is_put_in(server) && !names(own).any(|name| name == *server));
            if !ours.is_empty() {
                return Err(founded_elsewhere(&ours, network));
            }
            if let Some(server) = new.first() {
                return Err(Failure::new(exit::REFUSED, "list-founded-again", founded_apart(server, network)));
            }
            Some(own.origin)
        }
        (None, []) => None,
        (None, [(origin, _)]) => Some(*origin),
        (None, [..]) => return Err(founded_twice(&foundings, network)),
    };
    let (lists, apart): (Vec<_>, Vec<_>) = held.into_iter().partition(|(_, known)| Some(known.list().origin) == origin);
    Ok(OneFounding { lists, apart: apart.into_iter().map(|(server, _)| server).collect() })
}

/// Asks the servers of the network `name` for their lists, before this computer changes who is in it or signs a list. The newest list that the owner signed
/// takes the place of the one here, and the network here gets the servers of it: a computer that knows a part of the servers, or an old backup of one,
/// signs nobody out and brings nobody back. A server that joined here, and that no list was signed with yet, stays.
///
/// The servers of the network here and the ones the command is about are asked; when there is no list here, all that this computer has a login for.
/// A server that does not answer is named on `err` and stops nothing: it gets the next list from the others when it is back. When none answers, the change
/// holds on this computer and no list is signed ([`Found::Nobody`]).
///
/// # Errors
///
/// A name that cannot be a network, a damaged file of the network, the disk. A server that the command puts in under the name of another machine of the
/// network (2, `name-taken`), or that is in another network (2, `other-network`): it was not put in. After `name-taken` this computer has the newest list, so that
/// `network remove` can take the other machine out. A network that was founded again elsewhere (2, `list-founded-again`): nothing here is changed.
pub fn catch_up(ssh: &dyn SshTransport, home: &Home, name: &str, about: About<'_>, out: &mut dyn Write, err: &mut dyn Write) -> Result<CaughtUp, Failure> {
    let turn = Turn { _lock: Some(std::sync::Arc::new(home.turn(name)?)) };
    let there = home.network_names().iter().any(|known| known == name);
    let mut network = if there { home.network(name)? } else { Network::new(name).map_err(|error| proxy_failure(&error))? };
    let (named, skipped): (&[&str], Option<&str>) = match about {
        About::Network => (&[], None),
        About::Servers(names) | About::Leaving(names) => (names, None),
        About::Without(name) => (&[], Some(name)),
    };
    let fresh = named.iter().map(ToString::to_string).collect();
    let mut caught = CaughtUp { found: Found::NotAsked, silent: Vec::new(), newest: Newest::One, regained: Vec::new(), leaves: leaving(home, name)?, bare: Vec::new(), fresh, turn };
    // The names of servers that a person took out here before: another machine may have them.
    let free = caught.leaves.clone();
    // What a person says of a server now goes before what was said of it earlier.
    if let About::Servers(names) = about {
        caught.leaves.retain(|server| !names.contains(&server.as_str()));
    }
    let Ok(keys) = home.control_keys(false) else {
        save_leaving(home, name, caught.leaves.clone())?;
        return Ok(caught);
    };
    caught.found = Found::NothingNewer;
    let key = keys.keys.verify_keys();
    note_owner(home, &key)?;
    let mine = mine(home, name)?;
    // Without a list here nobody knows who is in the network, and every server that this computer has a login for may hold one.
    let every = if let Mine::List(_) = mine { Vec::new() } else { home.names() };
    let mut servers: Vec<String> = Vec::new();
    for server in network.members.iter().cloned().chain(named.iter().map(ToString::to_string)).chain(every) {
        if !servers.contains(&server) && Some(server.as_str()) != skipped && home.record(&server).is_ok() {
            servers.push(server);
        }
    }
    let own = match &mine {
        Mine::List(known) => Some(ServerList::of(known.list()).map_err(|why| Failure::config("list-damaged", why))?),
        Mine::Nothing | Mine::Damaged(_) => None,
    };
    // Its account may have been changed while it was out, and no list was signed without it.
    let back: Vec<String> = free.iter().filter(|server| !caught.leaves.contains(server)).cloned().collect();
    if let Some(own) = &own {
        acme_change::came_in(home, &own.id(), &back)?;
    }
    let mut newer = Newer::of(&mine);
    newer.seen.extend(own.clone());
    let is_put_in = |server: &str| matches!(about, About::Servers(names) if names.contains(&server));
    // Taken out now, or earlier by a command that not every server has heard of.
    let goes = |server: &str| matches!(about, About::Leaving(names) if names.contains(&server)) || caught.leaves.iter().any(|name| name == server);
    let mut elsewhere: Vec<String> = Vec::new();
    // The servers whose list is damaged. They are given the new one, and their answer is none about who is in the network.
    let mut damaged: Vec<String> = Vec::new();
    let mut held: Vec<(String, Box<Known>)> = Vec::new();
    let mut silent: Vec<(String, String)> = Vec::new();
    let mut bare: Vec<String> = Vec::new();
    let mut at = 0;
    while let Some(server) = servers.get(at).cloned() {
        at += 1;
        let why = match crate::fleet::read_list(ssh, home, &server, name, &key) {
            Ok(Holding::List(theirs)) => {
                // Another computer may have put a server in that this one knows, and that one may hold a list that is newer still.
                let list = ServerList::of(theirs.list()).map_err(|why| Failure::config("list-damaged", why))?;
                let is_this_network = own.as_ref().is_none_or(|own| own.origin == list.origin);
                let more: Vec<String> = list.members.iter().filter(|member| is_this_network && !servers.contains(&member.name) && Some(member.name.as_str()) != skipped && is_known(home, member)).map(|member| member.name.clone()).collect();
                servers.extend(more);
                held.push((server, theirs));
                continue;
            }
            Ok(Holding::NoList) => {
                bare.push(server);
                continue;
            }
            Ok(Holding::OfAnotherKey) => {
                // drop: a reader that went away ends no command that is under way
                let _ = writeln!(err, "azproxy: the server list of {name} on {server} was changed, or it is signed by another key than yours. It does not count");
                bare.push(server);
                continue;
            }
            Ok(Holding::Damaged) => {
                // drop: a reader that went away ends no command that is under way
                let _ = writeln!(err, "azproxy: the server list of {name} on {server} is damaged, so {server} does not say who is in the network. When no other server can say it: take the file network/{name}.txt out of its folder");
                bare.push(server.clone());
                damaged.push(server);
                continue;
            }
            Ok(Holding::Elsewhere(other)) if is_put_in(&server) => return Err(is_elsewhere(&server, name, &other)),
            // Without a list of this network here it is a server that this computer has a login for, and no more.
            Ok(Holding::Elsewhere(_)) if !network.members.contains(&server) => continue,
            Ok(Holding::Elsewhere(other)) => {
                elsewhere.push(server.clone());
                format!("it is in the network {other}")
            }
            Err(failure) => failure.message,
        };
        let later = if network.members.contains(&server) || named.contains(&server.as_str()) { ", and it gets the new list from the others when it is back" } else { "" };
        // drop: a reader that went away ends no command that is under way
        let _ = writeln!(err, "azproxy: {server} did not say which server list of {name} it holds ({why}). This goes on without it{later}");
        silent.push((server, why));
    }
    let founding = one_founding(own.as_ref(), held, name, &goes, &is_put_in)?;
    for (server, theirs) in &founding.lists {
        newer.hear(server, theirs, name, &key)?;
    }
    for server in founding.apart {
        let why = format!("{server} is in another network with the name {name}, one from before or one that was founded on another computer, and stays in that one. When you founded {name} again on another computer, let go of the old one here: azproxy network delete {name} --forget");
        // drop: as above
        let _ = writeln!(err, "azproxy: {why}");
        silent.push((server, why));
    }
    (caught.silent, caught.bare) = (silent, bare);
    let before = network.clone();
    // Joined here, and no list was signed with it yet.
    let waits = |server: &String| own.as_ref().is_some_and(|own| !names(own).any(|name| name == server));
    // A name that another machine has in the network is not free, whoever put that one in. A server that this computer had in the network itself may
    // come back with another key: it was set up anew.
    let mut refused = None;
    if let About::Servers(_) = about {
        let is_ours = |server: &String| free.contains(server) || (before.members.contains(server) && !waits(server));
        let is_out = |member: &Member| newer.known.as_ref().is_some_and(|known| known.list().is_removed(&member.link));
        let of_others = newer.seen.iter().flat_map(|list| &list.members).find(|member| named.contains(&member.name.as_str()) && !is_out(member) && !is_ours(&member.name) && is_another_machine(home, member));
        refused = of_others.map(|member| name_is_taken(name, member));
    }
    // The name means the machine of the list then, and not the one of this computer.
    let named: &[&str] = if refused.is_some() { &[] } else { named };
    // A list that the owner signed counts, whoever holds it.
    if !newer.heard {
        let answered: Vec<String> = caught.bare.iter().filter(|server| !damaged.contains(server)).cloned().collect();
        if let Some(silent) = who_was_silent(home, &before, &mine, named, skipped, &answered, &elsewhere) {
            caught.found = Found::Nobody(silent);
        }
    }
    let earlier: Vec<&str> = caught.leaves.iter().map(String::as_str).filter(|server| !named.contains(server)).collect();
    if !earlier.is_empty() {
        let which = earlier.join(", ");
        // drop: a reader that went away ends no command that is under way
        let _ = writeln!(err, "azproxy: {which} was taken out of {name} before, and not every server has a list without it. The next one goes without {which}. To have it in the network: azproxy network move {} {name}", earlier[0]);
    }
    let Some(known) = &newer.known else {
        caught.bare.clear();
        for server in &caught.leaves {
            network.remove(server).map_err(|error| proxy_failure(&error))?;
        }
        if network != before {
            home.save_network(&network)?;
        }
        save_leaving(home, name, caught.leaves.clone())?;
        return refused.map_or(Ok(caught), Err);
    };
    let list = ServerList::of(known.list()).map_err(|why| Failure::config("list-damaged", why))?;
    caught.bare.retain(|server| names(&list).any(|name| name == server));
    caught.newest = newer.newest;
    caught.regained = newer.regained(&list);
    caught.regained.retain(|member| !caught.leaves.contains(&member.name) && !named.contains(&member.name.as_str()) && Some(member.name.as_str()) != skipped);
    let is_new = newer.from.is_some();
    for server in &before.members {
        let stays = match list.members.iter().chain(&caught.regained).find(|member| member.name == *server) {
            Some(member) => !is_new || named.contains(&server.as_str()) || is_known(home, member),
            None => !is_new || waits(server),
        };
        if !stays || caught.leaves.contains(server) {
            network.remove(server).map_err(|error| proxy_failure(&error))?;
        }
    }
    let of_lists = list.members.iter().filter(|_| is_new).chain(&caught.regained);
    for member in of_lists.filter(|member| !caught.leaves.contains(&member.name)) {
        if is_known(home, member) || (named.contains(&member.name.as_str()) && home.record(&member.name).is_ok()) {
            network.add(&member.name).map_err(|error| proxy_failure(&error))?;
        }
    }
    // The list is written last: what stops before it does all of this again, and what stopped after it could take a server that another computer took
    // out for one that joined here.
    save_leaving(home, name, caught.leaves.clone())?;
    if network != before || (is_new && !there) {
        home.save_network(&network)?;
    }
    if is_new {
        // Who missed the list of before does not matter any more.
        save_undelivered(home, name, &[])?;
        note_members(home, &mine, known.list())?;
        let offered = kept(home, name, key).offer(&known.text()).map_err(|refused| refusal(&refused))?;
        if let Stored::Not(why) = offered.stored {
            return Err(unread(&file(home, name), &why));
        }
    }
    if !caught.regained.is_empty() {
        let which = caught.regained.iter().map(|member| member.name.as_str()).collect::<Vec<_>>().join(", ");
        // drop: as above
        let _ = writeln!(err, "azproxy: two computers of yours changed {name} at the same time, and the change that put {which} in was lost. The next list has {which} again");
    }
    if let Some(from) = &newer.from {
        let taken = TakenOver {
            from: from.clone(),
            issued: list.issued,
            joined: names(&list).filter(|name| !before.members.contains(name) && !caught.leaves.contains(name) && Some(name.as_str()) != skipped).cloned().collect(),
            left: before.members.iter().filter(|server| !names(&list).any(|name| name == *server) && !network.members.contains(server) && !waits(server)).cloned().collect(),
            foreign: names(&list).filter(|name| !network.members.contains(name) && !caught.leaves.contains(name) && Some(name.as_str()) != skipped).cloned().collect(),
        };
        out.write_all(taken.line(name).as_bytes()).map_err(|error| Failure::io("the output", &error))?;
        caught.found = Found::Newer(taken);
    }
    refused.map_or(Ok(caught), Err)
}

/// The address in a login that names no host but an address.
fn address_in(host: &str) -> Option<IpAddr> {
    host.trim_start_matches('[').trim_end_matches(']').parse().ok()
}

/// What this computer knows of the server `name` now: the fingerprints of its keys, the addresses of the host of the login (looked up when it is a name), the
/// place and the port. `last` is what the last list says of it: when the name cannot be looked up now, the addresses in it stay, and so does the place that
/// another computer gave it.
fn entry(home: &Home, name: &str, last: Option<&Member>, resolve: Resolve) -> Result<Member, Failure> {
    let record = home.record(name)?;
    let (_, host) = crate::home::split_login(&record.login)?;
    let mut addresses: Vec<IpAddr> = address_in(host).map_or_else(|| resolve(host), |address| vec![address]);
    // The answers of a look-up come in any order.
    addresses.sort_unstable();
    addresses.dedup();
    addresses.truncate(MOST_ADDRESSES);
    if let (true, Some(last)) = (addresses.is_empty(), last) {
        addresses.clone_from(&last.addresses);
    }
    let place = home.place(name)?.or_else(|| last.and_then(|last| last.place.clone()));
    let port = record.peer_port.filter(|_| !addresses.is_empty());
    Ok(Member { name: name.to_string(), id: crate::records::fingerprint(&record.bridge_public), link: record.link, addresses, place, port })
}

/// The servers of the next list of `network`: the ones of the last one, without the ones in `leaves`, with the ones that joined here and the ones whose change
/// was lost ([`CaughtUp::regained`]). Only the command that takes a server out takes it out: one that the network does not have here stays. Which servers are
/// listed as this computer knows them now ([`entry`]), and which stand as they were, says [`CaughtUp::stands`].
///
/// # Errors
///
/// A failure for a member with no record on this computer, or a record or place file that cannot be read.
pub fn build(home: &Home, network: &Network, caught: &CaughtUp, leaves: &[&str], resolve: Resolve) -> Result<Vec<Member>, Failure> {
    // A damaged list counts as none. The servers were asked, and one of them that answered holds none ([`Found::Nobody`]).
    let last: Vec<Member> = saved(home, &network.name)?.list().map(|list| list.members).unwrap_or_default().into_iter().chain(caught.regained.iter().cloned()).collect();
    let stands = |member: &&Member| !network.members.contains(&member.name) || caught.stands(home, member);
    let mut members: Vec<Member> = last.iter().filter(|member| !leaves.contains(&member.name.as_str())).filter(stands).cloned().collect();
    for name in &network.members {
        if !members.iter().any(|member| member.name == *name) {
            members.push(entry(home, name, last.iter().find(|member| member.name == *name), resolve)?);
        }
    }
    members.sort_by(|left, right| left.name.cmp(&right.name));
    // Each server says its keys itself. One that says those of another would make a list that every server refuses, and so nobody could be taken out.
    for (at, member) in members.iter().enumerate() {
        if let Some(twin) = members[..at].iter().find(|other| other.id == member.id || other.link == member.link) {
            return Err(Failure::new(exit::REFUSED, "twin-key", format!("{} and {} say that they have the same key, and no list names both. Take out the one that is wrong: azproxy network remove NAME", twin.name, member.name)));
        }
    }
    Ok(members)
}

/// What [`publish`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    pub list: ServerList,
    /// The servers that hold the list now.
    pub given: Vec<String>,
    /// The servers that did not take it, each with the reason. When nobody took it, the ones without a login here are among them.
    pub failed: Vec<(String, String)>,
    /// The servers in it for which this computer has no login: they take it from the others.
    pub others: Vec<String>,
    /// How many servers can still be taken out of this network.
    pub removals_left: usize,
    pub caught: CaughtUp,
}

impl Published {
    /// The line that says what happened.
    #[must_use]
    pub fn line(&self) -> String {
        let count = self.list.members.len();
        let mut line = format!("server list of {}: serial {}, {count} server{}", self.list.network, self.list.serial, if count == 1 { "" } else { "s" });
        if !self.given.is_empty() {
            line.push_str(&format!("; given to {}", self.given.join(", ")));
        }
        for (name, why) in &self.failed {
            line.push_str(&format!("; {name} did not take it ({why}){}", if self.given.is_empty() { "" } else { ", and gets it from a server that has it when it asks one" }));
        }
        if !self.others.is_empty() && !self.given.is_empty() {
            line.push_str(&format!("; {} without a login on this computer: from the other servers", self.others.join(", ")));
        }
        // Nobody has it, so nobody can hand it on: what the list says is not so on any server.
        if self.given.is_empty() && !self.list.members.is_empty() {
            line.push_str("; no server has this list, and a server that was taken out keeps its access until one has");
        }
        if self.removals_left < FEW_REMOVALS {
            line.push_str(&format!("; {} more servers can be taken out of this network, then make a new one", self.removals_left));
        }
        line.push('\n');
        line
    }
}

/// What became of the signed list of a network after a server of it was installed ([`renew`]).
#[derive(Clone, Debug)]
pub enum Renewed {
    /// Every server holds the list that says how the servers are now, or this computer has no key to sign one.
    Same,
    /// A new one was signed. [`Published::failed`] names the servers that do not have it.
    Signed(Published),
    NotSigned(Failure),
}

/// Whether the list says of the server `member` what this computer knows: its keys, and for one in `fresh` the addresses, the place and the port too.
fn is_as_known(home: &Home, member: &Member, fresh: &[String], resolve: Resolve) -> bool {
    is_known(home, member) && (!fresh.contains(&member.name) || entry(home, &member.name, Some(member), resolve).is_ok_and(|now| now == *member))
}

/// Whether `list` names each server of `network` as this computer knows it ([`is_as_known`]). The list may name more servers: this computer does not know them.
#[must_use]
fn is_current(home: &Home, network: &Network, list: &ServerList, fresh: &[String], resolve: Resolve) -> bool {
    network.members.iter().all(|name| list.members.iter().any(|member| member.name == *name && is_as_known(home, member, fresh, resolve)))
}

/// Whether the servers of `network` have the list that says how things are now, so that none is signed.
///
/// # Errors
///
/// The failure of a file that cannot be read.
pub fn is_settled(home: &Home, network: &Network, caught: &CaughtUp, resolve: Resolve) -> Result<bool, Failure> {
    if let Found::Nobody(_) = caught.found {
        return Ok(false);
    }
    Ok(match mine(home, &network.name)? {
        Mine::Nothing => network.members.is_empty(),
        Mine::Damaged(_) => false,
        Mine::List(known) => {
            let agree = caught.newest == Newest::One && is_one(&known) && caught.regained.is_empty() && caught.leaves.is_empty() && caught.bare.is_empty();
            agree && undelivered(home, &network.name).is_empty() && ServerList::of(known.list()).is_ok_and(|list| is_current(home, network, &list, &caught.fresh, resolve))
        }
    })
}

/// Whether the newest list says all that is known. When an older one takes out a server that this one does not name as removed, the next list says it.
fn is_one(known: &Known) -> bool {
    known.text() == known.newest().text()
}

/// Asks the servers of the network `name` for their lists after `server` of it was installed, and signs the list anew when there is none, when it is
/// damaged, when it does not name the servers as they are now ([`is_current`]), or when a server did not take the last one. All of them get it.
#[allow(clippy::too_many_arguments)]
pub fn renew(ssh: &dyn SshTransport, home: &Home, name: &str, server: &str, resolve: Resolve, now: u64, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Renewed {
    let mut look = || -> Result<Renewed, Failure> {
        let caught = catch_up(ssh, home, name, About::Servers(&[server]), out, err)?;
        let network = home.network(name)?;
        // Without the key of the owner this computer never signs one.
        let is_not_mine = caught.found == Found::NotAsked && saved(home, name)? == Saved::Nothing;
        if is_not_mine || is_settled(home, &network, &caught, resolve)? {
            return Ok(Renewed::Same);
        }
        publish(ssh, home, &network, caught, &[], resolve, now, rng, err).map(Renewed::Signed)
    };
    look().unwrap_or_else(Renewed::NotSigned)
}

/// Signs the list of the network `name` anew and gives it to its servers, for a program that calls it in its own process: names are looked up by the
/// system, the time and the random source are the ones of this computer. The servers are asked for their lists first. The ones that were taken out
/// ([`will_leave`]) are asked and told too, as by the command that took them out: a change that nobody had is made up for.
///
/// # Errors
///
/// As [`catch_up`] and [`publish`].
pub fn publish_now(ssh: &dyn SshTransport, home: &Home, name: &str) -> Result<Published, Failure> {
    let left = leaving(home, name)?;
    let left: Vec<&str> = left.iter().map(String::as_str).collect();
    let caught = catch_up(ssh, home, name, About::Leaving(&left), &mut std::io::sink(), &mut std::io::sink())?;
    let published = publish_quietly(ssh, home, &home.network(name)?, caught, &[])?;
    tell(ssh, home, name, &left, Refuse::by(&published), &mut azul_crypto::rng::OsRng, &mut std::io::sink(), &mut std::io::sink())?;
    Ok(published)
}

/// [`publish`] with the time and the random source of this computer, and nobody who reads along.
///
/// # Errors
///
/// As [`publish`].
pub fn publish_quietly(ssh: &dyn SshTransport, home: &Home, network: &Network, caught: CaughtUp, leaves: &[&str]) -> Result<Published, Failure> {
    publish(ssh, home, network, caught, leaves, crate::mesh::system_resolve, crate::clock::now(), &mut azul_crypto::rng::OsRng, &mut std::io::sink())
}

/// Signs the list of `network` with the control key of this computer, keeps it in `lists/NETWORK.txt` and gives it to every server of
/// the network over ssh, one after the other. When it would say what the last one says, and servers still take that one, it is given again: a command that is
/// typed until every server answers does not count the number up past the list that a silent one holds. A server that fails does not stop the others; it is a
/// part of the line, and the servers that hold the list give it to it at their next look.
///
/// # Errors
///
/// A failure when the list cannot be made or signed, or the file cannot be written; `nobody-says` (75) after [`Found::Nobody`].
#[allow(clippy::too_many_arguments)]
fn publish(ssh: &dyn SshTransport, home: &Home, network: &Network, caught: CaughtUp, leaves: &[&str], resolve: Resolve, now: u64, rng: &mut dyn Rng, err: &mut dyn Write) -> Result<Published, Failure> {
    let last = mine(home, &network.name)?;
    let out: Vec<&str> = leaves.iter().copied().chain(caught.leaves.iter().map(String::as_str)).collect();
    // Written before the list: a command that is stopped between the two, or before a server took it, is made up for by the next one.
    let stay: Vec<String> = members(home, &network.name).into_iter().chain(network.members.iter().cloned()).filter(|server| !out.contains(&server.as_str())).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    save_undelivered(home, &network.name, &stay)?;
    if let Found::Nobody(silent) = &caught.found {
        return Err(nobody_says(home, &network.name, &last, silent));
    }
    // Never made here: a key that no server trusts signs a list that every server refuses. `install` makes the key and brings it along.
    let keys = home.control_keys(false)?;
    note_owner(home, &keys.keys.verify_keys())?;
    if let Mine::List(known) = &last {
        new_keys_for_the_ones_that_come_back(ssh, home, network, known)?;
    }
    let servers: Vec<_> = build(home, network, &caught, &out, resolve)?.iter().map(Member::server).collect();
    let same = match &last {
        Mine::List(known) if known.list().servers == servers && caught.newest == Newest::One && is_one(known) => Some(Known::clone(known)),
        Mine::List(_) | Mine::Nothing | Mine::Damaged(_) => None,
    };
    let known = match same {
        Some(known) => known,
        None => sign(home, &network.name, &last, &keys.keys, servers, now, rng)?,
    };
    let (list, text) = (ServerList::of(known.list()).map_err(|why| Failure::new(exit::REFUSED, "list-malformed", why))?, known.text());
    let (mut given, mut failed) = (Vec::new(), Vec::new());
    for name in &network.members {
        let mut lines = Vec::new();
        // One that did not say anything when it was asked stands as it was ([`CaughtUp::stands`]), and may be there again now. The name of another one is
        // not looked up a second time: the answers may be others now.
        let was_silent = caught.silent.iter().any(|(server, _)| server == name);
        let is_listed_now = !was_silent || list.members.iter().any(|member| member.name == *name && is_as_known(home, member, &caught.fresh, resolve));
        match crate::issue::deliver(ssh, home, name, &text, false, rng, &mut lines, err) {
            Ok(done) if done.lines.iter().any(|line| line.contains(super::NOT_NAMED)) => failed.push((name.clone(), format!("its key is another one than this computer knows: azproxy install USER@SERVER --name {name} again"))),
            Ok(_) if is_listed_now => given.push(name.clone()),
            Ok(_) => failed.push((name.clone(), "it stands in it as it was before".to_string())),
            Err(failure) => failed.push((name.clone(), failure.message)),
        }
    }
    let others: Vec<String> = names(&list).filter(|name| !network.members.contains(name)).cloned().collect();
    // Nobody has the list, so nobody hands it on to them.
    if given.is_empty() {
        failed.extend(others.iter().map(|name| (name.clone(), "this computer has no login for it".to_string())));
    }
    save_undelivered(home, &network.name, &failed.iter().map(|(name, _)| name.clone()).collect::<Vec<_>>())?;
    // One that did not take it may hold a newer list that still names them, and that one would come back here.
    if failed.is_empty() {
        save_leaving(home, &network.name, Vec::new())?;
    }
    Ok(Published { list, given, failed, others, removals_left: known.list().removals_left(), caught: CaughtUp { turn: Turn::default(), ..caught } })
}

/// Signs the next list of `network` with the servers `servers`, or founds the network when this computer has no list of it, and none that can be read.
fn sign(home: &Home, network: &str, last: &Mine, keys: &azul_crypto::sig::SigningKeys, servers: Vec<azlin_mesh::list::Server>, now: u64, rng: &mut dyn Rng) -> Result<Known, Failure> {
    let path = file(home, network);
    perm::make_private_dir(&lists(home))?;
    let kept = kept(home, network, keys.verify_keys());
    let changed = match last {
        Mine::List(known) => {
            let stand = known.stand();
            kept.change(keys, now, rng, |list| {
                if list.serial != stand.serial {
                    return Err(Failure::new(exit::TRY_LATER, "list-older", format!("another program has signed a server list of {network} meanwhile: the same command again")));
                }
                list.servers = servers;
                note_members(home, last, list)
            })
        }
        Mine::Nothing | Mine::Damaged(_) => {
            if let Mine::Damaged(_) = last {
                move_aside(home, network, "damaged")?;
            }
            kept.found(keys, now, rng, |list| {
                list.servers = servers;
                Ok(())
            })
        }
    };
    let not_signed = |why: &str| Failure::new(exit::FAILED, "list-signature", format!("the server list of {network} is not signed: {why}"));
    let changed = changed.map_err(|why| match why {
        NotChanged::Stopped(failure) => failure,
        NotChanged::Trouble(Trouble::Refused(refused)) => refusal(&refused),
        NotChanged::Trouble(trouble) => unread(&path, &trouble),
        NotChanged::NotTheOwner => not_signed("the control key of this computer is not the one of this network"),
        NotChanged::NoList => not_signed("its last list was taken away meanwhile"),
        NotChanged::IsThere => not_signed("another program has signed one meanwhile"),
        NotChanged::NoRandomness => not_signed("the system gave no randomness"),
        NotChanged::NumbersUsedUp => not_signed("there is no number after the one of the last list"),
    })?;
    match changed.stored {
        Stored::Safe | Stored::InPlaceOfDamaged(_) => Ok(Known::clone(&changed.known)),
        // The servers must not get a list that this computer may forget: it would sign another one with the same number.
        Stored::Not(why) => Err(unread(&path, &why)),
    }
}

/// A server that was taken out of the network and is put in again gets a new key for its links on the way: the list names the old one as removed for ever.
fn new_keys_for_the_ones_that_come_back(ssh: &dyn SshTransport, home: &Home, network: &Network, known: &Known) -> Result<(), Failure> {
    for name in &network.members {
        if home.record(name).is_ok_and(|record| known.list().is_removed(&record.link)) {
            let _link = crate::fleet::renew_link_key(ssh, home, name).map_err(|failure| {
                Failure { message: format!("{name} was taken out of {} before and needs a new key on the server to come back, and that did not work: {}. To leave it out: azproxy network remove {name}", network.name, failure.message), ..failure }
            })?;
        }
    }
    Ok(())
}

/// The servers that a change took out of a network.
#[derive(Clone, Copy, Debug)]
pub struct Leavers<'a> {
    pub servers: &'a [&'a str],
    pub hear: Hears,
}

impl Leavers<'_> {
    /// A change that took nobody out.
    pub const NOBODY: Leavers<'static> = Leavers { servers: &[], hear: Hears::Nothing };
}

/// Whether a server that left is given the list that names it no more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hears {
    TheList,
    /// It said itself that it is not in that network any more.
    Nothing,
}

/// [`publish`] after servers joined or left. The ones in `left` are given the new list too, which names them no more: a server that is
/// told lets its links to the others go at once, and when the last servers leave together, their list is the empty one, so that they do
/// not go on as a network of their own. `None` for a network that has no server and lost none, or never had a list.
///
/// # Errors
///
/// As [`publish`]. A server in `left` that cannot be told is a line, no failure: the others refuse it.
#[allow(clippy::too_many_arguments)]
pub fn publish_change(ssh: &dyn SshTransport, home: &Home, network: &Network, caught: CaughtUp, left: Leavers<'_>, resolve: Resolve, now: u64, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<Option<Published>, Failure> {
    // Nobody holds a list that was never signed, so the last server that leaves needs no empty one.
    if network.members.is_empty() && (left.servers.is_empty() || (saved(home, &network.name)? == Saved::Nothing && !matches!(caught.found, Found::Nobody(_)))) {
        return Ok(None);
    }
    let published = publish(ssh, home, network, caught, left.servers, resolve, now, rng, err)?;
    out.write_all(published.line().as_bytes()).map_err(|error| Failure::io("the output", &error))?;
    match left.hear {
        Hears::TheList => tell(ssh, home, &network.name, left.servers, Refuse::by(&published), rng, out, err)?,
        Hears::Nothing => {}
    }
    Ok(Some(published))
}

/// Gives the servers in `left`, which are out of `network` already, the list that says it once more: one that was off missed it. Without such a list nobody has to
/// be told.
///
/// # Errors
///
/// The disk, the output. A server that cannot be told is a line.
pub fn tell_again(ssh: &dyn SshTransport, home: &Home, network: &str, left: &[&str], out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
    let left: Vec<&str> = left.iter().copied().filter(|server| home.record(server).is_ok()).collect();
    match saved(home, network)? {
        Saved::List(_) => tell(ssh, home, network, &left, Refuse::Yes, &mut azul_crypto::rng::OsRng, out, err),
        Saved::Nothing | Saved::Damaged(_) => Ok(()),
    }
}

/// Whether servers have the new list, which refuse a server that is out of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refuse {
    Yes,
    NobodyHasIt,
}

impl Refuse {
    fn by(published: &Published) -> Refuse {
        if published.given.is_empty() { Refuse::NobodyHasIt } else { Refuse::Yes }
    }
}

/// Gives the servers in `left` the list that was signed last, which names them no more. A line for each.
#[allow(clippy::too_many_arguments)]
fn tell(ssh: &dyn SshTransport, home: &Home, network: &str, left: &[&str], others: Refuse, rng: &mut dyn Rng, out: &mut dyn Write, err: &mut dyn Write) -> Result<(), Failure> {
    if left.is_empty() {
        return Ok(());
    }
    let mut say = |line: String| out.write_all(line.as_bytes()).map_err(|error| Failure::io("the output", &error));
    let text = std::fs::read_to_string(file(home, network)).map_err(|error| Failure::io(&file(home, network).display().to_string(), &error))?;
    for name in left {
        let mut lines = Vec::new();
        match crate::issue::deliver(ssh, home, name, &text, false, rng, &mut lines, err) {
            Ok(_) => say(format!("{name} knows that it is out\n"))?,
            Err(failure) => say(format!("{name} was not told that it is out ({}){}\n", failure.message, match others {
                Refuse::Yes => "; the others refuse it",
                Refuse::NobodyHasIt => "",
            }))?,
        }
    }
    Ok(())
}

/// Whether `server` goes by a list of `network` from before it was taken out: the list here says of the very key that the one on the server names that it is
/// out for ever. A server that another computer has put in again since has a new key.
///
/// # Errors
///
/// A file here that cannot be read, a server that does not answer.
pub fn is_behind(ssh: &dyn SshTransport, home: &Home, network: &str, server: &str) -> Result<bool, Failure> {
    let known = match mine(home, network)? {
        Mine::List(known) => known,
        Mine::Nothing | Mine::Damaged(_) => return Ok(false),
    };
    let owner = home.control_keys(false)?.keys.verify_keys();
    let theirs = match crate::fleet::read_list(ssh, home, server, network, &owner)? {
        Holding::List(theirs) => ServerList::of(theirs.list()).map_err(|why| Failure::config("list-damaged", why))?,
        Holding::NoList | Holding::OfAnotherKey | Holding::Damaged | Holding::Elsewhere(_) => return Ok(false),
    };
    // It is in a network that was founded again since: what was taken out of the one before says nothing about it.
    if theirs.origin != known.list().origin {
        return Ok(false);
    }
    Ok(theirs.members.iter().find(|member| member.name == server).is_some_and(|member| known.list().is_removed(&member.link)))
}

/// Whether something waits for a server of `network`: it is in the list, or not every server knows yet that it is out ([`will_leave`]).
///
/// # Errors
///
/// The disk, and (78) for a damaged list: it may name somebody.
pub fn who_waits(home: &Home, network: &str) -> Result<Vec<String>, Failure> {
    if let Saved::Damaged(why) = saved(home, network)? {
        return Err(Failure::config("list-damaged", why));
    }
    let mut all = members(home, network);
    all.extend(leaving(home, network)?);
    all.sort();
    all.dedup();
    Ok(all)
}

/// Takes away what this computer keeps of the list of `network`, for a network that is deleted. One of the same name is another network then.
///
/// # Errors
///
/// The disk.
pub fn forget(home: &Home, network: &str) -> Result<(), Failure> {
    for end in ["txt", "txt.left", "txt.damaged", "undelivered", "leaving"] {
        save_names(&lists(home).join(format!("{network}.{end}")), &[])?;
    }
    Ok(())
}
