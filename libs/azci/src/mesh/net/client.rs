//! This machine's side of the mesh: asking to join, asking whether a member is there, handing lists over, sending a job.
//!
//! A job goes out as a signed envelope. The serving machine pulls the files it lacks over the same connection, so this side
//! serves the hashes of THIS job and no others (the files of the tree, the list of them, the tools). The log comes back
//! while the job runs, the exit code is the job's, and with an output folder the files the job wrote come back by hash.

use std::{
    collections::HashMap,
    fs,
    io::Write,
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};

use iroh::{endpoint::Connection, Endpoint, EndpointId};
use n0_future::StreamExt;
use serde_json::{json, Value};

use crate::job::Spec;

use super::{
    blobs::{self, BlobStore, Manifest, Served},
    devices::{self, clean_name, Signed},
    endpoint::{self, Lan},
    keys::Identity,
    limits::*,
    pair,
    signed,
    util::{read_capped, s, write_private, Home},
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

/// Keeps the addresses a member was seen at.
pub fn remember(home: &Home, id: &str, addrs: &[SocketAddr]) -> Result<(), String> {
    let mut all = read_hints(home);
    all.insert(id.to_string(), addrs.iter().copied().take(MAX_HINT_ADDRS).collect());
    let map: serde_json::Map<String, Value> = all.into_iter().take(MAX_HINT_IDS).map(|(id, list)| (id, json!(list.iter().map(SocketAddr::to_string).collect::<Vec<_>>()))).collect();
    let bytes = serde_json::to_vec_pretty(&Value::Object(map)).map_err(s)?;
    home.ensure()?;
    write_private(&home.hints_file(), &bytes)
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
    devices::load(home)?.ok_or_else(|| "this machine is in no mesh: `azci mesh serve` on the first machine founds one, `azci join` on the others".to_string())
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
        Some(name) => all.into_iter().find(|t| t.name == name || t.id == name).ok_or_else(|| format!("no member called {name:?}: `azci mesh ls` lists them")),
        None => match all.len() {
            0 => Err("this machine is the only member of its mesh: `azci join` on another machine adds one".to_string()),
            1 => all.into_iter().next().ok_or_else(|| "no member".to_string()),
            _ => Err(format!("more than one member ({}): say which with --on NAME", all.iter().map(|t| t.name.clone()).collect::<Vec<_>>().join(", "))),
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
    match std::process::Command::new("hostname").output() {
        Ok(out) if out.status.success() => clean_name(String::from_utf8_lossy(&out.stdout).trim()),
        _ => "machine".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// joining

/// Where to find a member without the local network's search.
pub struct Direct {
    pub id: EndpointId,
    pub addr: SocketAddr,
}

/// Asks the mesh of the machines on the local network to let this machine join, and waits for a person to accept (or
/// refuse) on one of them. `say` tells the person what is going on. The list that comes back is checked and kept.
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
        let founder = current.list.founder().map_or("?".to_string(), |d| d.name.clone());
        return Err(format!("this machine is a member of the mesh of {founder} already (epoch {}); `azci mesh forget` first if you want another", current.list.epoch));
    }
    let bound = endpoint::bind(identity, relay, if direct.is_some() { Lan::Off } else { Lan::Look }).await?;
    let my_name = name.map_or_else(hostname, clean_name);
    let mut last = "no machine answered".to_string();
    let mut tried = 0;
    let mut candidates: Vec<(EndpointId, Vec<SocketAddr>)> = Vec::new();
    if let Some(direct) = direct {
        candidates.push((direct.id, vec![direct.addr]));
    }
    if let Some(note) = &bound.lan_note {
        last = note.clone();
    }
    let mut events = match &bound.mdns {
        Some(mdns) => Some(mdns.subscribe().await),
        None => None,
    };
    if events.is_some() {
        say("looking for a serving machine on the local network ...");
    }
    let deadline = tokio::time::Instant::now() + FIND_BOX;
    let mut seen: Vec<EndpointId> = Vec::new();
    let result = loop {
        if candidates.is_empty() {
            let Some(stream) = events.as_mut() else { break Err(last) };
            let next = tokio::time::timeout_at(deadline, stream.next()).await;
            match next {
                Ok(Some(iroh_mdns_address_lookup::DiscoveryEvent::Discovered { endpoint_info, .. })) => {
                    let serving = endpoint_info.data.user_data().is_some_and(|u| AsRef::<str>::as_ref(u) == BOX_TAG);
                    if serving && !seen.contains(&endpoint_info.endpoint_id) {
                        seen.push(endpoint_info.endpoint_id);
                        let addrs: Vec<SocketAddr> = endpoint_info.data.ip_addrs().copied().take(MAX_HINT_ADDRS).collect();
                        candidates.push((endpoint_info.endpoint_id, addrs));
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => break Err(if seen.is_empty() { "no serving machine was found on the local network; start `azci mesh serve` on one, or name it with --box ID --at IP:PORT".to_string() } else { last }),
            }
            continue;
        }
        let (id, addrs) = candidates.remove(0);
        tried += 1;
        if tried > MAX_CANDIDATES {
            break Err(last);
        }
        say(&format!("found a serving machine ({}), asking it ...", id.fmt_short()));
        let conn = match endpoint::connect(&bound.endpoint, id, &addrs).await {
            Ok(conn) => conn,
            Err(why) => {
                last = why;
                continue;
            }
        };
        let mut shown = false;
        let mut show = |member: &str, code: &str, fp: &str| {
            shown = true;
            say(&format!("asking \"{member}\" to let this machine (\"{my_name}\") join."));
            say(&format!("  code:         {code}"));
            say(&format!("  fingerprint:  {fp}"));
            say(&format!("Compare the code and the fingerprint with what \"{member}\" shows, then accept there (`azci node accept {my_name}`). The request stays open for {} minutes.", wait.as_secs() / 60));
        };
        let answer = pair::joiner_side(&conn, identity, &my_name, wait, &mut show).await;
        conn.close(0u32.into(), b"joined");
        match answer {
            Ok(envelope) => {
                let list = devices::List::open(&envelope, None)?;
                pair::check_joined(&list, identity, &id.to_string())?;
                let signed = devices::accept(home, &envelope)?;
                let hints: Vec<SocketAddr> = addrs.iter().copied().collect();
                let _ = remember(home, &id.to_string(), &hints);
                break Ok(signed);
            }
            Err(why) => {
                // once the person has seen the request, a "no" or a time-out is the answer, not a reason to try another machine
                if shown {
                    break Err(why);
                }
                last = why;
            }
        }
    };
    bound.endpoint.close().await;
    result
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
            send_json(&mut send, &json!({"t": "list-push", "list": signed.envelope})).await?;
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

/// After a ping: the machine whose list has the higher epoch hands it to the other. Returns a line to say when a list moved.
pub async fn sync_list(conn: &Connection, home: &Home, pong: &Value) -> Option<String> {
    let theirs = pong.get("epoch").and_then(Value::as_u64)?;
    let mine = devices::load(home).ok().flatten()?;
    let (mut send, mut recv) = conn.open_bi().await.ok()?;
    if theirs > mine.list.epoch {
        send_json(&mut send, &json!({"t": "list"})).await.ok()?;
        let _ = send.finish();
        let answer = tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await.ok()?.ok()?;
        let (list, kept) = devices::offer(home, answer.get("list")?).ok()?;
        return kept.then(|| format!("took the list of members at epoch {} (this machine had {})", list.epoch, mine.list.epoch));
    }
    if theirs < mine.list.epoch {
        send_json(&mut send, &json!({"t": "list-push", "list": mine.envelope})).await.ok()?;
        let _ = send.finish();
        let answer = tokio::time::timeout(Duration::from_secs(10), recv_json(&mut recv)).await.ok()?.ok()?;
        return (text(&answer, "t") == Ok("ok")).then(|| format!("handed over the list of members at epoch {} (it had {theirs})", mine.list.epoch));
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// sending a job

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

/// Sends `spec` with `files` to the box on `conn` as a job signed for `target`, writes the log to `log`, and when `out` is
/// a folder brings the files the job wrote into it.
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
    let body = signed::new_body(identity, target, &tree, &spec.to_text(), now).map_err(early)?;
    let envelope = signed::sign(identity, &body).map_err(early)?;
    let serving = tokio::spawn(serve_blobs(conn.clone(), served));
    let result = submit_on(conn, store, &envelope, out, log).await;
    serving.abort();
    result
}

async fn submit_on(conn: &Connection, store: &BlobStore, envelope: &Value, out: Option<&Path>, log: &mut (dyn Write + Send)) -> Result<Outcome, SubmitError> {
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| SubmitError { why: e.to_string(), ran: false })?;
    send_json(&mut send, &json!({"t": "job", "job": envelope})).await.map_err(|why| SubmitError { why, ran: false })?;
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
                "rejected" => return Err(SubmitError { why: format!("the box refused the job: {}", text(&message, "why").unwrap_or("no reason given")), ran: false }),
                "failed" => {
                    let ran = message.get("ran").and_then(Value::as_bool).unwrap_or(true);
                    return Err(SubmitError { why: format!("the job failed on the box: {}", text(&message, "why").unwrap_or("no reason given")), ran });
                }
                "error" => return Err(SubmitError { why: format!("the box answered with an error: {}", text(&message, "why").unwrap_or("no reason given")), ran: accepted }),
                "done" => break message,
                _ => {}
            },
        }
    };
    let status = text(&done, "status").unwrap_or("failed").to_string();
    let exit = done.get("exit").and_then(Value::as_i64);
    let seconds = done.get("seconds").and_then(Value::as_u64).unwrap_or(0);
    let mut count = 0;
    if let Some(dir) = out {
        let list = done.get("outputs").and_then(Value::as_array).cloned().unwrap_or_default();
        if list.len() > MAX_OUTPUT_FILES {
            let _ = writeln!(log, "[mesh] the job wrote {} files; at most {MAX_OUTPUT_FILES} come back, none were taken", list.len());
        } else {
            let bytes = serde_json::to_vec(&json!({"v": 1, "files": list})).unwrap_or_default();
            let manifest = Manifest::parse(&bytes).map_err(|why| SubmitError { why: format!("the list of the job's files: {why}"), ran: true })?;
            let total: u64 = manifest.entries.iter().map(|e| e.size).sum();
            if total > MAX_OUTPUT_BYTES {
                let _ = writeln!(log, "[mesh] the files of the job are over {} GB; none were taken", MAX_OUTPUT_BYTES >> 30);
            } else {
                blobs::make_room(store, total, u64::MAX / 2, &std::collections::HashSet::new()).map_err(|why| SubmitError { why, ran: true })?;
                blobs::fetch(conn, store, &manifest.wants(), &mut |_done: u64, _total: u64| {}).await.map_err(|why| SubmitError { why: format!("the files of the job: {why}"), ran: true })?;
                fs::create_dir_all(dir).map_err(|e| SubmitError { why: format!("{}: {e}", dir.display()), ran: true })?;
                blobs::materialize(&manifest, store, dir).map_err(|why| SubmitError { why, ran: true })?;
                count = manifest.entries.len();
                // the files are where the job's folder wants them; the second copy in the store goes
                for want in manifest.wants() {
                    let _ = fs::remove_file(store.path(&want.id));
                }
            }
        }
    }
    let _ = send_json(&mut send, &json!({"t": "bye"})).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(5), send.stopped()).await;
    Ok(Outcome { status, exit, files: count, seconds })
}

#[cfg(test)]
#[path = "client_test.rs"]
mod tests;
