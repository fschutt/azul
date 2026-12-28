//! One resolver for `--node <name>`. A node is this machine, an ssh node, a member of the mesh or a forge node, and it differs
//! from the others only in how it was added. The name is looked up in that order for every verb, so `azci run --node box`
//! reaches a mesh member the same way as an ssh node. A name that no node answers to prints every node that is known.

use crate::{
    forge,
    job::{Code, Store},
    mesh,
    node::Node,
    system,
};

/// `--node any`: the scheduler picks this machine or a member of the network. No node has this name.
pub const ANY: &str = "any";

/// How a node was added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Here,
    Ssh,
    Mesh,
    Forge,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Here => "this machine",
            Kind::Ssh => "ssh",
            Kind::Mesh => "mesh",
            Kind::Forge => "forge",
        }
    }
}

/// What a name stands for.
#[derive(Debug, PartialEq, Eq)]
pub enum Resolved {
    Here,
    Ssh(Node),
    Mesh(String),
    Forge(String),
    /// An ssh machine that joined the mesh: one node with two ways to reach it.
    SshAndMesh(Node),
}

/// `--via ssh|mesh`: which way to reach a node that has two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Via {
    Ssh,
    Mesh,
}

/// The nodes that are known, each with the way it was added. A machine that is added two ways is listed twice.
pub fn known(store: &Store, members: &[String]) -> Vec<(String, Kind)> {
    let mut out = vec![("here".to_string(), Kind::Here)];
    out.extend(crate::node::names(store).into_iter().map(|name| (name, Kind::Ssh)));
    let mut members = members.to_vec();
    members.sort();
    out.extend(members.into_iter().map(|name| (name, Kind::Mesh)));
    out.extend(forge::names(store).into_iter().map(|name| (name, Kind::Forge)));
    out
}

/// The name that is wrong, and what to type instead.
fn unknown(store: &Store, name: &str, members: &[String]) -> String {
    let mut lines: Vec<(String, Vec<&'static str>)> = Vec::new();
    for (known, kind) in known(store, members) {
        match lines.iter_mut().find(|(n, _)| *n == known) {
            Some((_, kinds)) => kinds.push(kind.word()),
            None => lines.push((known, vec![kind.word()])),
        }
    }
    let list: Vec<String> = lines.iter().map(|(n, kinds)| format!("{n} ({})", kinds.join(", "))).collect();
    let next = if lines.len() == 1 {
        "azci install --ssh USER@HOST --key FILE adds a machine, azci join (on that machine) asks to enter the mesh"
    } else {
        "azci list shows each node and whether it answers"
    };
    format!("there is no node {name:?}; the nodes are: {}\nNext: {next}", list.join(", "))
}

/// The node a name stands for, with the name of this machine and the members of the mesh given.
pub fn resolve_in(store: &Store, name: &str, this: Option<&str>, members: &[String]) -> Result<Resolved, String> {
    if name == "here" || this.is_some_and(|this| this == name) {
        return Ok(Resolved::Here);
    }
    if name == ANY {
        return Err("--node any is for azci run: it picks the machine that a new job goes to\nNext: azci list shows where a job runs".to_string());
    }
    let ssh = match Node::load(store, name) {
        Ok(node) => Some(node),
        // a node file that is there and unreadable says so, and is not taken for a name nobody knows
        Err(why) if crate::node::names(store).iter().any(|n| n == name) => return Err(why),
        Err(_) => None,
    };
    let mesh = members.iter().any(|m| m == name);
    match (ssh, mesh) {
        (Some(node), true) => return Ok(Resolved::SshAndMesh(node)),
        (Some(node), false) => return Ok(Resolved::Ssh(node)),
        (None, true) => return Ok(Resolved::Mesh(name.to_string())),
        (None, false) => {}
    }
    if forge::names(store).iter().any(|n| n == name) {
        return Ok(Resolved::Forge(name.to_string()));
    }
    Err(unknown(store, name, members))
}

/// The node a name stands for on this machine.
pub fn resolve(store: &Store, name: &str) -> Result<Resolved, String> {
    // this machine answers to its host name and to its own name in the mesh
    let this = system::host_name().into_iter().chain(mesh::verbs::own_name()).find(|own| own == name);
    let found = resolve_in(store, name, this.as_deref(), &mesh::verbs::member_names())?;
    if matches!(found, Resolved::Ssh(_) | Resolved::SshAndMesh(_)) {
        crate::node::say_mux_off(store);
    }
    Ok(found)
}

/// `--via ssh|mesh`, taken out of the arguments before `--`.
pub fn take_via(args: &[String]) -> Result<(Option<Via>, Vec<String>), String> {
    let end = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let Some(at) = args[..end].iter().position(|a| a == "--via") else { return Ok((None, args.to_vec())) };
    let word = args.get(at + 1).filter(|_| at + 1 < end).ok_or("--via needs ssh or mesh")?;
    let via = match word.as_str() {
        "ssh" => Via::Ssh,
        "mesh" => Via::Mesh,
        other => return Err(format!("--via takes ssh or mesh, not {other:?}")),
    };
    let mut rest = args.to_vec();
    rest.drain(at..at + 2);
    Ok((Some(via), rest))
}

/// The way to reach the node: a node with two ways uses ssh unless `--via mesh` says otherwise, because only ssh has every verb
/// until a job on the mesh has a code on the machine that sent it.
pub fn pick(name: &str, found: Resolved, via: Option<Via>) -> Result<Resolved, String> {
    match (found, via) {
        (Resolved::SshAndMesh(node), Some(Via::Mesh)) => Ok(Resolved::Mesh(node.name)),
        (Resolved::SshAndMesh(node), _) => Ok(Resolved::Ssh(node)),
        (found, None) => Ok(found),
        (found @ Resolved::Ssh(_), Some(Via::Ssh)) | (found @ Resolved::Mesh(_), Some(Via::Mesh)) => Ok(found),
        (Resolved::Ssh(_), Some(Via::Mesh)) => Err(format!("--via mesh: {name:?} is an ssh node, not a member of the mesh\nNext: azci join, on that machine")),
        (Resolved::Mesh(_), Some(Via::Ssh)) => Err(format!("--via ssh: {name:?} is a member of the mesh and was not installed over ssh\nNext: azci install --ssh USER@HOST --key FILE --name {name}")),
        (_, Some(_)) => Err(format!("--via ssh and --via mesh are for a node that is reached over ssh or the mesh, and {name:?} is neither")),
    }
}

/// The ssh node a name stands for, for a verb that sends work over ssh (a split).
pub fn ssh_of(store: &Store, name: &str) -> Result<Node, String> {
    match resolve(store, name)? {
        Resolved::Ssh(node) | Resolved::SshAndMesh(node) => Ok(node),
        Resolved::Here => Err("`here` is this machine: a split with no node runs on it".to_string()),
        Resolved::Mesh(_) => Err(format!("{name:?} is a member of the mesh, and a split sends its steps over ssh nodes\nNext: azci install --ssh USER@HOST --key FILE --name {name}")),
        Resolved::Forge(_) => Err(format!("{name:?} is a forge node, and a split sends its steps over ssh nodes")),
    }
}

/// The most characters of a node name.
pub const MOST_NODE_NAME: usize = 64;

/// A node name has letters, digits, `-`, `_` and `.`.
pub fn is_node_name(text: &str) -> bool {
    !text.is_empty() && text.len() <= MOST_NODE_NAME && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// The verbs that take the code of a job: on a member of the mesh they are the verbs of this machine, because a job that runs on a
/// member is a job of this machine (see `remote.rs`).
static JOB_VERBS: [&str; 7] = ["status", "wait", "watch", "logs", "files", "get", "cancel"];

/// A verb on a mesh member or a forge node. `args` start with the verb. `None`: the verb is the one of this machine, and runs here.
pub fn on_other(store: &Store, found: &Resolved, args: &[String], given: &crate::secrets::Given) -> Result<Option<u8>, String> {
    let (verb, rest) = args.split_first().map_or(("", &[][..]), |(v, r)| (v.as_str(), r));
    match found {
        Resolved::Mesh(name) if verb == "run" => crate::run(store, rest, Some(crate::remote::Goes { node: name, next: None }), given).map(Some),
        Resolved::Mesh(name) if JOB_VERBS.contains(&verb) => on_member(store, name, verb, rest),
        Resolved::Mesh(name) => Err(format!(
            "`azci {verb} --node {name}` is not a verb of a member of the mesh\n\
             Next: azci run --node {name} -- '<command>' starts a job there; azci {} CODE follows it",
            JOB_VERBS.join("|")
        )),
        Resolved::Forge(name) if matches!(verb, "status" | "wait" | "logs") => {
            // the verb of the forge for the log of a run is `log`
            let mut forge_args = vec![if verb == "logs" { "log" } else { verb }.to_string(), name.clone()];
            forge_args.extend(rest.iter().cloned());
            forge::command(store, &forge_args).map(Some)
        }
        Resolved::Forge(name) => Err(format!(
            "the forge node {name:?} takes `azci status|wait|logs --node {name} <run id>`; a run starts with the forge verbs\n\
             Next: azci forge run {name} REF RUNNER '<command>'"
        )),
        _ => Err("this node is reached by its own verbs".to_string()),
    }
}

/// A verb that takes the code of a job, with `--node` naming a member of the mesh: the job must be a job on that member, and then
/// the verb runs here. `status` with no code says how the member is and which jobs of this machine run on it.
fn on_member(store: &Store, name: &str, verb: &str, rest: &[String]) -> Result<Option<u8>, String> {
    let codes: Vec<&String> = rest.iter().filter(|a| !a.starts_with('-') && Code::parse(a).is_some()).collect();
    if codes.is_empty() && verb == "status" {
        let said = mesh::verbs::member_status(store, name)?;
        crate::list(store, &crate::agent::caller(), Some(name));
        return Ok(Some(said));
    }
    for code in codes {
        let job = store.job_named(code)?;
        match crate::remote::node_of(&job) {
            Some(node) if node == name => {}
            Some(node) => return Err(format!("job {} runs on {node}, not on {name}\nNext: azci {verb} {} --node {node}", job.code, job.code)),
            None => return Err(format!("job {} runs on this machine, not on {name}\nNext: azci {verb} {}", job.code, job.code)),
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "nodes_test.rs"]
mod tests;
