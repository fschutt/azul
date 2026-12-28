//! This machine's side of the mesh: asking to join, asking whether a member is there, handing lists over, sending a job.
//!
//! A job goes out as a signed envelope. The serving machine pulls the files it lacks over the same link, so this side
//! gives the hashes of THIS job and no others (the files of the tree, the list of them, the tools). The log comes back
//! while the job runs, the exit code is the job's, and with an output folder the files the job wrote come back by hash.
//!
//! A question that left whole and got no answer may have been done: [`SubmitError::begun`] is never [`Begun::No`] then, and nobody starts such a job a
//! second time by himself.

use crate::fsio::{read_capped, write_private};
use std::{
    collections::{BTreeMap, HashMap},
    fmt, fs,
    io::Write,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azlin_mesh::{
    answer::{Answer, Answers, Net, Reason, Sent},
    kept::{NotCompared, Theirs, MOST_ANSWER},
    list::News,
    open,
    peer::Failed,
    record::Reply,
    Id, Me, Member as Membership,
};
use azul_crypto::sig::VerifyKeys;
use iroh::{endpoint::Connection, Endpoint, EndpointId};
use n0_future::StreamExt;
use serde_json::{json, Value};

use crate::{job::Spec, refusal::Refusal};

use super::{
    blobs::{self, BlobStore, Giving, Manifest},
    endpoint::{self, Lan},
    keys::Identity,
    limits::*,
    link::{unpacked, Heard, Link, NoAnswer, Row, Talk, Why},
    members::{self, clean_name, Member, Network, Role, View},
    network::{name_lost, Unnamed},
    pair::{self, Joined},
    release,
    rights::{self, Offered},
    seal, signed, stranger,
    talk::{Ask, Begun, JobStatus, ListNews, Outputs, Said},
    util::{s, Home},
};

/// How long a machine has for the answer to a short question.
const ANSWER_TIME: Duration = Duration::from_secs(10);
/// How long a job waits for the machine with the owner key, before it goes out and before its result counts.
const KEEPER_TIME: Duration = Duration::from_secs(4);

// ---------------------------------------------------------------------------------------------------------------
// where the members were seen

/// Machines whose addresses are kept.
const MAX_HINT_IDS: usize = 64;
/// Addresses kept for one machine.
const MAX_HINT_ADDRS: usize = 8;

/// Where a machine can be dialed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Places {
    /// It proved itself to this machine from there, the last one first.
    seen: Vec<SocketAddr>,
    /// Somebody said so: another member, the local network, a person. They are dialed after the others, and nobody who comes from there counts as this machine.
    told: Vec<SocketAddr>,
}

impl Places {
    fn all(self) -> Vec<SocketAddr> {
        self.seen.into_iter().chain(self.told).take(MAX_HINT_ADDRS).collect()
    }

    fn read(value: &Value) -> Places {
        let list = |key: &str| value.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter_map(|text| text.parse().ok()).take(MAX_HINT_ADDRS).collect();
        Places { seen: list("seen"), told: list("told") }
    }

    fn json(&self) -> Value {
        let list = |addrs: &[SocketAddr]| addrs.iter().map(SocketAddr::to_string).collect::<Vec<_>>();
        json!({"seen": list(&self.seen), "told": list(&self.told)})
    }
}

fn read_places(home: &Home) -> BTreeMap<String, Places> {
    let Ok(bytes) = read_capped(&home.hints_file(), 256 << 10) else { return BTreeMap::new() };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else { return BTreeMap::new() };
    map.into_iter().take(MAX_HINT_IDS).map(|(id, places)| (id, Places::read(&places))).collect()
}

/// The addresses a member was last seen at (it is found again on the local network when they are old), and behind them the ones that somebody told.
pub fn hints_of(home: &Home, id: &str) -> Vec<SocketAddr> {
    read_places(home).remove(id).unwrap_or_default().all()
}

fn write_places(home: &Home, all: BTreeMap<String, Places>) -> Result<(), String> {
    let map: serde_json::Map<String, Value> = all.into_iter().filter(|(_, places)| *places != Places::default()).take(MAX_HINT_IDS).map(|(id, places)| (id, places.json())).collect();
    let bytes = serde_json::to_vec_pretty(&Value::Object(map)).map_err(s)?;
    home.ensure()?;
    write_private(&home.hints_file(), &bytes)
}

/// Whether an address is one that a machine can be dialed at.
fn dialable(addr: &SocketAddr) -> bool {
    addr.port() != 0 && !addr.ip().is_unspecified() && !addr.ip().is_multicast()
}

/// Keeps the addresses at which a person or the local network says that a member is, and forgets the ones from before.
pub fn remember(home: &Home, id: &str, addrs: &[SocketAddr]) -> Result<(), String> {
    let mut all = read_places(home);
    all.insert(id.to_string(), Places { seen: Vec::new(), told: addrs.iter().copied().filter(dialable).take(MAX_HINT_ADDRS).collect() });
    write_places(home, all)
}

/// Puts the address from which a member just proved itself to this machine in front of the addresses kept for it.
pub fn note_seen(home: &Home, id: &str, addr: SocketAddr) -> Result<(), String> {
    if !dialable(&addr) {
        return Ok(());
    }
    let mut all = read_places(home);
    let places = all.entry(id.to_string()).or_default();
    if places.seen.first() == Some(&addr) {
        return Ok(());
    }
    places.seen.retain(|kept| *kept != addr);
    places.told.retain(|kept| *kept != addr);
    places.seen.insert(0, addr);
    places.seen.truncate(MAX_HINT_ADDRS);
    write_places(home, all)
}

/// The addresses this machine holds for the other members, as JSON for a message to a member (`{id: [address]}`).
pub fn hints_json(home: &Home, view: &View, me: &Id) -> Value {
    let mut all = read_places(home);
    let map: serde_json::Map<String, Value> = view
        .others(me)
        .map(Member::id_text)
        .filter_map(|id| all.remove(&id).map(Places::all).filter(|addrs| !addrs.is_empty()).map(|addrs| (id, json!(addrs.iter().map(SocketAddr::to_string).collect::<Vec<_>>()))))
        .collect();
    Value::Object(map)
}

/// The machines that proved themselves to this one from `ip`. It says nothing about who is there now: the listener keeps some places for connections from such an
/// address. What other members told does not count, else each of them could keep these places full from somewhere else.
pub fn seen_at(home: &Home, ip: IpAddr) -> Vec<Id> {
    read_places(home).iter().filter(|(_, places)| places.seen.iter().any(|have| have.ip().to_canonical() == ip.to_canonical())).filter_map(|(id, _)| Id::parse(id)).collect()
}

/// Adds the addresses a member told for the other members behind the ones this machine holds (the ones it saw itself
/// stay in front). The addresses only say where to dial: who answers there is checked at the link.
pub fn take_hints(home: &Home, view: &View, me: &Id, given: &Value) {
    let Some(given) = given.as_object() else { return };
    let mut all = read_places(home);
    let mut changed = false;
    for id in view.others(me).map(Member::id_text) {
        let Some(items) = given.get(&id).and_then(Value::as_array) else { continue };
        let have = all.entry(id).or_default();
        for addr in items.iter().filter_map(Value::as_str).filter_map(|t| t.parse::<SocketAddr>().ok()).filter(dialable).take(MAX_HINT_ADDRS) {
            if have.seen.len() + have.told.len() < MAX_HINT_ADDRS && !have.seen.contains(&addr) && !have.told.contains(&addr) {
                have.told.push(addr);
                changed = true;
            }
        }
    }
    if changed {
        // drop: an address that is not kept is found on the local network again
        let _ = write_places(home, all);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the other members

/// A member of this machine's mesh, other than this machine.
#[derive(Clone, Debug)]
pub struct Target {
    pub name: String,
    /// The id as text, as the signed messages name it.
    pub id: String,
    pub member: Id,
    pub role: Role,
    /// Where iroh dials it; `None` when the list does not say.
    pub dial: Option<EndpointId>,
    pub hints: Vec<SocketAddr>,
}

impl Target {
    pub fn of(home: &Home, member: &Member) -> Target {
        let id = member.id_text();
        Target { name: member.name.clone(), member: member.id, role: member.role, dial: member.dial, hints: hints_of(home, &id), id }
    }
}

/// What a machine without a network says.
pub static NO_NETWORK: &str = "this machine is in no network: `azci network create NAME` on the first machine makes one, `azci join NAME` on the others";

/// The members of this machine's network, or the sentence that says it has none.
pub fn my_view(home: &Home) -> Result<View, String> {
    members::load(home)?.map(|(_, view)| view).ok_or_else(|| no_network(home))
}

/// What a machine says that has no file with the name of its network: it is in none, or it lost that file.
pub fn no_network(home: &Home) -> String {
    match Unnamed::of(home) {
        Ok(Unnamed::Nothing) => NO_NETWORK.to_string(),
        Ok(Unnamed::Rest) => name_lost(home),
        Err(why) => why,
    }
}

/// The other members, by name.
pub fn targets(home: &Home, me: &Id) -> Result<Vec<Target>, String> {
    let mut all: Vec<Target> = my_view(home)?.others(me).map(|member| Target::of(home, member)).collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(all)
}

/// Why there is no machine to send a job to.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoTarget {
    /// The list of the members cannot be read now. It says nothing about the machine.
    NotRead(String),
    /// This machine is in no network.
    NoNetwork,
    /// The list has no machine of this name or id.
    NotInList(String),
    /// Nobody else is in the network.
    Alone,
    /// The names of the machines: the person has to say which.
    Several(Vec<String>),
}

impl fmt::Display for NoTarget {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoTarget::NotRead(why) => out.write_str(why),
            NoTarget::NoNetwork => out.write_str(NO_NETWORK),
            NoTarget::NotInList(name) => write!(out, "no member called {name:?}: `azci list` lists them"),
            NoTarget::Alone => out.write_str("this machine is the only member of its mesh: `azci join` on another machine adds one"),
            NoTarget::Several(names) => write!(out, "more than one member ({}): say which with --node NAME", names.join(", ")),
        }
    }
}

/// The member called `name`, or the only other member when `name` is `None`.
pub fn target_named(home: &Home, me: &Id, name: Option<&str>) -> Result<Target, NoTarget> {
    let (_, view) = match (members::load(home).map_err(NoTarget::NotRead)?, Unnamed::of(home).map_err(NoTarget::NotRead)?) {
        (Some(found), Unnamed::Nothing | Unnamed::Rest) => found,
        (None, Unnamed::Nothing) => return Err(NoTarget::NoNetwork),
        (None, Unnamed::Rest) => return Err(NoTarget::NotRead(name_lost(home))),
    };
    let mut others = view.others(me);
    let member = match name {
        Some(name) => others.find(|member| member.is(name)).ok_or_else(|| NoTarget::NotInList(name.to_string()))?,
        None => match (others.next(), others.next()) {
            (None, _) => return Err(NoTarget::Alone),
            (Some(only), None) => only,
            (Some(_), Some(_)) => return Err(NoTarget::Several(view.others(me).map(|member| member.name.clone()).collect())),
        },
    };
    Ok(Target::of(home, member))
}

/// This machine's name for the list: the host name.
pub fn hostname() -> String {
    for var in ["HOSTNAME", "HOST", "COMPUTERNAME"] {
        if let Ok(name) = std::env::var(var) {
            if !name.trim().is_empty() {
                return clean_name(name.trim());
            }
        }
    }
    match crate::system::host_name() {
        Some(name) => clean_name(&name),
        None => "machine".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// joining

/// How long a question to the person may take before the machine is dialed anew; well under `STRANGER_IDLE_S`.
const AGAIN_AFTER: Duration = Duration::from_secs(5);

/// Where to find a member without the local network's search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Direct {
    pub id: EndpointId,
    pub addr: SocketAddr,
}

/// Which network a machine asks to join.
#[derive(Clone, Copy, Debug, Default)]
pub struct JoinWant<'a> {
    /// The name of the network, in lower case; `None` takes the first serving machine.
    pub network: Option<&'a str>,
    /// The short id that the person typed.
    pub id: Option<&'a str>,
    /// The UDP port this machine serves on: the members dial it there.
    pub listen: Option<u16>,
}

impl JoinWant<'_> {
    fn matches(&self, name: &str, id: &str) -> bool {
        match self.network {
            None => true,
            Some(want) => want == name && self.id.is_none_or(|typed| typed == id),
        }
    }
}

/// A network as the machine that serves it tells about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Announced {
    pub name: String,
    /// The short id.
    pub id: String,
    pub members: usize,
    /// The name of the machine that answered.
    pub machine: String,
    /// Where iroh reached the machine that answered.
    pub device: String,
}

impl Announced {
    /// The block that shows the person which network a request goes to: `Joining home (id a1b2c3) through device 9c8a62b5...`.
    pub fn joining_line(&self) -> String {
        let device: String = self.device.chars().take(8).collect();
        format!("Joining {} (id {}) through device {device}...", self.name, self.id)
    }

    fn of(net: stranger::Net, members: usize, machine: &str, device: String) -> Result<Announced, String> {
        if super::names::check(&net.name).as_deref() != Ok(net.name.as_str()) || net.id.len() > 64 || !net.id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("the machine told a name or an id of its network that is none".to_string());
        }
        Ok(Announced { name: net.name, id: net.id, members, machine: machine.chars().take(MAX_ABOUT * 2).collect(), device })
    }
}

/// Asks a serving machine which network it is in.
pub async fn ask_about(conn: &Connection) -> Result<Announced, String> {
    let asking = async {
        let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
        stranger::send(&mut send, &stranger::Asks::About).await?;
        // drop: a stream that is closed already shows at the next read
        let _ = send.finish();
        stranger::receive(&mut recv, stranger::MOST_ANSWERED).await
    };
    match tokio::time::timeout(ANSWER_TIME, asking).await {
        Ok(Ok(stranger::Tells::About { net, members, machine, id: _ })) => Announced::of(net, members, &machine, conn.remote_id().to_string()),
        Ok(Ok(stranger::Tells::Refused { why })) => Err(why),
        Ok(Ok(stranger::Tells::Nonce { .. } | stranger::Tells::Accepted { .. } | stranger::Tells::NotKnown)) => Err("an answer that is not about a network".to_string()),
        Ok(Err(why)) => Err(why),
        Err(_) => Err("no answer within 10 seconds".to_string()),
    }
}

/// The networks of a list of announcements, once each: `home (id a1b2c3), lab (id d4e5f6)`.
fn networks_line(all: &[(String, String)]) -> String {
    let mut seen: Vec<&(String, String)> = Vec::new();
    for one in all {
        if !seen.contains(&one) && !one.0.is_empty() {
            seen.push(one);
        }
    }
    seen.iter().map(|(name, id)| format!("{name} (id {id})")).collect::<Vec<_>>().join(", ")
}

/// One serving machine found on the local network: its id, its addresses, the name and the short id of its network.
type Found = (EndpointId, Vec<SocketAddr>, String, String);

/// Listens on the local network for serving machines. The machines of the wanted network come first, with every other network
/// that was announced.
async fn search_lan(bound: &endpoint::Bound, want: &JoinWant<'_>, say: &mut (dyn FnMut(&str) + Send)) -> Result<(Vec<Found>, Vec<(String, String)>), String> {
    let Some(mdns) = &bound.mdns else {
        return Err(bound.lan_note.clone().unwrap_or_else(|| "the search of the local network is off".to_string()));
    };
    let mut events = mdns.subscribe().await;
    say("looking for a serving machine on the local network ...");
    let deadline = tokio::time::Instant::now() + FIND_BOX;
    let mut settle: Option<tokio::time::Instant> = None;
    let (mut found, mut others, mut seen): (Vec<Found>, Vec<(String, String)>, Vec<EndpointId>) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        let until = settle.map_or(deadline, |at| at.min(deadline));
        match tokio::time::timeout_at(until, events.next()).await {
            Ok(Some(iroh_mdns_address_lookup::DiscoveryEvent::Discovered { endpoint_info, .. })) => {
                let tag = endpoint_info.data.user_data().and_then(|u| endpoint::parse_tag(AsRef::<str>::as_ref(u)));
                let Some((name, id)) = tag else { continue };
                if seen.contains(&endpoint_info.endpoint_id) {
                    continue;
                }
                seen.push(endpoint_info.endpoint_id);
                if want.matches(&name, &id) {
                    let addrs: Vec<SocketAddr> = endpoint_info.data.ip_addrs().copied().take(MAX_HINT_ADDRS).collect();
                    found.push((endpoint_info.endpoint_id, addrs, name, id));
                    // the machines of the same network that answer a moment later come with it
                    settle.get_or_insert(tokio::time::Instant::now() + std::time::Duration::from_millis(1500));
                } else {
                    others.push((name, id));
                }
            }
            Ok(Some(_)) => {}
            Ok(None) | Err(_) => break,
        }
    }
    Ok((found, others))
}

/// A list that was accepted for this machine: checked, and not kept yet.
#[derive(Debug)]
pub struct Accepted {
    pub view: View,
    /// The list as signed.
    pub list: String,
}

impl Accepted {
    /// Makes this network the one of this machine.
    pub fn keep(&self, home: &Home) -> Result<View, String> {
        members::accept_first(home, &self.view.name, &self.view.owner, &self.list).map(|(_, view)| view)
    }
}

/// Asks the network that `want` names, on the machines of the local network or on the machine `direct` names, to let this
/// machine join, and waits for a person to accept (or refuse) on one of them. `confirm` is told which network the machine
/// serves before anything is asked of the machine: it shows the person the block and returns an error for a "no". `say` tells
/// the person what is going on. The list that comes back is checked; it is NOT kept (the caller does that, after it has left
/// the network of this machine, if there is one).
#[allow(clippy::too_many_arguments)]
pub async fn join_with(
    home: &Home,
    identity: &Identity,
    want: &JoinWant<'_>,
    name: Option<&str>,
    direct: Option<Direct>,
    relay: Option<&str>,
    wait: Duration,
    confirm: &mut (dyn FnMut(&Announced) -> Result<(), String> + Send),
    say: &mut (dyn FnMut(&str) + Send),
) -> Result<Accepted, String> {
    let bound = endpoint::bind(identity, relay, if direct.is_some() { Lan::Off } else { Lan::Look }).await?;
    let my_name = name.map_or_else(hostname, clean_name);
    let named = direct.is_some();
    let mut last = "no machine answered".to_string();
    let mut candidates: Vec<(EndpointId, Vec<SocketAddr>)> = Vec::new();
    let mut failure: Option<String> = None;
    if let Some(direct) = direct {
        candidates.push((direct.id, vec![direct.addr]));
    } else {
        match search_lan(&bound, want, say).await {
            Err(why) => failure = Some(why),
            Ok((found, others)) => {
                let wanted = want.network.unwrap_or("a network");
                let mut ids: Vec<(String, String)> = found.iter().map(|f| (f.2.clone(), f.3.clone())).collect();
                ids.sort();
                ids.dedup();
                if found.is_empty() {
                    failure = Some(if others.is_empty() {
                        format!("no machine of {wanted} was found on the local network; name one with --at ID@IP:PORT or --ssh USER@HOST")
                    } else {
                        format!("no machine announces {wanted} on the local network; the local network announces: {}", networks_line(&others))
                    });
                } else if ids.len() > 1 {
                    failure = Some(format!("{} networks are called {wanted} on the local network: {}; name one with --id SHORT", ids.len(), networks_line(&ids)));
                } else {
                    candidates = found.into_iter().map(|(id, addrs, ..)| (id, addrs)).collect();
                }
            }
        }
    }
    let result = if let Some(why) = failure {
        Err(why)
    } else {
        join_candidates(home, identity, want, &my_name, named, candidates, wait, confirm, say, &bound, &mut last).await
    };
    bound.endpoint.close().await;
    result
}

#[allow(clippy::too_many_arguments)]
async fn join_candidates(
    home: &Home,
    identity: &Identity,
    want: &JoinWant<'_>,
    my_name: &str,
    named: bool,
    candidates: Vec<(EndpointId, Vec<SocketAddr>)>,
    wait: Duration,
    confirm: &mut (dyn FnMut(&Announced) -> Result<(), String> + Send),
    say: &mut (dyn FnMut(&str) + Send),
    bound: &endpoint::Bound,
    last: &mut String,
) -> Result<Accepted, String> {
    for (id, addrs) in candidates.into_iter().take(MAX_CANDIDATES) {
        say(&format!("found a serving machine ({}), asking it ...", id.fmt_short()));
        let conn = match endpoint::connect(&bound.endpoint, id, &addrs, stranger::ALPN).await {
            Ok(conn) => conn,
            Err(why) => {
                *last = why;
                continue;
            }
        };
        let about = match ask_about(&conn).await {
            Ok(about) => about,
            Err(why) => {
                *last = why;
                conn.close(0u32.into(), b"about");
                continue;
            }
        };
        if !want.matches(&about.name, &about.id) {
            conn.close(0u32.into(), b"other network");
            let wanted = match (want.network, want.id) {
                (Some(name), Some(id)) => format!("{name} (id {id})"),
                (Some(name), None) => name.to_string(),
                _ => "the network you named".to_string(),
            };
            let why = format!("that machine is in {} (id {}), not in {wanted}", about.name, about.id);
            if named {
                return Err(why);
            }
            *last = why;
            continue;
        }
        let asked = std::time::Instant::now();
        if let Err(why) = confirm(&about) {
            conn.close(0u32.into(), b"not confirmed");
            return Err(why);
        }
        // a person takes a while to type the id, and the other side hangs up on a stranger who says nothing
        let conn = if asked.elapsed() < AGAIN_AFTER {
            conn
        } else {
            conn.close(0u32.into(), b"again");
            match endpoint::connect(&bound.endpoint, id, &addrs, stranger::ALPN).await {
                Ok(conn) => conn,
                Err(why) => {
                    *last = why;
                    continue;
                }
            }
        };
        let mut shown = false;
        let mut show = |member: &str, code: &str, fp: &str| {
            shown = true;
            say(&format!("asking \"{member}\" to let this machine (\"{my_name}\") join {}.", about.name));
            say(&format!("  code:         {code}"));
            say(&format!("  fingerprint:  {fp}"));
            say(&format!("Compare the code and the fingerprint with what \"{member}\" shows, then accept there with that code (`azci node accept {my_name} CODE`). The request stays open for {} minutes.", wait.as_secs() / 60));
        };
        let answer = pair::joiner_side(&conn, identity, my_name, Some(stranger::Net { name: about.name.clone(), id: about.id.clone() }), want.listen, wait, &mut show).await;
        conn.close(0u32.into(), b"joined");
        match answer {
            Ok(Joined { list, owner, hints, member }) => {
                let view = members::read_first(&about.name, &owner, &list)?;
                // the person confirmed this id: whoever gives other keys for the owner gives another id
                if view.short_id() != about.id {
                    return Err(format!("the list that came back is of {} (id {}), not of {} (id {}) that the machine told", view.name, view.short_id(), about.name, about.id));
                }
                pair::check_joined(&view, identity, &member, id)?;
                // drop: an address that is not kept is found on the local network again
                let _ = remember(home, &member.to_string(), &addrs);
                take_hints(home, &view, &identity.id(), &hints);
                return Ok(Accepted { view, list });
            }
            Err(why) => {
                // once the person has seen the request, a "no" or a time-out is the answer, not a reason to try another machine
                if shown {
                    return Err(why);
                }
                *last = why;
            }
        }
    }
    Err(last.clone())
}

/// Asks the machines of the local network to let this machine join: the first network that answers, kept at once. A machine
/// that is in a network already is refused.
#[cfg(test)]
pub async fn join(
    home: &Home,
    identity: &Identity,
    name: Option<&str>,
    direct: Option<Direct>,
    relay: Option<&str>,
    wait: Duration,
    say: &mut (dyn FnMut(&str) + Send),
) -> Result<View, String> {
    if let Some((_, current)) = members::load(home)? {
        return Err(format!("this machine is in the network {} already (version {}); `azci leave` first if you want another", current.name, current.serial));
    }
    join_with(home, identity, &JoinWant::default(), name, direct, relay, wait, &mut |_| Ok(()), say).await?.keep(home)
}

// ---------------------------------------------------------------------------------------------------------------
// asking

/// Everything a program needs to talk to the members of its network. A clone talks for the same machine.
#[derive(Clone)]
pub struct Caller {
    pub endpoint: Endpoint,
    pub home: Home,
    pub network: Arc<Network>,
    me: Arc<Me>,
    keys: String,
}

/// What came of asking the machine with the owner key for its list.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Keeper {
    /// It is this machine or the one that the question is about: nobody else has a newer list for sure.
    NobodyElse,
    /// It answered, and this machine knows what it knows.
    Asked,
    /// It did not answer: the list of this machine holds, in this version.
    Silent { name: String, version: u64, why: String },
    /// This machine cannot read its own list, so it sends nothing to anybody.
    NoList(String),
}

impl Keeper {
    /// What a person has to know about the machine `node` that got a job: empty when the newest list has it.
    pub fn note(&self, node: &str) -> String {
        match self {
            Keeper::NobodyElse | Keeper::Asked => String::new(),
            Keeper::Silent { name, version, why } => {
                format!("{name}, which holds the owner key, did not say whether {node} is still in the network ({why}): the list of this machine has it, version {version}")
            }
            Keeper::NoList(why) => why.clone(),
        }
    }
}

/// How a machine that leaves got out of the list of the machine with the owner key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum Out {
    /// That machine took it out now.
    Now,
    /// It was out already.
    Before,
}

/// How a member is.
#[derive(Clone, Debug)]
pub struct Pong {
    /// Its public keys: their digest is the id that the list has for it.
    pub keys: VerifyKeys,
    pub about: Value,
}

impl Caller {
    /// For a command: the network of `home`.
    pub fn new(endpoint: &Endpoint, home: &Home, identity: &Identity) -> Result<Caller, String> {
        let network = Arc::new(Network::open(home)?.ok_or_else(|| no_network(home))?);
        let me = Arc::new(identity.me(&network)?);
        Ok(Caller::of(endpoint, home, identity, network, me))
    }

    /// For a serving machine, whose links to both directions ask the same list.
    pub fn of(endpoint: &Endpoint, home: &Home, identity: &Identity, network: Arc<Network>, me: Arc<Me>) -> Caller {
        Caller { endpoint: endpoint.clone(), home: home.clone(), network, me, keys: identity.keys_hex() }
    }

    /// Calls a member.
    pub async fn call(&self, target: &Target) -> Result<Link, NoAnswer> {
        let Some(dial) = target.dial else {
            return Err(NoAnswer::never(Why::NoAddress, format!("the list of the members does not say where {} is dialed", target.name)));
        };
        Link::call(&self.endpoint, &self.me, &self.network.name, &target.member, dial, &target.hints).await
    }

    /// Asks a member how it is: its cores, disk, jobs running, the number of its list. Its public keys are kept for the signatures of its other messages.
    pub async fn ping(&self, link: &Link) -> Result<Pong, String> {
        let (said, _) = link.ask(&Ask::Ping { keys: self.keys.clone() }, &[], 0, ANSWER_TIME).await?;
        match said {
            Said::Pong { keys, about } => Ok(Pong { keys: members::learn(&self.home, &self.network.now()?, link.peer(), &keys)?, about }),
            other => Err(other.instead_of("how it is")),
        }
    }

    /// After a ping: the two machines bring each other's list of members, addresses and settings up to date. A line to say when something moved, or was
    /// refused.
    pub async fn sync(&self, link: &Link, pong: &Pong) -> Option<String> {
        let moved = self.sync_members(link, pong).await;
        if let Ok(view) = self.network.now() {
            take_hints(&self.home, &view, link.own(), &pong.about["hints"]);
        }
        // the settings are checked against the list, so they come after it
        let settings = self.sync_rights(link, pong).await;
        match (moved, settings) {
            (Some(one), Some(two)) => Some(format!("{one}; {two}")),
            (one, two) => one.or(two),
        }
    }

    /// The two machines compare what they know of the members, and each takes from the other what it does not know.
    async fn sync_members(&self, link: &Link, pong: &Pong) -> Option<String> {
        let compared = open::compare(self.network.kept(), link.peer(), |words| {
            let link = link.clone();
            async move { link.ask_mesh(&words, MOST_ANSWER, ANSWER_TIME).await }
        });
        let news = match compared.await {
            Ok(news) => news,
            Err(why) => {
                return match &*why {
                    // a machine that does not answer this answers nothing else either, and its caller says so
                    NotCompared::Failed(_) | NotCompared::Ended => None,
                    NotCompared::TheirsNotRead | NotCompared::Odd | NotCompared::Refused(_) => Some(why.to_string()),
                };
            }
        };
        let view = self.network.now().ok()?;
        let had = pong.about["epoch"].as_u64().unwrap_or(0);
        news_line(&view, news).or_else(|| {
            if had >= view.serial {
                return None;
            }
            let theirs = self.network.kept().rows(link.own()).into_iter().find(|row| row.id == *link.peer()).map(|row| row.theirs);
            Some(match theirs {
                Some(Theirs::Same) => format!("handed over the list of members, version {} (it had {had})", view.serial),
                Some(Theirs::NotAsked | Theirs::Older { .. } | Theirs::Newer { .. } | Theirs::Other { .. } | Theirs::HasNone | Theirs::NotKnown(_)) | None => {
                    format!("it does not have the list of members, version {}, yet (it had {had})", view.serial)
                }
            })
        })
    }

    /// One question of `azlin-mesh` to a member on a connection of its own.
    pub async fn ask_mesh(&self, target: &Target, words: &[u8]) -> Result<Reply, Failed> {
        let link = self.call(target).await?;
        let answer = link.ask_mesh(words, MOST_ANSWER, ANSWER_TIME).await;
        link.close();
        answer
    }

    /// The machine whose settings of the runners have the higher number hands them to the other. The one that gets them checks them itself.
    async fn sync_rights(&self, link: &Link, pong: &Pong) -> Option<String> {
        let theirs = pong.about["rights"]["epoch"].as_u64()?;
        // the name that the owner's list has for the machine, not the one that it gives itself
        let from = self.network.now().ok().and_then(|view| view.find(link.peer()).map(|member| member.name.clone())).unwrap_or_default();
        // settings that cannot be read here any more count as none: the ones of the other machine are taken when they are good
        let mine = rights::load(&self.home).ok().flatten();
        let held = mine.as_ref().map_or(0, |mine| mine.record.epoch);
        if theirs > held {
            let (said, _) = link.ask(&Ask::Rights, &[], 0, ANSWER_TIME).await.ok()?;
            let Said::Rights { rights: envelope } = said else { return None };
            if envelope.is_null() {
                return None;
            }
            return match rights::offer(&self.home, &envelope, &from) {
                Ok(Offered::Taken(epoch)) => Some(format!("took the settings of the machines, version {epoch}")),
                Ok(Offered::Held(_)) => None,
                Err(why) => Some(format!("refused the settings of the machines that {from} has: {why}")),
            };
        }
        let mine = mine.filter(|_| theirs < held)?;
        match link.ask(&Ask::RightsPush { rights: mine.envelope }, &[], 0, ANSWER_TIME).await.ok()?.0 {
            Said::RightsTaken { .. } => Some(format!("handed over the settings of the machines, version {held}")),
            other => Some(format!("it did not take the settings of the machines, version {held}: {}", other.instead_of("a receipt for the settings"))),
        }
    }

    /// Hands the signed list to the member at the other end.
    async fn push(&self, link: &Link) -> Row<ListNews> {
        let (Some(list), Ok(view)) = (self.network.text(), self.network.now()) else {
            return Answer::NotAsked(Reason::new(Why::NoList, "this machine has no list of members"));
        };
        let ask = Ask::ListPush { hints: hints_json(&self.home, &view, link.peer()), rights: rights::envelope(&self.home) };
        match link.ask(&ask, list.as_bytes(), 0, ANSWER_TIME).await {
            Ok((Said::ListTaken { news: ListNews::NotKnown, .. }, _)) => Answer::NotKnown(Reason::new(Net::Unreadable.into(), "it took the list in a way that this azci does not know")),
            Ok((Said::ListTaken { news: ListNews::Conflict, .. }, _)) => Answer::Refused(Reason::new(Why::OtherList, "it has another list with the same number, and keeps it until the owner changes the members once more")),
            Ok((Said::ListTaken { news, .. }, _)) => Answer::Done(news),
            Ok((other, _)) => not_done(&other, "a receipt for the list"),
            Err(none) => none.into(),
        }
    }

    /// Hands the list that holds now to the other members, except the ones of `skip`: one row for each of them.
    pub async fn push_list(&self, skip: &[Id]) -> Result<Answers<ListNews, Why>, String> {
        let view = self.network.now()?;
        let mut out = Vec::new();
        for member in view.others(self.me.id()).filter(|member| !skip.contains(&member.id)) {
            let answer = match self.call(&Target::of(&self.home, member)).await {
                Ok(link) => {
                    let answer = self.push(&link).await;
                    link.close();
                    answer
                }
                Err(none) => none.into(),
            };
            out.push((member.name.clone(), answer));
        }
        let names: Vec<String> = out.iter().map(|(name, _)| name.clone()).collect();
        let mut rows: HashMap<String, Row<ListNews>> = out.into_iter().collect();
        Ok(Answers::ask(&names, |name| rows.remove(name).unwrap_or_else(|| Answer::NotAsked(Reason::new(Net::AskingEnded.into(), "it was not asked")))))
    }

    /// Asks the machine with the owner key for the newest list of members and the newest settings, before something goes to `target` or comes from it.
    pub async fn ask_keeper(&self, target: &Id) -> Keeper {
        let view = match self.network.now() {
            Ok(view) => view,
            Err(why) => return Keeper::NoList(why),
        };
        let Some(keeper) = view.founder().filter(|keeper| keeper.id != *self.me.id() && keeper.id != *target) else { return Keeper::NobodyElse };
        let asking = async {
            let link = self.call(&Target::of(&self.home, keeper)).await?;
            let learnt = self.learn_from(&link).await;
            link.close();
            learnt
        };
        let why = match tokio::time::timeout(KEEPER_TIME, asking).await {
            Ok(Ok(())) => return Keeper::Asked,
            Ok(Err(why)) => why,
            Err(_) => format!("no answer within {} s", KEEPER_TIME.as_secs()),
        };
        Keeper::Silent { name: keeper.name.clone(), version: view.serial, why }
    }

    /// Takes over what a member knows of the list and the settings. It is done when the lists were compared; settings that did not come leave the ones here.
    async fn learn_from(&self, link: &Link) -> Result<(), String> {
        let compared = open::compare(self.network.kept(), link.peer(), |words| {
            let link = link.clone();
            async move { link.ask_mesh(&words, MOST_ANSWER, ANSWER_TIME).await }
        });
        // drop: what is new holds from now on, and there is nobody here to tell it to
        let _ = compared.await.map_err(|why| why.to_string())?;
        let pong = self.ping(link).await?;
        // drop: only a line to print
        let _ = self.sync(link, &pong).await;
        Ok(())
    }

    /// Whether `target` is in the list of members as this machine has it now.
    pub fn member(&self, target: &Target) -> Membership {
        self.network.member(&self.network.name, &target.member)
    }

    /// Tells the machine that holds the owner key that this machine leaves the network: that machine takes it out of the list.
    pub async fn send_leave(&self, identity: &Identity) -> Row<Out> {
        let not_asked = |why: Why, text: String| Answer::NotAsked(Reason::new(why, text));
        let view = match self.network.now() {
            Ok(view) => view,
            Err(why) => return not_asked(Why::NoList, why),
        };
        // a machine that lost its keys is a stranger to the other one, which says "you are not in the list" to it: that is no word about the member of the list
        if view.find(&identity.id()).is_none() {
            return not_asked(Why::NotInList, "the keys of this machine are not the ones that the list names".to_string());
        }
        let Some(founder) = view.founder() else { return not_asked(Why::NoFounder, "the list names no machine with the owner key".to_string()) };
        if founder.id == identity.id() {
            return not_asked(Why::Founder, "this machine holds the owner key of its network".to_string());
        }
        let leave = match super::leave::sign(identity, &view.id(), crate::clock::now_s()) {
            Ok(leave) => leave,
            Err(why) => return not_asked(Why::NotMade, why),
        };
        let link = match self.call(&Target::of(&self.home, founder)).await {
            Ok(link) => link,
            Err(none) if none.reason.why == Why::NotAMember => return Answer::Done(Out::Before),
            Err(none) => return none.into(),
        };
        let answer = link.ask(&Ask::Leave { leave, keys: self.keys.clone() }, &[], 0, ANSWER_TIME).await;
        // a machine that is out of the list gets no record any more: the end of the connection says it
        let left = link.ended_as_left();
        link.close();
        match answer {
            Ok((other, _)) => not_done(&other, "a receipt for the leaving"),
            Err(_) if left => Answer::Done(Out::Now),
            // it is out already
            Err(none) if none.reason.why == Why::NotAMember => Answer::Done(Out::Before),
            Err(none) => none.into(),
        }
    }
}

/// The row of a machine that gave another answer than the one that was asked for.
fn not_done<T>(said: &Said, wanted: &str) -> Row<T> {
    let text = said.instead_of(wanted);
    match said {
        Said::Refused { .. } | Said::Rejected { .. } | Said::NotAllowed { .. } | Said::RightsRefused { .. } => Answer::Refused(Reason::new(Why::SaidNo, text)),
        Said::Failed { .. } => Answer::Failed(Reason::new(Why::SaidNo, text)),
        Said::NotUnderstood => Answer::Refused(Reason::new(Why::OtherVersion, text)),
        Said::Pong { .. }
        | Said::ListTaken { .. }
        | Said::Rights { .. }
        | Said::RightsTaken { .. }
        | Said::Release { .. }
        | Said::RelaySeen { .. }
        | Said::RelayAccepted { .. }
        | Said::Stats { .. }
        | Said::SealKey { .. }
        | Said::Accepted
        | Said::Started { .. }
        | Said::Attached { .. }
        | Said::JobState { .. }
        | Said::Done { .. }
        | Said::Carriers
        | Said::NotKnown => Answer::NotKnown(Reason::new(Net::Unreadable.into(), text)),
    }
}

/// What a person reads about a list that another machine gave; `None` when it said nothing new. A machine that was taken out by either of two lists stays out.
pub fn news_line(view: &View, news: News) -> Option<String> {
    let names = || view.members.iter().map(|member| member.name.as_str()).collect::<Vec<_>>().join(", ");
    let line = match news {
        News::Same => None,
        News::Newer => Some(format!("the list of members is at version {} now", view.serial)),
        News::LostChange => Some(format!(
            "the list of members is at version {} now, and it was not made from the one that was here: two changes were made at the same time, and one of them is lost unless it took a machine out. Look at the members ({}) and make the change again",
            view.serial,
            names()
        )),
        News::NewerNotKnown => Some(format!(
            "the list of members is at version {} now, and the one that was here is too old to say whether a change is lost. Look at the members ({})",
            view.serial,
            names()
        )),
        News::Removal => Some(format!("a machine that another list took out is out here as well. The members are {}", names())),
        News::Conflict { serial } => Some(format!(
            "there are two different lists of members with the number {serial}, and each machine keeps its own until the owner signs the next one. Look at the members ({}) and change them once more on the machine with the owner key",
            names()
        )),
    }?;
    Some(match view.in_file.trouble() {
        Some(why) => format!("{line}; the list is not safe on the disk: {why}"),
        None => line,
    })
}

/// Asks a member for the record of the release for `target`: the signed record as it holds it, or `None` when it holds none. The
/// file of that release is given on the same link until it ends.
pub async fn ask_release(link: &Link, target: &str) -> Result<Option<Value>, String> {
    match link.ask(&Ask::Release { target: target.to_string() }, &[], 0, ANSWER_TIME).await?.0 {
        Said::Release { record } => Ok(Some(record).filter(|record| !record.is_null())),
        other => Err(other.instead_of("a release")),
    }
}

/// Takes the file of the release that `found` names from the member at the other end. A member gives the file of its release on the
/// link that asked for the record, so the record is asked for on this link first.
pub async fn fetch_release(link: &Link, store: &BlobStore, found: &release::Release) -> Result<(), String> {
    if ask_release(link, &found.target).await?.is_none() {
        return Err(format!("the member holds no release for {} any more", found.target));
    }
    blobs::fetch(link, store, &[blobs::Want { id: found.id.clone(), size: found.size }], &mut |_done: u64, _total: u64| {}).await?.all()
}

// ---------------------------------------------------------------------------------------------------------------
// sending a job

/// A job that did not come to an end on the box.
#[derive(Debug)]
pub struct SubmitError {
    pub why: String,
    /// Whether the command can have begun there. Only a job with [`Begun::No`] is started a second time.
    pub begun: Begun,
}

impl SubmitError {
    fn never(why: String) -> SubmitError {
        SubmitError { why, begun: Begun::No }
    }

    /// The question got no answer: it may have come when it left whole.
    fn silent(none: NoAnswer) -> SubmitError {
        let begun = match none.sent {
            Sent::No => Begun::No,
            Sent::Maybe => Begun::Maybe,
        };
        SubmitError { why: format!("the connection to the box broke: {none}"), begun }
    }

    /// The box said something that ends the talk about a job before the job has a code.
    fn said(said: Said) -> SubmitError {
        match said {
            Said::Rejected { why } => SubmitError { why: format!("the box refused the job: {why}"), begun: Begun::No },
            Said::NotAllowed { refusal, begun } => SubmitError { why: format!("the box refused the job: {}", Refusal::from_json(&refusal)), begun },
            Said::Failed { why, begun } => SubmitError { why: format!("the job failed on the box: {why}"), begun },
            // a machine that does not know the question runs nothing for it
            other @ Said::NotUnderstood => SubmitError { why: other.instead_of("a job"), begun: Begun::No },
            other => SubmitError { why: format!("the box answered with an error: {}", other.instead_of("the start of a job")), begun: Begun::Maybe },
        }
    }
}

/// How a job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub status: JobStatus,
    pub exit: Option<i64>,
    pub files: usize,
    pub seconds: u64,
    /// The files the job wrote that were taken, as paths below the folder they were taken to.
    pub written: Vec<String>,
    /// Files of the job that did not arrive, one line for each reason, with a name or a count.
    pub missing: Vec<String>,
}

/// What a job needs from this machine.
pub struct Files {
    pub manifest: Manifest,
    /// Where each hash of the manifest is on this disk.
    pub paths: HashMap<String, PathBuf>,
    /// The tools of the spec: their digest and their file.
    pub tools: Vec<(String, PathBuf)>,
}

/// The packed secrets of a job and the key that the box made for them.
pub struct Secrets<'a> {
    pub key: azul_crypto::kem::KemPublic,
    pub pack: &'a [u8],
}

/// A signed job as it goes, and the files of it that this machine gives to the box.
struct Sending {
    ask: Ask,
    body: Vec<u8>,
    giving: Arc<Giving>,
}

/// The signed job for the machine at the other end of `link`.
fn signed_job(link: &Link, identity: &Identity, store: &BlobStore, files: Files, spec: &Spec, now: u64, detach: bool, secrets: Option<Secrets<'_>>) -> Result<Sending, String> {
    let target = link.peer().to_string();
    let tree = store.put(&files.manifest.to_bytes())?;
    let giving = Giving::new(link.network(), store);
    giving.allow(tree.clone(), store.path(&tree));
    files.paths.into_iter().chain(files.tools).for_each(|(id, path)| giving.allow(id, path));
    let text = spec.to_text();
    let sealed = secrets.map(|s| seal::seal_for(&s.key, &identity.id_text(), &target, &tree, &text, s.pack)).transpose()?;
    let (sealed, bytes) = sealed.map_or((None, Vec::new()), |(what, bytes)| (Some(what), bytes));
    let job = signed::Body { detach, sealed, ..signed::new_body(identity, &target, &tree, &text, now)? };
    let mut body = serde_json::to_vec(&signed::sign(identity, &job)?).map_err(s)?;
    let ask = Ask::Job { keys: identity.keys_hex(), envelope: body.len() };
    body.extend_from_slice(&bytes);
    Ok(Sending { ask, body, giving })
}

/// Sends `spec` with `files` to the box at the other end of `link` as a signed job, writes the log to `log`, and when `out` is
/// a folder brings the files the job wrote into it. The job ends with the connection. The box takes a job sent this way, and the tests
/// prove that with this function.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub async fn submit(link: &Link, identity: &Identity, store: &BlobStore, files: Files, spec: &Spec, out: Option<&Path>, now: u64, log: &mut (dyn Write + Send)) -> Result<Outcome, SubmitError> {
    let sending = signed_job(link, identity, store, files, spec, now, false, None).map_err(SubmitError::never)?;
    let giving = tokio::spawn(blobs::give_on(link.clone(), sending.giving.clone()));
    let result = submit_on(link, store, &sending, out, log).await;
    giving.abort();
    result
}

/// Sends the job as one that goes on by itself on the box: this returns when the box has the files and has started the
/// command, with the code of the job on the box. The connection may end after that. The first lines of the box (that the
/// files are there) are dropped, so that the log of the job stays what the job wrote.
#[cfg(test)]
pub async fn start_detached(link: &Link, identity: &Identity, store: &BlobStore, files: Files, spec: &Spec, now: u64) -> Result<String, SubmitError> {
    start_sealed(link, identity, store, files, spec, now, None).await
}

/// [`start_detached`] with the secrets of the job, sealed to the key that the box made for them.
pub async fn start_sealed(link: &Link, identity: &Identity, store: &BlobStore, files: Files, spec: &Spec, now: u64, secrets: Option<Secrets<'_>>) -> Result<String, SubmitError> {
    let sending = signed_job(link, identity, store, files, spec, now, true, secrets).map_err(SubmitError::never)?;
    let giving = tokio::spawn(blobs::give_on(link.clone(), sending.giving.clone()));
    let result = start_on_within(link, &sending.ask, &sending.body, Duration::from_secs(FRAME_WAIT_S), Duration::from_secs(START_WAIT_S)).await;
    giving.abort();
    result
}

/// `answer` is the wait for the first words of the box; once it accepted the job it pulls the files and starts the command,
/// which takes the longer wait `work` between two records. A box that stays silent for longer has stopped, and the submitter says so instead of waiting on it.
pub(crate) async fn start_on_within(link: &Link, ask: &Ask, body: &[u8], answer: Duration, work: Duration) -> Result<String, SubmitError> {
    let mut talk = link.talk().await.map_err(SubmitError::silent)?;
    talk.put(ask, body).await.map_err(SubmitError::silent)?;
    let mut wait = answer;
    loop {
        match talk.hear(wait).await.map_err(SubmitError::silent)? {
            Heard::Bytes(_) => {}
            Heard::Said(Said::Accepted) => wait = work,
            Heard::Said(Said::Started { job }) => return Ok(job),
            Heard::Said(other) => return Err(SubmitError::said(other)),
            Heard::End => return Err(SubmitError { why: "the box ended its answer without a word about the job".to_string(), begun: Begun::Maybe }),
        }
    }
}

#[cfg(test)]
async fn submit_on(link: &Link, store: &BlobStore, sending: &Sending, out: Option<&Path>, log: &mut (dyn Write + Send)) -> Result<Outcome, SubmitError> {
    let mut talk = link.talk().await.map_err(SubmitError::silent)?;
    talk.put(&sending.ask, &sending.body).await.map_err(SubmitError::silent)?;
    let begun = |why: String| SubmitError { why, begun: Begun::Maybe };
    loop {
        match talk.hear(Duration::from_secs(MAX_FOLLOW_S)).await.map_err(SubmitError::silent)? {
            Heard::Bytes(piece) => log.write_all(&unpacked(&piece).map_err(begun)?).map_err(|e| begun(e.to_string()))?,
            Heard::Said(Said::Accepted | Said::Started { .. }) => {}
            Heard::Said(Said::Done { status, exit, seconds, outputs }) => {
                let end = End { status, exit, seconds, outputs };
                return end.take(link, talk, store, out).await.map_err(|failed| begun(failed.why().to_string()));
            }
            Heard::Said(other) => return Err(SubmitError::said(other)),
            Heard::End => return Err(begun("the box ended its answer without a word about the end of the job".to_string())),
        }
    }
}

/// The end of a job as the box says it.
struct End {
    status: JobStatus,
    exit: Option<i64>,
    seconds: u64,
    outputs: Outputs,
}

impl End {
    /// Takes the files that the job wrote into the folder `out` (when there is one), and tells the box when all of them are here.
    async fn take(self, link: &Link, mut talk: Talk, store: &BlobStore, out: Option<&Path>) -> Result<Outcome, Follow> {
        let mut list = Vec::new();
        loop {
            match talk.hear(Duration::from_secs(FRAME_WAIT_S)).await.map_err(Follow::none)? {
                Heard::Bytes(piece) if list.len() + piece.len() <= MAX_OUTPUT_LIST => list.extend_from_slice(&piece),
                Heard::Bytes(_) => return Err(Follow::Refused(format!("the list of the job's files is over {} MiB", MAX_OUTPUT_LIST >> 20))),
                Heard::End => break,
                Heard::Said(other) => return Err(unwanted(&other)),
            }
        }
        let taken = match out {
            None => Taken::default(),
            Some(dir) => take_outputs(link, store, &self.outputs, &list, dir).await.map_err(|why| if link.is_gone() { Follow::Broken(why) } else { Follow::Refused(why) })?,
        };
        // a box that is not told keeps the files, so that they can be asked for again
        if taken.missing.is_empty() && talk.put(&Ask::Fetched, &[]).await.is_ok() {
            talk.read_by_the_other(Duration::from_secs(5)).await;
        }
        Ok(Outcome { status: self.status, exit: self.exit, files: taken.written.len(), seconds: self.seconds, written: taken.written, missing: taken.missing })
    }
}

/// What came of the files of a job.
#[derive(Debug, Default)]
struct Taken {
    written: Vec<String>,
    missing: Vec<String>,
}

impl Taken {
    fn nothing(why: String) -> Taken {
        Taken { written: Vec::new(), missing: vec![why] }
    }
}

/// The files that the box says the job wrote, taken into the folder `dir`. An error is for a link or a disk that broke; what the box
/// does not give is in `missing`.
async fn take_outputs(link: &Link, store: &BlobStore, outputs: &Outputs, list: &[u8], dir: &Path) -> Result<Taken, String> {
    let count = match outputs {
        Outputs::Listed { count: 0 } => return Ok(Taken::default()),
        Outputs::Listed { count } => *count,
        Outputs::Withheld { count, why } => return Ok(Taken::nothing(format!("the job wrote {count} files, and none of them came back: {why}"))),
        Outputs::NotKnown => return Ok(Taken::nothing("the box says of the files of the job what this azci does not know; none of them were taken".to_string())),
    };
    if count > MAX_OUTPUT_FILES {
        return Ok(Taken::nothing(format!("the job wrote {count} files; at most {MAX_OUTPUT_FILES} come back, none were taken")));
    }
    let mut manifest = Manifest::parse(list).map_err(|why| format!("the list of the job's files: {why}"))?;
    let mut taken = Taken::default();
    if manifest.entries.len() != count {
        taken.missing.push(format!("the box says the job wrote {count} files, and its list has {}", manifest.entries.len()));
    }
    let total: u64 = manifest.entries.iter().map(|e| e.size).sum();
    if total > MAX_OUTPUT_BYTES {
        return Ok(Taken::nothing(format!("the {count} files of the job are over {} GiB; none were taken", MAX_OUTPUT_BYTES >> 30)));
    }
    blobs::make_room(store, total, u64::MAX / 2, &std::collections::HashSet::new())?;
    let wants = manifest.wants();
    let fetched = blobs::fetch(link, store, &wants, &mut |_done: u64, _total: u64| {}).await.map_err(|why| format!("the files of the job: {why}"))?;
    for not_here in &fetched.not_here {
        // a hash can stand for several files
        for entry in manifest.entries.iter().filter(|entry| entry.id == not_here.id) {
            taken.missing.push(format!("{}: {}", entry.path, not_here.why));
        }
        manifest.entries.retain(|entry| entry.id != not_here.id);
    }
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    blobs::materialize(&manifest, store, dir)?;
    // the files are where the job's folder wants them; the second copy in the store goes
    for want in &wants {
        // drop: what stays in the store is cleaned when it is full
        let _ = fs::remove_file(store.path(&want.id));
    }
    taken.written = manifest.entries.into_iter().map(|e| e.path).collect();
    Ok(taken)
}

// ---------------------------------------------------------------------------------------------------------------
// a job that goes on by itself

/// What the box says of a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobState {
    pub status: JobStatus,
    pub exit: Option<i64>,
    pub seconds: u64,
}

/// Why a job could not be followed.
#[derive(Debug)]
pub enum Follow {
    /// The connection broke or the box did not answer: asking again later may work.
    Broken(String),
    /// The box (or this machine) says no, and asking again does not change it: it has no such job, or the job is another
    /// machine's, or a file cannot be kept.
    Refused(String),
}

impl Follow {
    pub fn why(&self) -> &str {
        match self {
            Follow::Broken(why) | Follow::Refused(why) => why,
        }
    }

    fn none(none: NoAnswer) -> Follow {
        Follow::Broken(format!("the connection to the box broke: {none}"))
    }
}

/// Opens a stream to the box and sends the signed message that asks `op` of the job `job`.
async fn ask_job(link: &Link, identity: &Identity, op: &str, job: &str, offset: u64, now: u64) -> Result<Talk, Follow> {
    let control = signed::new_control(identity, &link.peer().to_string(), op, job, offset, now).map_err(Follow::Refused)?;
    let req = signed::sign_control(identity, &control).map_err(Follow::Refused)?;
    let mut talk = link.talk().await.map_err(Follow::none)?;
    talk.put(&Ask::Control { req, keys: identity.keys_hex() }, &[]).await.map_err(Follow::none)?;
    Ok(talk)
}

/// What a box answers that is no answer to the question: a refusal, an error.
fn unwanted(said: &Said) -> Follow {
    Follow::Refused(format!("the box refused: {}", said.instead_of("the job")))
}

async fn job_state_of(link: &Link, identity: &Identity, op: &str, job: &str, now: u64) -> Result<JobState, Follow> {
    let mut talk = ask_job(link, identity, op, job, 0, now).await?;
    match talk.whole(0, Duration::from_secs(30)).await.map_err(Follow::none)?.0 {
        Said::JobState { status, exit, seconds, .. } => Ok(JobState { status, exit, seconds }),
        other => Err(unwanted(&other)),
    }
}

/// How the job `job` is on the box.
pub async fn job_state(link: &Link, identity: &Identity, job: &str, now: u64) -> Result<JobState, Follow> {
    job_state_of(link, identity, "status", job, now).await
}

/// Stops the job `job` on the box, and says how it is then.
pub async fn cancel_job(link: &Link, identity: &Identity, job: &str, now: u64) -> Result<JobState, Follow> {
    job_state_of(link, identity, "cancel", job, now).await
}

/// Follows the job `job` on the box: its log from byte `offset` goes to `log` while it runs, and when it has ended the files it
/// wrote go to `out` (when there is one). A job that ended long ago answers at once with the rest of its log.
#[allow(clippy::too_many_arguments)]
pub async fn attach(link: &Link, identity: &Identity, store: &BlobStore, job: &str, offset: u64, out: Option<&Path>, log: &mut (dyn Write + Send), now: u64) -> Result<Outcome, Follow> {
    let mut talk = ask_job(link, identity, "attach", job, offset, now).await?;
    let mut taken = offset;
    // the stream stays open until the files are here: the box gives them until it hears no more
    loop {
        // a command that writes nothing is silent for as long as it runs; a machine that is gone ends the connection
        match talk.hear(Duration::from_secs(MAX_FOLLOW_S)).await.map_err(Follow::none)? {
            Heard::Bytes(piece) => {
                let bytes = unpacked(&piece).map_err(Follow::Refused)?;
                taken = taken.saturating_add(bytes.len() as u64);
                if taken > MAX_LOG_BYTES {
                    return Err(Follow::Refused(format!("the log of the job is over {} MiB", MAX_LOG_BYTES >> 20)));
                }
                log.write_all(&bytes).and_then(|()| log.flush()).map_err(|e| Follow::Refused(format!("the log of the job: {e}")))?;
            }
            Heard::Said(Said::Attached { .. }) => {}
            Heard::Said(Said::Done { status, exit, seconds, outputs }) => return End { status, exit, seconds, outputs }.take(link, talk, store, out).await,
            Heard::Said(other) => return Err(unwanted(&other)),
            Heard::End => return Err(Follow::Broken("the box ended its answer before the job had ended".to_string())),
        }
    }
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
