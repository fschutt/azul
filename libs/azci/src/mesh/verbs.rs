//! The one set of verbs for the servers and runners of a person: `azci install --ssh USER@HOST`, `azci list`, `azci remove NAME`.
//!
//! A machine is one of two kinds. An `ssh` machine was installed over ssh (`node add`): AzCI sits on it, the person's key opens it.
//! A `mesh` machine joined the mesh of the person's own machines (`join`, accepted on a screen). `list` shows both, `remove` takes either
//! away, `install --ssh` is `node add` under the word the pages use.
//!
//! With `--json` each command prints one line, `{"v":1,...}`, and an error is `{"v":1,"ok":false,"error":...}` with exit code 1.

use serde_json::{json, Value};

use crate::{
    args::take_flag,
    job::Store,
    machine_check::{self, Level},
    node::{self, Node},
};

/// What a command that was asked for JSON says when it fails.
fn failure(why: &str) -> Result<u8, String> {
    crate::say_json(&json!({"v": 1, "ok": false, "error": why}));
    Ok(1)
}

/// `azci install --ssh USER@HOST ...`.
pub fn install(store: &Store, args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let result = install_machine(store, &mut args, json_out);
    match result {
        Err(why) if json_out => failure(&why),
        other => other,
    }
}

fn install_machine(store: &Store, args: &mut Vec<String>, json_out: bool) -> Result<u8, String> {
    const USAGE: &str = "usage: azci install --ssh USER@HOST[:PORT] --key FILE [--password] [--name NAME] [--host-key SHA256:FP]; azci install --lan USER@NAME --host-key SHA256:FP --key FILE";
    let has_password_only = take_flag(args, "--password");
    let by_name = args.iter().any(|a| a == "--lan");
    let word = if by_name { "--lan" } else { "--ssh" };
    let at = args.iter().position(|a| a == word).ok_or(USAGE)?;
    if at + 1 >= args.len() {
        return Err(format!("{word} needs a machine; {USAGE}"));
    }
    let target = args.remove(at + 1);
    args.remove(at);
    let mut add = vec![target];
    if by_name {
        add.push("--lan".to_string());
    }
    add.append(args);
    if has_password_only {
        if json_out {
            return Err("--password asks a person at the terminal, and --json has none".to_string());
        }
        bring_key(store, &add)?;
    }
    let node = node::add_node(store, &add)?;
    // the machine joins the network of this one: its service starts with the join; a machine that cannot keep a service says why and
    // stays an ssh machine
    let joined = join_network(&node);
    let next = format!("azci run --node {} -- 'ls'", node.name);
    // a look at the machine: it changes nothing, and an install that worked stays one that worked
    let checked = machine_check::over_ssh(&node).map(|facts| {
        let findings = machine_check::judge(&facts, &[]);
        (facts, findings)
    });
    if json_out {
        let (line, why) = match &joined {
            Ok(brought) => (Some(brought.to_string()), None),
            Err(why) => (None, Some(why.to_string())),
        };
        crate::say_json(&json!({"v": 1, "ok": true, "kind": "ssh", "name": node.name, "login": node.login, "port": node.port, "next": next, "joined": line, "join_error": why,
            "check": checked.as_ref().ok().map(|(facts, findings)| machine_check::to_json(facts, findings)), "check_error": checked.as_ref().err()}));
    } else {
        match &joined {
            Ok(brought) => crate::say(&format!("{}: {brought}", node.name)),
            Err(why) => eprintln!("AzCI: {}: it did not join the network: {why}", node.name),
        }
        match &checked {
            Ok((_, findings)) => {
                for finding in findings.iter().filter(|finding| finding.level != Level::Fine) {
                    crate::say(&finding.to_string());
                }
            }
            Err(why) => eprintln!("AzCI: {}: the check of the machine: {why}", node.name),
        }
    }
    Ok(0)
}

/// A machine that has only a password gets the key first.
#[cfg(feature = "ssh-password")]
fn bring_key(store: &Store, add: &[String]) -> Result<(), String> {
    crate::install_password::first(store, add)
}

#[cfg(not(feature = "ssh-password"))]
fn bring_key(_: &Store, _: &[String]) -> Result<(), String> {
    Err("this build of azci takes a key only: ssh-copy-id puts yours there".to_string())
}

/// The machine that was installed over ssh joins the network of this machine.
#[cfg(feature = "mesh")]
fn join_network(node: &Node) -> Result<super::net::over_ssh::Brought, super::net::over_ssh::NotJoined> {
    super::net::over_ssh::bring_node(node)
}

#[cfg(not(feature = "mesh"))]
fn join_network(_: &Node) -> Result<String, String> {
    Err("this build of azci has no network".to_string())
}

/// `azci list` and `azci remove`.
pub fn command(store: &Store, name: &str, args: &[String]) -> Result<u8, String> {
    let json_out = args.iter().any(|a| a == "--json");
    let result = match name {
        "list" => list(store, args),
        _ => remove(store, args),
    };
    match result {
        Err(why) if json_out => failure(&why),
        other => other,
    }
}

/// One SSH node read from `<store>/nodes/<name>` without calling `ssh` or printing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshEntry {
    pub name: String,
    /// `Some` when the file parsed; `None` when it is missing or damaged.
    pub node: Option<Node>,
    /// The last loss note for a valid node, or the read/parse error for a damaged node.
    pub why: Option<String>,
}

/// Reads all SSH nodes from `<store>/nodes/` without printing or spawning `ssh`.
pub fn list_ssh(store: &Store) -> Vec<SshEntry> {
    let mut entries = Vec::new();
    for name in node::names(store) {
        if !node::valid_name(&name) {
            entries.push(SshEntry { name: name.clone(), node: None, why: Some(format!("there is no node {name:?}, see `azci list`")) });
            continue;
        }
        match std::fs::read_to_string(store.root.join("nodes").join(&name)) {
            Ok(text) => match Node::parse(&name, &text) {
                Some(node) => entries.push(SshEntry { name: name.clone(), node: Some(node), why: node::last_lost(store, &name) }),
                None => entries.push(SshEntry { name: name.clone(), node: None, why: Some(format!("the file of node {name:?} is damaged")) }),
            },
            Err(_) => entries.push(SshEntry { name: name.clone(), node: None, why: Some(format!("there is no node {name:?}, see `azci list`")) }),
        }
    }
    entries
}

/// The machines that were installed over ssh, as JSON: they are not asked, so `online` is null.
fn ssh_machines(store: &Store) -> Vec<Value> {
    list_ssh(store)
        .into_iter()
        .map(|entry| match entry.node {
            Some(node) => json!({
                "kind": "ssh", "name": node.name, "login": node.login, "port": node.port, "key": node.key.display().to_string(),
                "this_machine": false, "online": Value::Null, "why": entry.why,
            }),
            None => json!({"kind": "ssh", "name": entry.name, "this_machine": false, "online": false, "why": entry.why.unwrap_or_default()}),
        })
        .collect()
}

/// The names of the other members of the mesh of this machine, from the file.
pub fn member_names() -> Vec<String> {
    #[cfg(feature = "mesh")]
    return super::net::cli::member_names();
    #[cfg(not(feature = "mesh"))]
    Vec::new()
}

/// The name of this machine in its mesh, when it is in one.
pub fn own_name() -> Option<String> {
    #[cfg(feature = "mesh")]
    return super::net::cli::own_name();
    #[cfg(not(feature = "mesh"))]
    None
}

/// `azci status --node NAME` for a member of the mesh: how it is, from the box itself.
pub fn member_status(store: &Store, name: &str) -> Result<u8, String> {
    #[cfg(feature = "mesh")]
    return super::net::cli::member_status(store, name);
    #[cfg(not(feature = "mesh"))]
    {
        let _ = store;
        Err(format!("this build of azci has no mesh, so {name:?} cannot be reached\nNext: azci install --ssh USER@HOST --key FILE"))
    }
}

/// The mesh of this machine (asked now), or nothing, or why it could not be read.
#[cfg(feature = "mesh")]
fn mesh_view(store: &Store) -> (Option<super::net::cli::View>, Option<String>) {
    match super::net::cli::view(store) {
        Ok(view) => (view, None),
        Err(why) => (None, Some(why)),
    }
}

fn list(store: &Store, args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let json_out = take_flag(&mut args, "--json");
    if let Some(extra) = args.first() {
        return Err(format!("`azci list` takes --json only, not {extra:?}"));
    }
    let ssh = ssh_machines(store);
    #[cfg(feature = "mesh")]
    let (view, mesh_error) = mesh_view(store);
    #[cfg(not(feature = "mesh"))]
    let (view, mesh_error): (Option<()>, Option<String>) = (None, None);

    if json_out {
        #[cfg(feature = "mesh")]
        let (machines, header) = {
            let mut machines = ssh;
            let header = view.as_ref().map(|v| {
                machines.extend(v.machines.iter().cloned());
                super::net::cli::view_header(v)
            });
            (machines, header)
        };
        #[cfg(not(feature = "mesh"))]
        let (machines, header): (Vec<Value>, Option<Value>) = (ssh, None);
        // version 1: {"v":1,"machines":[...],"mesh":{founder,epoch,owner_fingerprint}|null,"mesh_error":string|null}
        crate::say_json(&json!({"v": 1, "machines": machines, "mesh": header, "mesh_error": mesh_error}));
        return Ok(0);
    }

    let text = |m: &Value, key: &str| m.get(key).and_then(Value::as_str).unwrap_or("?").to_string();
    for m in &ssh {
        let line = match m.get("login") {
            Some(_) => format!("{:<16} ssh      {}:{}", text(m, "name"), text(m, "login"), m.get("port").and_then(Value::as_u64).unwrap_or(22)),
            None => format!("{:<16} ssh      {}", text(m, "name"), text(m, "why")),
        };
        match m.get("why").and_then(Value::as_str) {
            Some(lost) if m.get("login").is_some() => crate::say(&format!("{line}  {lost}")),
            _ => crate::say(&line),
        }
    }
    #[cfg(feature = "mesh")]
    {
        if let Some(view) = &view {
            super::net::cli::print_view(view);
        }
    }
    if let Some(why) = &mesh_error {
        crate::say(&format!("mesh: {why}"));
    }
    if ssh.is_empty() && view.is_none() && mesh_error.is_none() {
        crate::say("no machines yet");
    }
    Ok(0)
}

/// Which kind of machine `remove NAME` means.
fn pick(name: &str, is_ssh: bool, is_mesh: bool, only_ssh: bool, only_mesh: bool) -> Result<&'static str, String> {
    if only_ssh && only_mesh {
        return Err("--ssh and --mesh exclude each other".to_string());
    }
    match (is_ssh && !only_mesh, is_mesh && !only_ssh) {
        (true, true) => Err(format!("{name:?} is a machine installed over ssh and a member of the mesh: say --ssh or --mesh")),
        (true, false) => Ok("ssh"),
        (false, true) => Ok("mesh"),
        (false, false) => Err(format!("there is no machine {name:?} here, see `azci list`")),
    }
}

fn remove(store: &Store, args: &[String]) -> Result<u8, String> {
    let mut args = args.to_vec();
    let json_out = take_flag(&mut args, "--json");
    let (only_ssh, only_mesh) = (take_flag(&mut args, "--ssh"), take_flag(&mut args, "--mesh"));
    let [name] = args.as_slice() else { return Err("usage: azci remove NAME [--ssh|--mesh] [--json]".to_string()) };
    let is_ssh = node::names(store).contains(name);
    #[cfg(feature = "mesh")]
    let is_mesh = !only_ssh && super::net::cli::is_member(name);
    #[cfg(not(feature = "mesh"))]
    let is_mesh = false;
    let kind = pick(name, is_ssh, is_mesh, only_ssh, only_mesh)?;
    #[cfg(feature = "mesh")]
    {
        if kind == "mesh" {
            let mut take_out = vec!["remove".to_string(), name.clone()];
            if json_out {
                take_out.push("--json".to_string());
            }
            return super::net::cli::command(store, "network", &take_out);
        }
    }
    debug_assert_eq!(kind, "ssh");
    forget_ssh(store, name, json_out)
}

/// An ssh machine is forgotten here without printing: its file in `nodes` and its note about the last loss go.
pub fn forget_ssh_quiet(store: &Store, name: &str) -> Result<(), String> {
    if !node::valid_name(name) {
        return Err(format!("there is no node {name:?}, see `azci list`"));
    }
    std::fs::remove_file(store.root.join("nodes").join(name)).map_err(|e| format!("{name}: {e}"))?;
    let _ = std::fs::remove_file(store.root.join("node-status").join(name));
    Ok(())
}

/// An ssh machine is forgotten here: its file in `nodes` and its note about the last loss go. `name` is one of the entries of the folder.
fn forget_ssh(store: &Store, name: &str, json_out: bool) -> Result<u8, String> {
    forget_ssh_quiet(store, name)?;
    if json_out {
        crate::say_json(&json!({"v": 1, "ok": true, "kind": "ssh", "removed": name}));
    } else {
        crate::say(&format!("removed {name:?} from this machine's list; AzCI stays on it (~/.local/bin/azci there)"));
    }
    Ok(0)
}

#[cfg(test)]
#[path = "verbs_test.rs"]
mod tests;
