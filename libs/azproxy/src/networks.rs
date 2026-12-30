//! `azproxy network`: the names of the proxies that get the same pages, and the one loop that does a thing for each of
//! them.
//!
//! A network is a list of the proxy records of this computer ([`azlin_sdt::network`]). A deploy to it puts the one file on
//! each proxy. Taking a proxy out raises the epoch of the network, and the proxy gets no further file. The commands that change a network are in
//! `cli/network.rs`.
//!
//! What is done for a network is done for each proxy, and one that fails does not stop the others. What came of it is a row for each of them
//! ([`crate::outcome`]): the lines, the summary, the exit status and what AzWorkspace shows are made from these rows.

use std::{
    io::Write,
    sync::{Mutex, PoisonError},
};

use azdrive_cli::tools::exit::{self, Failure};
use azlin_sdt::network::Network;

use crate::{
    home::Home,
    outcome::{Answer, Answers},
};

/// The network of a server that was installed without `--network`, and of a site that nobody named another network for.
pub const DEFAULT: &str = "default";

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
        return Err(Failure::new(exit::REFUSED, "network-empty", format!("the network {name} has no server yet. Put one in: azproxy network move SERVER {name}")));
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
