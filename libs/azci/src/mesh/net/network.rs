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

use super::{
    cli::{runtime, take_value},
    client::{self, Announced, Direct, JoinWant},
    devices::{self, clean_name},
    endpoint::{self, Lan},
    keys, names, pair,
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
}

impl Summary {
    /// `home (id a1b2c3), 3 machines`
    pub fn line(&self) -> String {
        format!("{} (id {}), {} machine{}", self.name, self.id, self.machines, if self.machines == 1 { "" } else { "s" })
    }
}

/// The network of this machine, read from its list; `None` when the machine is in no network.
pub fn summary(home: &Home) -> Result<Option<Summary>, String> {
    let Some(signed) = devices::load(home)? else { return Ok(None) };
    let this_id = match keys::own_id(home)? {
        Some(id) => id,
        None => keys::load_or_create(home)?.id_hex(),
    };
    let list = &signed.list;
    let keeper = list.founder();
    Ok(Some(Summary {
        name: list.name.clone(),
        id: list.short_id(),
        keeper_name: keeper.map_or(String::new(), |d| d.name.clone()),
        keeper_id: keeper.map_or(String::new(), |d| d.id.clone()),
        owner_here: home.owner_key_file().is_file(),
        machines: list.devices.len(),
        epoch: list.epoch,
        fingerprint: pair::owner_fingerprint(&list.owner_keys),
        this_name: list.find(&this_id).map_or(String::new(), |d| d.name.clone()),
        this_id,
    }))
}

/// The line `azci status` shows under the listener line; `None` for a machine in no network.
pub fn status_line() -> Option<String> {
    let home = Home::open().ok()?;
    let have = summary(&home).ok().flatten()?;
    let mut lines = vec![format!("network: {}", have.line())];
    // a machine that never saw settings has nothing to tell about them
    let told = if matches!(super::rights::load(&home), Ok(None)) && !home.rights_state_file().exists() { Vec::new() } else { super::rights::status_lines(&home) };
    lines.extend(told.into_iter().map(|line| format!("settings of this machine: {line}")));
    Some(lines.join("\n"))
}

/// The name and the short id of the network of this machine, read from the file; no question goes out on the network.
pub fn own_network() -> Option<(String, String)> {
    let home = Home::open().ok()?;
    let signed = devices::load(&home).ok().flatten()?;
    Some((signed.list.name.clone(), signed.list.short_id()))
}

/// What `-n NAME` and `--network NAME` accept: the name of the network of this machine (the job runs as it would without -n) and the hosted network
/// of Azlin (a line says it opens later). Every other name is answered with one line.
pub fn check_selected(asked: &str) -> Result<(), String> {
    check_selected_in(asked, own_network())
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
    if home.owner_key_file().is_file() {
        return Err(format!("{} holds the owner key of an earlier network; move the file away to found a new one", home.owner_key_file().display()));
    }
    let identity = keys::load_or_create(&home)?;
    let wanted = clean_name(&machine.unwrap_or_else(client::hostname));
    let owner = keys::create_owner(&home)?;
    devices::found_named(&home, &owner, &identity, &wanted, &network)?;
    let have = summary(&home)?.ok_or("the list of the new network is not there")?;
    let installed = listener::install_here(store, mode);
    if json_out {
        let listener_json = installed.as_ref().ok().map(|(done, manager, unit)| serde_json::from_str::<Value>(&done.json(*manager, unit)).unwrap_or(Value::Null));
        json_line(&json!({
            "v": 1, "ok": true, "name": have.this_name, "network": have.name, "id": have.id, "epoch": have.epoch,
            "owner_fingerprint": have.fingerprint, "listener": listener_json, "listener_error": installed.as_ref().err(),
        }));
        return Ok(0);
    }
    crate::say(&format!(
        "created the network {} (id {}): this machine (\"{}\") holds the owner key ({}); owner fingerprint {}.",
        have.name,
        have.id,
        have.this_name,
        home.owner_key_file().display(),
        have.fingerprint
    ));
    match installed {
        Ok((done, _, _)) => {
            crate::say(&done.line);
            for line in &done.next {
                crate::say(line);
            }
        }
        Err(why) => {
            eprintln!("AzCI: the listener service was not installed: {why}");
            crate::say("Next: azci mesh serve   (the listener in this terminal)");
        }
    }
    Ok(0)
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
        if json_out {
            json_line(&json!({"v": 1, "ok": true, "network": Value::Null}));
        } else {
            crate::say("This machine is in no network yet: azci network create NAME makes one, azci join NAME joins one.");
        }
        return Ok(0);
    };
    let signed = client::my_list(&home)?;
    let port = listener::running_port(&home, now_s());
    if json_out {
        let machines: Vec<Value> = signed.list.devices.iter().map(|d| json!({"name": d.name, "id": d.id, "role": d.role})).collect();
        json_line(&json!({
            "v": 1, "ok": true,
            "network": {
                "name": have.name, "id": have.id, "machines": have.machines, "epoch": have.epoch,
                "owner_fingerprint": have.fingerprint, "machine_list": machines,
            },
            "this_machine": {"name": have.this_name, "id": have.this_id, "owner_key": have.owner_here, "port": port},
        }));
        return Ok(0);
    }
    crate::say(&format!("network: {}", have.line()));
    crate::say(&format!("list of members at epoch {} (owner fingerprint {})", have.epoch, have.fingerprint));
    for device in &signed.list.devices {
        let here = if device.id == have.this_id { "  (this machine)" } else { "" };
        let key = match device.role.as_str() {
            _ if device.id == have.keeper_id => "  holds the owner key",
            devices::ROLE_AGENT => "  agent",
            _ => "  member",
        };
        crate::say(&format!("  {:<20}{key}{here}", device.name));
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------------------------
// network remove

/// What [`remove_member`] did: the removed member, the new epoch, and the push result for each remaining member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedMember {
    pub name: String,
    pub id: String,
    pub network: String,
    pub epoch: u64,
    pub handed_to: Vec<(String, Result<(), String>)>,
}

/// Takes a member out of the list using the owner key in `home`, commits the new epoch, and tries to push it to
/// the remaining members without printing. When only the founder remains, no key is created and no endpoint is bound.
pub fn remove_member(store: &Store, home: &Home, key: &str) -> Result<RemovedMember, String> {
    let owner = keys::load_owner(home)?.ok_or("only the machine with the owner key takes a machine out of the list")?;
    let signed = client::my_list(home)?;
    let mut list = signed.list.clone();
    let gone = list.remove(key)?;
    let committed = devices::commit(home, &owner, &list)?;
    // the member is out from here on: what fails now is told for each machine that still has the old list, never as a removal that failed
    let handed_to = hand_to_others(store, home, &committed, &gone.id);
    Ok(RemovedMember { name: gone.name, id: gone.id, network: committed.list.name, epoch: committed.list.epoch, handed_to })
}

/// Makes a member an agent, whose machine sends runs and takes none, or an agent a member again. The name of the member, the epoch of the
/// list and the push result for each other machine; none of them when the member had the role already.
pub fn change_role(store: &Store, home: &Home, key: &str, role: &str) -> Result<(String, u64, Vec<(String, Result<(), String>)>), String> {
    let owner = keys::load_owner(home)?.ok_or("only the machine with the owner key says who is an agent")?;
    let mut list = client::my_list(home)?.list;
    let name = list.devices.iter().find(|d| d.id == key || d.name == key).map_or_else(|| key.to_string(), |d| d.name.clone());
    if !list.set_role(key, role)? {
        return Ok((name, list.epoch, Vec::new()));
    }
    let committed = devices::commit(home, &owner, &list)?;
    let handed_to = hand_to_others(store, home, &committed, "");
    Ok((name, committed.list.epoch, handed_to))
}

/// Hands a list that is kept here to the other machines. The change is made already, so a machine that cannot be reached is told for itself.
fn hand_to_others(store: &Store, home: &Home, committed: &devices::Signed, gone: &str) -> Vec<(String, Result<(), String>)> {
    let others: Vec<String> = committed.list.devices.iter().filter(|d| d.role != devices::ROLE_FOUNDER).map(|d| d.name.clone()).collect();
    if others.is_empty() {
        return Vec::new();
    }
    push_to_others(store, home, committed, gone).unwrap_or_else(|why| others.into_iter().map(|name| (name, Err(why.clone()))).collect())
}

/// Hands the list to every member but this machine and `gone`: one outcome for each. `Err` when this machine cannot open a connection at all.
fn push_to_others(store: &Store, home: &Home, signed: &devices::Signed, gone: &str) -> Result<Vec<(String, Result<(), String>)>, String> {
    let relay = settings::load(store).relay;
    let identity = keys::load_or_create(home)?;
    let skip = vec![identity.id_hex(), gone.to_string()];
    runtime()?.block_on(async {
        let bound = endpoint::bind(&identity, relay.as_deref(), Lan::Look).await?;
        let pushed = client::push_list(&bound.endpoint, home, signed, &skip).await;
        bound.endpoint.close().await;
        Ok(pushed)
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
        json_line(&json!({"v": 1, "ok": true, "kind": "network", "removed": removed.name, "id": removed.id, "epoch": removed.epoch, "handed_to": handed_json(&removed.handed_to)}));
        return Ok(0);
    }
    crate::say(&format!(
        "removed \"{}\" ({}) from {}; the list of members is at epoch {}. The machine is refused from its next connection.",
        removed.name,
        id12(&removed.id),
        removed.network,
        removed.epoch
    ));
    say_handed(&removed.handed_to);
    Ok(0)
}

fn say_handed(handed_to: &[(String, Result<(), String>)]) {
    for (name, outcome) in handed_to {
        match outcome {
            Ok(()) => crate::say(&format!("  {name} has the new list")),
            Err(why) => crate::say(&format!("  {name} could not be reached ({why}); it takes the list when it next talks to a machine that has it")),
        }
    }
}

fn handed_json(handed_to: &[(String, Result<(), String>)]) -> Vec<Value> {
    handed_to.iter().map(|(name, outcome)| json!({"name": name, "ok": outcome.is_ok(), "why": outcome.as_ref().err()})).collect()
}

/// `azci network role MACHINE agent|member [--json]`: on the machine that holds the owner key.
pub fn role_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let [key, role] = args.as_slice() else { return Err("usage: azci network role MACHINE agent|member [--json]".to_string()) };
    let (name, epoch, handed_to) = change_role(store, &Home::open()?, key, role)?;
    if json_out {
        json_line(&json!({"v": 1, "ok": true, "kind": "network", "machine": name, "role": role, "epoch": epoch, "handed_to": handed_json(&handed_to)}));
        return Ok(0);
    }
    crate::say(&format!("\"{name}\" is {} of the network; the list of members is at epoch {epoch}.", if role == devices::ROLE_AGENT { "an agent" } else { "a member" }));
    say_handed(&handed_to);
    Ok(0)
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

/// Takes the settings of the machines, the name file and the list away from this machine's folder. The list goes last, so that a leave
/// that broke off is done again.
pub(super) fn forget_rest(home: &Home) -> Result<(), String> {
    for file in [home.rights_file(), home.rights_state_file(), home.network_file(), home.members_file()] {
        if file.is_file() {
            std::fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        }
    }
    Ok(())
}

/// [`forget_rest`], and an owner key is kept under the name of its network.
pub(super) fn forget_files(home: &Home, have: &Summary) -> Result<(), String> {
    forget_rest(home)?;
    let owner = home.owner_key_file();
    if owner.is_file() {
        let kept = home.dir.join(format!("owner-{}-{}.key", have.name, have.id));
        std::fs::rename(&owner, &kept).map_err(|e| format!("{}: {e}", owner.display()))?;
    }
    Ok(())
}

/// Takes this machine out of its network. A machine without the owner key tells the machine that holds it first (the line
/// says how that went). The last machine ends the network. Returns the lines to say.
fn leave_here(relay: Option<&str>, home: &Home, have: &Summary) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    if have.owner_here {
        let kept = home.dir.join(format!("owner-{}-{}.key", have.name, have.id));
        if have.machines == 1 {
            lines.push(format!("{} ends with its last machine; the owner key is kept in {}", have.name, kept.display()));
        } else {
            lines.push(format!("the owner key of {} is kept in {}; the other machines keep their list", have.name, kept.display()));
        }
    } else {
        let identity = keys::load_or_create(home)?;
        let told = runtime()?.block_on(async {
            let bound = endpoint::bind(&identity, relay, Lan::Look).await?;
            let told = client::send_leave(&bound.endpoint, home, &identity).await;
            bound.endpoint.close().await;
            Ok::<_, String>(told)
        })?;
        lines.push(match told {
            Ok(()) => format!("{} was told and took this machine out of {}", have.keeper_name, have.name),
            Err(why) => format!(
                "{} could not be told ({why}); the machine that holds the owner key takes this machine out of {} with azci network remove {}",
                have.keeper_name, have.name, have.this_name
            ),
        });
    }
    forget_files(home, have)?;
    Ok(lines)
}

/// `azci leave [--json]`.
pub fn leave_command(store: &Store, rest: &[String]) -> Result<u8, String> {
    let mut args = rest.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("usage: azci leave [--json]; not {extra:?}"));
    }
    let home = Home::open()?;
    let Some(have) = summary(&home)? else {
        // the files of a network that lost its list
        forget_rest(&home)?;
        if json_out {
            json_line(&json!({"v": 1, "ok": true, "left": Value::Null}));
        } else {
            crate::say("This machine is in no network.");
        }
        return Ok(0);
    };
    let lines = leave_here(settings::load(store).relay.as_deref(), &home, &have)?;
    let restarted = listener::restart_if_installed(store, None);
    if json_out {
        json_line(&json!({"v": 1, "ok": true, "left": have.name, "id": have.id, "lines": lines, "listener": restarted}));
        return Ok(0);
    }
    for line in &lines {
        crate::say(line);
    }
    crate::say(&format!("This machine left {} (id {}).", have.name, have.id));
    if let Some(line) = restarted {
        crate::say(&line);
    }
    Ok(0)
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
        return Err("this machine is in no network: azci network create NAME makes one, and azci install --ssh adds the machine to it".to_string());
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
        &format!("{}@{}", have.this_id, SocketAddr::new(ip, port)),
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
    let id = machine.get("id").and_then(Value::as_str).ok_or("the answer has no id of the machine")?;
    let udp = machine.get("port").and_then(Value::as_u64).and_then(|p| u16::try_from(p).ok()).ok_or_else(|| format!("the listener of {login} is not running; azci join NAME starts it there"))?;
    let addr = (host.as_str(), udp).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.find(SocketAddr::is_ipv4).ok_or_else(|| format!("{host} has no IPv4 address"))?;
    Ok((Direct { id: id.parse().map_err(|e| format!("the id of the machine at {login} is none: {e}"))?, addr }, said.get("network").cloned()))
}

/// Reads `ID@IP:PORT`.
fn parse_at(text: &str) -> Result<Direct, String> {
    let (id, addr) = text.split_once('@').ok_or_else(|| format!("--at takes ID@IP:PORT, for example --at {}@192.168.1.5:7477; azci network --json on the machine prints the id", "9c8a62b5".repeat(8)))?;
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
    let current = summary(&home)?;
    if let Some(have) = &current {
        if have.name == network && typed_id.as_deref().is_none_or(|id| id == have.id) {
            return Err(format!("This machine is in {} (id {}) already", have.name, have.id));
        }
    }
    let identity = keys::load_or_create(&home)?;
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
    let mut confirm = confirmation(typed_id.as_deref(), current.as_ref().map(|have| (have.name.clone(), have.id.clone())), json_out);
    let rt = runtime()?;
    let signed = rt.block_on(client::join_with(&home, &identity, &want, machine.as_deref(), direct, conf.relay.as_deref(), wait, &mut confirm, &mut say))?;
    // a machine that is in a network leaves it, and the files of the new network take their place
    let mut left_lines = Vec::new();
    let kept = current.as_ref().map(|_| std::fs::read(home.members_file())).transpose().map_err(|e| format!("{}: {e}", home.members_file().display()))?;
    if let Some(have) = &current {
        left_lines = leave_here(conf.relay.as_deref(), &home, have)?;
    }
    if let Err(why) = devices::accept(&home, &signed.envelope) {
        if let Some(bytes) = kept {
            let _ = std::fs::write(home.members_file(), bytes);
        }
        return Err(why);
    }
    let me = signed.list.find(&identity.id_hex()).map_or("this machine".to_string(), |d| d.name.clone());
    // the machine that joined takes jobs, too: its listener service is installed (or started again) in the same step
    let installed = listener::install_here(store, mode);
    if json_out {
        let members: Vec<Value> = signed.list.devices.iter().map(|d| json!({"name": d.name, "role": d.role, "id": d.id})).collect();
        let listener_json = installed.as_ref().ok().map(|(done, manager, unit)| serde_json::from_str::<Value>(&done.json(*manager, unit)).unwrap_or(Value::Null));
        json_line(&json!({
            "v": 1, "ok": true, "name": me, "network": signed.list.name, "id": signed.list.short_id(), "epoch": signed.list.epoch,
            "owner_fingerprint": pair::owner_fingerprint(&signed.list.owner_keys), "members": members, "left": current.as_ref().map(|have| have.name.clone()),
            "listener": listener_json, "listener_error": installed.as_ref().err(),
        }));
        return Ok(0);
    }
    for line in &left_lines {
        crate::say(line);
    }
    crate::say(&format!(
        "Joined: \"{me}\" is a member of {} (id {}), epoch {}, owner fingerprint {}.",
        signed.list.name,
        signed.list.short_id(),
        signed.list.epoch,
        pair::owner_fingerprint(&signed.list.owner_keys)
    ));
    crate::say("Members:");
    for d in &signed.list.devices {
        crate::say(&format!("  {:<20} {}", d.name, super::cli::role_word(&d.role)));
    }
    match installed {
        Ok((done, _, _)) => {
            crate::say(&done.line);
            for line in &done.next {
                crate::say(line);
            }
        }
        Err(why) => eprintln!("AzCI: the listener service was not installed: {why}\nNext: azci mesh serve runs the listener in this terminal"),
    }
    Ok(0)
}

#[cfg(test)]
#[path = "network_test.rs"]
mod tests;
