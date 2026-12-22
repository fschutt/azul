//! The topology of a site on the servers of a network, called from the owner's computer over ssh ([`crate::relay::remote`]).
//!
//! Every server of the network keeps the same topology. A switch of the primary closes the old one once and then tells every
//! server; one that missed it finds its primary closed for writes and writes nowhere, until it is told ([`set`]).

use std::io::Write;

use azdrive_cli::tools::exit::{self, Failure};
use azworkspace_core::ssh::SshTransport;
use serde_json::{json, Value as Json};
use zeroize::Zeroizing;

use super::{config::Topology, router::NODES_FRESH_SECONDS};
use crate::{
    args::Parsed,
    cli::{say, Env},
    home::Home,
    relay::remote::{ask, each, names_of, report, OnServer, Servers},
};

/// What a switch did.
#[derive(Clone, Debug)]
pub struct Switched {
    pub topology: Topology,
    /// What is left to do, for the person.
    pub notes: Vec<String>,
    /// The servers that do not know the new primary yet, and why.
    pub missed: Vec<(String, Failure)>,
}

/// Runs `azproxy relay WORDS --site SITE --json` on each server and gives what each one answers.
///
/// # Errors
///
/// A usage failure for a name that is none, a refusal for an unknown server or network.
pub fn call(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, words: &[&str], input: Option<&[u8]>) -> Result<Vec<OnServer<Json>>, Failure> {
    let line: Vec<&str> = std::iter::once("relay").chain(words.iter().copied()).chain(["--site", site, "--json"]).collect();
    each(home, to, site, |proxy| ask(ssh, home, proxy, &line, input, None))
}

/// How the servers of the database stand, as each proxy sees them.
///
/// # Errors
///
/// As [`call`].
pub fn nodes(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str) -> Result<Vec<OnServer<Json>>, Failure> {
    call(ssh, home, to, site, &["nodes"], None)
}

/// Writes the topology on every server.
///
/// # Errors
///
/// As [`call`], and a refusal for a topology that does not fit together.
pub fn set(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, topology: &Topology) -> Result<Vec<OnServer<Json>>, Failure> {
    topology.check().map_err(|why| Failure::new(exit::REFUSED, "relay-topology", why))?;
    call(ssh, home, to, site, &["topology", "set"], Some(topology.to_toml().as_bytes()))
}

/// An administrator of the database, for one switch.
#[derive(Clone)]
pub struct Admin {
    pub user: String,
    pub password: Zeroizing<String>,
}

/// What to do about a server of the network that is gone for good. Without it, the other ones could never be told anything again.
fn way_out(to: &Servers, proxy: &str) -> String {
    match to {
        Servers::Network(network) => format!(". If {proxy} is gone for good, take it out first: azproxy network remove {network} {proxy}. It must not come back with the old topology"),
        Servers::Proxy(_) => String::new(),
    }
}

/// How a server gets the topology of another one.
fn copy_words(site: &str, proxy: &str) -> String {
    format!("azproxy relay topology --site {site} --proxy OTHER > topology.toml, then azproxy relay topology set --moved --site {site} --proxy {proxy} < topology.toml")
}

/// Whether the switch to `name` may start: every proxy answers, uses the same epoch, and none of them reaches a primary that is called lost.
///
/// # Errors
///
/// A refusal with the reason.
pub fn may_switch(seen: &[OnServer<Json>], to: &Servers, name: &str, lost: bool) -> Result<(), Failure> {
    let refused = |why: String| Err(Failure::new(exit::REFUSED, "relay-topology", why));
    let mut epoch = None;
    for one in seen {
        let row = match &one.result {
            Ok(row) => row,
            Err(failure) => return refused(format!("{} does not answer ({}): it could go on writing to the old primary, so nothing is switched{}", one.proxy, failure.message, way_out(to, &one.proxy))),
        };
        if let Some(trouble) = row["trouble"].as_str() {
            return refused(format!("{} does not use the topology of its file ({trouble}): put that right first", one.proxy));
        }
        let rows = || row["nodes"].as_array().into_iter().flatten();
        let Some(shard) = rows().find(|node| node["name"] == name).map(|node| node["shard"].as_str().unwrap_or("")) else {
            return refused(format!("{} knows no server {name}", one.proxy));
        };
        let here = row["epoch"].as_u64();
        if epoch.is_some_and(|epoch| here != epoch) {
            return refused(format!("{} has another topology than the others: set the topology on every server first", one.proxy));
        }
        epoch = Some(here);
        let primary_up = rows().any(|node| node["role"] == "primary" && node["shard"].as_str().unwrap_or("") == shard && node["up"] == true);
        if lost && primary_up {
            return refused(format!("{} still reaches the primary: it is not lost", one.proxy));
        }
    }
    Ok(())
}

/// The network of a proxy that has other servers in it: they would go on with the topology of before, and nobody would say so.
fn network_with_others(home: &Home, to: &Servers) -> Option<(String, String)> {
    let Servers::Proxy(proxy) = to else { return None };
    home.network_names().into_iter().find(|network| crate::networks::members_of(home, network).is_ok_and(|net| net.members.len() > 1 && net.members.contains(proxy))).map(|network| (proxy.clone(), network))
}

/// Goes back to one database on every server. Each one takes the primary of its own file, so all of them must have the same: one that
/// missed a switch would bring the old primary back.
///
/// # Errors
///
/// A refusal that names the server which has another topology or does not answer.
pub fn remove(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str) -> Result<Vec<OnServer<Json>>, Failure> {
    let refused = |why: String| Err(Failure::new(exit::REFUSED, "relay-topology", why));
    if let Some((proxy, network)) = network_with_others(home, to) {
        return refused(format!("{proxy} is in the network {network}, and every server of it needs the same topology: use --network {network}"));
    }
    let seen = call(ssh, home, to, site, &["topology"], None)?;
    let mut first: Option<(&str, &Json)> = None;
    for one in &seen {
        let have = match &one.result {
            Ok(have) => have,
            Err(failure) => return refused(format!("{} does not answer ({}), so nobody knows which primary it has. Nothing was changed{}", one.proxy, failure.message, way_out(to, &one.proxy))),
        };
        match first {
            None => first = Some((one.proxy.as_str(), have)),
            Some((_, same)) if same == have => {}
            Some((other, _)) => return refused(format!("{} and {other} do not have the same topology. Nothing was changed. Copy the right one first: {}", one.proxy, copy_words(site, &one.proxy))),
        }
    }
    call(ssh, home, to, site, &["topology", "remove"], None)
}

/// Makes the replica `name` the primary for every proxy of the network.
///
/// # Errors
///
/// A refusal with the reason when nothing was switched. A proxy that could not be told afterwards is in [`Switched::missed`].
pub fn promote(ssh: &dyn SshTransport, home: &Home, to: &Servers, site: &str, name: &str, lost: bool, admin: Option<&Admin>) -> Result<Switched, Failure> {
    if let Some((proxy, network)) = network_with_others(home, to) {
        return Err(Failure::new(exit::REFUSED, "relay-topology", format!("{proxy} is in the network {network}, and every server of it has to know the new primary: use --network {network}")));
    }
    let seen = nodes(ssh, home, to, site)?;
    may_switch(&seen, to, name, lost)?;
    let first = seen.first().ok_or_else(|| Failure::new(exit::REFUSED, "relay-topology", "this network has no server"))?.proxy.clone();
    let mut line = vec!["relay", "promote", name, "--site", site, "--json"];
    if lost {
        line.push("--lost");
    }
    if let Some(admin) = admin {
        line.extend(["--admin", admin.user.as_str()]);
    }
    let answer = ask(ssh, home, &first, &line, admin.map(|admin| admin.password.as_bytes()), None)?;
    let toml = answer["toml"].as_str().unwrap_or("");
    let topology = Topology::parse(toml).map_err(|why| Failure::new(exit::FAILED, "relay-topology", format!("{first} switched and its answer cannot be read ({why})")))?;
    let mut notes: Vec<String> = answer["notes"].as_array().into_iter().flatten().filter_map(Json::as_str).map(str::to_string).collect();
    let mut missed = Vec::new();
    for proxy in names_of(home, to)?.into_iter().filter(|proxy| *proxy != first) {
        // Twice, because a proxy that was not told goes on with the old primary. The same topology again changes nothing.
        let tell = || ask(ssh, home, &proxy, &["relay", "topology", "set", "--moved", "--site", site, "--json"], Some(toml.as_bytes()), None);
        match tell().or_else(|_| tell()) {
            // Every server says the same about a replica that is open: once is enough.
            Ok(answer) => notes.extend(answer["warning"].as_str().map(str::to_string).filter(|warning| !notes.contains(warning))),
            Err(failure) => missed.push((proxy, failure)),
        }
    }
    if !missed.is_empty() {
        notes.push("a server that was not told writes to the old primary as soon as that one takes writes: keep it closed or switched off until every server is told".to_string());
    }
    Ok(Switched { topology, notes, missed })
}

/// The answer of `relay topology --json` as the file that `relay topology set` reads.
fn as_file(have: &Json, site: &str) -> Result<String, Failure> {
    if have["epoch"] == 0 {
        return Ok(format!("{site} has one database\n"));
    }
    super::command::from_json(have).map(|topology| topology.to_toml()).map_err(|why| Failure::new(exit::FAILED, "relay-topology", why))
}

/// `azproxy relay topology | nodes | promote | settings` with `--proxy` or `--network`.
#[allow(clippy::too_many_arguments)]
pub(in crate::relay) fn command(parsed: &Parsed, env: &Env, ssh: &dyn SshTransport, home: &Home, servers: &Servers, sub: &str, site: &str, out: &mut dyn Write) -> Result<i32, Failure> {
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    if sub == "promote" {
        let [_, name] = words[..] else { return Err(Failure::usage("relay promote: say which replica: relay promote NAME --site HOST")) };
        let admin = match (parsed.value("admin"), &env.stdin) {
            (None, _) => None,
            (Some(_), None) => return Err(Failure::usage("relay promote: --admin USER reads the password from the standard input")),
            (Some(user), Some(input)) => {
                let bytes = Zeroizing::new(input.read(4096).map_err(|error| Failure::io("stdin", &error))?);
                let password = std::str::from_utf8(&bytes).map_err(|_| Failure::usage("the password is not text"))?.trim_end_matches(['\r', '\n']);
                Some(Admin { user: user.to_string(), password: Zeroizing::new(password.to_string()) })
            }
        };
        let done = promote(ssh, home, servers, site, name, parsed.has("lost"), admin.as_ref())?;
        if parsed.has("json") {
            say(out, &format!("{}\n", json!({ "topology": super::command::to_json(&done.topology), "notes": done.notes, "missed": done.missed.iter().map(|(proxy, _)| proxy).collect::<Vec<_>>() })))?;
        } else {
            say(out, &format!("{name} is the primary now (epoch {})\n", done.topology.epoch))?;
            for note in &done.notes {
                say(out, &format!("{note}\n"))?;
            }
            for (proxy, failure) in &done.missed {
                say(out, &format!("{proxy} was not told ({}). Give it the topology of another server: {}\n", failure.message, copy_words(site, proxy)))?;
            }
        }
        return Ok(if done.missed.is_empty() { exit::OK } else { exit::TRY_LATER });
    }
    let input = if words == ["topology", "set"] {
        Some(match (parsed.value("file"), &env.stdin) {
            (Some(path), _) => azdrive_cli::tools::perm::read_capped(std::path::Path::new(path), 512 * 1024)?,
            (None, Some(input)) => input.read(512 * 1024).map_err(|error| Failure::io("stdin", &error))?,
            (None, None) => return Err(Failure::usage("relay topology set: give the topology on standard input or with --file PATH")),
        })
    } else {
        None
    };
    let mut words = words;
    if parsed.has("moved") {
        words.push("--moved");
    }
    let done = if words == ["topology", "remove"] { remove(ssh, home, servers, site)? } else { call(ssh, home, servers, site, &words, input.as_deref())? };
    if parsed.has("json") {
        let rows: Vec<Json> = done.iter().map(|one| match &one.result { Ok(value) => json!({ "proxy": one.proxy, "ok": true, "answer": value }), Err(failure) => json!({ "proxy": one.proxy, "ok": false, "message": failure.message }) }).collect();
        say(out, &format!("{}\n", json!({ "proxies": rows, "fresh_seconds": NODES_FRESH_SECONDS })))?;
        return Ok(done.iter().find_map(|one| one.result.as_ref().err()).map_or(exit::OK, |failure| failure.exit));
    }
    // The topology of one server is a file: what this prints can be given to `topology set`.
    if let ([OnServer { result: Ok(have), .. }], ["topology"]) = (done.as_slice(), &words[..]) {
        say(out, &as_file(have, site)?)?;
        return Ok(exit::OK);
    }
    report(&done, false, out, &mut |value: &Json| value["message"].as_str().map_or_else(|| value.to_string(), str::to_string))
}

#[cfg(test)]
#[path = "remote_test.rs"]
mod tests;
