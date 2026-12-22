//! `azproxy relay topology | nodes | promote` on the server that holds the site. The calls of the owner's computer run these there.

use std::{io::Write, path::Path, time::Duration};

use azdrive_cli::tools::{
    exit::{self, Failure},
    perm,
};
use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use super::{
    config::{Kind, Node, Range, Role, Topology, FILE},
    connector,
    promote::{promote, Hands, Pace},
    router::{Router, NODES_FILE, NODES_FRESH_SECONDS},
};
use crate::{
    args::Parsed,
    cli::{say, Env},
    relay::{backend::{BackendKind, TlsMode, HARD_ROW_CAP}, command::own_like, mysql::SessionRules, store},
};

/// The sessions of the switch itself may do everything their user may.
const OPEN: SessionRules = SessionRules { read_only: false, row_limit: HARD_ROW_CAP };
/// The most bytes of a topology that is given.
const MAX_BYTES: usize = 512 * 1024;

/// The highest epoch that a person can set; a switch counts on from it.
const MAX_SET_EPOCH: u64 = 1_000_000_000;

fn refused(why: impl Into<String>) -> Failure {
    Failure::new(exit::REFUSED, "relay-topology", why)
}

/// The topology as JSON: what the screen of AzWorkspace draws. No secret is in it, only the names of secrets.
#[must_use]
pub fn to_json(topology: &Topology) -> Json {
    json!({
        "kind": topology.kind.word(), "epoch": topology.epoch, "max_lag_s": topology.max_lag_s, "own_writes_s": topology.own_writes_s,
        "nodes": topology.nodes.iter().map(|node| json!({ "name": node.name, "role": node.role.word(), "shard": node.shard, "address": node.address, "secret_name": node.secret_name, "tls": node.tls.word(), "former": node.former })).collect::<Vec<_>>(),
        "shard_claim": topology.shard_claim,
        "shard_args": topology.shard_args.iter().map(|(handle, slot)| json!({ "handle": handle, "slot": slot })).collect::<Vec<_>>(),
        "shard_map": topology.shard_map.iter().map(|range| json!({ "shard": range.shard, "from": range.from, "to": range.to })).collect::<Vec<_>>(),
    })
}

/// Reads what [`to_json`] wrote.
///
/// # Errors
///
/// A sentence for a value that is none, or a topology that does not fit together.
pub fn from_json(value: &Json) -> Result<Topology, String> {
    let bad = || "the topology of the server cannot be read: update azproxy there".to_string();
    let text = |row: &Json, key: &str| row[key].as_str().map(str::to_string).ok_or_else(bad);
    let number = |row: &Json, key: &str| row[key].as_u64().ok_or_else(bad);
    let small = |row: &Json, key: &str| row[key].as_u64().and_then(|number| u16::try_from(number).ok()).ok_or_else(bad);
    let rows = |key: &str| value[key].as_array().map_or(&[][..], Vec::as_slice);
    let mut topology = Topology { kind: Kind::from_word(&text(value, "kind")?).ok_or_else(bad)?, epoch: number(value, "epoch")?, max_lag_s: number(value, "max_lag_s")?, own_writes_s: number(value, "own_writes_s")?, shard_claim: value["shard_claim"].as_str().map(str::to_string), ..Topology::default() };
    for row in rows("nodes") {
        let mut node = Node::new(&text(row, "name")?, &text(row, "address")?, &text(row, "secret_name")?);
        node.role = Role::from_word(&text(row, "role")?).ok_or_else(bad)?;
        node.shard = text(row, "shard")?;
        node.tls = TlsMode::parse(&text(row, "tls")?).map_err(|error| error.to_string())?;
        node.former = row["former"].as_u64().filter(|_| node.role == Role::Replica).unwrap_or(0);
        topology.nodes.push(node);
    }
    for row in rows("shard_args") {
        topology.shard_args.insert(text(row, "handle")?, usize::from(small(row, "slot")?));
    }
    for row in rows("shard_map") {
        topology.shard_map.push(Range { shard: text(row, "shard")?, from: small(row, "from")?, to: small(row, "to")? });
    }
    topology.check()?;
    Ok(topology)
}

/// Writes the topology, and gives the files to the user of the proxy, also when the writing failed after a folder was made. `Some` with a
/// sentence when the topology is written and something after it went wrong.
fn save(root: &Path, relay_dir: &Path, topology: &Topology) -> Result<Option<String>, String> {
    let saved = topology.save(relay_dir);
    let synced = if saved.is_ok() { super::sync_config(relay_dir, topology) } else { Ok(()) };
    let owned = own_like(root, &[relay_dir.to_path_buf(), relay_dir.join("config.toml"), relay_dir.join(FILE), relay_dir.join(FILE).with_extension("lock")]);
    saved?;
    let wrong: Vec<String> = [
        synced.err().map(|why| format!("the configuration of the relay does not name the primary ({why})")),
        owned.err().map(|failure| format!("the files do not belong to the user of the proxy ({})", failure.message)),
    ].into_iter().flatten().collect();
    Ok((!wrong.is_empty()).then(|| wrong.join("; ")))
}

/// [`save`] for a call that can be made again: whatever went wrong is a refusal.
fn save_whole(root: &Path, relay_dir: &Path, topology: &Topology) -> Result<(), Failure> {
    match save(root, relay_dir, topology).map_err(refused)? {
        None => Ok(()),
        Some(wrong) => Err(refused(format!("the topology is written, and {wrong}. Put that right and do the same again"))),
    }
}

/// The replicas that take writes, after one look at each server. An own write parts such a server from its primary. libSQL has no such
/// word: its replicas send the writes to their primary.
fn open_replicas(topology: &Topology, connect: super::router::Connect) -> Vec<String> {
    let Ok(router) = Router::still(topology.clone(), None, connect) else { return Vec::new() };
    router.look_at_all();
    let report = router.report(0);
    let is_open = |name: &str| report["nodes"].as_array().into_iter().flatten().any(|node| node["name"] == name && node["up"] == true && node["writable"] == true);
    topology.nodes.iter().filter(|node| node.role == Role::Replica && node.engine() != BackendKind::LibSql && is_open(&node.name)).map(|node| node.name.clone()).collect()
}

/// What a person reads about the open replicas; `None` when there is none.
fn open_words(open: &[String]) -> Option<String> {
    (!open.is_empty()).then(|| format!("{} takes writes and is a replica: a write of its own parts it from the primary. Close it (SET GLOBAL read_only = ON, and read_only in its configuration file)", open.join(", ")))
}

/// The one database of a site with no topology, as `relay bind` wrote it.
///
/// # Errors
///
/// A sentence for a configuration that cannot be read: then nobody knows where the rows of the site are.
fn one_database(relay_dir: &Path) -> Result<Option<Topology>, String> {
    if !relay_dir.join("config.toml").exists() {
        return Ok(None);
    }
    let config = store::load_config(relay_dir)?;
    let address = config.address.ok_or("the configuration of the relay names no address: run relay bind with --url first")?;
    Ok(Some(Topology { nodes: vec![Node::new("main", &address, &config.secret_name)], ..Topology::default() }))
}

fn told(parsed: &Parsed, out: &mut dyn Write, text: String) -> Result<i32, Failure> {
    say(out, &if parsed.has("json") { format!("{}\n", json!({ "ok": true, "message": text })) } else { format!("{text}\n") })?;
    Ok(exit::OK)
}

fn load(relay_dir: &Path, host: &str) -> Result<Topology, Failure> {
    Topology::load(relay_dir).map_err(refused)?.ok_or_else(|| refused(format!("{host} has one database and no topology")))
}

/// The state of the servers: the last look of the proxy that runs, or a look of this program when there is none.
fn nodes(root: &Path, relay_dir: &Path, host: &str, topology: &Topology, now: u64) -> Result<Json, Failure> {
    let last = perm::read_capped(&relay_dir.join(NODES_FILE), 256 * 1024).ok().and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok());
    let fresh = |row: &Json| row["checked"].as_u64().is_some_and(|at| now.abs_diff(at) <= NODES_FRESH_SECONDS);
    if let Some(mut last) = last.filter(fresh) {
        // What runs counts, and not what the file asks for.
        if last["epoch"].as_u64() != Some(topology.epoch) && last["trouble"].is_null() {
            last["trouble"] = json!(format!("the proxy still uses epoch {}, and the file has {}", last["epoch"], topology.epoch));
        }
        return Ok(last);
    }
    let router = Router::still(topology.clone(), None, connector(relay_dir, &root.join("secrets"), host, 1, super::probe::TIMEOUT, OPEN)).map_err(|error| refused(error.to_string()))?;
    router.look_at_all();
    Ok(router.report(now))
}

/// Runs one of the three. `root` is the folder of the proxy.
///
/// # Errors
///
/// A usage failure (64) for a call that is wrong, a refusal (2) with the reason, an IO failure (74).
pub fn run(sub: &str, parsed: &Parsed, env: &Env, root: &Path, host: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let relay_dir = crate::store::Store::new(root).site(host)?.relay_dir();
    let word = |at: usize| parsed.positionals.get(at).map(String::as_str);
    match (sub, word(1)) {
        ("topology", None) => {
            let found = Topology::load(&relay_dir).map_err(refused)?;
            if parsed.has("json") {
                say(out, &format!("{}\n", found.as_ref().map_or_else(|| json!({ "kind": "single", "epoch": 0, "nodes": [] }), to_json)))?;
            } else {
                say(out, &found.map_or_else(|| format!("{host} has one database\n"), |topology| topology.to_toml()))?;
            }
            Ok(exit::OK)
        }
        ("topology", Some("set")) => {
            let bytes = match (parsed.value("file"), &env.stdin) {
                (Some(path), _) => perm::read_capped(Path::new(path), MAX_BYTES as u64)?,
                (None, Some(input)) => input.read(MAX_BYTES).map_err(|error| Failure::io("stdin", &error))?,
                (None, None) => return Err(Failure::usage("relay topology set: give the topology on standard input or with --file PATH")),
            };
            let topology = Topology::parse(std::str::from_utf8(&bytes).map_err(|_| refused("the topology is not text"))?).map_err(refused)?;
            // A server whose password is not here yet would take the site down when the proxy reads the file.
            for node in &topology.nodes {
                store::secret_read(&root.join("secrets"), host, &node.secret_name).map_err(|_| refused(format!("the secret {} of server {} is not on this proxy yet", node.secret_name, node.name)))?;
            }
            // The next numbers have to fit into the file for as long as anybody switches.
            if topology.epoch > MAX_SET_EPOCH {
                return Err(refused(format!("an epoch counts the changes: {} is no such number", topology.epoch)));
            }
            if !parsed.has("moved") {
                let before = Topology::load(&relay_dir).and_then(|found| found.map_or_else(|| one_database(&relay_dir), |found| Ok(Some(found))));
                let before = before.map_err(|why| refused(format!("nobody can say which server has the rows of the site ({why}). If this topology is right, say so with --moved")))?;
                before.map_or(Ok(()), |have| topology.keeps_the_data_of(&have)).map_err(refused)?;
            }
            // What the proxy would find out when it opens the servers: a certificate file that is missing, TLS that cannot be used.
            let connect = connector(&relay_dir, &root.join("secrets"), host, 1, super::probe::TIMEOUT, OPEN);
            for node in &topology.nodes {
                connect(node, super::router::Use::Probe).map_err(|error| refused(format!("server {}: {error}", node.name)))?;
            }
            let warning = open_words(&open_replicas(&topology, connect));
            // After a switch the servers are told with --moved: that must go through, whatever the old primary does.
            if let Some(why) = warning.as_ref().filter(|_| !parsed.has("moved")) {
                return Err(refused(why.clone()));
            }
            save_whole(root, &relay_dir, &topology)?;
            let text = format!("{host}: {} with {} servers, epoch {}", topology.kind.word(), topology.nodes.len(), topology.epoch);
            if parsed.has("json") {
                say(out, &format!("{}\n", json!({ "ok": true, "message": text, "warning": warning })))?;
            } else {
                say(out, &format!("{text}\n{}", warning.map_or_else(String::new, |warning| format!("{warning}\n"))))?;
            }
            Ok(exit::OK)
        }
        ("topology", Some("remove")) => {
            // Not a file that goes: the relay would open the address of its configuration, which is the primary of before a switch, and
            // a topology with an old epoch could come back.
            if let Some(have) = Topology::load(&relay_dir).map_err(refused)? {
                let primary = match have.kind {
                    Kind::Sharded => return Err(refused("the rows of a sharded site are on several servers: bring them together first, then set a topology with --moved")),
                    Kind::MultiPrimary => have.nodes.first(),
                    Kind::Single | Kind::Replicas => have.primary(""),
                };
                let node = Node { role: Role::Primary, ..primary.cloned().ok_or_else(|| refused("the topology has no primary"))? };
                let single = Topology { epoch: have.epoch + 1, nodes: vec![node], max_lag_s: have.max_lag_s, own_writes_s: have.own_writes_s, ..Topology::default() };
                save_whole(root, &relay_dir, &single)?;
            }
            told(parsed, out, format!("{host} has one database"))
        }
        ("nodes", None) => {
            let report = nodes(root, &relay_dir, host, &load(&relay_dir, host)?, env.now)?;
            if parsed.has("json") {
                say(out, &format!("{report}\n"))?;
                return Ok(exit::OK);
            }
            if let Some(trouble) = report["trouble"].as_str() {
                say(out, &format!("{trouble}\n"))?;
            }
            for node in report["nodes"].as_array().into_iter().flatten() {
                let lag = node["lag_ms"].as_u64().map_or_else(|| "-".to_string(), |lag| format!("{lag} ms"));
                let state = if node["up"].as_bool() == Some(true) { "up" } else { "DOWN" };
                let writes = if node["writable"].as_bool() == Some(true) { "takes writes" } else { "read only" };
                say(out, &format!("{}   {}   {state}   {writes}   behind {lag}\n", node["name"].as_str().unwrap_or(""), node["role"].as_str().unwrap_or("")))?;
            }
            Ok(exit::OK)
        }
        ("promote", Some(name)) => {
            let topology = load(&relay_dir, host)?;
            let site = connector(&relay_dir, &root.join("secrets"), host, 1, Duration::from_secs(10), OPEN);
            let admin = match parsed.value("admin") {
                None => None,
                Some(user) => {
                    let input = env.stdin.as_ref().ok_or_else(|| Failure::usage("relay promote: --admin USER reads the password from the standard input"))?;
                    let bytes = Zeroizing::new(input.read(4096).map_err(|error| Failure::io("stdin", &error))?);
                    let password = std::str::from_utf8(&bytes).map_err(|_| Failure::usage("the password is not text"))?.trim_end_matches(['\r', '\n']);
                    Some(super::admin_connector(&relay_dir, user, Zeroizing::new(password.to_string())))
                }
            };
            let mut done = promote(&topology, name, parsed.has("lost"), &Hands { site: &site, admin: admin.as_ref() }, Pace::default()).map_err(refused)?;
            // The switch is made. The other servers of the network are told only when this one answers, so what went wrong after the topology is a note.
            let wrong = save(root, &relay_dir, &done.topology).map_err(|why| refused(format!("{name} takes writes now, and the topology could not be written: {why}")))?;
            done.notes.extend(wrong.map(|wrong| format!("the topology is written here, and {wrong}: run relay topology set again with it")));
            done.notes.extend(open_words(&open_replicas(&done.topology, connector(&relay_dir, &root.join("secrets"), host, 1, super::probe::TIMEOUT, OPEN))));
            if parsed.has("json") {
                say(out, &format!("{}\n", json!({ "topology": to_json(&done.topology), "toml": done.topology.to_toml(), "notes": done.notes })))?;
            } else {
                say(out, &format!("{name} is the primary now (epoch {})\n", done.topology.epoch))?;
                for note in &done.notes {
                    say(out, &format!("{note}\n"))?;
                }
            }
            Ok(exit::OK)
        }
        ("promote", None) => Err(Failure::usage("relay promote: say which replica: relay promote NAME --site HOST")),
        (_, Some(other)) => Err(Failure::usage(format!("relay {sub}: {other:?} is not known here"))),
        _ => Err(Failure::usage(format!("relay: {sub:?} is not known"))),
    }
}

#[cfg(test)]
#[path = "command_test.rs"]
mod tests;
