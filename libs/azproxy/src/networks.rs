//! `azproxy network`: the names of the proxies that get the same pages, and the one loop that does a thing for each of
//! them.
//!
//! A network is a list of the proxy records of this computer ([`azlin_sdt::network`]). A deploy to it puts the one file on
//! each proxy. Taking a proxy out raises the epoch of the network, and the proxy gets no further file.
//!
//! What is done for a network is done for each proxy in turn, one at a time. A proxy that fails does not stop the others:
//! each failure is a line on `err`, the summary says how many did it, and the exit status is the one of the first failure.

use std::io::Write;

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::network::{Network, MAX_MEMBERS};

use crate::{
    args::Parsed,
    home::{proxy_failure, Home},
};

fn say(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    out.write_all(text.as_bytes()).map_err(|error| Failure::io("the output", &error))
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// The command: `network create | add | remove | list | show`.
///
/// # Errors
///
/// A usage failure (64) for a word that is not a verb or a missing name; a refusal (2) for a network that is there already or
/// is not, a proxy that this computer has no record of, a network that is full; (74) for the disk.
pub fn run(parsed: &Parsed, home: &Home, out: &mut dyn Write) -> Result<i32, Failure> {
    let words: Vec<&str> = parsed.positionals.iter().map(String::as_str).collect();
    let Some((verb, rest)) = words.split_first() else {
        return Err(Failure::usage("network: say what to do: create, add, remove, list or show. Try: azproxy help network"));
    };
    match *verb {
        "create" => create(home, rest, out),
        "add" => add(home, rest, out),
        "remove" => remove(home, rest, out),
        "list" if rest.is_empty() => list(home, out),
        "show" => show(home, rest, out),
        "list" => Err(Failure::usage("network list: it takes no name. To see one network: azproxy network show NAME")),
        other => Err(Failure::usage(format!("network: {other:?} is not something it does: create, add, remove, list or show. Try: azproxy help network"))),
    }
}

/// The name of the network and the proxies after it.
fn split<'a, 'b>(verb: &str, rest: &'b [&'a str], need_proxies: bool) -> Result<(&'a str, &'b [&'a str]), Failure> {
    let Some((name, proxies)) = rest.split_first() else {
        return Err(Failure::usage(format!("network {verb}: the name of the network is needed. Try: azproxy help network")));
    };
    if need_proxies && proxies.is_empty() {
        return Err(Failure::usage(format!("network {verb}: name at least one proxy. Try: azproxy help network")));
    }
    Ok((*name, proxies))
}

/// Every proxy that is named must have a record on this computer: a network of names that mean nothing would only fail at the
/// first page.
fn known(home: &Home, proxies: &[&str]) -> Result<(), Failure> {
    for proxy in proxies {
        home.record(proxy)?;
    }
    Ok(())
}

fn create(home: &Home, rest: &[&str], out: &mut dyn Write) -> Result<i32, Failure> {
    let (name, proxies) = split("create", rest, false)?;
    let mut network = Network::new(name).map_err(|error| proxy_failure(&error))?;
    if home.networks_dir().join(name).exists() {
        return Err(Failure::new(exit::REFUSED, "network-exists", format!("the network {name} is there already. Add proxies to it: azproxy network add {name} PROXY...")));
    }
    known(home, proxies)?;
    for proxy in proxies {
        network.add(proxy).map_err(|error| proxy_failure(&error))?;
    }
    home.save_network(&network)?;
    say(out, &format!("network {name}: made, epoch {}, {}{}\n", network.epoch, plural(network.members.len(), "proxy", "proxies"), members_text(&network)))?;
    if network.members.is_empty() {
        say(out, &format!("Next: azproxy network add {name} PROXY...\n"))?;
    } else {
        say(out, &format!("Next: azproxy deploy FOLDER --site HOST --network {name}\n"))?;
    }
    Ok(exit::OK)
}

fn members_text(network: &Network) -> String {
    if network.members.is_empty() {
        String::new()
    } else {
        format!(": {}", network.members.join(", "))
    }
}

fn add(home: &Home, rest: &[&str], out: &mut dyn Write) -> Result<i32, Failure> {
    let (name, proxies) = split("add", rest, true)?;
    let mut network = home.network(name)?;
    known(home, proxies)?;
    let (mut added, mut already) = (Vec::new(), Vec::new());
    for proxy in proxies {
        if network.add(proxy).map_err(|error| proxy_failure(&error))? {
            added.push(*proxy);
        } else if !already.contains(proxy) {
            already.push(*proxy);
        }
    }
    // The file is written only when every name was taken: a full network changes nothing.
    if !added.is_empty() {
        home.save_network(&network)?;
    }
    let mut line = format!("network {name}:");
    if !added.is_empty() {
        line.push_str(&format!(" added {}.", added.join(", ")));
    }
    if !already.is_empty() {
        line.push_str(&format!(" Members already: {}.", already.join(", ")));
    }
    line.push_str(&format!(" {} now, epoch {}.\n", plural(network.members.len(), "proxy", "proxies"), network.epoch));
    say(out, &line)?;
    if !added.is_empty() {
        say(out, "The next deploy to the network puts the file on the proxies that were added too.\n")?;
        say(out, &format!("Next: azproxy deploy FOLDER --site HOST --network {name}\n"))?;
    }
    Ok(exit::OK)
}

fn remove(home: &Home, rest: &[&str], out: &mut dyn Write) -> Result<i32, Failure> {
    let (name, proxies) = split("remove", rest, true)?;
    let mut network = home.network(name)?;
    for proxy in proxies {
        if !network.members.iter().any(|member| member == proxy) {
            return Err(Failure::new(exit::REFUSED, "not-a-member", format!("{proxy} is no member of the network {name}{}", if network.members.is_empty() { " (it has none)".to_string() } else { format!(" (its members: {})", network.members.join(", ")) })));
        }
    }
    let mut taken: Vec<&str> = Vec::new();
    for proxy in proxies {
        if network.remove(proxy).map_err(|error| proxy_failure(&error))? {
            taken.push(*proxy);
        }
    }
    home.save_network(&network)?;
    say(out, &format!("network {name}: took out {}. {} now, epoch {}.\n", taken.join(", "), plural(network.members.len(), "proxy", "proxies"), network.epoch))?;
    say(out, "A proxy that is out gets no further file, and the others take nothing from it and send it no visitor, once they hold the list without it. It keeps the files it has and still answers with them. To stop that: azproxy site remove HOST --proxy NAME.\n")?;
    say(out, &format!("Next: azproxy site list --network {name}\n"))?;
    if crate::acme::acme_dir(home).is_dir() {
        say(out, &crate::cli::acme_key_left(&taken.join(", "), &format!("azproxy cert HOST --acme --network {name} --new-account")))?;
    }
    Ok(exit::OK)
}

fn list(home: &Home, out: &mut dyn Write) -> Result<i32, Failure> {
    let names = home.network_names();
    if names.is_empty() {
        say(out, "no networks yet. Make one: azproxy network create NAME PROXY...\n")?;
    }
    for name in names {
        match home.network(&name) {
            Ok(network) => say(out, &format!("{name:<16} epoch {}  {}{}\n", network.epoch, plural(network.members.len(), "proxy", "proxies"), members_text(&network)))?,
            Err(failure) => say(out, &format!("{name:<16} unreadable: {}\n", failure.message))?,
        }
    }
    Ok(exit::OK)
}

fn show(home: &Home, rest: &[&str], out: &mut dyn Write) -> Result<i32, Failure> {
    let (name, extra) = split("show", rest, false)?;
    if !extra.is_empty() {
        return Err(Failure::usage("network show: it takes one name"));
    }
    let network = home.network(name)?;
    say(out, &format!("network {name}\nepoch {}\nproxies {} of at most {MAX_MEMBERS}\n", network.epoch, network.members.len()))?;
    for member in &network.members {
        match home.record(member) {
            Ok(record) => say(out, &format!("  {member:<16} {}:{}  http://{}/  {}\n", record.login, record.ssh_port, record.address(), record.object.as_deref().map_or_else(|| "not connected".to_string(), |object| format!("follows {object}"))))?,
            Err(_) => say(out, &format!("  {member:<16} no record on this computer: azproxy network remove {name} {member}\n"))?,
        }
    }
    Ok(exit::OK)
}

/// What ends the summary line of a command for several proxies when some did not do it: `; it did not work for a, b`.
pub const NOT_DONE: &str = "; it did not work for ";

/// The end of a summary line: [`NOT_DONE`] and the names of the proxies that did not do it, or nothing when all did.
#[must_use]
pub fn not_done(failed: &[&str]) -> String {
    if failed.is_empty() {
        String::new()
    } else {
        format!("{NOT_DONE}{}", failed.join(", "))
    }
}

/// The proxies that the summary lines of `text` (what a command for several proxies wrote) name as not done, each once, in the order
/// they come. A program that calls the commands in its own process reads which machines took a call from it.
#[must_use]
pub fn missed_in(text: &str) -> Vec<String> {
    let mut missed: Vec<String> = Vec::new();
    for line in text.lines() {
        let Some((_, names)) = line.split_once(NOT_DONE) else { continue };
        for name in names.split(", ").map(str::trim).filter(|name| !name.is_empty()) {
            if !missed.iter().any(|have| have == name) {
                missed.push(name.to_string());
            }
        }
    }
    missed
}

/// The network `name`, which must have at least one proxy.
///
/// # Errors
///
/// A refusal (2) for a network that is unknown or has no proxy.
pub fn members_of(home: &Home, name: &str) -> Result<Network, Failure> {
    let network = home.network(name)?;
    if network.members.is_empty() {
        return Err(Failure::new(exit::REFUSED, "network-empty", format!("the network {name} has no proxy yet. Add one: azproxy network add {name} PROXY...")));
    }
    Ok(network)
}

/// Does `action` for each proxy of the network, one after the other, and says what came of it. A proxy whose action fails is
/// a line on `err` and the others go on. The last line on `out` says how many did it, and the result is the exit status of
/// the first failure, or 0 when none failed.
///
/// `done` completes the sentence "network NAME: N of M ...", for example "proxies took the file".
pub fn for_each(network: &Network, done: &str, out: &mut dyn Write, err: &mut dyn Write, action: &mut dyn FnMut(&str, &mut dyn Write, &mut dyn Write) -> Result<i32, Failure>) -> i32 {
    let mut first_failure = exit::OK;
    let mut failed: Vec<&str> = Vec::new();
    for member in &network.members {
        let status = match action(member, out, err) {
            Ok(status) => status,
            Err(failure) => {
                let _ = writeln!(err, "azproxy: {member}: {}", failure.message);
                failure.exit
            }
        };
        if status != exit::OK {
            failed.push(member);
            if first_failure == exit::OK {
                first_failure = status;
            }
        }
    }
    let total = network.members.len();
    let _ = writeln!(out, "network {}: {} of {total} {done}{}", network.name, total - failed.len(), not_done(&failed));
    first_failure
}

/// [`for_each`] for all proxies at once, each in a thread of its own: a deploy to a network takes as long as its slowest server, not
/// as long as all of them together. What each one writes is kept and written after the others, in the order of the network, so the
/// lines of two servers never mix.
pub fn for_each_at_once(network: &Network, done: &str, out: &mut dyn Write, err: &mut dyn Write, action: &(dyn Fn(&str, &mut dyn Write, &mut dyn Write) -> Result<i32, Failure> + Sync)) -> i32 {
    let results: Vec<(Vec<u8>, Vec<u8>, i32)> = std::thread::scope(|scope| {
        let running: Vec<_> = network
            .members
            .iter()
            .map(|member| {
                scope.spawn(move || {
                    let (mut said, mut warned) = (Vec::new(), Vec::new());
                    let status = match action(member, &mut said, &mut warned) {
                        Ok(status) => status,
                        Err(failure) => {
                            let _ = writeln!(warned, "azproxy: {member}: {}", failure.message);
                            failure.exit
                        }
                    };
                    (said, warned, status)
                })
            })
            .collect();
        running.into_iter().map(|thread| thread.join().unwrap_or_else(|_| (Vec::new(), b"azproxy: the thread of a server ended early\n".to_vec(), exit::FAILED))).collect()
    });
    let mut first_failure = exit::OK;
    let mut failed: Vec<&str> = Vec::new();
    for (member, (said, warned, status)) in network.members.iter().zip(results) {
        let _ = err.write_all(&warned);
        let _ = out.write_all(&said);
        if status != exit::OK {
            failed.push(member);
            if first_failure == exit::OK {
                first_failure = status;
            }
        }
    }
    let total = network.members.len();
    let _ = writeln!(out, "network {}: {} of {total} {done}{}", network.name, total - failed.len(), not_done(&failed));
    first_failure
}

#[cfg(test)]
#[path = "networks_test.rs"]
mod tests;
