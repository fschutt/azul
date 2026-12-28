//! Which server has stopped sending heartbeats. When all others are silent at once, this server reports one fault of its own connection instead of many silent servers.

use std::collections::BTreeMap;

use crate::alert::What;

/// How often a server gives a sign of life.
pub const BEAT_MS: u64 = 5_000;
/// After this time without one it is silent: three signs that did not come, and the time for a new connection.
pub const SILENT_MS: u64 = 20_000;
/// A look that comes so much later than the one before says that this server itself stood still (a laptop that slept, a full disk).
const STOOD_STILL_MS: u64 = 10_000;

/// Whether a server is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hearing {
    /// It has never sent a heartbeat here: its watch is off, or it cannot reach this server.
    Never,
    Heard { ms_ago: u64 },
    Silent { since_ms: u64 },
}

/// The last sign of life of each other server.
#[derive(Clone, Debug, Default)]
pub struct Silence {
    /// Counted from here when the last sign is older: this server listens only since then.
    from_ms: u64,
    looked_ms: u64,
    /// The ones that were told as silent.
    told: BTreeMap<String, u64>,
    alone_since: Option<u64>,
}

impl Silence {
    #[must_use]
    pub fn new(now_ms: u64) -> Silence {
        Silence { from_ms: now_ms, looked_ms: now_ms, ..Silence::default() }
    }

    /// Whether a server with this last sign of life is heard.
    #[must_use]
    pub fn hearing(&self, last_ms: Option<u64>, now_ms: u64) -> Hearing {
        let Some(last) = last_ms else { return Hearing::Never };
        if now_ms.saturating_sub(last.max(self.from_ms)) >= SILENT_MS {
            Hearing::Silent { since_ms: last }
        } else {
            Hearing::Heard { ms_ago: now_ms.saturating_sub(last) }
        }
    }

    /// Looks at the servers of the network (id, last sign of life in this server's time) and says what is new.
    pub fn look(&mut self, servers: &BTreeMap<String, Option<u64>>, now_ms: u64) -> Vec<What> {
        if now_ms.saturating_sub(self.looked_ms) > STOOD_STILL_MS || now_ms < self.looked_ms {
            self.from_ms = now_ms;
        }
        self.looked_ms = now_ms;
        let mut out = Vec::new();
        // a server that was removed from the network is no longer expected
        self.told.retain(|server, _| servers.contains_key(server));
        let states: Vec<(&String, Hearing)> = servers.iter().map(|(server, last)| (server, self.hearing(*last, now_ms))).filter(|(_, hearing)| *hearing != Hearing::Never).collect();
        for (server, hearing) in &states {
            if matches!(hearing, Hearing::Heard { .. }) && self.told.remove(*server).is_some() {
                out.push(What::HeardAgain { server: (*server).clone() });
            }
        }
        let silent: Vec<(&String, u64)> = states.iter().filter_map(|(server, hearing)| if let Hearing::Silent { since_ms } = hearing { Some((*server, *since_ms)) } else { None }).collect();
        // all of several at once: rather the line of this server. Those that were told before stay told.
        if states.len() >= 2 && silent.len() == states.len() {
            if self.alone_since.is_none() && silent.iter().any(|(server, _)| !self.told.contains_key(*server)) {
                let since_ms = silent.iter().map(|(_, since)| *since).max().unwrap_or(now_ms);
                self.alone_since = Some(since_ms);
                out.push(What::HearsNobody { since_ms });
            }
            return out;
        }
        // one is heard again and others are not: these are silent for themselves, and get the time to come back that a new connection takes
        if self.alone_since.take().is_some() {
            self.from_ms = now_ms;
            return out;
        }
        for (server, since_ms) in silent {
            if !self.told.contains_key(server) {
                self.told.insert(server.clone(), since_ms);
                out.push(What::Silent { server: server.clone(), since_ms });
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "silence_test.rs"]
mod tests;
