//! This machine's side of the mesh: asking to join, asking whether a member is there, handing lists over, sending a job.
//!
//! A job goes out as a signed envelope. The serving machine pulls the files it lacks over the same connection, so this side
//! serves the hashes of THIS job and no others (the files of the tree, the list of them, the tools). The log comes back
//! while the job runs, the exit code is the job's, and with an output folder the files the job wrote come back by hash.

use crate::fsio::{read_capped, write_private};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use iroh::{
    endpoint::{Connection, RecvStream},
    Endpoint, EndpointId,
};
use n0_future::StreamExt;
use serde_json::{json, Value};

use crate::job::Spec;

use super::{
    blobs::{self, BlobStore, Manifest, Served},
    devices::{self, clean_name, Signed},
    endpoint::{self, Lan},
    keys::Identity,
    limits::*,
    pair::{self, Joined},
    release, rights, seal, signed,
    util::{s, Home},
    wire::{recv_frame, recv_json, send_json, text, Frame},
};

// ---------------------------------------------------------------------------------------------------------------
// where the members were seen

/// Machines whose addresses are kept.
const MAX_HINT_IDS: usize = 64;
/// Addresses kept for one machine.
const MAX_HINT_ADDRS: usize = 8;

fn read_hints(home: &Home) -> HashMap<String, Vec<SocketAddr>> {
    let mut all = HashMap::new();
    let Ok(bytes) = read_capped(&home.hints_file(), 256 << 10) else { return all };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&bytes) else { return all };
    for (id, list) in map.into_iter().take(MAX_HINT_IDS) {
        let addrs: Vec<SocketAddr> = list.as_array().map(|a| a.iter().filter_map(Value::as_str).filter_map(|t| t.parse().ok()).take(MAX_HINT_ADDRS).collect()).unwrap_or_default();
        all.insert(id, addrs);
    }
    all
}

/// The addresses a member was last seen at (it is found again on the local network when they are old).
pub fn hints_of(home: &Home, id: &str) -> Vec<SocketAddr> {
    read_hints(home).remove(id).unwrap_or_default()
}

fn write_hints(home: &Home, all: HashMap<String, Vec<SocketAddr>>) -> Result<(), String> {
    let map: serde_json::Map<String, Value> = all.into_iter().filter(|(_, list)| !list.is_empty()).take(MAX_HINT_IDS).map(|(id, list)| (id, json!(list.iter().map(SocketAddr::to_string).collect::<Vec<_>>()))).collect();
    let bytes = serde_json::to_vec_pretty(&Value::Object(map)).map_err(s)?;
    home.ensure()?;
    write_private(&home.hints_file(), &bytes)
}

/// Whether an address is one that a machine can be dialed at.
fn dialable(addr: &SocketAddr) -> bool {
    addr.port() != 0 && !addr.ip().is_unspecified() && !addr.ip().is_multicast()
}

/// Keeps the addresses a member was seen at.
pub fn remember(home: &Home, id: &str, addrs: &[SocketAddr]) -> Result<(), String> {
    let mut all = read_hints(home);
    all.insert(id.to_string(), addrs.iter().copied().filter(dialable).take(MAX_HINT_ADDRS).collect());
    write_hints(home, all)
}

/// Puts the address a member just connected from in front of the addresses kept for it.
pub fn note_seen(home: &Home, id: &str, addr: SocketAddr) -> Result<(), String> {
    if !dialable(&addr) {
        return Ok(());
    }
    let mut all = read_hints(home);
    let list = all.entry(id.to_string()).or_default();
    if list.first() == Some(&addr) {
        return Ok(());
    }
    list.retain(|kept| *kept != addr);
    list.insert(0, addr);
    list.truncate(MAX_HINT_ADDRS);
    write_hints(home, all)
}

/// The addresses this machine holds for the other members of `list`, as JSON for a message to a member (`{id: [address]}`).
pub fn hints_json(home: &Home, list: &devices::List, me: &str) -> Value {
    let mut all = read_hints(home);
    let map: serde_json::Map<String, Value> = list
        .devices
        .iter()
        .filter(|d| d.id != me)
        .filter_map(|d| all.remove(&d.id).filter(|addrs| !addrs.is_empty()).map(|addrs| (d.id.clone(), json!(addrs.iter().map(SocketAddr::to_string).collect::<Vec<_>>()))))
        .collect();
    Value::Object(map)
}

/// Adds the addresses a member told for the other members of `list` behind the ones this machine holds (the ones it saw itself
/// stay in front). The addresses only say where to dial: the id that answers is checked at the connection.
pub fn take_hints(home: &Home, list: &devices::List, me: &str, given: Option<&Value>) {
    let Some(given) = given.and_then(Value::as_object) else { return };
    let mut all = read_hints(home);
    let mut changed = false;
    for device in list.devices.iter().filter(|d| d.id != me) {
        let Some(items) = given.get(&device.id).and_then(Value::as_array) else { continue };
        let have = all.entry(device.id.clone()).or_default();
        for addr in items.iter().filter_map(Value::as_str).filter_map(|t| t.parse::<SocketAddr>().ok()).filter(dialable).take(MAX_HINT_ADDRS) {
            if have.len() < MAX_HINT_ADDRS && !have.contains(&addr) {
                have.push(addr);
                changed = true;
            }
        }
    }
    if changed {
        let _ = write_hints(home, all);
    }
}

/// After a ping: keeps the addresses the pong names for the other members.
pub fn keep_pong_hints(home: &Home, me: &str, pong: &Value) {
    if let Ok(Some(signed)) = devices::load(home) {
        take_hints(home, &signed.list, me, pong.get("hints"));
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the other members

/// A member of this machine's mesh, other than this machine.
#[derive(Clone, Debug)]
pub struct Target {
    pub name: String,
    pub id: String,
    pub role: String,
    pub hints: Vec<SocketAddr>,
}

impl Target {
    pub fn endpoint_id(&self) -> Result<EndpointId, String> {
        self.id.parse::<EndpointId>().map_err(|e| format!("the id of {} is not an id: {e}", self.name))
    }
}

/// The list of this machine's mesh, or the sentence that says it has none.
pub fn my_list(home: &Home) -> Result<Signed, String> {
    devices::load(home)?.ok_or_else(|| "this machine is in no network: `azci network create NAME` on the first machine makes one, `azci join NAME` on the others".to_string())
}

/// The other members, by name.
pub fn targets(home: &Home, me: &str) -> Result<Vec<Target>, String> {
    let signed = my_list(home)?;
    let mut all: Vec<Target> = signed
        .list
        .devices
        .iter()
        .filter(|d| d.id != me)
        .map(|d| Target { name: d.name.clone(), id: d.id.clone(), role: d.role.clone(), hints: hints_of(home, &d.id) })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(all)
}

/// The member called `name`, or the only other member when `name` is `None`.
pub fn target_named(home: &Home, me: &str, name: Option<&str>) -> Result<Target, String> {
    let all = targets(home, me)?;
    match name {
        Some(name) => all.into_iter().find(|t| t.name == name || t.id == name).ok_or_else(|| format!("no member called {name:?}: `azci list` lists them")),
        None => match all.len() {
            0 => Err("this machine is the only member of its mesh: `azci join` on another machine adds one".to_string()),
            1 => all.into_iter().next().ok_or_else(|| "no member".to_string()),
            _ => Err(format!("more than one member ({}): say which with --node NAME", all.iter().map(|t| t.name.clone()).collect::<Vec<_>>().join(", "))),
        },
    }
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

/// Where to find a member without the local network's search.
#[derive(Debug)]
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
    /// The id of the machine that answered, as the connection proved it.
    pub device: String,
}

impl Announced {
    /// The block that shows the person which network a request goes to: `Joining home (id a1b2c3) through device 9c8a62b5...`.
    pub fn joining_line(&self) -> String {
        let device: String = self.device.chars().take(8).collect();
        format!("Joining {} (id {}) through device {device}...", self.name, self.id)
    }

    fn from_json(answer: &Value, device: String) -> Result<Announced, String> {
        let name = text(answer, "name")?.to_string();
        let id = text(answer, "id")?.to_string();
        if super::names::check(&name).as_deref() != Ok(name.as_str()) || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("the machine told a name or an id of its network that is none".to_string());
        }
        Ok(Announced {
            name,
            id,
            members: answer.get("members").and_then(Value::as_u64).map_or(0, |n| usize::try_from(n).unwrap_or(0)),
            machine: answer.get("machine").and_then(Value::as_str).unwrap_or("").chars().take(MAX_ABOUT * 2).collect(),
            device,
        })
    }
}

/// Asks a serving machine which network it is in.
pub async fn ask_about(conn: &Connection) -> Result<Announced, String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    send_json(&mut send, &json!({"t": "about"})).await?;
    let _ = send.finish();
    match tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await {
        Ok(Ok(answer)) if text(&answer, "t") == Ok("about") => Announced::from_json(&answer, conn.remote_id().to_string()),
        Ok(Ok(answer)) => Err(text(&answer, "why").unwrap_or("an answer that is not about a network").to_string()),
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
) -> Result<Signed, String> {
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
) -> Result<Signed, String> {
    for (id, addrs) in candidates.into_iter().take(MAX_CANDIDATES) {
        say(&format!("found a serving machine ({}), asking it ...", id.fmt_short()));
        let conn = match endpoint::connect(&bound.endpoint, id, &addrs).await {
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
        if let Err(why) = confirm(&about) {
            conn.close(0u32.into(), b"not confirmed");
            return Err(why);
        }
        let mut shown = false;
        let mut show = |member: &str, code: &str, fp: &str| {
            shown = true;
            say(&format!("asking \"{member}\" to let this machine (\"{my_name}\") join {}.", about.name));
            say(&format!("  code:         {code}"));
            say(&format!("  fingerprint:  {fp}"));
            say(&format!("Compare the code and the fingerprint with what \"{member}\" shows, then accept there with that code (`azci node accept {my_name} CODE`). The request stays open for {} minutes.", wait.as_secs() / 60));
        };
        let answer = pair::joiner_side(&conn, identity, my_name, Some((&about.name, &about.id)), want.listen, wait, &mut show).await;
        conn.close(0u32.into(), b"joined");
        match answer {
            Ok(Joined { list: envelope, hints }) => {
                let list = devices::List::open(&envelope, None)?;
                if list.name != about.name || list.short_id() != about.id {
                    return Err(format!("the list that came back is of {} (id {}), not of {} (id {}) that the machine told", list.name, list.short_id(), about.name, about.id));
                }
                pair::check_joined(&list, identity, &id.to_string())?;
                let _ = remember(home, &id.to_string(), &addrs);
                take_hints(home, &list, &identity.id_hex(), Some(&hints));
                return Ok(Signed { list, envelope });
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
) -> Result<Signed, String> {
    if let Some(current) = devices::load(home)? {
        return Err(format!("this machine is in the network {} already (epoch {}); `azci leave` first if you want another", current.list.name, current.list.epoch));
    }
    let signed = join_with(home, identity, &JoinWant::default(), name, direct, relay, wait, &mut |_| Ok(()), say).await?;
    devices::accept(home, &signed.envelope)
}

/// Tells the machine of the network of `home` that holds the owner key that this machine leaves it: that machine takes it out of
/// the list. The error says why that machine could not be told.
pub async fn send_leave(endpoint: &Endpoint, home: &Home, identity: &Identity) -> Result<(), String> {
    let signed = my_list(home)?;
    let founder = signed.list.founder().ok_or("the list names no machine with the owner key")?;
    if founder.id == identity.id_hex() {
        return Err("this machine holds the owner key of its network".to_string());
    }
    let id = founder.id.parse::<EndpointId>().map_err(s)?;
    let conn = endpoint::connect(endpoint, id, &hints_of(home, &founder.id)).await?;
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    let message = super::leave::sign(identity, &signed.list.id(), crate::clock::now_s())?;
    send_json(&mut send, &json!({"t": "leave", "leave": message})).await?;
    let _ = send.finish();
    let answer = match tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await {
        Ok(answer) => answer?,
        Err(_) => return Err(format!("{} did not answer within 10 seconds", founder.name)),
    };
    conn.close(0u32.into(), b"left");
    if text(&answer, "t") == Ok("left") {
        Ok(())
    } else {
        Err(text(&answer, "why").unwrap_or("an answer that is not left").to_string())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// asking

/// Asks a member how it is: its name, cores, disk, jobs running, the epoch of its list.
pub async fn ping(conn: &Connection) -> Result<Value, String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    send_json(&mut send, &json!({"t": "ping"})).await?;
    let _ = send.finish();
    match tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await {
        Ok(Ok(answer)) if text(&answer, "t") == Ok("pong") => Ok(answer),
        Ok(Ok(answer)) => Err(text(&answer, "why").unwrap_or("an answer that is not a pong").to_string()),
        Ok(Err(why)) => Err(why),
        Err(_) => Err("no answer within 10 seconds".to_string()),
    }
}

/// Asks a member for the record of the release for `target`: the signed record as it holds it, or `None` when it holds none. The
/// file of that release is served on the same connection until it is closed.
pub async fn ask_release(conn: &Connection, target: &str) -> Result<Option<Value>, String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    send_json(&mut send, &json!({"t": "release", "target": target})).await?;
    let _ = send.finish();
    match tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await {
        Ok(Ok(answer)) if text(&answer, "t") == Ok("release") => Ok(answer.get("record").filter(|r| !r.is_null()).cloned()),
        Ok(Ok(answer)) => Err(text(&answer, "why").unwrap_or("an answer that is not a release").to_string()),
        Ok(Err(why)) => Err(why),
        Err(_) => Err("no answer within 10 seconds".to_string()),
    }
}

/// Takes the file of the release that `found` names from the member on `conn`. A member serves the file of its release on the
/// connection that asked for the record, so the record is asked for on this connection first.
pub async fn fetch_release(conn: &Connection, store: &BlobStore, found: &release::Release) -> Result<(), String> {
    if ask_release(conn, &found.target).await?.is_none() {
        return Err(format!("the member holds no release for {} any more", found.target));
    }
    blobs::fetch(conn, store, &[blobs::Want { id: found.id.clone(), size: found.size }], &mut |_done: u64, _total: u64| {}).await
}

/// Hands a list to the members of it, except `skip` (ids). Each answer is the name of the member and how it went.
pub async fn push_list(endpoint: &Endpoint, home: &Home, signed: &Signed, skip: &[String]) -> Vec<(String, Result<(), String>)> {
    let mut out = Vec::new();
    for device in &signed.list.devices {
        if skip.contains(&device.id) {
            continue;
        }
        let outcome: Result<(), String> = async {
            let id = device.id.parse::<EndpointId>().map_err(s)?;
            let conn = endpoint::connect(endpoint, id, &hints_of(home, &device.id)).await?;
            let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
            send_json(&mut send, &json!({"t": "list-push", "list": signed.envelope, "hints": hints_json(home, &signed.list, ""), "rights": rights::envelope(home)})).await?;
            let _ = send.finish();
            let answer = match tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await {
                Ok(answer) => answer?,
                Err(_) => return Err("no answer within 10 seconds".to_string()),
            };
            conn.close(0u32.into(), b"pushed");
            if text(&answer, "t") == Ok("ok") {
                Ok(())
            } else {
                Err(text(&answer, "why").unwrap_or("an answer that is not ok").to_string())
            }
        }
        .await;
        out.push((device.name.clone(), outcome));
    }
    out
}

/// After a ping: the two machines bring each other's list of members and settings up to date. Returns a line to say when something moved.
pub async fn sync_list(conn: &Connection, home: &Home, pong: &Value) -> Option<String> {
    let moved = sync_members(conn, home, pong).await;
    // the settings are checked against the list, so they come after it
    let settings = sync_rights(conn, home, pong).await;
    match (moved, settings) {
        (Some(one), Some(two)) => Some(format!("{one}; {two}")),
        (one, two) => one.or(two),
    }
}

/// Asks `what` of a member and waits a moment for the answer.
async fn ask_once(conn: &Connection, what: &Value) -> Result<Value, String> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(s)?;
    send_json(&mut send, what).await?;
    let _ = send.finish();
    tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await.map_err(|_| "no answer within 10 seconds".to_string())?
}

/// How long a job with secrets waits for the machine with the owner key.
const KEEPER_TIME: Duration = Duration::from_secs(4);

/// The name that the owner's list has for the key of the connection, not the one that the machine gives itself.
fn name_of_peer(conn: &Connection, home: &Home) -> String {
    let peer = conn.remote_id().to_string();
    my_list(home).ok().and_then(|signed| signed.list.find(&peer).map(|device| device.name.clone())).unwrap_or_default()
}

/// The machine whose settings of the runners have the higher number hands them to the other. The one that gets them checks them itself.
async fn sync_rights(conn: &Connection, home: &Home, pong: &Value) -> Option<String> {
    let theirs = pong["rights"]["epoch"].as_u64()?;
    let from = name_of_peer(conn, home);
    // settings that cannot be read here any more count as none: the ones of the other machine are taken when they are good
    let mine = rights::load(home).ok().flatten();
    let held = mine.as_ref().map_or(0, |mine| mine.record.epoch);
    if theirs > held {
        let answer = ask_once(conn, &json!({"t": "rights"})).await.ok()?;
        let envelope = answer.get("rights").filter(|envelope| !envelope.is_null())?;
        return match rights::offer(home, envelope, &from) {
            Ok(rights::Offered::Taken(epoch)) => Some(format!("took the settings of the machines, version {epoch}")),
            Ok(rights::Offered::Held(_)) => None,
            Err(why) => Some(format!("refused the settings of the machines that {from} has: {why}")),
        };
    }
    let mine = mine.filter(|_| theirs < held)?;
    let answer = ask_once(conn, &json!({"t": "rights-push", "rights": mine.envelope})).await.ok()?;
    (text(&answer, "t") == Ok("ok")).then(|| format!("handed over the settings of the machines, version {held}"))
}

/// The machine whose list has the higher epoch hands it to the other.
async fn sync_members(conn: &Connection, home: &Home, pong: &Value) -> Option<String> {
    let theirs = pong.get("epoch").and_then(Value::as_u64)?;
    let mine = devices::load(home).ok().flatten()?;
    if theirs > mine.list.epoch {
        let answer = ask_once(conn, &json!({"t": "list"})).await.ok()?;
        let (list, kept) = devices::offer(home, answer.get("list")?).ok()?;
        // the list says from which number on this machine has to have the settings: they come with it
        if let Some(envelope) = answer.get("rights").filter(|envelope| !envelope.is_null()) {
            // drop: a refusal is noted for azci status, and the settings are asked for once more after the list
            let _ = rights::offer(home, envelope, &name_of_peer(conn, home));
        }
        return kept.then(|| format!("took the list of members at epoch {} (this machine had {})", list.epoch, mine.list.epoch));
    }
    if theirs < mine.list.epoch {
        let answer = ask_once(conn, &json!({"t": "list-push", "list": mine.envelope, "hints": hints_json(home, &mine.list, ""), "rights": rights::envelope(home)})).await.ok()?;
        return (text(&answer, "t") == Ok("ok")).then(|| format!("handed over the list of members at epoch {} (it had {theirs})", mine.list.epoch));
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// sending a job

/// Why the box did not take or start a job: the reason that its settings gave, else its own words.
fn why_of(message: &Value) -> String {
    match message.get("refusal") {
        Some(refusal) if !refusal.is_null() => crate::refusal::Refusal::from_json(refusal).to_string(),
        Some(_) | None => text(message, "why").unwrap_or("no reason given").to_string(),
    }
}

/// Asks the machine with the owner key for the newest settings, unless it is `target` or this machine. It may not answer: the settings that
/// are here go on then.
pub async fn ask_keeper(endpoint: &Endpoint, home: &Home, me: &str, target: &str) {
    let Some(keeper) = my_list(home).ok().and_then(|signed| signed.list.founder().map(|device| device.id.clone())) else { return };
    if keeper == me || keeper == target {
        return;
    }
    let asking = async {
        let conn = endpoint::connect(endpoint, keeper.parse::<EndpointId>().map_err(s)?, &hints_of(home, &keeper)).await?;
        let pong = ping(&conn).await?;
        // drop: only a line to print; settings that did not come leave the ones that are here
        let _ = sync_list(&conn, home, &pong).await;
        conn.close(0u32.into(), b"asked");
        Ok::<_, String>(())
    };
    // drop: a keeper that does not answer leaves the settings that are here
    let _ = tokio::time::timeout(KEEPER_TIME, asking).await;
}

/// A job that did not come to an end on the box.
#[derive(Debug)]
pub struct SubmitError {
    pub why: String,
    /// The box began the command (so the job must not be run again here).
    pub ran: bool,
}

/// How a job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub status: String,
    pub exit: Option<i64>,
    pub files: usize,
    pub seconds: u64,
    /// The files the job wrote that were taken, as paths below the folder they were taken to.
    pub written: Vec<String>,
}

/// Answers the box's requests for the files of this job.
async fn serve_blobs(conn: Connection, served: Served) {
    while let Ok((mut send, mut recv)) = conn.accept_bi().await {
        let served = served.clone();
        tokio::spawn(async move {
            let Ok(request) = recv_json(&mut recv).await else { return };
            if request.get("t").and_then(Value::as_str) == Some("get") {
                let _ = blobs::serve_get(&mut send, &request, &served).await;
            }
        });
    }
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

/// The request with the signed job, and the hashes of it that this machine serves to the box.
fn signed_job(identity: &Identity, target: &str, store: &BlobStore, files: Files, spec: &Spec, now: u64, detach: bool, secrets: Option<Secrets<'_>>) -> Result<(Value, Served), SubmitError> {
    let early = |why: String| SubmitError { why, ran: false };
    let tree = store.put(&files.manifest.to_bytes()).map_err(early)?;
    let served = blobs::served();
    if let Ok(mut map) = served.lock() {
        map.insert(tree.clone(), store.path(&tree));
        for (id, path) in files.paths {
            map.insert(id, path);
        }
        for (id, path) in files.tools {
            map.insert(id, path);
        }
    }
    let text = spec.to_text();
    let sealed = secrets.map(|s| seal::seal_for(&s.key, &identity.id_hex(), target, &tree, &text, s.pack)).transpose().map_err(early)?;
    let (sealed, bytes) = sealed.map_or((None, None), |(what, bytes)| (Some(what), Some(bytes)));
    let body = signed::Body { detach, sealed, ..signed::new_body(identity, target, &tree, &text, now).map_err(early)? };
    let mut request = json!({"t": "job", "job": signed::sign(identity, &body).map_err(early)?});
    if let Some(bytes) = bytes {
        request["sealed"] = json!(super::util::hex(&bytes));
    }
    Ok((request, served))
}

/// Sends `spec` with `files` to the box on `conn` as a job signed for `target`, writes the log to `log`, and when `out` is
/// a folder brings the files the job wrote into it. The job ends with the connection. The box takes a job sent this way, and the tests
/// prove that with this function.
#[cfg(test)]
pub async fn submit(
    conn: &Connection,
    identity: &Identity,
    target: &str,
    store: &BlobStore,
    files: Files,
    spec: &Spec,
    out: Option<&Path>,
    now: u64,
    log: &mut (dyn Write + Send),
) -> Result<Outcome, SubmitError> {
    let (request, served) = signed_job(identity, target, store, files, spec, now, false, None)?;
    let serving = tokio::spawn(serve_blobs(conn.clone(), served));
    let result = submit_on(conn, store, &request, out, log).await;
    serving.abort();
    result
}

/// Sends the job as one that goes on by itself on the box: this returns when the box has the files and has started the
/// command, with the code of the job on the box. The connection may end after that. The first lines of the box (that the
/// files are there) are dropped, so that the log of the job stays what the job wrote.
#[cfg(test)]
pub async fn start_detached(conn: &Connection, identity: &Identity, target: &str, store: &BlobStore, files: Files, spec: &Spec, now: u64) -> Result<String, SubmitError> {
    start_sealed(conn, identity, target, store, files, spec, now, None).await
}

/// [`start_detached`] with the secrets of the job, sealed to the key that the box made for them.
#[allow(clippy::too_many_arguments)]
pub async fn start_sealed(conn: &Connection, identity: &Identity, target: &str, store: &BlobStore, files: Files, spec: &Spec, now: u64, secrets: Option<Secrets<'_>>) -> Result<String, SubmitError> {
    let (request, served) = signed_job(identity, target, store, files, spec, now, true, secrets)?;
    let serving = tokio::spawn(serve_blobs(conn.clone(), served));
    let result = start_on(conn, &request).await;
    serving.abort();
    result
}

/// The next frame of the box, within `limit`: a box that stays silent for longer has stopped, and the submitter says so
/// instead of waiting on it (and keeping the lock of its follower).
async fn frame_within(recv: &mut RecvStream, limit: Duration) -> Result<Frame, String> {
    match tokio::time::timeout(limit, recv_frame(recv)).await {
        Ok(frame) => frame,
        Err(_) => Err(format!("the box was silent for {} seconds", limit.as_secs())),
    }
}

async fn start_on(conn: &Connection, request: &Value) -> Result<String, SubmitError> {
    start_on_within(conn, request, Duration::from_secs(FRAME_WAIT_S), Duration::from_secs(START_WAIT_S)).await
}

/// `request` is the message with the signed job. `answer` is the wait for the first words of the box; once it accepted the job it pulls the files and starts the command,
/// which takes the longer wait `work` between two frames.
pub(crate) async fn start_on_within(conn: &Connection, request: &Value, answer: Duration, work: Duration) -> Result<String, SubmitError> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| SubmitError { why: e.to_string(), ran: false })?;
    // a message that did not leave whole starts no job; one that left may have, unless the box says otherwise
    send_json(&mut send, request).await.map_err(|why| SubmitError { why, ran: false })?;
    let mut accepted = false;
    loop {
        match frame_within(&mut recv, if accepted { work } else { answer }).await {
            Err(why) => return Err(SubmitError { why: format!("the connection to the box broke: {why}"), ran: accepted }),
            Ok(Frame::Log(_)) => {}
            Ok(Frame::Json(message)) => match text(&message, "t").unwrap_or("") {
                "accepted" => accepted = true,
                "started" => return text(&message, "job").map(str::to_string).map_err(|why| SubmitError { why, ran: true }),
                "rejected" => return Err(SubmitError { why: format!("the box refused the job: {}", why_of(&message)), ran: false }),
                "failed" => {
                    let ran = message.get("ran").and_then(Value::as_bool).unwrap_or(true);
                    return Err(SubmitError { why: format!("the job failed on the box: {}", why_of(&message)), ran });
                }
                "error" => return Err(SubmitError { why: format!("the box answered with an error: {}", text(&message, "why").unwrap_or("no reason given")), ran: accepted }),
                _ => {}
            },
        }
    }
}

#[cfg(test)]
async fn submit_on(conn: &Connection, store: &BlobStore, request: &Value, out: Option<&Path>, log: &mut (dyn Write + Send)) -> Result<Outcome, SubmitError> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| SubmitError { why: e.to_string(), ran: false })?;
    // a message that did not leave whole starts no job; one that left may have, unless the box says otherwise
    send_json(&mut send, request).await.map_err(|why| SubmitError { why, ran: false })?;
    let mut accepted = false;
    let done = loop {
        match recv_frame(&mut recv).await {
            Err(why) => return Err(SubmitError { why: format!("the connection to the box broke: {why}"), ran: accepted }),
            Ok(Frame::Log(bytes)) => {
                let _ = log.write_all(&bytes);
                let _ = log.flush();
            }
            Ok(Frame::Json(message)) => match text(&message, "t").unwrap_or("") {
                "accepted" => accepted = true,
                "rejected" => return Err(SubmitError { why: format!("the box refused the job: {}", why_of(&message)), ran: false }),
                "failed" => {
                    let ran = message.get("ran").and_then(Value::as_bool).unwrap_or(true);
                    return Err(SubmitError { why: format!("the job failed on the box: {}", why_of(&message)), ran });
                }
                "error" => return Err(SubmitError { why: format!("the box answered with an error: {}", text(&message, "why").unwrap_or("no reason given")), ran: accepted }),
                "done" => break message,
                _ => {}
            },
        }
    };
    let (written, count) = take_outputs(conn, store, &done, out, log).await.map_err(|why| SubmitError { why, ran: true })?;
    let _ = send_json(&mut send, &json!({"t": "bye"})).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(5), send.stopped()).await;
    Ok(outcome_of(&done, count, written))
}

fn outcome_of(done: &Value, files: usize, written: Vec<String>) -> Outcome {
    Outcome {
        status: text(done, "status").unwrap_or("failed").to_string(),
        exit: done.get("exit").and_then(Value::as_i64),
        files,
        seconds: done.get("seconds").and_then(Value::as_u64).unwrap_or(0),
        written,
    }
}

/// The files that the box says the job wrote, taken into the folder `out` (when there is one): the paths and how many.
async fn take_outputs(conn: &Connection, store: &BlobStore, done: &Value, out: Option<&Path>, log: &mut (dyn Write + Send)) -> Result<(Vec<String>, usize), String> {
    let Some(dir) = out else { return Ok((Vec::new(), 0)) };
    let list = match done.get("outputs_file") {
        None => done.get("outputs").and_then(Value::as_array).cloned().unwrap_or_default(),
        Some(file) => {
            let (id, size) = (text(file, "h")?.to_string(), file.get("s").and_then(Value::as_u64).ok_or("the list of the job's files has no size")?);
            if !blobs::valid_id(&id) || size > MAX_OUTPUT_LIST {
                return Err(format!("the list of the job's files is {} MiB; the most is {} MiB", size >> 20, MAX_OUTPUT_LIST >> 20));
            }
            blobs::fetch(conn, store, &[blobs::Want { id: id.clone(), size }], &mut |_done: u64, _total: u64| {}).await?;
            let bytes = store.read(&id, MAX_OUTPUT_LIST as usize)?;
            let _ = fs::remove_file(store.path(&id));
            let list: Value = serde_json::from_slice(&bytes).map_err(|e| format!("the list of the job's files: {e}"))?;
            list.get("files").and_then(Value::as_array).cloned().ok_or("the list of the job's files has no files")?
        }
    };
    if list.len() > MAX_OUTPUT_FILES {
        let _ = writeln!(log, "[mesh] the job wrote {} files; at most {MAX_OUTPUT_FILES} come back, none were taken", list.len());
        return Ok((Vec::new(), 0));
    }
    let bytes = serde_json::to_vec(&json!({"v": 1, "files": list})).unwrap_or_default();
    let manifest = Manifest::parse(&bytes).map_err(|why| format!("the list of the job's files: {why}"))?;
    let total: u64 = manifest.entries.iter().map(|e| e.size).sum();
    if total > MAX_OUTPUT_BYTES {
        let _ = writeln!(log, "[mesh] the files of the job are over {} GiB; none were taken", MAX_OUTPUT_BYTES >> 30);
        return Ok((Vec::new(), 0));
    }
    blobs::make_room(store, total, u64::MAX / 2, &std::collections::HashSet::new())?;
    blobs::fetch(conn, store, &manifest.wants(), &mut |_done: u64, _total: u64| {}).await.map_err(|why| format!("the files of the job: {why}"))?;
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    blobs::materialize(&manifest, store, dir)?;
    // the files are where the job's folder wants them; the second copy in the store goes
    for want in manifest.wants() {
        let _ = fs::remove_file(store.path(&want.id));
    }
    Ok((manifest.entries.iter().map(|e| e.path.clone()).collect(), manifest.entries.len()))
}

// ---------------------------------------------------------------------------------------------------------------
// a job that goes on by itself

/// What the box says of a job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobState {
    /// `running`, or `passed`, `failed`, `cancelled` or `lost`.
    pub status: String,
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
}

/// Opens a stream to the box and sends the signed message that asks `op` of the job `job`.
async fn ask_job(conn: &Connection, identity: &Identity, target: &str, op: &str, job: &str, offset: u64, now: u64) -> Result<(iroh::endpoint::SendStream, iroh::endpoint::RecvStream), Follow> {
    let control = signed::new_control(identity, target, op, job, offset, now).map_err(Follow::Refused)?;
    let envelope = signed::sign_control(identity, &control).map_err(Follow::Refused)?;
    let (mut send, recv) = conn.open_bi().await.map_err(|e| Follow::Broken(e.to_string()))?;
    send_json(&mut send, &json!({"t": "control", "req": envelope})).await.map_err(Follow::Broken)?;
    Ok((send, recv))
}

/// What a box answers that is no answer to the question: a refusal, an error.
fn unwanted(message: &Value) -> Follow {
    let why = text(message, "why").unwrap_or("no reason given");
    match text(message, "t").unwrap_or("") {
        "rejected" => Follow::Refused(format!("the box refused: {why}")),
        "error" => Follow::Refused(format!("the box answered with an error: {why}")),
        other => Follow::Refused(format!("the box answered {other:?}, which this AzCI does not know")),
    }
}

async fn job_state_of(conn: &Connection, identity: &Identity, target: &str, op: &str, job: &str, now: u64) -> Result<JobState, Follow> {
    let (mut send, mut recv) = ask_job(conn, identity, target, op, job, 0, now).await?;
    let _ = send.finish();
    let answer = match tokio::time::timeout(Duration::from_secs(30), recv_json(&mut recv)).await {
        Ok(Ok(answer)) => answer,
        Ok(Err(why)) => return Err(Follow::Broken(why)),
        Err(_) => return Err(Follow::Broken("no answer within 30 seconds".to_string())),
    };
    if text(&answer, "t") != Ok("job-state") {
        return Err(unwanted(&answer));
    }
    Ok(JobState { status: text(&answer, "status").unwrap_or("lost").to_string(), exit: answer.get("exit").and_then(Value::as_i64), seconds: answer.get("seconds").and_then(Value::as_u64).unwrap_or(0) })
}

/// How the job `job` is on the box.
pub async fn job_state(conn: &Connection, identity: &Identity, target: &str, job: &str, now: u64) -> Result<JobState, Follow> {
    job_state_of(conn, identity, target, "status", job, now).await
}

/// Stops the job `job` on the box, and says how it is then.
pub async fn cancel_job(conn: &Connection, identity: &Identity, target: &str, job: &str, now: u64) -> Result<JobState, Follow> {
    job_state_of(conn, identity, target, "cancel", job, now).await
}

/// Follows the job `job` on the box: its log from byte `offset` goes to `log` while it runs, and when it has ended the files it
/// wrote go to `out` (when there is one). A job that ended long ago answers at once with the rest of its log.
#[allow(clippy::too_many_arguments)]
pub async fn attach(
    conn: &Connection,
    identity: &Identity,
    target: &str,
    store: &BlobStore,
    job: &str,
    offset: u64,
    out: Option<&Path>,
    log: &mut (dyn Write + Send),
    now: u64,
) -> Result<Outcome, Follow> {
    let (mut send, mut recv) = ask_job(conn, identity, target, "attach", job, offset, now).await?;
    let mut taken = offset;
    // the stream stays open until the files are here: the box serves them until it hears no more
    let done = loop {
        match recv_frame(&mut recv).await {
            Err(why) => return Err(Follow::Broken(format!("the connection to the box broke: {why}"))),
            Ok(Frame::Log(bytes)) => {
                taken = taken.saturating_add(bytes.len() as u64);
                if taken > MAX_LOG_BYTES {
                    return Err(Follow::Refused(format!("the log of the job is over {} MiB", MAX_LOG_BYTES >> 20)));
                }
                log.write_all(&bytes).map_err(|e| Follow::Refused(format!("the log of the job: {e}")))?;
                let _ = log.flush();
            }
            Ok(Frame::Json(message)) => match text(&message, "t").unwrap_or("") {
                "attached" => {}
                "done" => break message,
                _ => return Err(unwanted(&message)),
            },
        }
    };
    let (written, count) = take_outputs(conn, store, &done, out, log).await.map_err(|why| if conn.close_reason().is_some() { Follow::Broken(why) } else { Follow::Refused(why) })?;
    let _ = send_json(&mut send, &json!({"t": "bye"})).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(5), send.stopped()).await;
    Ok(outcome_of(&done, count, written))
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
