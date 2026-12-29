//! The connections of an app: the ones it takes and the ones it opens. The engine opens and takes every one of them, and asks these rules each time,
//! with the address that is really connected and not with the name that led to it. What no rule names is refused, on every kernel: another address
//! of the server, the port of another app, the app's own one, a name that is looked up. The rules know no difference between TCP and UDP.
//!
//! - **Takes:** connections to its own port, from the ports of the runner ([`crate::callers`]). It may name any address for it, and listens on the loopback
//!   ([`azlin_syscalls::ways`]).
//! - **Opens:** connections to the doors that the proxy has for it, on the loopback of the runner. [`Way`] names them all.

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

#[cfg(test)]
#[path = "ways_test.rs"]
mod tests;
