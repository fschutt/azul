//! The words of the mesh on the command line. Nothing here runs at program start: the endpoint, the key and the network are
//! made inside a command that needs them.
//!
//! ```text
//! azci mesh serve [--name N]            this machine serves: it founds a mesh if it has none, takes jobs, shows requests to join
//! azci join [--name N] [--box ID --at IP:PORT]
//!                                       this machine asks to join; prints its code and fingerprint, waits for a person
//! azci node requests | accept N | refuse N | ask N      (the same words under `azci mesh`, and alone)
//! azci mesh ls | run | revoke N | forget | set | status
//! ```

use std::{
    io::{BufRead, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use serde_json::{json, Value};

use crate::{
    job::{Spec, Store},
    mesh::settings,
    runner,
};

use super::{
    blobs::{self, BlobStore},
    client::{self, Direct, Files, SubmitError},
    devices::{self, clean_name},
    endpoint::{self, Lan},
    exec::{Executor, RunnerExecutor},
    keys::{self, Identity},
    limits::*,
    pair, release,
    serve::{self, Config, Server},
    util::{now_s, s, Home},
};

/// The lines `azci help` adds in a build with the mesh.
pub static HELP: &str = "  azci mesh serve [--name NAME]     on a machine that runs jobs for you: founds a mesh if it has none, shows \"machine xyz wants
                                     to join\", takes jobs. Nothing to configure; machines find each other on the local network
  azci join [--name NAME] [--box ID --at IP:PORT]
                                     on a new machine: asks to join, prints its code and fingerprint, waits (10 minutes) until a
                                     person compares them with the screen of the machine it asked and accepts there
  azci node requests [--json]        on a serving machine: who wants to join, with the code and the fingerprint
  azci node accept NAME              the founder accepts after comparing both screens (`refuse NAME` says no; a member that is
                                     not the founder says `ask NAME`, which sends the request to the founder)
  azci mesh run [--on NAME] [--out DIR] [--use PKG] [--tool NAME] -- '<cmd>'
                                     run the command on a member; the log comes back, the exit code is the job's, the files it
                                     wrote go into DIR. A member that is not there: it runs here, with one line that says so
  azci mesh ls                       the members of the mesh, and whether they are there
  azci mesh revoke NAME              the founder takes a member out (the list gets the next epoch; the member is refused)
  azci mesh forget                   this machine forgets its mesh (not the founder)
  azci mesh set disk-max <size>      the most disk this machine uses for AzCI's caches and for files of jobs: 20480, 512M, 20G
  azci mesh set relay <https://...>|off
                                     a relay of your own (none by default: no public relay is ever asked)
  azci mesh status                   the key of this machine, its mesh, the settings and where they come from
  azci update [--json]               which azci each machine runs, against the newest release the mesh holds for its kind of machine
  azci update --apply                take the newest release from a member of the mesh: signed by the owner key, checked by hash and
                                     size, run once with --version, then swapped in (the old file stays as azci.prev); never a
                                     file that a package manager owns. `--rollback` puts azci.prev back
  azci update --publish FILE [--version V] [--target T]
                                     the founder signs FILE as the release for T (default: the name azci-<T> of the file, else this
                                     machine's kind); the members get it from any member that holds it
  --json                             on join, node requests|accept|refuse|ask, mesh ls|status|set|revoke|forget, update: one line of JSON,
                                     {\"v\":1,...}, an error is {\"v\":1,\"ok\":false,\"error\":...} with exit code 1 (what AzWorkspace reads)";

/// `azci mesh ...`, `azci node requests|accept|refuse|ask ...` and `azci join|requests|accept|refuse ...`.
pub fn command(store: &Store, name: &str, args: &[String]) -> Result<u8, String> {
    let (sub, rest) = if matches!(name, "mesh" | "node") {
        match args.split_first() {
            Some((sub, rest)) => (sub.as_str(), rest),
            None => {
                crate::say(HELP);
                return Ok(0);
            }
        }
    } else {
        (name, args)
    };
    let json_out = rest.iter().any(|a| a == "--json") && matches!(sub, "join" | "requests" | "accept" | "refuse" | "ask" | "revoke" | "forget" | "ls" | "list" | "set" | "status" | "update");
    let result = match sub {
        "serve" => serve_command(store, rest),
        "join" => join_command(rest),
        "requests" => requests_command(rest),
        "accept" | "refuse" | "ask" => decide_command(sub, rest),
        "revoke" => revoke_command(rest),
        "forget" => forget_command(rest),
        "ls" | "list" => ls_command(store, rest),
        "run" => run_command(store, rest),
        "set" => set_command(store, rest),
        "status" => status_command(store, rest),
        "update" => update_command(store, rest),
        "help" | "-h" | "--help" => {
            crate::say(HELP);
            Ok(0)
        }
        other => Err(format!("unknown command `{name} {other}`, see `azci help`")),
    };
    match result {
        // a command that was asked for JSON answers an error in JSON too: one line, exit code 1
        Err(why) if json_out => {
            crate::say(&json!({"v": 1, "ok": false, "error": why}).to_string());
            Ok(1)
        }
        other => other,
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(s)
}

/// The value after a flag, and the arguments without both.
fn take_value(args: &mut Vec<String>, flag: &str) -> Result<Option<String>, String> {
    let Some(at) = args.iter().position(|a| a == flag) else { return Ok(None) };
    if at + 1 >= args.len() {
        return Err(format!("{flag} needs a value"));
    }
    let value = args.remove(at + 1);
    args.remove(at);
    Ok(Some(value))
}

/// Whether `flag` is among the arguments, and the arguments without it.
fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != flag);
    args.len() != before
}

fn short(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

// ---------------------------------------------------------------------------------------------------------------
// serve

fn serve_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let name = take_value(&mut args, "--name")?;
    if let Some(extra) = args.first() {
        return Err(format!("`mesh serve` takes --name NAME only, not {extra:?}"));
    }
    let home = Home::open()?;
    let identity = keys::load_or_create(&home)?;
    let conf = settings::load(store);
    let wanted_name = clean_name(&name.unwrap_or_else(client::hostname));
    let (owner, founded) = match devices::load(&home)? {
        Some(_) => (keys::load_owner(&home)?, false),
        None => {
            if home.owner_key_file().is_file() {
                return Err(format!("{} exists, but this machine has no list of members; move the file away to found a new mesh", home.owner_key_file().display()));
            }
            let owner = keys::create_owner(&home)?;
            devices::found(&home, &owner, &identity, &wanted_name)?;
            (Some(owner), true)
        }
    };
    let signed = client::my_list(&home)?;
    let name = signed.list.find(&identity.id_hex()).map_or(wanted_name, |d| d.name.clone());
    let limit = crate::cache::default_limit(&home.dir);
    let exec: Arc<dyn Executor> = Arc::new(RunnerExecutor { store: store.clone() });
    let id = identity.id_hex();
    let lifetime = Duration::from_secs(conf.request_minutes() * 60);
    let role = if owner.is_some() { "the founder".to_string() } else { format!("a member of the mesh of {}", signed.list.founder().map_or("?", |d| d.name.as_str())) };
    let owner_note = pair::owner_fingerprint(&signed.list.owner_keys);
    let epoch = signed.list.epoch;
    let disk_source = settings::disk_max_source(store);
    let server = Server::new(Config { home, identity, owner, name: name.clone(), exec, store: Some(store.clone()), limit_bytes: limit, request_lifetime: lifetime, quiet: false })?;
    let for_bind = keys::load_or_create(&server.home)?;
    let rt = runtime()?;
    rt.block_on(async move {
        let bound = endpoint::bind(&for_bind, conf.relay.as_deref(), Lan::Announce).await?;
        let port = endpoint::port_of(&bound.endpoint).unwrap_or(0);
        if let Some(note) = &bound.lan_note {
            server.say(&format!("NOTE: {note}"));
        }
        let mut at = String::from("<ip of this machine>");
        for _ in 0..20 {
            let found = bound.endpoint.addr().ip_addrs().find(|a| a.is_ipv4() && !a.ip().is_loopback()).copied();
            if let Some(found) = found {
                at = found.ip().to_string();
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        if founded {
            server.say(&format!("founded a new mesh: this machine (\"{name}\") is its founder and holds the owner key ({}).", server.home.owner_key_file().display()));
        }
        server.say(&format!("AzCI machine \"{name}\" is serving as {role}; the list of members is at epoch {epoch}, owner fingerprint {owner_note}."));
        server.say(&format!("  id {id}, port {port}, disk maximum {} MB ({disk_source})", limit >> 20));
        server.say("  another machine on this network joins with:  azci join");
        server.say(&format!("  without multicast:                         azci join --box {id} --at {at}:{port}"));
        server.say(&format!("A request to join shows here and in `azci node requests`; it stays open {} minutes and is never accepted by itself.", lifetime.as_secs() / 60));
        server.say("Here you can type: accept NAME, refuse NAME, ask NAME, requests, list, quit.");
        let stop = Arc::new(tokio::sync::Notify::new());
        {
            let server = server.clone();
            let stop = stop.clone();
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines() {
                    let Ok(line) = line else { break };
                    if matches!(line.trim(), "quit" | "exit" | "stop") {
                        stop.notify_one();
                        break;
                    }
                    server.console(&line);
                }
            });
        }
        let watching = tokio::spawn(server.clone().watch());
        tokio::select! {
            _ = server.clone().run(bound.endpoint.clone()) => {}
            _ = stop.notified() => {}
        }
        watching.abort();
        server.shutdown();
        bound.endpoint.close().await;
        Ok::<(), String>(())
    })?;
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// join

fn join_command(rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let name = take_value(&mut args, "--name")?;
    let box_id = take_value(&mut args, "--box")?;
    let at = take_value(&mut args, "--at")?;
    if let Some(extra) = args.first() {
        return Err(format!("usage: azci join [--name NAME] [--box ID --at IP:PORT] [--json]; there is no code to give any more (got {extra:?})"));
    }
    let direct = match (box_id, at) {
        (Some(id), Some(at)) => Some(Direct {
            id: id.parse().map_err(|e| format!("--box {id:?} is not an id: {e}"))?,
            addr: at.parse().map_err(|e| format!("--at {at:?} is not an address like 192.168.1.5:4000: {e}"))?,
        }),
        (None, None) => None,
        _ => return Err("--box and --at go together".to_string()),
    };
    let home = Home::open()?;
    let identity = keys::load_or_create(&home)?;
    let store = Store::open_default()?;
    let conf = settings::load(&store);
    let wait = Duration::from_secs(conf.request_minutes() * 60);
    let rt = runtime()?;
    // with --json the waiting lines go to stderr and the one line of the result to stdout
    let mut say = |line: &str| {
        if json_out {
            eprintln!("{line}");
        } else {
            crate::say(line);
        }
    };
    let signed = rt.block_on(client::join(&home, &identity, name.as_deref(), direct, conf.relay.as_deref(), wait, &mut say))?;
    let me = signed.list.find(&identity.id_hex()).map_or("this machine".to_string(), |d| d.name.clone());
    let founder = signed.list.founder().map_or("?".to_string(), |d| d.name.clone());
    if json_out {
        let members: Vec<Value> = signed.list.devices.iter().map(|d| json!({"name": d.name, "role": d.role, "id": d.id})).collect();
        let owner_fingerprint = pair::owner_fingerprint(&signed.list.owner_keys);
        crate::say(&json!({"v": 1, "ok": true, "name": me, "founder": founder, "epoch": signed.list.epoch, "owner_fingerprint": owner_fingerprint, "members": members}).to_string());
        return Ok(0);
    }
    crate::say(&format!("Joined: \"{me}\" is a member of the mesh of {founder} (epoch {}, owner fingerprint {}).", signed.list.epoch, pair::owner_fingerprint(&signed.list.owner_keys)));
    crate::say("Members:");
    for d in &signed.list.devices {
        crate::say(&format!("  {:<20} {}", d.name, d.role));
    }
    crate::say("Next: azci list");
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// requests, accept, refuse, ask

/// The open requests that serving machines on this computer mirrored into the folder, not yet expired.
fn open_requests(home: &Home) -> Vec<Value> {
    let mut all = Vec::new();
    let now = now_s();
    if let Ok(entries) = std::fs::read_dir(home.requests_dir()) {
        for entry in entries.flatten() {
            if entry.path().extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(bytes) = super::util::read_capped(&entry.path(), 64 << 10) else { continue };
            let Ok(value) = serde_json::from_slice::<Value>(&bytes) else { continue };
            if value.get("expires").and_then(Value::as_u64).is_some_and(|at| at > now) {
                all.push(value);
            }
            if all.len() >= MAX_REQUESTS {
                break;
            }
        }
    }
    all.sort_by_key(|v| v.get("expires").and_then(Value::as_u64).unwrap_or(0));
    all
}

/// The open requests to join now, for the window (an empty list when this machine has no mesh folder yet).
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn open_requests_now() -> Vec<Value> {
    Home::open().map(|home| open_requests(&home)).unwrap_or_default()
}

/// What the window does when a person presses a button: writes the decision (`accept`, `refuse` or `ask`) for the request `handle` and
/// returns at once; the serving machine acts within half a second and leaves its answer, which [`take_result`] reads.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn decide_now(handle: &str, verb: &str) -> Result<(), String> {
    if !matches!(verb, "accept" | "refuse" | "ask") {
        return Err(format!("{verb:?} is not a decision"));
    }
    let home = Home::open()?;
    if !open_requests(&home).iter().any(|r| text_of(r, "handle") == handle) {
        return Err(format!("no request to join from {handle:?} is open any more"));
    }
    let result = home.requests_dir().join(format!("{handle}.result"));
    let _ = std::fs::remove_file(&result);
    serve::write_decision(&home, handle, verb, "window")
}

/// The answer of the serving machine to a decision made with [`decide_now`], once it is there: the text, and whether it said ok.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn take_result(handle: &str) -> Option<(bool, String)> {
    let home = Home::open().ok()?;
    let path = home.requests_dir().join(format!("{handle}.result"));
    let bytes = super::util::read_capped(&path, 16 << 10).ok()?;
    let _ = std::fs::remove_file(&path);
    let answer = String::from_utf8_lossy(&bytes).to_string();
    Some(match answer.split_once(": ") {
        Some(("ok", message)) => (true, message.to_string()),
        Some((_, message)) => (false, message.to_string()),
        None => (false, answer),
    })
}

fn text_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("?")
}

fn requests_command(rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("`requests` takes --json only, not {extra:?}"));
    }
    let home = Home::open()?;
    let open = open_requests(&home);
    if json_out {
        // the shape AzWorkspace reads: version 1; every field is text except `founder`, `asked` and `expires`
        crate::say(&serde_json::to_string(&json!({"v": 1, "requests": open})).map_err(s)?);
        return Ok(0);
    }
    if open.is_empty() {
        crate::say("no request to join is open (they show while `azci mesh serve` runs on a member)");
        return Ok(0);
    }
    let now = now_s();
    let mut next: Option<String> = None;
    for r in &open {
        let left = r.get("expires").and_then(Value::as_u64).unwrap_or(0).saturating_sub(now);
        let via = r.get("relayed_by").and_then(Value::as_str).map_or(String::new(), |m| format!(", forwarded by {m}"));
        crate::say(&format!(
            "machine \"{}\" wants to join {}: code {}, fingerprint {} ({} {}, azci {}{via}), {} min left",
            text_of(r, "name"),
            text_of(r, "served_by"),
            text_of(r, "code"),
            text_of(r, "fp"),
            text_of(r, "os"),
            text_of(r, "arch"),
            text_of(r, "azci"),
            left.div_ceil(60),
        ));
        let handle = text_of(r, "handle");
        if r.get("founder").and_then(Value::as_bool) == Some(true) {
            crate::say(&format!("  compare both screens, then:  azci node accept {handle}   or   azci node refuse {handle}"));
            next.get_or_insert_with(|| format!("Next: azci node accept {handle}   (after comparing the code and the fingerprint with the screen of that machine)"));
        } else if r.get("asked").and_then(Value::as_bool) == Some(true) {
            crate::say(&format!("  sent to the founder ({}); its answer comes to the machine that asked", text_of(r, "founder_name")));
        } else {
            crate::say(&format!("  only the founder ({}) accepts: `azci node ask {handle}` sends it there, `azci node refuse {handle}` says no", text_of(r, "founder_name")));
            next.get_or_insert_with(|| format!("Next: azci node ask {handle}"));
        }
    }
    if let Some(line) = next {
        crate::say(&line);
    }
    Ok(0)
}

/// After the founder accepted: when this machine holds a release newer than the azci of the machine that joined, a line that says so.
fn release_hint(home: &Home, open: &[Value], handle: &str) -> Option<String> {
    let asked = open.iter().find(|r| text_of(r, "handle") == handle)?;
    let (os, arch, azci) = (text_of(asked, "os"), text_of(asked, "arch"), text_of(asked, "azci"));
    let signed = devices::load(home).ok()??;
    let held = release::summary(home, &signed.list.owner_keys);
    held.as_object()?
        .iter()
        .filter(|(target, _)| release::target_fits(os, arch, target))
        .filter_map(|(target, what)| Some((target.clone(), what.get("version")?.as_str()?.to_string())))
        .find(|(_, version)| release::newer(version, azci))
        .map(|(target, version)| format!("this machine holds azci {version} for {target}; the new machine runs {azci}: `azci update --apply` there takes it"))
}

fn decide_command(verb: &str, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let [who] = args.as_slice() else { return Err(format!("usage: azci node {verb} NAME [--json]  (`azci node requests` lists the names)")) };
    let home = Home::open()?;
    let handle = clean_name(who).replace('.', "-");
    let open = open_requests(&home);
    if !open.iter().any(|r| text_of(r, "handle") == handle) {
        return Err(format!("no request to join from {who:?} is open (`azci node requests` lists them; a serving machine must be running)"));
    }
    let result = home.requests_dir().join(format!("{handle}.result"));
    let _ = std::fs::remove_file(&result);
    serve::write_decision(&home, &handle, verb, "cli")?;
    let mut waited = Duration::ZERO;
    let answer = loop {
        if let Ok(bytes) = super::util::read_capped(&result, 16 << 10) {
            let _ = std::fs::remove_file(&result);
            break String::from_utf8_lossy(&bytes).to_string();
        }
        if waited >= Duration::from_secs(40) {
            break "error: the serving machine did not answer within 40 seconds; is `azci mesh serve` still running there?".to_string();
        }
        std::thread::sleep(Duration::from_millis(200));
        waited += Duration::from_millis(200);
    };
    let (ok, message) = match answer.split_once(": ") {
        Some(("ok", message)) => (true, message.to_string()),
        Some((_, message)) => (false, message.to_string()),
        None => (false, answer),
    };
    if json_out {
        crate::say(&serde_json::to_string(&json!({"v": 1, "ok": ok, "decision": verb, "request": handle, "message": message})).map_err(s)?);
        return Ok(if ok { 0 } else { 1 });
    }
    if ok {
        crate::say(&message);
        if verb == "accept" {
            if let Some(line) = release_hint(&home, &open, &handle) {
                crate::say(&line);
            }
            crate::say("Next: azci list");
        }
        Ok(0)
    } else {
        Err(message)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// ls

/// The mesh as this machine sees it, with every other member asked now.
pub struct View {
    pub founder: String,
    pub epoch: u64,
    pub fingerprint: String,
    /// One JSON object for each member (`"kind": "mesh"`); a member that did not answer has `"online": false` and `"why"`.
    pub machines: Vec<Value>,
}

/// The mesh of this machine, or `None` when it is in no mesh (nothing is made then: no key, no endpoint).
pub fn view(store: &Store) -> Result<Option<View>, String> {
    let home = Home::open()?;
    let Some(signed) = devices::load(&home)? else { return Ok(None) };
    let identity = keys::load_or_create(&home)?;
    let me = identity.id_hex();
    let founder = signed.list.founder().map_or("?".to_string(), |d| d.name.clone());
    let fingerprint = pair::owner_fingerprint(&signed.list.owner_keys);
    let mut machines: Vec<Value> = Vec::new();
    for d in &signed.list.devices {
        if d.id == me {
            machines.push(json!({
                "kind": "mesh", "name": d.name, "id": d.id, "role": d.role, "this_machine": true, "online": true,
                "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "azci": env!("CARGO_PKG_VERSION"),
                "target": release::target(), "releases": release::summary(&home, &signed.list.owner_keys),
                "epoch": signed.list.epoch, "why": Value::Null,
            }));
        }
    }
    let targets = client::targets(&home, &me)?;
    if !targets.is_empty() {
        let relay = settings::load(store).relay;
        let rt = runtime()?;
        let asked = rt.block_on(async {
            let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
            let mut answers: Vec<(client::Target, Result<(Value, Option<String>), String>)> = Vec::new();
            for target in &targets {
                let answer = async {
                    let conn = endpoint::connect(&bound.endpoint, target.endpoint_id()?, &target.hints).await?;
                    let pong = client::ping(&conn).await;
                    let moved = match &pong {
                        Ok(pong) => client::sync_list(&conn, &home, pong).await,
                        Err(_) => None,
                    };
                    conn.close(0u32.into(), b"ls");
                    pong.map(|pong| (pong, moved))
                }
                .await;
                answers.push((target.clone(), answer));
            }
            bound.endpoint.close().await;
            Ok::<_, String>(answers)
        })?;
        for (target, answer) in asked {
            match answer {
                Ok((pong, moved)) => {
                    let number = |key: &str| pong.get(key).and_then(Value::as_u64).unwrap_or(0);
                    let word = |key: &str| pong.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
                    machines.push(json!({
                        "kind": "mesh", "name": target.name, "id": target.id, "role": target.role, "this_machine": false, "online": true,
                        "os": word("os"), "arch": word("arch"), "cores": number("cores"), "disk_max_mb": number("disk_max_mb"),
                        "free_mb": number("free_mb"), "jobs": number("jobs"), "azci": word("azci"), "epoch": number("epoch"),
                        "target": pong.get("target").cloned().unwrap_or(Value::Null), "releases": pong.get("releases").cloned().unwrap_or(Value::Null),
                        "list_moved": moved, "why": Value::Null,
                    }));
                }
                Err(why) => machines.push(json!({
                    "kind": "mesh", "name": target.name, "id": target.id, "role": target.role, "this_machine": false, "online": false, "why": why,
                })),
            }
        }
    }
    Ok(Some(View { founder, epoch: signed.list.epoch, fingerprint, machines }))
}

/// The lines of a view, as `mesh ls` and `list` show them.
pub fn print_view(view: &View) {
    crate::say(&format!("mesh of {}, list of members at epoch {} (owner fingerprint {})", view.founder, view.epoch, view.fingerprint));
    let text = |m: &Value, key: &str| m.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
    let number = |m: &Value, key: &str| m.get(key).and_then(Value::as_u64).unwrap_or(0);
    for m in &view.machines {
        let (name, role) = (text(m, "name"), text(m, "role"));
        if m.get("this_machine").and_then(Value::as_bool) == Some(true) {
            crate::say(&format!("{name:<16} {role:<8} this machine ({})", short(&text(m, "id"))));
        } else if m.get("online").and_then(Value::as_bool) == Some(true) {
            crate::say(&format!(
                "{name:<16} {role:<8} online   {} {}, {} cores, disk maximum {} MB, {} MB free, {} job(s) running, azci {}, epoch {}",
                text(m, "os"),
                text(m, "arch"),
                number(m, "cores"),
                number(m, "disk_max_mb"),
                number(m, "free_mb"),
                number(m, "jobs"),
                text(m, "azci"),
                number(m, "epoch"),
            ));
            if let Some(line) = m.get("list_moved").and_then(Value::as_str) {
                crate::say(&format!("  {line}"));
            }
        } else {
            crate::say(&format!("{name:<16} {role:<8} offline  ({})", text(m, "why")));
        }
    }
    if view.machines.len() == 1 {
        crate::say("no other member yet");
        crate::say("Next: azci join   (on another machine of yours)");
    }
}

/// Whether the list of members of this machine (read from the file; nothing is asked on the network) has a member of that name.
pub fn is_member(name: &str) -> bool {
    let Ok(home) = Home::open() else { return false };
    matches!(devices::load(&home), Ok(Some(signed)) if signed.list.devices.iter().any(|d| d.name == name))
}

/// The header of a view in JSON, `{"founder":..,"epoch":..,"owner_fingerprint":..}`.
pub fn view_header(view: &View) -> Value {
    json!({"founder": view.founder, "epoch": view.epoch, "owner_fingerprint": view.fingerprint})
}

fn ls_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("`ls` takes --json only, not {extra:?}"));
    }
    let Some(view) = view(store)? else {
        return Err("this machine is in no mesh: `azci mesh serve` on the first machine founds one, `azci join` on the others".to_string());
    };
    if json_out {
        // version 1: {"v":1,"mesh":{...},"machines":[...]}; a machine that did not answer has "online":false and "why"
        crate::say(&json!({"v": 1, "mesh": view_header(&view), "machines": view.machines}).to_string());
        return Ok(0);
    }
    print_view(&view);
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// revoke, forget

fn revoke_command(rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let [key] = args.as_slice() else { return Err("usage: azci mesh revoke NAME [--json]".to_string()) };
    let home = Home::open()?;
    let identity = keys::load_or_create(&home)?;
    let owner = keys::load_owner(&home)?.ok_or("only the founder (the machine with the owner key) removes a member")?;
    let signed = client::my_list(&home)?;
    let mut list = signed.list.clone();
    let gone = list.remove(key)?;
    let committed = devices::commit(&home, &owner, &list)?;
    if !json_out {
        crate::say(&format!("revoked \"{}\" ({}); the list of members is at epoch {}. The machine is refused from its next connection.", gone.name, short(&gone.id), committed.list.epoch));
    }
    let store = Store::open_default()?;
    let relay = settings::load(&store).relay;
    let rt = runtime()?;
    let skip = vec![identity.id_hex(), gone.id.clone()];
    let pushed = rt.block_on(async {
        let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
        let pushed = client::push_list(&bound.endpoint, &home, &committed, &skip).await;
        bound.endpoint.close().await;
        Ok::<_, String>(pushed)
    })?;
    if json_out {
        let handed: Vec<Value> = pushed.iter().map(|(name, outcome)| json!({"name": name, "ok": outcome.is_ok(), "why": outcome.as_ref().err()})).collect();
        crate::say(&json!({"v": 1, "ok": true, "kind": "mesh", "removed": gone.name, "id": gone.id, "epoch": committed.list.epoch, "handed_to": handed}).to_string());
        return Ok(0);
    }
    for (name, outcome) in pushed {
        match outcome {
            Ok(()) => crate::say(&format!("  {name} has the new list")),
            Err(why) => crate::say(&format!("  {name} could not be reached ({why}); it takes the list when it next talks to a machine that has it")),
        }
    }
    Ok(0)
}

fn forget_command(rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("`forget` takes --json only, not {extra:?}"));
    }
    let home = Home::open()?;
    if home.owner_key_file().is_file() {
        return Err("this machine holds the owner key: it is the founder, and a mesh without its founder cannot change any more (moving the key is not built yet)".to_string());
    }
    let file = home.members_file();
    let had = file.is_file();
    if had {
        std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    if json_out {
        crate::say(&json!({"v": 1, "ok": true, "forgot": had}).to_string());
    } else if had {
        crate::say("this machine forgot its mesh. The founder still lists it until `azci mesh revoke` is run there.");
    } else {
        crate::say("this machine is in no mesh");
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// set, status

fn set_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    match args.as_slice() {
        [key, value] if key == "disk-max" => {
            let asked = settings::parse_size_mb(value)?;
            let (mb, note) = settings::clamp_disk_mb(asked, &store.root);
            if let Some(note) = &note {
                eprintln!("AzCI: {note}");
            }
            settings::set(store, "disk", "max_mb", &mb.to_string())?;
            if json_out {
                crate::say(&json!({"v": 1, "ok": true, "key": "disk-max", "mb": mb, "changed_by": note, "file": settings::file(store).display().to_string()}).to_string());
            } else {
                crate::say(&format!("disk maximum: {mb} MB (written to {}; the variable AZCI_CACHE_MAX_MB, when set, still wins)", settings::file(store).display()));
            }
            Ok(0)
        }
        [key, value] if key == "relay" => {
            let shown = if value == "off" {
                settings::set(store, "mesh", "relay", "\"\"")?;
                None
            } else if value.starts_with("https://") && value.len() <= 300 && !value.contains(['"', '\\', '\n']) {
                settings::set(store, "mesh", "relay", &format!("\"{value}\""))?;
                Some(value.clone())
            } else {
                return Err("a relay is an https:// address, or `off`".to_string());
            };
            if json_out {
                crate::say(&json!({"v": 1, "ok": true, "key": "relay", "relay": shown}).to_string());
            } else {
                match &shown {
                    Some(value) => crate::say(&format!("relay: {value} (every member must name it)")),
                    None => crate::say("relay: off"),
                }
            }
            Ok(0)
        }
        _ => Err("usage: azci mesh set disk-max <size> | azci mesh set relay <https://...>|off  [--json]".to_string()),
    }
}

fn status_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("`status` takes --json only, not {extra:?}"));
    }
    let home = Home::open()?;
    let id = if home.key_file().is_file() { Some(keys::load_or_create(&home)?.id_hex()) } else { None };
    let signed = devices::load(&home)?;
    let founder_here = home.owner_key_file().is_file();
    let limit = crate::cache::default_limit(&home.dir);
    let source = settings::disk_max_source(store);
    let conf = settings::load(store);
    if json_out {
        let role = if founder_here { "founder" } else { "member" };
        let mesh = signed.as_ref().map(|signed| {
            let founder: Option<String> = signed.list.founder().map(|d| d.name.clone());
            let members = signed.list.devices.len();
            let owner_fingerprint = pair::owner_fingerprint(&signed.list.owner_keys);
            json!({"founder": founder, "role": role, "members": members, "epoch": signed.list.epoch, "owner_fingerprint": owner_fingerprint})
        });
        crate::say(&json!({
            "v": 1, "folder": home.dir.display().to_string(), "id": id, "mesh": mesh,
            "disk_max_mb": limit >> 20, "disk_max_source": source, "disk_floor_mb": settings::MIN_DISK_MB, "disk_ceiling_percent": settings::MAX_DISK_PERCENT,
            "relay": conf.relay, "request_minutes": conf.request_minutes(),
        }).to_string());
        return Ok(0);
    }
    crate::say(&format!("folder of the mesh:  {}", home.dir.display()));
    match &id {
        Some(id) => crate::say(&format!("id of this machine:  {id}")),
        None => crate::say("id of this machine:  none yet (made by the first `mesh serve` or `join`)"),
    }
    match &signed {
        Some(signed) => {
            let founder = signed.list.founder().map_or("?".to_string(), |d| d.name.clone());
            let role = if founder_here { "the founder (holds the owner key)" } else { "a member" };
            crate::say(&format!(
                "mesh:                of {founder}, this machine is {role}; {} members, epoch {}, owner fingerprint {}",
                signed.list.devices.len(),
                signed.list.epoch,
                pair::owner_fingerprint(&signed.list.owner_keys)
            ));
        }
        None => crate::say("mesh:                none (`azci mesh serve` founds one, `azci join` asks to join one)"),
    }
    crate::say(&format!("disk maximum:        {} MB, from {source} (floor {} MB, ceiling {} percent of the disk)", limit >> 20, settings::MIN_DISK_MB, settings::MAX_DISK_PERCENT));
    crate::say(&format!("relay:               {}", conf.relay.clone().unwrap_or_else(|| "none (local network only)".to_string())));
    crate::say(&format!("requests stay open:  {} minutes", conf.request_minutes()));
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// update

/// `azci update`: what each machine runs; `--apply` takes the newest release of the mesh for this machine; `--rollback`; `--publish`.
fn update_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let (apply, rollback) = (take_flag(&mut args, "--apply"), take_flag(&mut args, "--rollback"));
    let publish = take_value(&mut args, "--publish")?;
    let (version, target) = (take_value(&mut args, "--version")?, take_value(&mut args, "--target")?);
    if let Some(extra) = args.first() {
        return Err(format!("usage: azci update [--json] | --apply | --rollback | --publish FILE [--version V] [--target T]; not {extra:?}"));
    }
    if usize::from(apply) + usize::from(rollback) + usize::from(publish.is_some()) > 1 {
        return Err("--apply, --rollback and --publish are three different things: one at a time".to_string());
    }
    if (version.is_some() || target.is_some()) && publish.is_none() {
        return Err("--version and --target go with --publish".to_string());
    }
    if let Some(file) = publish {
        return publish_release(&file, version, target, json_out);
    }
    if rollback {
        let exe = std::env::current_exe().map_err(s)?;
        let prev = release::rollback(&exe)?;
        if json_out {
            crate::say(&json!({"v": 1, "ok": true, "rolled_back": true, "file": exe.display().to_string(), "previous": prev.display().to_string()}).to_string());
        } else {
            crate::say(&format!("went back: {} is the file that was {}; the one that ran is {} now", exe.display(), prev.display(), prev.display()));
        }
        return Ok(0);
    }
    if apply {
        return apply_update(store, json_out);
    }
    let Some(view) = view(store)? else {
        return Err("this machine is in no mesh: `azci mesh serve` on the first machine founds one, `azci join` on the others".to_string());
    };
    let states = release::states(&view.machines);
    if json_out {
        // version 1: {"v":1,"mesh":{...},"machines":[{name,azci,target,latest,state,why,this_machine}]}
        crate::say(&json!({"v": 1, "mesh": view_header(&view), "machines": states}).to_string());
        return Ok(0);
    }
    let text = |m: &Value, key: &str| m.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
    crate::say(&format!("mesh of {}: the azci of each machine, and the newest release the mesh holds for its kind of machine", view.founder));
    for m in &states {
        let line = format!("{:<16} {:<10} {:<28} {}", text(m, "name"), text(m, "azci"), text(m, "target"), text(m, "state"));
        match m.get("why").and_then(Value::as_str) {
            Some(why) => crate::say(&format!("{line}  ({why})")),
            None => crate::say(&line),
        }
    }
    let behind: Vec<&Value> = states.iter().filter(|m| text(m, "state") == "behind").collect();
    let nothing_held = states.iter().all(|m| m.get("latest").is_none_or(Value::is_null));
    if let Some(m) = behind.iter().find(|m| m.get("this_machine").and_then(Value::as_bool) == Some(true)) {
        crate::say(&format!("Next: azci update --apply   (this machine runs {}, the mesh holds {})", text(m, "azci"), text(m, "latest")));
    } else if let Some(m) = behind.first() {
        crate::say(&format!("Next: azci update --apply   (on {}, which runs {}; the mesh holds {})", text(m, "name"), text(m, "azci"), text(m, "latest")));
    } else if nothing_held && Home::open().is_ok_and(|home| home.owner_key_file().is_file()) {
        crate::say("Next: azci update --publish FILE   (the azci file for each kind of machine; the name azci-<target> says which)");
    }
    Ok(0)
}

fn publish_release(file: &str, version: Option<String>, target: Option<String>, json_out: bool) -> Result<u8, String> {
    let home = Home::open()?;
    let owner = keys::load_owner(&home)?.ok_or("only the founder (the machine with the owner key) publishes a release")?;
    let file = std::path::absolute(file).map_err(s)?;
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let target = target.or_else(|| release::target_of_file_name(&name)).unwrap_or_else(|| release::target().to_string());
    let version = match version {
        Some(version) => version,
        None if target == release::target() => release::version_of(&file)?,
        None => return Err(format!("name the version with --version: this machine cannot run a file for {target}")),
    };
    let (_, published) = release::publish(&home, &owner, &file, &version, &target)?;
    if json_out {
        crate::say(&json!({"v": 1, "ok": true, "published": {"version": published.version, "target": published.target, "id": published.id, "size": published.size}}).to_string());
    } else {
        crate::say(&format!(
            "published azci {} for {} ({} bytes, {}). A member gets it from any member that holds it, with `azci update --apply`.",
            published.version, published.target, published.size, published.id
        ));
        crate::say("Next: azci update   (shows which machine is behind)");
    }
    Ok(0)
}

/// `azci update --apply`: asks the members, takes the first release for this machine that is newer than this program, checks it and swaps.
fn apply_update(store: &Store, json_out: bool) -> Result<u8, String> {
    let home = Home::open()?;
    let identity = keys::load_or_create(&home)?;
    let signed = client::my_list(&home)?;
    let pinned = signed.list.owner_keys.clone();
    let (mine, current) = (release::target(), env!("CARGO_PKG_VERSION"));
    let exe = std::env::current_exe().map_err(s)?;
    if let Some(who) = release::owned_by(&exe) {
        return Err(format!("{} belongs to {who}; update it with that, not with `azci update`", exe.display()));
    }
    let targets = client::targets(&home, &identity.id_hex())?;
    if targets.is_empty() {
        return Err("this mesh has no other member to take a release from".to_string());
    }
    let relay = settings::load(store).relay;
    let rt = runtime()?;
    let (got, notes) = rt.block_on(async {
        let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
        let blob_store = BlobStore::open(home.blobs_dir())?;
        let mut got: Option<(release::Release, Value, String)> = None;
        let mut notes: Vec<String> = Vec::new();
        for target in &targets {
            let attempt = async {
                let conn = endpoint::connect(&bound.endpoint, target.endpoint_id()?, &target.hints).await?;
                let Some(envelope) = client::ask_release(&conn, mine).await? else {
                    conn.close(0u32.into(), b"none");
                    return Ok::<_, String>(None);
                };
                let found = release::Release::open(&envelope, &pinned)?;
                if found.target != mine || !release::newer(&found.version, current) {
                    conn.close(0u32.into(), b"none");
                    return Ok(None);
                }
                blobs::fetch(&conn, &blob_store, &[blobs::Want { id: found.id.clone(), size: found.size }], &mut |_done: u64, _total: u64| {}).await?;
                conn.close(0u32.into(), b"done");
                Ok(Some((found, envelope)))
            }
            .await;
            match attempt {
                Ok(Some((found, envelope))) => {
                    got = Some((found, envelope, target.name.clone()));
                    break;
                }
                Ok(None) => {}
                Err(why) => notes.push(format!("{}: {why}", target.name)),
            }
        }
        bound.endpoint.close().await;
        Ok::<_, String>((got, notes))
    })?;
    for note in &notes {
        eprintln!("AzCI: {note}");
    }
    let Some((found, envelope, from)) = got else {
        if json_out {
            crate::say(&json!({"v": 1, "ok": true, "updated": false, "version": current, "target": mine, "why": "no member holds a newer release for this machine", "notes": notes}).to_string());
        } else {
            crate::say(&format!("azci {current} ({mine}) is the newest that a member of the mesh holds for this machine"));
        }
        return Ok(0);
    };
    let blob = BlobStore::open(home.blobs_dir())?.path(&found.id);
    let prev = release::install(&blob, &exe, &found)?;
    // this machine holds it now and hands it on
    let _ = release::keep(&home, &envelope, &found, Some(&blob));
    let _ = std::fs::remove_file(&blob);
    if json_out {
        crate::say(&json!({"v": 1, "ok": true, "updated": true, "from": current, "to": found.version, "source": from, "file": exe.display().to_string(), "previous": prev.display().to_string()}).to_string());
    } else {
        crate::say(&format!("updated azci {current} -> {} (from {from}): {}", found.version, exe.display()));
        crate::say(&format!("the old file is {}; `azci update --rollback` puts it back. A running `azci mesh serve` keeps the old version until it is started again.", prev.display()));
        crate::say("Next: azci --version");
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// run

/// `--on NAME` and `--out DIR`, taken out of the arguments before `--`.
fn take_run_flags(args: &[String]) -> Result<(Option<String>, Option<PathBuf>, Vec<String>), String> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let (mut on, mut out, mut rest) = (None, None, Vec::new());
    let mut at = 0;
    while at < args.len() {
        if at < end && (args[at] == "--on" || args[at] == "--out") {
            let value = args.get(at + 1).filter(|_| at + 1 < end).ok_or_else(|| format!("{} needs a value", args[at]))?;
            if args[at] == "--on" {
                on = Some(value.clone());
            } else {
                out = Some(PathBuf::from(value));
            }
            at += 2;
            continue;
        }
        rest.push(args[at].clone());
        at += 1;
    }
    Ok((on, out, rest))
}

/// The exit code of a job that ended with `status` and `exit`.
pub fn exit_code(status: &str, exit: Option<i64>) -> u8 {
    match (status, exit) {
        ("passed", _) => 0,
        (_, Some(code)) => code.clamp(1, 255) as u8,
        _ => 1,
    }
}

fn run_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let (on, out, args) = take_run_flags(rest)?;
    let mut run = crate::parse_run(&args)?;
    if run.json || run.and_wait {
        return Err("--json and --and-wait are for a job on this machine: `mesh run` streams the log and returns the job's exit code".to_string());
    }
    let wanted = &run.wanted;
    if !wanted.names.is_empty() || wanted.repository.is_some() || wanted.environment.is_some() || wanted.store.is_some() {
        return Err("no secret goes to another machine: the mesh sends none (see the note M-PQ). Run the job here, or take the secret out of the job".to_string());
    }
    let home = Home::open()?;
    let identity = keys::load_or_create(&home)?;
    let target = client::target_named(&home, &identity.id_hex(), on.as_deref())?;
    let checkout = runner::checkout_root()?;
    crate::github::add(&mut run.spec.variables, &checkout);
    let tools = crate::tool_use::fetch_for_job(store, &run.tools, &mut run.wanted)?;
    run.spec.tools.extend(tools);
    let names = runner::checkout_files(&checkout)?;
    eprintln!("AzCI: hashing {} files of the checkout ...", names.len());
    let (manifest, paths) = blobs::build_manifest(&checkout, &names)?;
    let tool_files: Vec<(String, PathBuf)> = run.spec.tools.iter().map(|used| (used.digest.clone(), crate::tool_use::blob(store, used))).collect();
    let relay = settings::load(store).relay;
    let rt = runtime()?;
    let files = Files { manifest, paths, tools: tool_files };
    let attempt = rt.block_on(offload(&home, &identity, &target, relay.as_deref(), files, &run.spec, out.as_deref()));
    match attempt {
        Ok(outcome) => {
            eprintln!(
                "AzCI: {}: {}{}, {} s there{}",
                target.name,
                outcome.status,
                outcome.exit.map_or(String::new(), |c| format!(" (exit {c})")),
                outcome.seconds,
                if outcome.files > 0 { format!(", {} file(s) back", outcome.files) } else { String::new() }
            );
            Ok(exit_code(&outcome.status, outcome.exit))
        }
        Err(SubmitError { why, ran: false }) => {
            eprintln!("AzCI: {} is not used: {why}; running here", target.name);
            run_here(store, &run.spec, &checkout, out.as_deref())
        }
        Err(SubmitError { why, ran: true }) => Err(format!("{why}. The job began on {} and is NOT run again here", target.name)),
    }
}

async fn offload(home: &Home, identity: &Identity, target: &client::Target, relay: Option<&str>, files: Files, spec: &Spec, out: Option<&Path>) -> Result<client::Outcome, SubmitError> {
    let early = |why: String| SubmitError { why, ran: false };
    let bound = endpoint::bind(identity, relay, Lan::Look).await.map_err(early)?;
    let connected = endpoint::connect(&bound.endpoint, target.endpoint_id().map_err(early)?, &target.hints).await;
    let conn = match connected {
        Ok(conn) => conn,
        Err(why) => {
            bound.endpoint.close().await;
            return Err(early(why));
        }
    };
    let store = BlobStore::open(home.blobs_dir()).map_err(early)?;
    let mut stdout = std::io::stdout();
    let result = client::submit(&conn, identity, &target.id, &store, files, spec, out, now_s(), &mut stdout).await;
    conn.close(0u32.into(), b"done");
    bound.endpoint.close().await;
    result
}

/// The job on this machine, as the fallback of a member that is not there: the same executor, the same log, the same outputs.
fn run_here(store: &Store, spec: &Spec, checkout: &Path, out: Option<&Path>) -> Result<u8, String> {
    let exec = RunnerExecutor { store: store.clone() };
    let mut running = exec.start(spec, &mut |work: &Path| runner::copy_checkout(checkout, work))?;
    let mut stdout = std::io::stdout();
    let finished = loop {
        let bytes = running.log();
        if !bytes.is_empty() {
            let _ = stdout.write_all(&bytes);
            let _ = stdout.flush();
        }
        if let Some(finished) = running.finished() {
            let rest = running.log();
            let _ = stdout.write_all(&rest);
            let _ = stdout.flush();
            break finished;
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    if let Some(dir) = out {
        for name in &finished.outputs {
            let target = dir.join(name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            std::fs::copy(finished.work.join(name), &target).map_err(|e| format!("{}: {e}", target.display()))?;
        }
    }
    Ok(exit_code(&finished.status, finished.exit.map(i64::from)))
}

#[cfg(test)]
#[path = "cli_test.rs"]
mod tests;
