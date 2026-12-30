//! The machines this computer installed on: `list`, `remove` and `update`. Each is a function with a result value, so that a
//! program that is not the command line (the Workspace app) calls it and reads the value; the command line prints the value as
//! lines, or as JSON with `--json`.
//!
//! `list` reads the records in `<home>/proxies/`. `look` says what a server has and `remove` takes azproxy away from it ([`crate::farewell`]). A
//! proxy that is in a network with others is not removed: it is taken out of the network first, so that the next deploy to the network does not go to it.

#[cfg(feature = "install")]
use azdrive_cli::tools::exit;
use azdrive_cli::tools::exit::Failure;

use crate::home::{Home, ProxyRecord};

/// One machine of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Machine {
    pub name: String,
    /// `user@host`; empty when the record cannot be read.
    pub login: String,
    pub ssh_port: u16,
    /// Where the proxy answers, `host:port`.
    pub address: String,
    /// What the program on the server said it is, at the last install.
    pub version: String,
    /// The instance on the server, when it is not the first proxy there.
    pub instance: Option<String>,
    /// What the proxy follows, when it is connected.
    pub follows: Option<String>,
    /// The networks the proxy is a member of.
    pub networks: Vec<String>,
    /// Why the record cannot be read, when it cannot.
    pub problem: Option<String>,
}

impl Machine {
    fn of(record: &ProxyRecord, networks: Vec<String>) -> Machine {
        Machine {
            name: record.name.clone(),
            login: record.login.clone(),
            ssh_port: record.ssh_port,
            address: record.address(),
            version: record.version.replace('_', " "),
            instance: record.instance.clone(),
            follows: record.object.clone(),
            networks,
            problem: None,
        }
    }
}

/// The networks `name` is a member of, in the order of their names, for a command that decides by them.
///
/// # Errors
///
/// (78) for a network that cannot be read, with its file: `name` may be in it, and is not taken for a server that is in none.
pub fn networks_of(home: &Home, name: &str) -> Result<Vec<String>, Failure> {
    let mut found = Vec::new();
    for network in home.network_names() {
        let one = home.network(&network).map_err(|failure| {
            let failure = crate::networks::unreadable(home, &network, failure);
            Failure { message: format!("{}, and {name} may be in it", failure.message), ..failure }
        })?;
        if one.members.iter().any(|member| member == name) {
            found.push(network);
        }
    }
    Ok(found)
}

/// The networks `name` is a member of as far as they can be read, for the words of a line on the screen. A command that changes something asks
/// [`networks_of`].
#[must_use]
pub fn networks_shown(home: &Home, name: &str) -> Vec<String> {
    home.network_names().into_iter().filter(|network| home.network(network).is_ok_and(|one| one.members.iter().any(|member| member == name))).collect()
}

/// Whether nobody else is in `network`, also no server that another computer put in: its signed list names those.
#[cfg(feature = "install")]
fn is_alone_in(home: &Home, network: &str, name: &str) -> bool {
    home.network(network).is_ok_and(|one| one.members == [name]) && crate::proxylist::saved(home, network).is_ok_and(|kept| kept.list().is_none_or(|list| list.members.iter().all(|member| member.name == name)))
}

/// Empties the networks that had only `name`: nobody is left who would have to be told.
///
/// # Errors
///
/// A failure for a network file that cannot be read or written.
#[cfg(feature = "install")]
pub(crate) fn leave_own_networks(home: &Home, name: &str) -> Result<(), Failure> {
    for network in networks_of(home, name)?.iter().filter(|network| is_alone_in(home, network, name)) {
        home.change_network(network, |one| one.remove(name).map_err(|error| crate::home::proxy_failure(&error)))?;
    }
    Ok(())
}

/// Refuses a proxy that is in a network with others.
///
/// # Errors
///
/// A refusal (2, `in-network`) whose sentence names the command that takes the proxy out of each network, and the failure of [`networks_of`].
#[cfg(feature = "install")]
pub fn check_not_in_network(home: &Home, name: &str) -> Result<(), Failure> {
    let networks: Vec<String> = networks_of(home, name)?.into_iter().filter(|network| !is_alone_in(home, network, name)).collect();
    if networks.is_empty() {
        return Ok(());
    }
    let steps: Vec<String> = networks.iter().map(|network| format!("azproxy network remove {network} {name}")).collect();
    Err(Failure::new(exit::REFUSED, "in-network", format!("{name} is a member of {}, and the next deploy to the network would still go to it. Take it out first: {}", networks.join(", "), steps.join(" ; "))))
}

/// The machines this computer installed on, by name. A record that cannot be read is a line of its own with the reason.
#[must_use]
pub fn list(home: &Home) -> Vec<Machine> {
    home.names()
        .into_iter()
        .map(|name| match home.record(&name) {
            Ok(record) => Machine::of(&record, networks_shown(home, &name)),
            Err(failure) => Machine { name, login: String::new(), ssh_port: 0, address: String::new(), version: String::new(), instance: None, follows: None, networks: Vec::new(), problem: Some(failure.message) },
        })
        .collect()
}

/// The lines of `azproxy list`.
#[must_use]
pub fn list_text(machines: &[Machine]) -> String {
    if machines.is_empty() {
        return "no proxies yet\nNext: azproxy install USER@HOST --name web1\n".to_string();
    }
    let mut text = String::new();
    for machine in machines {
        if let Some(problem) = &machine.problem {
            text.push_str(&format!("{:<16} unreadable: {problem}\n", machine.name));
            continue;
        }
        let follows = machine.follows.as_deref().map_or_else(|| "not connected".to_string(), |object| format!("follows {object}"));
        let networks = if machine.networks.is_empty() { String::new() } else { format!("  in {}", machine.networks.join(", ")) };
        text.push_str(&format!("{:<16} {}:{}  http://{}/  {follows}{networks}\n", machine.name, machine.login, machine.ssh_port, machine.address));
    }
    text.push_str("Next: azproxy status\n");
    text
}

/// `azproxy list --json`.
#[must_use]
pub fn list_json(machines: &[Machine]) -> String {
    let rows: Vec<serde_json::Value> = machines
        .iter()
        .map(|machine| {
            serde_json::json!({
                "name": machine.name,
                "login": machine.login,
                "ssh_port": machine.ssh_port,
                "address": machine.address,
                "version": machine.version,
                "instance": machine.instance,
                "follows": machine.follows,
                "networks": machine.networks,
                "problem": machine.problem,
            })
        })
        .collect();
    crate::json::pretty(&serde_json::json!({ "machines": rows }))
}

#[cfg(feature = "install")]
pub use crate::farewell::{find, look, remove, Found, How, Removed};

#[cfg(test)]
#[path = "machines_test.rs"]
mod tests;
