//! The connections of an app: the ones it takes and the ones it opens. The engine opens and takes every one of them, and asks these rules each time,
//! with the address that is really connected and not with the name that led to it. What no rule names is refused, on every kernel: another address
//! of the server, the port of another app, the app's own one, a name that is looked up. The rules know no difference between TCP and UDP.
//!
//! - **Takes:** connections to its own port, on any address that it chooses, from the ports of the runner ([`crate::callers`]).
//! - **Opens:** connections to the doors that the proxy has for it, on the loopback of the runner. [`Way`] names them all.

use std::path::Path;

use crate::{callers::Listens, plan::Plan};

/// Where a door of the proxy leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The relay to its database.
    Database,
    /// The mail server of its owner.
    Mail,
    /// The hosts that its version names.
    Hosts,
}

impl Way {
    pub const ALL: [Way; 3] = [Way::Database, Way::Mail, Way::Hosts];

    /// The port on the loopback that leads there, once the runner has opened it.
    #[must_use]
    pub fn port(self, plan: &Plan) -> Option<u16> {
        match self {
            Way::Database => plan.relay.as_ref()?.port,
            Way::Mail => plan.outside.as_ref()?.mail.port,
            Way::Hosts => plan.outside.as_ref()?.hosts.as_ref()?.door.port,
        }
    }
}

/// The ports of the open doors of an app.
#[must_use]
pub fn doors(plan: &Plan) -> Vec<u16> {
    Way::ALL.into_iter().filter_map(|way| way.port(plan)).collect()
}

/// The rules for the engine (`--net=RULES`). `listens` is `None` for a job, which takes no connection.
#[must_use]
pub fn rules(listens: Option<&Listens>, doors: &[u16]) -> String {
    // A program may say "localhost" for the loopback. The engine lets it connect to what a name leads to, on the port of the rule: with 0 to nothing.
    let mut rules = vec!["dns:allow=localhost:0".to_string()];
    if let Some(Listens { port, from }) = listens {
        let (first, last) = (from.start(), from.end());
        rules.extend([format!("ipv4:allow=*:{port}/in"), format!("ipv6:allow=*:{port}/in")]);
        // Whoever calls stands in a rule for the way out. A program that listens on IPv6 sees the runner under the second name.
        rules.extend([format!("ipv4:allow=127.0.0.1:{first}-{last}/out"), format!("ipv6:allow=[::ffff:127.0.0.1]:{first}-{last}/out")]);
    }
    // A program with one kind of socket for IPv4 and IPv6 writes the address the second way.
    rules.extend(doors.iter().flat_map(|door| [format!("ipv4:allow=127.0.0.1:{door}/out"), format!("ipv6:allow=[::ffff:127.0.0.1]:{door}/out")]));
    rules.join(",")
}

/// The word of the engine for the connections of an app whose version has the folder `run_dir`. On Windows the ports of the version are in a folder
/// ([`crate::inward`]), and whatever is not in there does not exist: the engine opens no other connection, and its container has no network.
#[must_use]
pub fn word(listens: Option<&Listens>, doors: &[u16], run_dir: &Path) -> String {
    #[cfg(windows)]
    {
        let _ = (listens, doors);
        format!("--net-loopback={}", crate::inward::folder(run_dir).display())
    }
    #[cfg(not(windows))]
    {
        let _ = run_dir;
        format!("--net={}", rules(listens, doors))
    }
}

/// The word for a process that connects nowhere. On Windows there is none: the engine has no connections then.
#[must_use]
pub fn none() -> Option<String> {
    (!cfg!(windows)).then(|| format!("--net={}", rules(None, &[])))
}

#[cfg(test)]
#[path = "ways_test.rs"]
mod tests;
