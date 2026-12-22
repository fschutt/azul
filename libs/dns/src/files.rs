//! The servers of `/etc/resolv.conf`, asked by `microdns`.

use std::{
    net::{IpAddr, SocketAddr},
    time::Duration,
};

use microdns::{Error, RecordType, Resolver, ResolverConfig};

use crate::{Answer, Kind, Mx, NoAnswer, Record, Srv};

/// The most servers that are asked for one name.
const MOST: usize = 2;

/// The servers of a `resolv.conf`, without a public one in their place when it names none.
fn servers_of(text: &str) -> Vec<SocketAddr> {
    let mut servers = ResolverConfig::from_resolv_conf(text).servers;
    servers.truncate(MOST);
    servers
}

/// Asks the servers `named`, else those of the system.
pub(crate) fn look_up(name: &str, kind: Kind, named: &[IpAddr], patience: Duration) -> Result<Answer, NoAnswer> {
    let servers = if named.is_empty() {
        servers_of(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default())
    } else {
        named.iter().take(MOST).map(|ip| SocketAddr::new(*ip, 53)).collect()
    };
    ask(name, kind, servers, patience)
}

/// Asks `servers` in their order, each once.
pub(crate) fn ask(name: &str, kind: Kind, servers: Vec<SocketAddr>, patience: Duration) -> Result<Answer, NoAnswer> {
    if servers.is_empty() {
        return Err(NoAnswer);
    }
    let mut config = ResolverConfig::new(servers);
    (config.timeout, config.attempts) = (patience, 1);
    let found = match Resolver::new(config).lookup(name, RecordType::from(kind.code())) {
        Ok(found) => found,
        Err(Error::NoRecordsFound) => return Ok(Answer { exists: true, records: Vec::new() }),
        Err(Error::NxDomain) => return Ok(Answer { exists: false, records: Vec::new() }),
        Err(_) => return Err(NoAnswer),
    };
    let plain = |host: String| host.trim_end_matches('.').to_ascii_lowercase();
    let records = match kind {
        Kind::Txt => found.txt().into_iter().map(Record::Txt).collect(),
        Kind::Mx => found.mx().into_iter().map(|r| Record::Mx(Mx { priority: r.priority, host: plain(r.server) })).collect(),
        Kind::Srv => {
            let srv = |r: microdns::SrvRecord| Srv { priority: r.priority, weight: r.weight, port: r.port, target: plain(r.target) };
            found.srv().into_iter().map(srv).map(Record::Srv).collect()
        }
    };
    Ok(Answer { exists: true, records })
}

#[cfg(test)]
#[path = "files_test.rs"]
mod files_test;
