//! A machine that was reached over ssh joins the network of this computer, in the ssh session that reached it.
//!
//! `azci install --ssh` and AzWorkspace put azci on a server and then call [`bring`]. No machine is dialed for it: a computer behind a router cannot be
//! reached from the server, so what the two say to each other goes through ssh, where azci there is started twice:
//!
//! ```text
//! here -> there   __join ask     the network (name, short id), this machine (id, where iroh dials it), 32 random bytes, a nonce
//! there -> here                  its public keys, a nonce of its own, SIGNATURE of the transcript of pair.rs with its own signing key
//! here            the owner key puts the machine into the list of members and signs the list
//! here -> there   __join take    the list, the public keys of the owner, the settings of the machines with their approvals, the known addresses
//! there -> here                  whether its listener runs, and on which port
//! ```
//!
//! A machine that was taken out before is asked a second time, with `__join renew`: it makes new keys, because its old ones never get in again.
//!
//! In place of the two screens that a person compares (`pair.rs`) stands ssh: every call is a connection of its own, and all of them go to one host key. In
//! AzWorkspace, and with `--host-key`, that is the key that the person confirmed; without `--host-key` it is the one that the first contact showed. The account
//! that azci has there opened with the key of the person. The random bytes stand where `pair.rs` has the value of its TLS connection: an answer to another
//! question does not verify.
//!
//! Joining approves nothing: the settings go along as the owner signed them before.

use std::{
    io::Read,
    net::{IpAddr, SocketAddr},
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

use azlin_mesh::Id;
use azul_crypto::{rng::OsRng, Rng};
use iroh::EndpointId;
use serde_json::{json, Value};

use crate::{
    job::Store,
    mesh::{firewall, listener},
    node::Node,
};

use super::{
    client,
    keys::{self, Gone, DOMAIN_JOIN},
    members::{self, clean_name, InFile, Member, Network, View},
    network,
    pair::{self, About, Asking},
    rights::{self, Offered},
    util::{hex, unhex32, Home},
};

/// The version of the texts.
const VERSION: u64 = 1;
/// The most that azci reads of one of them.
const MAX_TEXT: u64 = 8 << 20;
/// How long one call may take: the machine starts its listener in it.
const PATIENCE: Duration = Duration::from_secs(120);

/// Why azci on the machine gave no answer.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NoReach {
    /// The connection did not come up, or it broke.
    Lost(String),
    /// azci there ended with an error, and said this.
    Ended(String),
}

/// Runs azci on the machine with these words (plain letters, without blanks) and one line of text on its standard input: what it printed. Every call goes to the
/// same host key.
pub type Reach<'a> = &'a mut dyn FnMut(&[&str], &str) -> Result<String, NoReach>;

/// Whether the machine takes jobs.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Listens {
    /// On this UDP port.
    On(u16),
    /// Its service did not start, and why.
    Not(String),
}

/// A machine that is in the network now.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub struct Brought {
    /// Its name in the list.
    pub name: String,
    pub network: String,
    pub listens: Listens,
}

impl std::fmt::Display for Brought {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "joined {} as \"{}\"", self.network, self.name)?;
        match &self.listens {
            Listens::On(_) => Ok(()),
            Listens::Not(why) => write!(f, "; it takes no jobs yet: {why}"),
        }
    }
}

/// Why a machine is not in the network.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NotJoined {
    /// This computer is in no network.
    NoNetwork(String),
    /// Another machine holds the owner key of the network.
    NotOwner { keeper: String, network: String },
    /// The machine is in a network of this name already, and leaves it only when a person says so there.
    InAnother(String),
    Reach(NoReach),
    /// What the machine answered does not hold.
    Refused(String),
    /// The machine is in the list of the members, and it did not take the list: it takes no jobs until the next try.
    Listed(String),
    /// This computer could not do its part.
    Here(String),
}

impl std::fmt::Display for NotJoined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NotJoined::NoNetwork(why) => write!(f, "{why}; azci install --ssh then adds the machine to it"),
            NotJoined::NotOwner { keeper, network } => write!(f, "{keeper} accepts new machines into {network}: run azci install --ssh there"),
            NotJoined::InAnother(network) => write!(f, "it is in the network {network} already; azci leave on it takes it out"),
            NotJoined::Listed(why) => write!(f, "it is in the network and takes no jobs yet: {why}"),
            NotJoined::Reach(NoReach::Lost(why) | NoReach::Ended(why)) | NotJoined::Refused(why) | NotJoined::Here(why) => f.write_str(why),
        }
    }
}

fn here(why: impl std::fmt::Display) -> NotJoined {
    NotJoined::Here(why.to_string())
}

fn text_of<'a>(value: &'a Value, key: &str) -> Result<&'a str, String> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| format!("the text has no {key}"))
}

fn dial_of(value: &Value, key: &str) -> Result<EndpointId, String> {
    text_of(value, key)?.parse().map_err(|why| format!("{key}: {why}"))
}

fn id_of(value: &Value, key: &str) -> Result<Id, String> {
    Id::parse(text_of(value, key)?).ok_or_else(|| format!("{key} is no id of a machine"))
}

fn read(text: &str) -> Result<Value, String> {
    let value: Value = serde_json::from_str(text).map_err(|why| format!("that is no JSON: {why}"))?;
    if value["v"].as_u64() == Some(VERSION) { Ok(value) } else { Err("the text is of another version of azci".to_string()) }
}

/// What this machine asks of the other one.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Question {
    network: String,
    /// The short id of the network.
    id: String,
    member: Id,
    dial: EndpointId,
    bind: [u8; 32],
    nonce: [u8; 16],
    /// What the machine is to be called.
    name: String,
}

impl Question {
    fn new(view: &View, member: Id, dial: EndpointId, name: &str) -> Result<Question, String> {
        let mut bind = [0u8; 32];
        OsRng.fill(&mut bind).map_err(|_| "the system gave no randomness".to_string())?;
        Ok(Question { network: view.name.clone(), id: view.short_id(), member, dial, bind, nonce: pair::nonce()?, name: clean_name(name) })
    }

    fn text(&self) -> String {
        json!({
            "v": VERSION, "network": self.network, "id": self.id, "mid": self.member.to_string(), "md": self.dial.to_string(),
            "bind": hex(&self.bind), "nm": hex(&self.nonce), "name": self.name,
        })
        .to_string()
    }

    fn read(text: &str) -> Result<Question, String> {
        let value = read(text)?;
        Ok(Question {
            network: text_of(&value, "network")?.to_string(),
            id: text_of(&value, "id")?.to_string(),
            member: id_of(&value, "mid")?,
            dial: dial_of(&value, "md")?,
            bind: unhex32(text_of(&value, "bind")?)?,
            nonce: pair::unhex16(text_of(&value, "nm")?)?,
            name: clean_name(text_of(&value, "name")?),
        })
    }

    /// The machine that answered: it signed this question with the keys that it names. It is called what this computer calls it.
    fn answered_by(&self, asking: &Asking) -> Result<Member, String> {
        if asking.member_id != self.member || asking.member_dial != self.dial || asking.bind != self.bind || asking.nonce_m != self.nonce {
            return Err("the machine answered another question".to_string());
        }
        asking.verify()?;
        Ok(Member { name: self.name.clone(), ..asking.member() })
    }
}

/// `__join ask`: what this machine answers to the question.
fn answer(home: &Home, text: &str) -> Result<Value, String> {
    let question = Question::read(text)?;
    if let Some(have) = network::current(home)?.filter(|have| have.id() != question.id) {
        return Ok(json!({"v": VERSION, "in": have.name()}));
    }
    let me = keys::load_or_create(home)?;
    let mut asking = Asking {
        about: About::this_machine(&question.name),
        keys: me.verify.clone(),
        joiner_dial: me.dial(),
        member_id: question.member,
        member_dial: question.dial,
        bind: question.bind,
        nonce_j: pair::nonce()?,
        nonce_m: question.nonce,
        sig: Vec::new(),
    };
    asking.sig = keys::sign(&me, DOMAIN_JOIN, &asking.transcript().bytes())?;
    Ok(json!({"v": VERSION, "ask": asking.to_json()}))
}

/// `__join renew`: the owner took this machine out of the network and takes it back, over the ssh login. Its old keys stay shut out for good, so it makes
/// new ones and answers with them. A machine of another network, and one that holds an owner key, keep what they have.
fn renew(home: &Home, text: &str) -> Result<Value, String> {
    let question = Question::read(text)?;
    if let Some(have) = network::current(home)?.filter(|have| have.id() != question.id) {
        return Ok(json!({"v": VERSION, "in": have.name()}));
    }
    if home.owner_key_file().is_file() {
        return Err("this machine holds the owner key of a network and keeps its keys".to_string());
    }
    match keys::forget(home)? {
        // the old key is of no use to anybody: the list of the members names it as taken out
        Gone::All | Gone::EntryStays { .. } => {}
    }
    network::forget_rest(home)?;
    answer(home, text)
}

/// `__join take`: this machine takes the list that has it, and what the owner signed for the machines. `listen` starts its listener.
fn take(home: &Home, text: &str, listen: &mut dyn FnMut() -> Result<u16, String>) -> Result<Value, String> {
    let value = read(text)?;
    let (name, id, list) = (text_of(&value, "network")?, text_of(&value, "id")?, text_of(&value, "list")?);
    let owner = keys::verify_keys_of(text_of(&value, "owner")?)?;
    let (from, dial) = (id_of(&value, "mid")?, dial_of(&value, "md")?);
    let me = keys::load_or_create(home)?;
    let view = match network::current(home)? {
        Some(have) if have.id() != id => return Err(format!("this machine is in the network {} already", have.name())),
        // the owner of the network that is here signs what is newer
        Some(_) => Network::open(home)?.ok_or("the network of this machine is gone")?.offer(list)?.view,
        None => {
            let first = members::read_first(name, &owner, list)?;
            if first.short_id() != id {
                return Err(format!("the list is of the network {} (id {}), not of id {id}", first.name, first.short_id()));
            }
            pair::check_joined(&first, &me, &from, dial)?;
            members::accept_first(home, name, &owner, list)?.1
        }
    };
    if !value["settings"].is_null() {
        let keeper = view.founder().map_or("the owner", |member| member.name.as_str());
        match rights::offer(home, &value["settings"], keeper).map_err(|why| why.to_string())? {
            Offered::Taken(_) | Offered::Held(_) => {}
        }
    }
    client::take_hints(home, &view, &me.id(), &value["hints"]);
    Ok(match listen() {
        Ok(port) => json!({"v": VERSION, "port": port}),
        Err(why) => json!({"v": VERSION, "port": null, "why": why}),
    })
}

/// `azci __join ask`, `azci __join renew` and `azci __join take`: the text is on standard input, the answer is one JSON document.
pub fn command(store: &Store, args: &[String]) -> Result<u8, String> {
    let mut text = String::new();
    std::io::stdin().take(MAX_TEXT).read_to_string(&mut text).map_err(|why| format!("standard input: {why}"))?;
    let home = Home::open()?;
    let said = match args {
        [word] if word == "ask" => answer(&home, &text)?,
        [word] if word == "renew" => renew(&home, &text)?,
        // nobody is there to be asked about the firewall
        [word] if word == "take" => take(&home, &text, &mut || listener::install_here(store, firewall::Mode::No).map(|(done, _, _)| done.port))?,
        _ => return Err("usage: azci __join ask|renew|take".to_string()),
    };
    crate::say_json(&said);
    Ok(0)
}

/// This computer in its network, with the key that signs the list.
struct Owned {
    network: Network,
    view: View,
    owner: keys::Owner,
}

fn owned(home: &Home) -> Result<Owned, NotJoined> {
    let Some((network, view)) = members::load(home).map_err(here)? else { return Err(NotJoined::NoNetwork(client::no_network(home))) };
    match keys::load_owner(home).map_err(here)? {
        Some(owner) => Ok(Owned { network, view, owner }),
        None => Err(NotJoined::NotOwner { keeper: view.founder().map_or_else(|| "another machine".to_string(), |member| member.name.clone()), network: view.name }),
    }
}

/// What the machine answers to `question`, asked with `word`: who it is, when the answer holds.
fn asked(question: &Question, word: &str, reach: &mut dyn FnMut(&[&str], &str) -> Result<String, NoReach>) -> Result<Member, NotJoined> {
    let said = read(&reach(&["__join", word], &question.text()).map_err(NotJoined::Reach)?).map_err(NotJoined::Refused)?;
    if let Some(other) = said["in"].as_str() {
        return Err(NotJoined::InAnother(crate::terminal::plain(other).chars().take(64).collect()));
    }
    Asking::from_json(&said["ask"]).and_then(|asking| question.answered_by(&asking)).map_err(NotJoined::Refused)
}

/// The machine that `reach` reaches joins the network of this computer under `name`. `at`: its address for the others. One that is in this network already
/// gets the newest list and settings.
pub fn bring(home: &Home, name: &str, at: Option<IpAddr>, reach: Reach<'_>) -> Result<Brought, NotJoined> {
    let Owned { network, view, owner } = owned(home)?;
    let me = keys::load_or_create(home).map_err(here)?;
    let question = Question::new(&view, me.id(), me.dial(), name).map_err(here)?;
    let mut member = asked(&question, "ask", reach)?;
    if network.is_removed(&member.id).map_err(here)? {
        // it was taken out and is added again: with new keys, to a question of its own
        let question = Question::new(&view, me.id(), me.dial(), name).map_err(here)?;
        member = asked(&question, "renew", reach)?;
    }
    let is_in = view.find(&member.id).is_some_and(|have| have.dial == member.dial);
    let (member, view) = if is_in { (view.find(&member.id).cloned().unwrap_or(member), view) } else { network.add(&owner, &member).map_err(here)? };
    // a list that is on no disk here would be forgotten, and the machine with it
    if let InFile::No(why) = &view.in_file {
        return Err(here(format!("the list of the members cannot be kept: {why}")));
    }
    give(home, &network, &view, &me, &member, at, reach)
}

/// Hands the newest list and settings to the member `name`, for example after an approval.
pub fn hand(home: &Home, name: &str, at: Option<IpAddr>, reach: Reach<'_>) -> Result<Brought, NotJoined> {
    let Owned { network, view, .. } = owned(home)?;
    let me = keys::load_or_create(home).map_err(here)?;
    let member = view.named(&clean_name(name)).cloned().ok_or_else(|| here(format!("no machine {name:?} in {}", view.name)))?;
    give(home, &network, &view, &me, &member, at, reach)
}

fn give(home: &Home, network: &Network, view: &View, me: &keys::Identity, member: &Member, at: Option<IpAddr>, reach: Reach<'_>) -> Result<Brought, NotJoined> {
    let text = json!({
        "v": VERSION, "network": view.name, "id": view.short_id(), "owner": hex(&view.owner.to_bytes()), "list": network.text().ok_or_else(|| here("the list of the members is gone"))?,
        "settings": rights::envelope(home), "hints": client::hints_json(home, view, &me.id()), "mid": me.id_text(), "md": me.dial().to_string(),
    });
    let said = reach(&["__join", "take"], &text.to_string()).map_err(|(NoReach::Lost(why) | NoReach::Ended(why))| NotJoined::Listed(why))?;
    let said = read(&said).map_err(NotJoined::Listed)?;
    let port = said["port"].as_u64().and_then(|port| u16::try_from(port).ok()).filter(|port| *port != 0);
    if let (Some(ip), Some(port)) = (at, port) {
        client::remember(home, &member.id_text(), &[SocketAddr::new(ip, port)]).map_err(here)?;
    }
    let listens = port.map_or_else(|| Listens::Not(crate::terminal::plain(said["why"].as_str().unwrap_or("its listener does not run")).chars().take(300).collect()), Listens::On);
    Ok(Brought { name: member.name.clone(), network: view.name.clone(), listens })
}

/// [`bring`] with the ssh of this computer: `azci install --ssh`.
pub fn bring_node(node: &Node) -> Result<Brought, NotJoined> {
    node.check_cli_key().map_err(here)?;
    let home = Home::open().map_err(here)?;
    let host = node.login.split_once('@').map_or(node.login.as_str(), |(_, host)| host);
    let at = address_of(host, node.port);
    bring(&home, &node.name, at, &mut |words, text| {
        let lost = |why: std::io::Error| NoReach::Lost(format!("ssh: {why}"));
        let words: Vec<String> = words.iter().map(|word| (*word).to_string()).collect();
        let (status, out, err) = talk(&mut node.azci(&words), text, PATIENCE).map_err(lost)?;
        match status.code() {
            Some(0) => Ok(out),
            // the code of ssh itself
            Some(255) | None => Err(NoReach::Lost(first_line(&err))),
            Some(_) => Err(NoReach::Ended(first_line(&err))),
        }
    })
}

/// Runs `command` with `text` on its standard input: how it ended, what it printed and what it said on stderr. One that takes longer than `patience` is
/// ended, and no more than [`MAX_TEXT`] of either is kept.
fn talk(command: &mut Command, text: &str, patience: Duration) -> std::io::Result<(ExitStatus, String, String)> {
    use std::io::Write;
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    fn kept(from: Option<impl Read>) -> String {
        let mut bytes = Vec::new();
        // drop: a pipe that breaks ends the text
        let _ = from.map(|from| from.take(MAX_TEXT).read_to_end(&mut bytes));
        String::from_utf8_lossy(&bytes).into_owned()
    }
    std::thread::scope(|scope| {
        scope.spawn(move || {
            if let Some(mut stdin) = stdin {
                // drop: a machine that hung up says why in its output
                let _ = stdin.write_all(text.as_bytes());
            }
        });
        let (out, err) = (scope.spawn(move || kept(stdout)), scope.spawn(move || kept(stderr)));
        let end = Instant::now() + patience;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
                late => {
                    // drop: it ended a moment ago then
                    let _ = child.kill();
                    let status = child.wait();
                    break late.and(status);
                }
            }
        };
        Ok((status?, out.join().unwrap_or_default(), err.join().unwrap_or_default()))
    })
}

/// The address of `host` for the other machines: the first one that it has.
pub fn address_of(host: &str, port: u16) -> Option<IpAddr> {
    use std::net::ToSocketAddrs;
    (host.trim_matches(['[', ']']), port).to_socket_addrs().ok()?.next().map(|found| found.ip())
}

/// The first line of what azci or ssh said, for a person.
pub fn first_line(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("it failed");
    crate::terminal::plain(line).chars().take(300).collect()
}

#[cfg(test)]
#[path = "over_ssh_test.rs"]
mod tests;
