//! The one set of verbs for the servers and runners of a person: `azci install --ssh USER@HOST`, `azci list`, `azci remove NAME`.
//!
//! A machine is one of two kinds. An `ssh` machine was installed over ssh (`node add`): AzCI sits on it, the person's key opens it.
//! A `mesh` machine joined the mesh of the person's own machines (`join`, accepted on a screen). `list` shows both, `remove` takes either
//! away, `install --ssh` is `node add` under the word the pages use. The old words `node add` and `node ls` stay and say the new ones.
//!
//! With `--json` each command prints one line, `{"v":1,...}`, and an error is `{"v":1,"ok":false,"error":...}` with exit code 1.

use serde_json::{json, Value};

use crate::{
    job::Store,
    node::{self, Node},
};

/// The lines `azci help` adds for these verbs.
pub static HELP: &str = "  azci install --ssh USER@HOST[:PORT] --key FILE [--name NAME] [--binary FILE] [--json]
                                     put AzCI on a Linux machine over ssh and run a smoke job there (alias of `node add`);
                                     the last line is `Next: azci run --node NAME -- 'ls'`
  azci list [--json]                 the machines of this person: those installed over ssh, and the members of the mesh
                                     (with whether they are there)
  azci remove NAME [--ssh|--mesh] [--json]
                                     take a machine out: an ssh machine is forgotten here (AzCI stays on it); a member of the mesh
                                     is revoked by the founder
  azci remove --service [--json]     take the listener service of this machine away (what `azci install` put there)
  --server NAME, --runner NAME       other words for --node NAME";

/// The line the old words say, on stderr, when the new word does the same: `node add` and `node ls`.
pub fn hint(args: &[String]) -> Option<&'static str> {
    match args.first().map(String::as_str) {
        Some("add") => Some("also: azci install --ssh USER@HOST --key FILE"),
        Some("ls") => Some("also: azci list"),
        _ => None,
    }
}

/// Takes `flag` out of the arguments; whether it was there.
fn take_flag(args: &mut Vec<String>, flag: &str) -> bool {
    let before = args.len();
    args.retain(|a| a != flag);
    args.len() != before
}

/// What a command that was asked for JSON says when it fails.
fn failure(why: &str) -> Result<u8, String> {
    crate::say(&json!({"v": 1, "ok": false, "error": why}).to_string());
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
    let at = args.iter().position(|a| a == "--ssh").ok_or("usage: azci install --ssh USER@HOST[:PORT] --key FILE [--name NAME]")?;
    if at + 1 >= args.len() {
        return Err("--ssh needs USER@HOST[:PORT]; usage: azci install --ssh USER@HOST[:PORT] --key FILE [--name NAME]".to_string());
    }
    let target = args.remove(at + 1);
    args.remove(at);
    let mut add = vec![target];
    add.append(args);
    let node = node::add_node(store, &add)?;
    // the listener service goes on the machine with the program: its own `azci install`, run there; a machine that cannot keep a
    // service says why and stays an ssh machine
    let listener = remote_listener(&node);
    let next = format!("azci run --node {} -- 'ls'", node.name);
    if json_out {
        crate::say(&json!({"v": 1, "ok": true, "kind": "ssh", "name": node.name, "login": node.login, "port": node.port, "next": next, "listener": listener.as_ref().ok(), "listener_error": listener.as_ref().err()}).to_string());
    } else {
        match &listener {
            Ok(lines) => lines.lines().for_each(|line| crate::say(&format!("{}: {line}", node.name))),
            Err(why) => eprintln!("AzCI: {}: the listener service was not installed: {why}", node.name),
        }
        crate::say(&format!("Next: {next}"));
    }
    Ok(0)
}

/// `azci install` on the machine that was installed over ssh: the lines it printed, or why the service was not installed.
fn remote_listener(node: &Node) -> Result<String, String> {
    let out = node.azci(&["install".to_string()]).stdin(std::process::Stdio::null()).output().map_err(|e| format!("ssh: {e}"))?;
    let said = |bytes: &[u8]| String::from_utf8_lossy(bytes).trim().to_string();
    if out.status.success() {
        Ok(said(&out.stdout))
    } else {
        let why = if out.stderr.is_empty() { said(&out.stdout) } else { said(&out.stderr) };
        Err(why.lines().next().unwrap_or("it failed").to_string())
    }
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

/// The machines that were installed over ssh, as JSON: they are not asked, so `online` is null.
fn ssh_machines(store: &Store) -> Vec<Value> {
    let mut machines = Vec::new();
    for name in node::names(store) {
        match Node::load(store, &name) {
            Ok(node) => machines.push(json!({
                "kind": "ssh", "name": node.name, "login": node.login, "port": node.port, "key": node.key.display().to_string(),
                "this_machine": false, "online": Value::Null, "why": node::last_lost(store, &name),
            })),
            Err(why) => machines.push(json!({"kind": "ssh", "name": name, "this_machine": false, "online": false, "why": why})),
        }
    }
    machines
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
        crate::say(&json!({"v": 1, "machines": machines, "mesh": header, "mesh_error": mesh_error}).to_string());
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
        crate::say("Next: azci install --ssh USER@HOST --key FILE");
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
    if take_flag(&mut args, "--service") {
        if let Some(extra) = args.first() {
            return Err(format!("`azci remove --service` takes --json only, not {extra:?}"));
        }
        return super::remove_listener(store, json_out);
    }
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
            let mut revoke = vec!["revoke".to_string(), name.clone()];
            if json_out {
                revoke.push("--json".to_string());
            }
            return super::net::cli::command(store, "mesh", &revoke);
        }
    }
    debug_assert_eq!(kind, "ssh");
    forget_ssh(store, name, json_out)
}

/// An ssh machine is forgotten here: its file in `nodes` and its note about the last loss go. `name` is one of the entries of the folder.
fn forget_ssh(store: &Store, name: &str, json_out: bool) -> Result<u8, String> {
    std::fs::remove_file(store.root.join("nodes").join(name)).map_err(|e| format!("{name}: {e}"))?;
    let _ = std::fs::remove_file(store.root.join("node-status").join(name));
    if json_out {
        crate::say(&json!({"v": 1, "ok": true, "kind": "ssh", "removed": name}).to_string());
    } else {
        crate::say(&format!("removed {name:?} from this machine's list; AzCI stays on it (~/.local/bin/azci there)"));
    }
    Ok(0)
}

#[cfg(test)]
#[path = "verbs_test.rs"]
mod tests;
