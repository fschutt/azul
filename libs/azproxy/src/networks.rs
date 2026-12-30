//! `azproxy network`: the names of the proxies that get the same pages, and the one loop that does a thing for each of
//! them.
//!
//! A network is a list of the proxy records of this computer ([`azlin_sdt::network`]). A deploy to it puts the one file on
//! each proxy. Taking a proxy out raises the epoch of the network, and the proxy gets no further file.
//!
//! What is done for a network is done for each proxy, and one that fails does not stop the others. What came of it is a row for each of them
//! ([`crate::outcome`]): the lines, the summary, the exit status and what AzWorkspace shows are made from these rows.

use std::{
    io::Write,
    sync::{Mutex, PoisonError},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::network::{Network, MAX_MEMBERS};

use crate::{
    args::Parsed,
    home::{proxy_failure, Home},
    outcome::{Answer, Answers},
};

/// The network of a server that was installed without `--network`, and of a site that nobody named another network for.
pub const DEFAULT: &str = "default";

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
    if parsed.has("json") {
        return Err(Failure::usage("network: --json goes with azproxy network alone, which shows every network with its servers"));
    }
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

fn is_there_already(name: &str) -> Failure {
    Failure::new(exit::REFUSED, "network-exists", format!("the network {name} is there already. Add proxies to it: azproxy network add {name} PROXY..."))
}

fn create(home: &Home, rest: &[&str], out: &mut dyn Write) -> Result<i32, Failure> {
    let (name, proxies) = split("create", rest, false)?;
    let mut network = Network::new(name).map_err(|error| proxy_failure(&error))?;
    if home.networks_dir().join(name).exists() {
        return Err(is_there_already(name));
    }
    known(home, proxies)?;
    for proxy in proxies {
        network.add(proxy).map_err(|error| proxy_failure(&error))?;
    }
    if !home.make_network(&network)? {
        return Err(is_there_already(name));
    }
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
    home.network(name)?;
    known(home, proxies)?;
    let (mut added, mut already) = (Vec::new(), Vec::new());
    // The file is written only when every name was taken: a full network changes nothing.
    let (network, ()) = home.change_network(name, |network| {
        for proxy in proxies {
            if network.add(proxy).map_err(|error| proxy_failure(&error))? {
                added.push(*proxy);
            } else if !already.contains(proxy) {
                already.push(*proxy);
            }
        }
        Ok(())
    })?;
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

/// Whether the server list of `network` names `proxy`, as this computer has it, or not every server has the list without it yet.
#[cfg(feature = "install")]
fn is_listed(home: &Home, network: &str, proxy: &str) -> bool {
    crate::serverlist::is_leaving(home, network, proxy) || crate::serverlist::saved(home, network).is_ok_and(|kept| kept.list().is_some_and(|list| list.members.iter().any(|member| member.name == proxy)))
}

#[cfg(not(feature = "install"))]
fn is_listed(_home: &Home, _network: &str, _proxy: &str) -> bool {
    false
}

fn remove(home: &Home, rest: &[&str], out: &mut dyn Write) -> Result<i32, Failure> {
    let (name, proxies) = split("remove", rest, true)?;
    let network = home.network(name)?;
    for proxy in proxies {
        // One that the list names and this computer has no login for, or that could not be taken off the list the last time.
        if !network.members.iter().any(|member| member == proxy) && !is_listed(home, name, proxy) {
            return Err(Failure::new(exit::REFUSED, "not-a-member", format!("{proxy} is no member of the network {name}{}", if network.members.is_empty() { " (it has none)".to_string() } else { format!(" (its members: {})", network.members.join(", ")) })));
        }
    }
    let (network, ()) = home.change_network(name, |network| {
        for proxy in proxies {
            network.remove(proxy).map_err(|error| proxy_failure(&error))?;
        }
        Ok(())
    })?;
    say(out, &format!("network {name}: took out {}. {} now, epoch {}.\n", proxies.join(", "), plural(network.members.len(), "proxy", "proxies"), network.epoch))?;
    say(out, "A proxy that is out gets no further file, and the others take nothing from it and send it no visitor, once they hold the list without it. It keeps the files it has and still answers with them. To stop that: azproxy site remove HOST --proxy NAME.\n")?;
    say(out, &format!("Next: azproxy site list --network {name}\n"))?;
    if crate::acme::acme_dir(home).is_dir() {
        say(out, &crate::cli::acme_key_left(&proxies.join(", "), &format!("azproxy cert HOST --acme --network {name} --new-account")))?;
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
    let foreign = without_login(home, &network)?;
    say(out, &format!("network {name}\nepoch {}\nproxies {} of at most {MAX_MEMBERS}\n", network.epoch, network.members.len() + foreign.len()))?;
    for member in &network.members {
        match home.record(member) {
            Ok(record) => say(out, &format!("  {member:<16} {}:{}  http://{}/  {}\n", record.login, record.ssh_port, record.address(), record.object.as_deref().map_or_else(|| "not connected".to_string(), |object| format!("follows {object}"))))?,
            Err(_) => say(out, &format!("  {member:<16} no record on this computer: azproxy network remove {name} {member}\n"))?,
        }
    }
    for member in foreign {
        say(out, &format!("  {member:<16} no login on this computer: azproxy install USER@SERVER --name {member} --network {name}\n"))?;
    }
    Ok(exit::OK)
}

/// The servers that another computer of the owner put into `network` and that this one has no login for: they are in the signed list only.
#[cfg(feature = "install")]
pub(crate) fn without_login(home: &Home, network: &Network) -> Result<Vec<String>, Failure> {
    let list = crate::serverlist::saved(home, &network.name)?.list();
    let names = list.into_iter().flat_map(|list| list.members).map(|member| member.name);
    Ok(names.filter(|name| !network.members.contains(name) && !crate::serverlist::is_leaving(home, &network.name, name)).collect())
}

/// The failure of the network `name` that cannot be read, with its file: `the network shop cannot be read (/home/me/.config/azproxy/networks/shop: ...)`.
pub(crate) fn unreadable(home: &Home, name: &str, failure: Failure) -> Failure {
    Failure { message: format!("the network {name} cannot be read ({}: {})", home.networks_dir().join(name).display(), failure.message), ..failure }
}

/// Every server of the network `name`: the ones of this computer, and those that only its signed list names.
///
/// # Errors
///
/// The failure of a network that cannot be read, (78) for a list that is damaged: it may have named somebody.
pub(crate) fn all_servers(home: &Home, name: &str) -> Result<Vec<String>, Failure> {
    let network = home.network(name)?;
    #[cfg(feature = "install")]
    if let crate::serverlist::Saved::Damaged(why) = crate::serverlist::saved(home, name)? {
        return Err(Failure::config("list-damaged", why));
    }
    let others = without_login(home, &network)?;
    Ok(network.members.into_iter().chain(others).collect())
}

/// The servers of all networks here that this computer cannot ask what they hold: another computer of the owner put them in.
///
/// # Errors
///
/// The failure of a network or of a list that cannot be read, (78) for a damaged one: it may have named somebody.
#[cfg(feature = "install")]
pub fn cannot_be_asked(home: &Home) -> Result<Vec<String>, Failure> {
    let mut servers = Vec::new();
    for name in home.network_names() {
        if let crate::serverlist::Saved::Damaged(why) = crate::serverlist::saved(home, &name)? {
            return Err(Failure::config("list-damaged", why));
        }
        servers.extend(without_login(home, &home.network(&name)?)?);
    }
    Ok(servers)
}

/// A program without `install` signs no list.
#[cfg(not(feature = "install"))]
pub(crate) fn without_login(_home: &Home, _network: &Network) -> Result<Vec<String>, Failure> {
    Ok(Vec::new())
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

/// Does `action` for each of `servers`, one after the other. One that fails does not stop the others: its row says what
/// came of it, and the caller prints the rows ([`outcome::say_troubles`], [`outcome::summary`]).
pub fn for_each<T>(servers: &[String], out: &mut dyn Write, err: &mut dyn Write, action: &mut dyn FnMut(&str, &mut dyn Write, &mut dyn Write) -> Answer<T>) -> Answers<T> {
    Answers::ask(servers, |server| action(server, out, err))
}

/// [`for_each`] for all servers at once, each in a thread of its own: a deploy to a network takes as long as its slowest server, not
/// as long as all of them together. What each one writes is kept and written after the others, in the order of the network, so the
/// lines of two servers never mix.
pub fn for_each_at_once<T: Send>(servers: &[String], out: &mut dyn Write, err: &mut dyn Write, action: &(dyn Fn(&str, &mut dyn Write, &mut dyn Write) -> Answer<T> + Sync)) -> Answers<T> {
    let written: Mutex<Vec<(String, Vec<u8>, Vec<u8>)>> = Mutex::new(Vec::new());
    let answers = Answers::ask_at_once(servers, |server| {
        let (mut said, mut warned) = (Vec::new(), Vec::new());
        let answer = action(server, &mut said, &mut warned);
        written.lock().unwrap_or_else(PoisonError::into_inner).push((server.to_string(), said, warned));
        answer
    });
    let written = written.into_inner().unwrap_or_else(PoisonError::into_inner);
    for server in servers {
        for (_, said, warned) in written.iter().filter(|(name, _, _)| name == server) {
            // drop: a reader that went away ends no command that is under way, and the rows say what came of it
            let _ = err.write_all(warned);
            // drop: a reader that went away ends no command, as with the line before
            let _ = out.write_all(said);
        }
    }
    answers
}

#[cfg(test)]
#[path = "networks_test.rs"]
mod tests;
