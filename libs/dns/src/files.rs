//! The servers of `/etc/resolv.conf`, asked by `microdns`.

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use microdns::{RecordType, Resolver, ResolverConfig};

use crate::NoAnswer;

/// The most servers that are asked for one name.
const MOST: usize = 2;

/// The servers of a `resolv.conf`, without a public one in their place when it names none.
fn servers_of(text: &str) -> Vec<SocketAddr> {
    let mut servers = ResolverConfig::from_resolv_conf(text).servers;
    servers.truncate(MOST);
    servers
}

/// Asks the servers `named`, else those of the system.
pub(crate) fn txt(name: &str, named: &[IpAddr], patience: Duration) -> Result<Vec<String>, NoAnswer> {
    let servers = if named.is_empty() {
        servers_of(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default())
    } else {
        named.iter().take(MOST).map(|ip| SocketAddr::new(*ip, 53)).collect()
    };
    ask(name, servers, patience)
}

/// Asks `servers` in their order, each once.
pub(crate) fn ask(name: &str, servers: Vec<SocketAddr>, patience: Duration) -> Result<Vec<String>, NoAnswer> {
    if servers.is_empty() {
        return Err(NoAnswer);
    }
    let mut config = ResolverConfig::new(servers);
    (config.timeout, config.attempts) = (patience, 1);
    match Resolver::new(config).lookup(name, RecordType::TXT) {
        Ok(found) => Ok(found.txt()),
        Err(why) if why.is_missing() => Ok(Vec::new()),
        Err(_) => Err(NoAnswer),
    }
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;
