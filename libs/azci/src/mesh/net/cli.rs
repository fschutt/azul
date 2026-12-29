//! The words of the mesh on the command line. Nothing here runs at program start: the endpoint, the key and the network are
//! made inside a command that needs them.
//!
//! ```text
//! azci mesh serve [--name N] [--port P] this machine serves in this terminal: it founds a mesh if it has none, takes jobs, shows requests
//!                                       to join
//! azci network create NAME [--name M]   this machine makes the network NAME and installs its listener service; the unit runs the
//!                                       hidden `azci __serve`
//! azci network [--json]                 the name, the short id and the machines of the network of this machine
//! azci network remove MACHINE           the machine with the owner key takes a machine out of the list
//! azci network role MACHINE agent       .. or makes it an agent: it sends runs and takes none
//! azci leave                            this machine leaves its network
//! azci set port N                       the UDP port of the listener service
//! azci join NAME [--lan | --ssh USER@HOST | --at ID@IP:PORT] [--id SHORT] [--name M]
//!                                       this machine asks to join the network NAME; prints its code and fingerprint, waits for a person
//! azci node requests | accept N | refuse N | ask N      (the same words under `azci mesh`, and alone)
//! azci mesh ls | set | status
//! azci run --node NAME [--out DIR] -- '<cmd>'      a job on a member (the verb of every node): a job of this machine that follows it there
//! azci status --node NAME                           how the member is, and the jobs of this machine that run on it
//! ```

use std::{io::BufRead, sync::Arc, time::Duration};

use azlin_update_flow::{
    flow::Report,
    lock::Turn,
    rollout::{self, AfterFault, Step, Turnout},
};
use serde_json::{json, Value};

use crate::{
    args::take_flag,
    clock::now_s,
    job::Store,
    log_keep,
    machine_update::{self, Files, ThisMachine},
    mesh::{firewall, listener, settings},
    textfmt::id12,
};

use super::{
    blobs::BlobStore,
    client::{self, Caller},
    custody,
    endpoint::{self, Lan},
    exec::{Executor, RunnerExecutor},
    keys::{self, Identity, Owner},
    members::{self, clean_name, Role},
    names, network, pair, relay, release,
    parts::Parts,
    serve::{self, Config, Server},
    update_net::Members,
    util::{s, Home},
};

/// `azci mesh ...`, `azci node requests|accept|refuse|ask ...` and `azci join|requests|accept|refuse ...`.
pub fn command(store: &Store, name: &str, args: &[String]) -> Result<u8, String> {
    let (sub, rest) = if name == "network" && args.first().is_none_or(|a| a.starts_with("--")) {
        ("show", args)
    } else if matches!(name, "mesh" | "node" | "network") {
        match args.split_first() {
            Some((sub, rest)) => (sub.as_str(), rest),
            None => {
                crate::say(&crate::help::text_of(name));
                return Ok(0);
            }
        }
    } else {
        (name, args)
    };
    let json_out = rest.iter().any(|a| a == "--json") && matches!(sub, "join" | "requests" | "accept" | "refuse" | "ask" | "leave" | "ls" | "list" | "set" | "status" | "update" | "create" | "show" | "remove" | "role" | "defaults");
    let result = match sub {
        "serve" => serve_command(store, rest),
        "__serve" => daemon_command(store, rest),
        "__join" => super::over_ssh::command(store, rest),
        "create" if name == "network" => network::create_command(store, rest),
        "show" if name == "network" => network::show_command(rest),
        "remove" if name == "network" => network::remove_command(store, rest),
        "role" if name == "network" => network::role_command(store, rest),
        "defaults" if name == "network" => network::defaults_command(store, rest),
        _ if name == "network" => Err(format!("usage: azci network [--json]; azci network create NAME; azci network remove MACHINE; azci network role MACHINE agent|member; azci network defaults; azci join NAME; azci leave; not `network {sub}`")),
        "join" => network::join_command(store, rest),
        "leave" => network::leave_command(store, rest),
        "requests" => requests_command(rest),
        "accept" | "refuse" | "ask" => decide_command(sub, rest),
        "ls" | "list" => ls_command(store, rest),
        "set" => set_command(store, rest),
        "status" => status_command(store, rest),
        "update" => update_command(store, rest),
        "help" | "-h" | "--help" => {
            crate::say(&crate::help::text_of(name));
            Ok(0)
        }
        "create" | "revoke" | "forget" if name == "mesh" => Err(format!("azci mesh {sub} is {}", match sub {
            "create" => "azci network create NAME",
            "revoke" => "azci network remove MACHINE",
            _ => "azci leave",
        })),
        other => Err(format!("unknown command `{name} {other}`, see `azci help`")),
    };
    match result {
        // a command that was asked for JSON answers an error in JSON too: one line, exit code 1
        Err(why) if json_out => {
            crate::say_json(&json!({"v": 1, "ok": false, "error": why}));
            Ok(1)
        }
        other => other,
    }
}

pub(super) fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().map_err(s)
}

/// The value after a flag, and the arguments without both.
pub(super) fn take_value(args: &mut Vec<String>, flag: &str) -> Result<Option<String>, String> {
    let Some(at) = args.iter().position(|a| a == flag) else { return Ok(None) };
    if at + 1 >= args.len() {
        return Err(format!("{flag} needs a value"));
    }
    let value = args.remove(at + 1);
    args.remove(at);
    Ok(Some(value))
}

// ---------------------------------------------------------------------------------------------------------------
// serve

/// How one serving process differs from another.
struct Serve {
    /// The name of this machine when it founds a network.
    name: Option<String>,
    /// A fixed UDP port; `None`: the system picks one.
    port: Option<u16>,
    /// A machine in no network founds one (`mesh serve`); the listener service never does.
    found: bool,
    /// A person types at the console of the process (`mesh serve`); the service has none.
    console: bool,
    /// The process renews the file `listening` of the mesh folder (the service).
    beat: bool,
}

/// The value of `--port`, in the range a setting may have.
fn take_port(args: &mut Vec<String>) -> Result<Option<u16>, String> {
    let Some(text) = take_value(args, "--port")? else { return Ok(None) };
    port_in_range(&text).map(Some)
}

fn port_in_range(text: &str) -> Result<u16, String> {
    match text.parse::<u16>() {
        Ok(port) if port >= settings::LEAST_PORT => Ok(port),
        _ => Err(format!("{text:?} is not a port: write a whole number from {} to {}", settings::LEAST_PORT, u16::MAX)),
    }
}

/// `azci mesh serve [--name N] [--port P]`: the listener in this terminal.
fn serve_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let name = take_value(&mut args, "--name")?;
    let port = take_port(&mut args)?;
    if let Some(extra) = args.first() {
        return Err(format!("`mesh serve` takes --name NAME and --port N only, not {extra:?}"));
    }
    let home = Home::open()?;
    if let Some(port) = listener::running_port(&home, now_s()) {
        return Err(format!("the listener service of this machine serves already, on UDP port {port}; `{}` stops it", listener::REMOVE_WORD));
    }
    serve_loop(store, Serve { name, port, found: true, console: true, beat: false })
}

/// The hidden word the unit of the listener runs: wait until the machine is in a network, then serve on the fixed port.
fn daemon_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let port = take_port(&mut args)?;
    if let Some(extra) = args.first() {
        return Err(format!("`__serve` takes --port N only, not {extra:?}"));
    }
    let home = Home::open()?;
    let port = port.unwrap_or_else(|| settings::load(store).listener_port());
    let mut said = false;
    while !listener::has_network(&home) {
        if !said {
            crate::say(&match (members::load(&home), network::Unnamed::of(&home)) {
                (Err(why), _) | (Ok(_), Err(why)) => why,
                (Ok(_), Ok(network::Unnamed::Nothing)) => "waiting for a network: azci network create NAME, or azci join NAME".to_string(),
                (Ok(_), Ok(network::Unnamed::Rest)) => network::name_lost(&home),
            });
            said = true;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    serve_loop(store, Serve { name: None, port: Some(port), found: false, console: false, beat: true })
}

/// Makes the owner key and the list of members, with this machine as the founder.
fn found_here(home: &Home, identity: &Identity, name: &str) -> Result<Owner, String> {
    // First, and before a key is made: the owner key that is here can be the one of the list that is left.
    match network::Unnamed::of(home)? {
        network::Unnamed::Nothing => {}
        network::Unnamed::Rest => return Err(network::name_lost(home)),
    }
    if home.owner_key_file().is_file() {
        return Err(format!("{} exists, but this machine has no list of members; move the file away to found a new mesh", home.owner_key_file().display()));
    }
    let owner = keys::create_owner(home)?;
    members::found(home, &owner, identity, name, names::DEFAULT_NAME)?;
    Ok(owner)
}

fn serve_loop(store: &Store, how: Serve) -> Result<u8, String> {
    let home = if how.console { Home::open()? } else { Home::open_quietly()? };
    let identity = keys::load_or_create(&home)?;
    let conf = settings::load(store);
    let wanted_name = clean_name(&how.name.clone().unwrap_or_else(client::hostname));
    let (owner, founded) = match members::load(&home)? {
        Some(_) => (keys::load_owner(&home)?, false),
        None if !how.found => return Err(client::no_network(&home)),
        None => (Some(found_here(&home, &identity, &wanted_name)?), true),
    };
    let view = client::my_view(&home)?;
    let name = view.find(&identity.id()).map_or(wanted_name, |member| member.name.clone());
    let limit = crate::cache::default_limit(&home.dir);
    let exec: Arc<dyn Executor> = Arc::new(RunnerExecutor { store: store.clone() });
    let (id, dial) = (identity.id_text(), identity.dial().to_string());
    let lifetime = Duration::from_secs(conf.request_minutes() * 60);
    let role = if owner.is_some() { "the machine that holds the owner key".to_string() } else { format!("a member of {}", view.name) };
    let owner_note = pair::owner_fingerprint(&view.owner);
    let epoch = view.serial;
    let (net_name, net_id) = (view.name.clone(), view.short_id());
    let disk_source = settings::disk_max_source(store);
    let server = Server::new(Config { home, identity, owner, name: name.clone(), exec, store: Some(store.clone()), limit_bytes: limit, request_lifetime: lifetime, quiet: false })?;
    let for_bind = keys::load_or_create(&server.home)?;
    let rt = runtime()?;
    let ended = rt.block_on(async move {
        let bound = endpoint::bind_announcing(&for_bind, conf.relay.as_deref(), how.port, &net_name, &net_id).await?;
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
        let mut parts = Parts::default();
        if how.beat {
            let server = server.clone();
            parts.start("its sign of life", async move {
                loop {
                    // drop: a listener whose sign of life is not written is shown as one that does not run
                    let _ = listener::write_beat(&server.home, port, &server.lets_in());
                    tokio::time::sleep(Duration::from_secs(listener::BEAT_S)).await;
                }
            });
        }
        if founded {
            server.say(&format!("created the network {net_name} (id {net_id}): this machine (\"{name}\") holds its owner key ({}).", server.home.owner_key_file().display()));
        }
        server.say(&format!("AzCI machine \"{name}\" is serving as {role}; the list of members is at epoch {epoch}, owner fingerprint {owner_note}."));
        server.say(&format!("  id {id}, port {port}, disk maximum {} MiB ({disk_source})", limit >> 20));
        server.say(&format!("  another machine on this network joins with:  azci join {net_name} --lan"));
        server.say(&format!("  without multicast:                         azci join {net_name} --at {dial}@{at}:{port}"));
        server.say(&format!("A request to join shows here and in `azci node requests`; it stays open {} minutes and is never accepted by itself.", lifetime.as_secs() / 60));
        let stop = Arc::new(tokio::sync::Notify::new());
        if how.console {
            server.say("Here you can type: accept NAME, refuse NAME, ask NAME, requests, list, quit.");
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
        let quiet = Arc::new(std::sync::atomic::AtomicBool::new(false));
        crate::lan::answer_in_the_background(store, &name, quiet.clone());
        parts.start("the requests to join", server.clone().watch());
        parts.start("the numbers of the machines", super::stats_net::watch(server.clone(), bound.endpoint.clone()));
        parts.start("the list of members", server.clone().keep_in_step(bound.endpoint.clone()));
        // Only a person ends it here (a service is ended by a signal): after any other end the listener is started again.
        let ended = tokio::select! {
            why = server.clone().run(bound.endpoint.clone()) => Err(format!("the listener ended: {why}")),
            why = parts.fault() => Err(format!("the listener ended: {why}")),
            _ = stop.notified() => Ok(()),
        };
        quiet.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(parts);
        if how.beat {
            listener::clear_beat(&server.home);
        }
        server.shutdown();
        bound.endpoint.close().await;
        Ok::<_, String>(ended)
    })?;
    let Err(why) = ended else { return Ok(0) };
    eprintln!("AzCI: {why}");
    Ok(crate::STARTS_AGAIN)
}

// ---------------------------------------------------------------------------------------------------------------
// requests, accept, refuse, ask

/// The open requests that serving machines on this computer mirrored into the folder, not yet expired.
fn open_requests(home: &Home) -> Vec<Value> {
    azlin_mesh_requests::Requests::of_mesh(&home.dir).open(now_s())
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
    // the window shows the code of the request and the person pressed the button next to it
    let code = open_requests(&home).iter().find(|r| text_of(r, "handle") == handle).map(|r| text_of(r, "code").to_string()).unwrap_or_default();
    serve::write_decision(&home, handle, verb, "window", &code)
}

/// The answer of the serving machine to a decision made with [`decide_now`], once it is there: the text, and whether it said ok.
#[cfg_attr(not(feature = "gui"), allow(dead_code))]
pub fn take_result(handle: &str) -> Option<(bool, String)> {
    let home = Home::open().ok()?;
    azlin_mesh_requests::Requests::of_mesh(&home.dir).take_result(handle)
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
        crate::say_json(&json!({"v": 1, "requests": open}));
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
            crate::say(&format!("  compare both screens, then:  azci node accept {handle} CODE   or   azci node refuse {handle}  (CODE: the digits that the joining machine shows)"));
            next.get_or_insert_with(|| format!("Next: azci node accept {handle} CODE   (after comparing the code and the fingerprint with the screen of that machine)"));
        } else if r.get("asked").and_then(Value::as_bool) == Some(true) {
            crate::say(&format!("  sent to the machine that holds the owner key ({}); its answer comes to the machine that asked", text_of(r, "founder_name")));
        } else {
            crate::say(&format!("  only the machine that holds the owner key ({}) accepts: `azci node ask {handle} CODE` sends it there, `azci node refuse {handle}` says no", text_of(r, "founder_name")));
            next.get_or_insert_with(|| format!("Next: azci node ask {handle} CODE"));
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
    let (_, view) = members::load(home).ok()??;
    let held = release::summary(home, &view.owner);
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
    let usage = if verb == "refuse" { format!("usage: azci node {verb} NAME [--json]") } else { format!("usage: azci node {verb} NAME CODE [--json] (CODE is the 6 digits that the joining machine shows)") };
    let Some((who, code)) = args.split_first() else { return Err(format!("{usage}; `azci node requests` lists the names")) };
    if verb != "refuse" && code.is_empty() || verb == "refuse" && !code.is_empty() {
        return Err(usage);
    }
    let home = Home::open()?;
    let handle = clean_name(who).replace('.', "-");
    let open = open_requests(&home);
    if !open.iter().any(|r| text_of(r, "handle") == handle) {
        return Err(format!("no request to join from {who:?} is open (`azci node requests` lists them; a serving machine must be running)"));
    }
    let result = home.requests_dir().join(format!("{handle}.result"));
    let _ = std::fs::remove_file(&result);
    serve::write_decision(&home, &handle, verb, "cli", &code.concat())?;
    let mut waited = Duration::ZERO;
    let answer = loop {
        if let Ok(bytes) = crate::fsio::read_capped(&result, 16 << 10) {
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
        crate::say_json(&json!({"v": 1, "ok": ok, "decision": verb, "request": handle, "message": message}));
        return Ok(if ok { 0 } else { 1 });
    }
    if ok {
        crate::say(&message);
        if verb == "accept" {
            if let Some(line) = release_hint(&home, &open, &handle) {
                crate::say(&line);
            }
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
    view_at(store, &home)
}

/// The mesh rooted at `home`, or `None` when it is in no mesh (nothing is made then: no key, no endpoint).
pub fn view_at(store: &Store, home: &Home) -> Result<Option<View>, String> {
    let Some((_, list)) = members::load(home)? else { return Ok(None) };
    let me = members::own_id(home, &list)?;
    let founder = list.founder().map_or("?".to_string(), |member| member.name.clone());
    let fingerprint = pair::owner_fingerprint(&list.owner);
    let mut machines: Vec<Value> = Vec::new();
    let listening = listener::listed(store).map(|l| json!({"installed": l.installed, "running_port": l.running, "port": l.port, "lets_nobody_in": l.lets_in.trouble()}));
    let here = crate::kvm::probe();
    if let Some(own) = list.find(&me) {
        machines.push(json!({
            "kind": "mesh", "name": own.name, "id": own.id_text(), "role": own.role.word(), "this_machine": true, "online": true, "listener": listening,
            "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "azci": env!("CARGO_PKG_VERSION"),
            "target": release::target(), "releases": release::summary(home, &list.owner),
            "epoch": list.serial, "why": Value::Null, "kvm": here.usable, "kvm_why": here.why, "emulators": crate::processor::emulators(),
            "settings": super::rights::pong_part(home, &own.id_text()),
        }));
    }
    let targets = client::targets(home, &me)?;
    if !targets.is_empty() {
        // without its key this machine cannot ask the others: they are listed as the file names them, with the reason
        let identity = match keys::load_or_create(home) {
            Ok(identity) => identity,
            Err(why) => {
                machines.extend(targets.iter().map(|target| json!({
                    "kind": "mesh", "name": target.name, "id": target.id, "role": target.role.word(), "this_machine": false, "online": false, "why": why,
                })));
                return Ok(Some(View { founder, epoch: list.serial, fingerprint, machines }));
            }
        };
        let relay = settings::load(store).relay;
        let rt = runtime()?;
        let asked = rt.block_on(async {
            let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
            let caller = Caller::new(&bound.endpoint, home, &identity)?;
            let mut answers: Vec<(client::Target, Result<(Value, Option<String>), String>)> = Vec::new();
            for target in targets {
                // the addresses kept so far: an earlier answer of this loop may have told one
                let target = client::Target { hints: client::hints_of(home, &target.id), ..target };
                let answer = async {
                    let link = caller.call(&target).await?;
                    let pong = caller.ping(&link).await;
                    let moved = match &pong {
                        Ok(pong) => caller.sync(&link, pong).await,
                        Err(_) => None,
                    };
                    link.close();
                    pong.map(|pong| (pong.about, moved))
                }
                .await;
                answers.push((target, answer));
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
                        "kind": "mesh", "name": target.name, "id": target.id, "role": target.role.word(), "this_machine": false, "online": true,
                        "os": word("os"), "arch": word("arch"), "cores": number("cores"), "disk_max_mb": number("disk_max_mb"),
                        "free_mb": number("free_mb"), "jobs": number("jobs"), "azci": word("azci"), "epoch": number("epoch"),
                        "target": pong.get("target").cloned().unwrap_or(Value::Null), "releases": pong.get("releases").cloned().unwrap_or(Value::Null),
                        "kvm": pong.get("kvm").cloned().unwrap_or(Value::Null), "kvm_why": pong.get("kvm_why").cloned().unwrap_or(Value::Null), "emulators": emulators_of(&pong),
                        "settings": pong.get("rights").cloned().unwrap_or(Value::Null), "list_moved": moved, "why": Value::Null,
                    }));
                }
                Err(why) => machines.push(json!({
                    "kind": "mesh", "name": target.name, "id": target.id, "role": target.role.word(), "this_machine": false, "online": false, "why": why,
                })),
            }
        }
    }
    Ok(Some(View { founder, epoch: list.serial, fingerprint, machines }))
}

/// The lines of a view, as `mesh ls` and `list` show them.
pub fn print_view(view: &View) {
    crate::say(&format!("network, list of members at epoch {} (owner fingerprint {}; the owner key is on {})", view.epoch, view.fingerprint, view.founder));
    print_machines(&view.machines);
    if view.machines.len() == 1 {
        crate::say("no other member yet");
    }
}

/// One line for each machine of a view.
fn print_machines(machines: &[Value]) {
    let text = |m: &Value, key: &str| m.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
    let number = |m: &Value, key: &str| m.get(key).and_then(Value::as_u64).unwrap_or(0);
    for m in machines {
        let (name, role) = (text(m, "name"), role_word(Role::parse(&text(m, "role"))));
        if m.get("this_machine").and_then(Value::as_bool) == Some(true) {
            let listening = match m.get("listener").filter(|l| !l.is_null()) {
                Some(l) if l.get("lets_nobody_in").is_some_and(Value::is_string) => format!(", listener lets nobody in: {}", text(l, "lets_nobody_in")),
                Some(l) if l.get("running_port").and_then(Value::as_u64).is_some() => format!(", listener on UDP port {}", l["running_port"]),
                Some(l) if l.get("installed").and_then(Value::as_bool) == Some(true) => ", listener installed, not running".to_string(),
                Some(_) => ", no listener: azci join NAME starts it".to_string(),
                None => String::new(),
            };
            crate::say(&format!("{name:<16} {role:<9} this machine ({}), {}{listening}", id12(&text(m, "id")), kvm_word(m)));
        } else if m.get("online").and_then(Value::as_bool) == Some(true) {
            crate::say(&format!(
                "{name:<16} {role:<9} online   {} {}, {} cores, disk maximum {} MiB, {} MiB free, {} job(s) running, azci {}, epoch {}, {}",
                text(m, "os"),
                text(m, "arch"),
                number(m, "cores"),
                number(m, "disk_max_mb"),
                number(m, "free_mb"),
                number(m, "jobs"),
                text(m, "azci"),
                number(m, "epoch"),
                kvm_word(m),
            ));
            if let Some(line) = m.get("list_moved").and_then(Value::as_str) {
                crate::say(&format!("  {line}"));
            }
        } else {
            crate::say(&format!("{name:<16} {role:<9} offline  ({})", text(m, "why")));
        }
        if let Some(line) = crate::processor::emulates_line(&emulators_of(m)) {
            crate::say(&format!("  {line}"));
        }
    }
}

/// The emulators that a machine names. It is another one: only names that can stand in a command line count.
pub(super) fn emulators_of(machine: &Value) -> Vec<String> {
    let names = machine.get("emulators").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string);
    crate::processor::named_well(names)
}

/// What a machine of a view answered about /dev/kvm: `kvm yes`, `kvm no (why)`, or that its azci is too old to say.
pub(super) fn kvm_word(machine: &Value) -> String {
    let why = machine.get("kvm_why").and_then(Value::as_str).unwrap_or("it gave no reason");
    match machine.get("kvm").and_then(Value::as_bool) {
        Some(true) => "kvm yes".to_string(),
        Some(false) => format!("kvm no ({why})"),
        None => "kvm unknown (an older azci sends no answer)".to_string(),
    }
}

/// The word a person reads for a role of the list: the machine that holds the owner key is shown by that.
pub(super) const fn role_word(role: Role) -> &'static str {
    match role {
        Role::Founder => "owner key",
        Role::Member | Role::Agent | Role::NotKnown => role.word(),
    }
}

/// The names of the other members of the mesh of this machine, read from the file (the network is not asked).
pub fn member_names() -> Vec<String> {
    let Ok(home) = Home::open() else { return Vec::new() };
    let Ok(Some((_, view))) = members::load(&home) else { return Vec::new() };
    let me = members::own(&home, &view).ok().flatten().map(|own| own.id);
    view.members.iter().filter(|member| Some(member.id) != me).map(|member| member.name.clone()).collect()
}

/// The name of this machine in its mesh, when it is in one.
pub fn own_name() -> Option<String> {
    let home = Home::open().ok()?;
    let (_, view) = members::load(&home).ok()??;
    members::own(&home, &view).ok()?.map(|own| own.name.clone())
}

/// Whether the list of members in `home` (read from the file; nothing is asked on the network) has a member of that name.
pub fn is_member_at(home: &Home, name: &str) -> bool {
    member_name_at(home, name).is_some()
}

/// The name of the member whose name or id is `key`, from the list of members in `home`.
pub fn member_name_at(home: &Home, key: &str) -> Option<String> {
    members::load(home).ok()??.1.named(key).map(|member| member.name.clone())
}

/// Whether the list of members of this machine (read from the file; nothing is asked on the network) has a member of that name.
pub fn is_member(name: &str) -> bool {
    let Ok(home) = Home::open() else { return false };
    is_member_at(&home, name)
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
        return Err(client::no_network(&Home::open()?));
    };
    if json_out {
        // version 1: {"v":1,"mesh":{...},"machines":[...]}; a machine that did not answer has "online":false and "why"
        crate::say_json(&json!({"v": 1, "mesh": view_header(&view), "machines": view.machines}));
        return Ok(0);
    }
    print_view(&view);
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// set, status

fn set_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let mode = firewall::take_mode(&mut args)?;
    match args.as_slice() {
        [key, value] if key == "disk-max" => {
            let asked = settings::parse_size_mb(value)?;
            let (mb, note) = settings::clamp_disk_mb(asked, &store.root);
            if let Some(note) = &note {
                eprintln!("AzCI: {note}");
            }
            settings::set(store, "disk", "max_mb", &mb.to_string())?;
            if json_out {
                crate::say_json(&json!({"v": 1, "ok": true, "key": "disk-max", "mb": mb, "changed_by": note, "file": settings::file(store).display().to_string()}));
            } else {
                crate::say(&format!("disk maximum: {mb} MiB (written to {}; the variable AZCI_CACHE_MAX_MB, when set, still wins)", settings::file(store).display()));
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
                crate::say_json(&json!({"v": 1, "ok": true, "key": "relay", "relay": shown}));
            } else {
                match &shown {
                    Some(value) => crate::say(&format!("relay: {value} (every member must name it)")),
                    None => crate::say("relay: off"),
                }
            }
            Ok(0)
        }
        [key, value] if key == "port" => {
            let port = port_in_range(value)?;
            settings::set(store, "mesh", "port", &port.to_string())?;
            let restarted = listener::restart_if_installed(store, Some(mode));
            if json_out {
                crate::say_json(&json!({"v": 1, "ok": true, "key": "port", "port": port, "restarted": restarted, "file": settings::file(store).display().to_string()}));
            } else {
                crate::say(&format!("listener port: UDP {port} (written to {})", settings::file(store).display()));
                crate::say(&restarted.unwrap_or_else(|| "the listener uses it when it starts: `azci join NAME` installs it".to_string()));
            }
            Ok(0)
        }
        [key, value] if key == "keys" => {
            let place = settings::KeysIn::parse(value).ok_or("keys is keyring or file")?;
            if place == settings::KeysIn::Keyring && !crate::keychain::HAS_KEYRING {
                return Err("this build of azci reaches no keyring; the keys stay in their files".to_string());
            }
            // back into the files first: a setting that says `file` while the keys are not there would mislead
            if place == settings::KeysIn::File {
                keys::settle(&Home::open()?, place)?;
            }
            settings::set(store, "mesh", "keys", &format!("\"{}\"", place.name()))?;
            let home = Home::open()?;
            if place == settings::KeysIn::Keyring {
                keys::settle(&home, place)?;
            }
            let state = custody::state(&home);
            if json_out {
                let shown = state.as_ref().map(|(word, sentence)| json!({"in": word, "text": sentence}));
                crate::say_json(&json!({"v": 1, "ok": true, "key": "keys", "value": place.name(), "keys": shown, "file": settings::file(store).display().to_string()}));
            } else {
                crate::say(&format!("keys: {} (written to {})", place.name(), settings::file(store).display()));
                if let Some((_, sentence)) = &state {
                    crate::say(&format!("key of this machine: {sentence}"));
                }
            }
            Ok(0)
        }
        [key, value] if key == "compiled-modules" => {
            if !matches!(value.as_str(), "signed" | "local") {
                return Err("compiled-modules is signed or local".to_string());
            }
            settings::set(store, "tools", "compiled_modules", &format!("\"{value}\""))?;
            if json_out {
                crate::say_json(&json!({"v": 1, "ok": true, "key": "compiled-modules", "value": value, "file": settings::file(store).display().to_string()}));
            } else {
                crate::say(&format!("compiled modules: {value} (written to {})", settings::file(store).display()));
            }
            Ok(0)
        }
        [key, value] if key == "storage-location" => {
            if value != "off" && !settings::is_location(value) {
                return Err("a storage location is drive:FOLDER, the whole path of a folder, or `off`".to_string());
            }
            let location = if value == "off" { "" } else { value.as_str() };
            set_plain(store, json_out, key, ("storage", "location"), &format!("\"{location}\""), json!(value))
        }
        [key, value] if key == "storage-when-full" => match settings::WhenFull::parse(value) {
            Some(when) => set_plain(store, json_out, key, ("storage", "when_full"), &format!("\"{}\"", when.name()), json!(when.name())),
            None => Err("storage-when-full is evict or fail".to_string()),
        },
        [key, value] if key == "disk-keep-free" => {
            let mb = settings::parse_size_mb(value)?;
            set_plain(store, json_out, key, ("disk", "keep_free_mb"), &mb.to_string(), json!(mb))
        }
        [key, value] if key == "storage-keep-days" => {
            let days = whole_in_range(key, value, 0, log_keep::MOST_FAILED_DAYS)?;
            set_plain(store, json_out, key, ("storage", "keep_days"), &days.to_string(), json!(days))
        }
        [key, value] if key == "runs-days" => {
            let days = whole_in_range(key, value, 1, log_keep::MOST_FAILED_DAYS)?;
            set_plain(store, json_out, key, ("jobs", "runs_days"), &days.to_string(), json!(days))
        }
        [key, value] if key == "logs-passed-minutes" => {
            let minutes = whole_in_range(key, value, 1, log_keep::MOST_PASSED_MINUTES)?;
            set_plain(store, json_out, key, ("logs", "passed_minutes"), &minutes.to_string(), json!(minutes))
        }
        [key, value] if key == "logs-failed-days" => {
            let days = whole_in_range(key, value, 1, log_keep::MOST_FAILED_DAYS)?;
            set_plain(store, json_out, key, ("logs", "failed_days"), &days.to_string(), json!(days))
        }
        [key, value] if key == "logs-stream" => match settings::Stream::parse(value) {
            Some(stream) => set_plain(store, json_out, key, ("logs", "stream"), &format!("\"{}\"", stream.name()), json!(stream.name())),
            None => Err("logs-stream is all, failed or none".to_string()),
        },
        [key, value] if key == "logs-stream-kinds" => {
            let kinds: Vec<&str> = value.split(',').collect();
            if kinds.iter().any(|kind| !crate::step_class::Class::ALL.iter().any(|class| class.name() == *kind)) {
                return Err("logs-stream-kinds is a list of generator, builder, runner and publisher with commas between, like builder,runner".to_string());
            }
            set_plain(store, json_out, key, ("logs", "stream_kinds"), &toml_list(&kinds), json!(kinds))
        }
        [key, value] if key == "logs-important" => {
            let words: Vec<&str> = if value == "off" { Vec::new() } else { value.split(',').collect() };
            if words.len() > settings::MOST_IMPORTANT_WORDS || words.iter().any(|word| !settings::is_important_word(word)) {
                return Err(format!(
                    "logs-important is a list of at most {} words with commas between, each of at most {} ASCII characters, or `off`",
                    settings::MOST_IMPORTANT_WORDS,
                    settings::LONGEST_IMPORTANT_WORD
                ));
            }
            set_plain(store, json_out, key, ("logs", "important"), &toml_list(&words), json!(words))
        }
        [key, value] if key == "logs-shorten" => {
            let lines = whole_in_range(key, value, 0, log_keep::MOST_SHORTEN)?;
            set_plain(store, json_out, key, ("logs", "shorten"), &lines.to_string(), json!(lines))
        }
        _ => Err("usage: azci set KEY VALUE (`azci set --help` lists the keys)".to_string()),
    }
}

/// A whole number of a setting, from `least` to `most`.
fn whole_in_range(key: &str, value: &str, least: u64, most: u64) -> Result<u64, String> {
    value.parse::<u64>().ok().filter(|n| (least..=most).contains(n)).ok_or_else(|| format!("{key} is a whole number from {least} to {most}"))
}

/// A list of words as TOML writes it. The words hold no quote and no backslash.
fn toml_list(words: &[&str]) -> String {
    format!("[{}]", words.iter().map(|word| format!("\"{word}\"")).collect::<Vec<_>>().join(", "))
}

/// Writes one setting of `[storage]` or `[logs]` into `ci.toml` and says what it wrote.
fn set_plain(store: &Store, json_out: bool, key: &str, (table, name): (&str, &str), written: &str, shown: Value) -> Result<u8, String> {
    settings::set(store, table, name, written)?;
    let file = settings::file(store).display().to_string();
    if json_out {
        crate::say_json(&json!({"v": 1, "ok": true, "key": key, "value": shown, "file": file}));
    } else {
        crate::say(&format!("{key}: {} (written to {file})", written.replace('"', "")));
    }
    Ok(0)
}

/// The settings of the logs and of the storage location as `status` shows them: the values in use, with the defaults filled in.
fn storage_json(store: &Store) -> Value {
    let (logs, _) = log_keep::Policy::load(store);
    let (jobs, _) = crate::retention::Policy::load(store);
    json!({
        "storage": {"location": logs.location.as_ref().map(crate::location::Folder::name), "when_full": jobs.when_full.name()},
        "logs": {
            "passed_minutes": logs.passed_ms / 60_000,
            "failed_days": logs.failed_ms / 86_400_000,
            "stream": logs.stream.name(),
            "stream_kinds": logs.kinds.iter().map(|class| class.name()).collect::<Vec<_>>(),
            "important": logs.important,
            "shorten": logs.shorten,
        },
    })
}

fn status_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("`status` takes --json only, not {extra:?}"));
    }
    let home = Home::open()?;
    let dial = keys::own_dial(&home)?;
    let custody = custody::state(&home);
    let view = members::load(&home)?.map(|(_, view)| view);
    // read from the list: the key stays in its keyring for a question like this
    let id = view.as_ref().map(|view| members::own(&home, view)).transpose()?.flatten().map(members::Member::id_text);
    let founder_here = home.owner_key_file().is_file();
    let limit = crate::cache::default_limit(&home.dir);
    let source = settings::disk_max_source(store);
    let conf = settings::load(store);
    let relay = relay::look(conf.relay.as_deref());
    let kept = storage_json(store);
    let (storage, logs) = (&kept["storage"], &kept["logs"]);
    if json_out {
        let role = if founder_here { "founder" } else { "member" };
        let mesh = view.as_ref().map(|view| {
            let founder: Option<String> = view.founder().map(|member| member.name.clone());
            let owner_fingerprint = pair::owner_fingerprint(&view.owner);
            json!({"founder": founder, "role": role, "members": view.members.len(), "epoch": view.serial, "owner_fingerprint": owner_fingerprint})
        });
        crate::say_json(&json!({
            "v": 1, "folder": home.dir.display().to_string(), "id": id, "dial": dial, "mesh": mesh,
            "settings": view.is_some().then(|| super::rights::status_json(&home)),
            "keys": custody.as_ref().map(|(word, sentence)| json!({"in": word, "text": sentence})),
            "disk_max_mb": limit >> 20, "disk_max_source": source, "disk_floor_mb": settings::MIN_DISK_MB, "disk_ceiling_percent": settings::MAX_DISK_PERCENT,
            "relay": conf.relay, "relay_state": relay.json(), "request_minutes": conf.request_minutes(), "port": conf.listener_port(),
            "listener": listener::listed(store).map(|l| json!({"installed": l.installed, "running_port": l.running, "port": l.port, "lets_nobody_in": l.lets_in.trouble()})),
            "firewall": listener::firewall_json(store),
            "storage": storage, "logs": logs,
        }));
        return Ok(0);
    }
    crate::say(&format!("folder of the mesh:  {}", home.dir.display()));
    match &id {
        Some(id) => crate::say(&format!("id of this machine:  {id}")),
        None => crate::say("id of this machine:  none yet (made by the first `mesh serve` or `join`)"),
    }
    if let Some(dial) = &dial {
        crate::say(&format!("dialed at:           {dial}"));
    }
    if let Some((_, sentence)) = &custody {
        crate::say(&format!("key of this machine: {sentence}"));
    }
    match &view {
        Some(view) => {
            let founder = view.founder().map_or("?".to_string(), |member| member.name.clone());
            let role = if founder_here { "holds the owner key" } else { "is a member" };
            crate::say(&format!(
                "network:             the owner key is on {founder}, this machine {role}; {} members, epoch {}, owner fingerprint {}",
                view.members.len(),
                view.serial,
                pair::owner_fingerprint(&view.owner)
            ));
        }
        None => crate::say("network:             none (`azci network create NAME` makes one, `azci join NAME` asks to join one)"),
    }
    if view.is_some() {
        for line in super::rights::status_lines(&home) {
            crate::say(&format!("settings:            {line}"));
        }
    }
    crate::say(&format!("disk maximum:        {} MiB, from {source} (floor {} MiB, ceiling {} percent of the disk)", limit >> 20, settings::MIN_DISK_MB, settings::MAX_DISK_PERCENT));
    crate::say(&format!("relay:               {}", conf.relay.clone().unwrap_or_else(|| "none (local network only)".to_string())));
    if let Some(text) = relay.text() {
        crate::say(&format!("                     {text}"));
    }
    crate::say(&format!("requests stay open:  {} minutes", conf.request_minutes()));
    crate::say(&format!("listener port:       UDP {}", conf.listener_port()));
    let list = |value: &Value| value.as_array().map_or_else(String::new, |items| items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "));
    crate::say(&format!("storage location:    {}", storage["location"].as_str().unwrap_or("none (the logs stay on this machine)")));
    crate::say(&format!("when full:           {}", storage["when_full"].as_str().unwrap_or("evict")));
    crate::say(&format!("logs stay:           passed {} minutes, failed {} days", logs["passed_minutes"], logs["failed_days"]));
    crate::say(&format!("logs to the storage: {} ({})", logs["stream"].as_str().unwrap_or("all"), list(&logs["stream_kinds"])));
    crate::say(&format!("important words:     {}", list(&logs["important"])));
    crate::say(&format!("logs shortened to:   {} lines (0 keeps the whole log)", logs["shorten"]));
    if let Some(line) = listener::status_text(store, false) {
        crate::say(&line);
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// update

/// `azci update`: what each machine runs; `--apply` takes the newest release of the mesh for this machine; `--rollback`; `--publish`. A
/// computer without other machines asks the host of the install scripts (`update_host`).
fn update_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let (apply, rollback) = (take_flag(&mut args, "--apply"), take_flag(&mut args, "--rollback"));
    let (go_on, all) = (take_flag(&mut args, "--continue"), take_flag(&mut args, "--all"));
    let publish = take_value(&mut args, "--publish")?;
    let (version, target) = (take_value(&mut args, "--version")?, take_value(&mut args, "--target")?);
    if let Some(extra) = args.iter().find(|arg| arg.starts_with('-')) {
        return Err(format!("usage: azci update [--json] | NAME... | --all | --apply | --rollback | --continue | --publish FILE [--version V] [--target T]; not {extra:?}"));
    }
    if [apply, rollback, go_on, all, !args.is_empty(), publish.is_some()].iter().filter(|given| **given).count() > 1 {
        return Err("NAME..., --all, --apply, --rollback, --continue and --publish are different things: one at a time".to_string());
    }
    if (version.is_some() || target.is_some()) && publish.is_none() {
        return Err("--version and --target go with --publish".to_string());
    }
    if let Some(file) = publish {
        return publish_release(&file, version, target, json_out);
    }
    if all || !args.is_empty() {
        return update_members(store, &args, all, json_out);
    }
    if go_on {
        return machine_update::continue_command(store, json_out);
    }
    if rollback {
        machine_update::stay_without_a_terminal();
        let files = Files::of_this_process()?;
        let turn = machine_update::turn(&files).map_err(|why| why.to_string())?;
        let version = release::stage_kept(&files.program)?;
        let program = files.program.clone();
        let report = machine_update::bring(&turn, files, &crate::update::build(), &version, &mut ThisMachine::new(store), &mut machine_update::say_step).map_err(|why| why.to_string())?;
        if json_out {
            crate::say_json(&machine_update::answer(&report, "", &program));
        }
        return Ok(machine_update::say_end(&report, json_out));
    }
    if apply {
        return apply_update(store, json_out);
    }
    let Some(view) = view(store)?.filter(|view| view.machines.len() > 1) else {
        return crate::update_host::show(store, json_out);
    };
    let states = release::states(&view.machines);
    if json_out {
        // version 1: {"v":1,"mesh":{...},"machines":[{name,azci,target,latest,state,why,this_machine}]}
        crate::say_json(&json!({"v": 1, "mesh": view_header(&view), "machines": states}));
        return Ok(0);
    }
    let text = |m: &Value, key: &str| m.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
    crate::say(&format!("the azci of each machine, and the newest release the network holds for its kind of machine (the owner key is on {})", view.founder));
    for m in &states {
        let line = format!("{:<16} {:<10} {:<28} {}", text(m, "name"), text(m, "azci"), text(m, "target"), text(m, "state"));
        match m.get("why").and_then(Value::as_str) {
            Some(why) => crate::say(&format!("{line}  ({why})")),
            None => crate::say(&line),
        }
    }
    Ok(0)
}

fn publish_release(file: &str, version: Option<String>, target: Option<String>, json_out: bool) -> Result<u8, String> {
    let home = Home::open()?;
    let owner = keys::load_owner(&home)?.ok_or("only the machine with the owner key publishes a release")?;
    let file = std::path::absolute(file).map_err(s)?;
    let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let target = target.or_else(|| release::target_of_file_name(&name)).unwrap_or_else(|| release::target().to_string());
    // This machine can ask the file for its version when the file is for its target, at a processor level that it runs (or at none).
    let (family, level) = crate::artifact::split_kind(&target);
    let runs_here = family == release::target() && level.is_none_or(|level| crate::artifact::Machine::here().is_some_and(|machine| machine.baselines.contains(&level)));
    let version = match version {
        Some(version) => version,
        None if runs_here => release::version_of(&file)?,
        None => return Err(format!("name the version with --version: this machine cannot run a file for {target}")),
    };
    let (_, published) = release::publish(&home, &owner, &file, &version, &target)?;
    if json_out {
        crate::say_json(&json!({"v": 1, "ok": true, "published": {"version": published.version, "target": published.target, "id": published.id, "size": published.size}}));
    } else {
        crate::say(&format!(
            "published azci {} for {} ({} bytes, {}). A member gets it from any member that holds it, with `azci update --apply`.",
            published.version, published.target, published.size, published.id
        ));
    }
    Ok(0)
}

/// `azci update --apply`: asks every member, takes the newest release for this machine that is newer than this program, checks it and puts it in.
fn apply_update(store: &Store, json_out: bool) -> Result<u8, String> {
    let home = Home::open()?;
    if !has_others(&home)? {
        return crate::update_host::take(store, json_out);
    }
    machine_update::stay_without_a_terminal();
    let files = Files::of_this_process()?;
    let turn = machine_update::turn(&files).map_err(|why| why.to_string())?;
    let current = env!("CARGO_PKG_VERSION");
    match take_from_members(store, &home, &turn, &files)? {
        Took::Nothing { notes } => {
            let mine = release::target();
            if json_out {
                crate::say_json(&json!({"v": 1, "ok": true, "updated": false, "version": current, "target": mine, "why": "no member holds a newer release for this machine", "notes": notes}));
            } else {
                crate::say(&format!("azci {current} ({mine}) is the newest that a member of the mesh holds for this machine"));
            }
            Ok(0)
        }
        Took::Ran { report, from } => {
            if json_out {
                crate::say_json(&machine_update::answer(&report, &from, &files.program));
            }
            Ok(machine_update::say_end(&report, json_out))
        }
    }
}

/// Whether this machine is in a network with another one.
fn has_others(home: &Home) -> Result<bool, String> {
    if members::load(home)?.is_none() {
        return Ok(false);
    }
    let identity = keys::load_or_create(home)?;
    Ok(!client::targets(home, &identity.id())?.is_empty())
}

/// What `take_from_members` did.
enum Took {
    Nothing { notes: Vec<String> },
    Ran { report: Report, from: String },
}

/// The update that the owner ordered; `None` when every member holds this release or an older one.
pub fn take_release(store: &Store, turn: &Turn, files: &Files) -> Result<Option<Report>, String> {
    // nobody is there whom a keyring could ask
    let home = Home::open_quietly()?;
    match take_from_members(store, &home, turn, files)? {
        Took::Nothing { .. } => Ok(None),
        Took::Ran { report, .. } => Ok(Some(report)),
    }
}

fn take_from_members(store: &Store, home: &Home, turn: &Turn, files: &Files) -> Result<Took, String> {
    let owner = members::load(home)?.ok_or_else(|| client::no_network(home))?.1.owner;
    let identity = keys::load_or_create(home)?;
    let (mine, current) = (release::target(), env!("CARGO_PKG_VERSION"));
    let targets = client::targets(home, &identity.id())?;
    release::replaceable(&files.program)?;
    let relay = settings::load(store).relay;
    let rt = runtime()?;
    // The kinds of file this machine takes, the best processor level first (`artifact::release_kinds`).
    let baselines = crate::artifact::Machine::here().map(|machine| machine.baselines).unwrap_or_default();
    let kinds = crate::artifact::release_kinds(mine, &baselines);
    let (got, notes) = rt.block_on(async {
        let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
        let caller = Caller::new(&bound.endpoint, home, &identity)?;
        let blob_store = BlobStore::open(home.blobs_dir())?;
        let mut got: Option<(release::Release, Value, String)> = None;
        let mut notes: Vec<String> = Vec::new();
        let mut failure: Option<String> = None;
        'kinds: for (at, kind) in kinds.iter().enumerate() {
            // every member is asked, and the records are tried newest first: the member that answers first holds a record that is
            // as old as it is
            let mut offers: Vec<(release::Release, (Value, usize))> = Vec::new();
            for (index, target) in targets.iter().enumerate() {
                let asked = async {
                    let link = caller.call(target).await?;
                    let told = client::ask_release(&link, kind).await;
                    link.close();
                    let Some(envelope) = told? else { return Ok::<_, String>(None) };
                    let found = release::Release::open(&envelope, &owner)?;
                    Ok(Some((found, envelope)))
                }
                .await;
                match asked {
                    Ok(Some((found, envelope))) if found.target == *kind && release::newer(&found.version, current) => offers.push((found, (envelope, index))),
                    Ok(_) => {}
                    Err(why) => notes.push(format!("{}: {why}", target.name)),
                }
            }
            for (found, (envelope, index)) in release::newest_first(offers) {
                let target = &targets[index];
                let fetched = async {
                    let link = caller.call(target).await?;
                    let fetched = client::fetch_release(&link, &blob_store, &found).await;
                    link.close();
                    fetched
                }
                .await;
                if let Err(why) = fetched {
                    notes.push(format!("{}: {why}", target.name));
                    continue;
                }
                let blob = blob_store.path(&found.id);
                match release::stage(&blob, &files.program, &found.version, release::Digest::Id(&found.id)) {
                    Ok(_) => {
                        got = Some((found, envelope, target.name.clone()));
                        break 'kinds;
                    }
                    Err(release::NotReplaced::IllegalInstruction) if at + 1 < kinds.len() => {
                        let _ = std::fs::remove_file(&blob);
                        eprintln!("AzCI: the file for {kind} stopped on an illegal instruction; taking {}", kinds[at + 1]);
                        continue 'kinds;
                    }
                    Err(why) => {
                        failure = Some(why.to_string());
                        break 'kinds;
                    }
                }
            }
        }
        bound.endpoint.close().await;
        match failure {
            Some(why) => Err(why),
            None => Ok::<_, String>((got, notes)),
        }
    })?;
    for note in &notes {
        eprintln!("AzCI: {note}");
    }
    let Some((found, envelope, from)) = got else { return Ok(Took::Nothing { notes }) };
    let blob = BlobStore::open(home.blobs_dir())?.path(&found.id);
    // the record is here before the program is replaced: the watch of this machine asks it whether the owner signed the new one
    if let Err(why) = release::keep_for_trial(home, &envelope, &found, &blob) {
        eprintln!("AzCI: the record of the release is not kept here: {why}");
    }
    let report = machine_update::bring(turn, files.clone(), current, &found.version, &mut ThisMachine::new(store), &mut machine_update::say_step).map_err(|why| why.to_string())?;
    let _ = std::fs::remove_file(&blob); // drop: a second copy; the next clean-up of the folder takes it
    Ok(Took::Ran { report, from })
}

/// `azci update NAME...` and `--all`: the other members one by one, each by an order that the owner key signs. The first one that goes back ends it.
fn update_members(store: &Store, names: &[String], all: bool, json_out: bool) -> Result<u8, String> {
    let home = Home::open()?;
    let owner = keys::load_owner(&home)?.ok_or("only the machine with the owner key updates the others; on this machine: azci update --apply")?;
    let (_, list) = members::load(&home)?.ok_or_else(|| client::no_network(&home))?;
    if owner.verify != list.owner {
        return Err("this is not the owner key of this network".to_string());
    }
    let identity = keys::load_or_create(&home)?;
    let targets = client::targets(&home, &identity.id())?;
    let wanted: Vec<String> = if all { targets.iter().map(|target| target.name.clone()).collect() } else { names.to_vec() };
    if let Some(unknown) = wanted.iter().find(|name| !targets.iter().any(|target| target.name == **name)) {
        return Err(format!("no other member is called {unknown:?}: `azci list` lists them"));
    }
    let relay = settings::load(store).relay;
    let runtime = runtime()?;
    let bound = runtime.block_on(endpoint::bind(&identity, relay.as_deref(), Lan::Look))?;
    let caller = Caller::new(&bound.endpoint, &home, &identity)?;
    let mut rows = Vec::new();
    let mut say_note = |name: &str, line: &str| if json_out { eprintln!("AzCI: {name}: {line}") } else { crate::say(&format!("{name}: {line}")) };
    let mut machines = Members { runtime: &runtime, caller: &caller, owner: &owner, net: list.id(), targets: &targets, say: &mut say_note };
    let ended = rollout::run(&mut machines, &wanted, AfterFault::LeaveGood, &mut |name, step| {
        if !json_out {
            crate::say(&format!("{name}: {}", step_words(step)));
        }
    });
    runtime.block_on(bound.endpoint.close());
    let good = ended.iter().all(|(_, step)| step.is_good());
    for (name, step) in &ended {
        rows.push(json!({"name": name, "state": step.word(), "message": step_words(step)}));
    }
    if json_out {
        crate::say_json(&json!({"v": 1, "ok": good, "machines": rows}));
    }
    Ok(u8::from(!good))
}

/// The step of a member as words of the command line.
fn step_words(step: &Step) -> String {
    match step {
        Step::Updating => "updating".to_string(),
        Step::Watching => "updated; it is asked once more".to_string(),
        Step::Ended(Turnout::Updated) => "updated".to_string(),
        Step::Ended(Turnout::Current) => "up to date".to_string(),
        Step::Ended(Turnout::NotTried(why)) => format!("not changed: {why}"),
        Step::Ended(Turnout::NoVersion(why)) => format!("no version for it: {why}"),
        Step::Ended(Turnout::Old(why)) => format!("the old azci runs again: {why}"),
        Step::Ended(Turnout::Broken(why)) => format!("look at it: {why}"),
        Step::Ended(Turnout::NotKnown(why)) => format!("look at it, it is not known what it runs: {why}"),
        Step::TakenBack => "the old azci runs again, with the others".to_string(),
        Step::Skipped => "not begun, because another machine had a fault".to_string(),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the state of one member

/// `azci status --node NAME` for a member of the mesh: how it is, from the box itself.
pub fn member_status(store: &Store, name: &str) -> Result<u8, String> {
    let Some(view) = view(store)? else {
        return Err(client::no_network(&Home::open()?));
    };
    let machines: Vec<Value> = view.machines.iter().filter(|m| m.get("name").and_then(Value::as_str) == Some(name)).cloned().collect();
    if machines.is_empty() {
        return Err(format!("no member called {name:?}: `azci list` lists them"));
    }
    print_machines(&machines);
    Ok(0)
}

#[cfg(test)]
#[path = "cli_test.rs"]
mod tests;
