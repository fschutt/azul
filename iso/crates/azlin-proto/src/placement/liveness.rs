//! Up, down, out and maintenance: whether a disk, server or datacenter answers right now.
//!
//! The signed map changes only when the operator plans something; whether a disk answers must
//! not wait for a signature at 3 a.m. The liveness overlay (kept by the metadata group, so a
//! partitioned server cannot decide alone) records when something went down, and after a delay
//! it counts as out: the effective placement then leaves it out ([`super::Placer::with_out`]) and
//! rebuilding starts. Clients never need the overlay: they write to the first candidate that
//! answers and read by trying candidates.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::map::{ClusterMap, DcId, DiskId, ServerId};

/// An unreachable disk counts out after 10 minutes (Ceph's default).
pub const DISK_OUT_SECS: crate::units::Secs = crate::units::Secs::new(600);
/// A server counts out after an hour: a reboot or a network blip must not start rebuilding 12
/// disks.
pub const SERVER_OUT_SECS: crate::units::Secs = crate::units::Secs::new(3600);
/// Writes go to substitutes once a datacenter has been down this long; it is never counted out
/// automatically (rebuilding a third of everything is the operator's call).
pub const DC_SUBSTITUTE_SECS: crate::units::Secs = crate::units::Secs::new(300);

/// What can go down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "kind", content = "id")]
pub enum Subject {
    Disk(DiskId),
    Server(ServerId),
    Dc(DcId),
}

/// One subject's state in the overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase", tag = "state")]
pub enum Liveness {
    Up,
    /// Not answering since `since`; `io_errors` when the disk itself reported errors (then it is
    /// out at once: waiting would only lose more reads).
    Down {
        since: i64,
        io_errors: bool,
    },
    /// Planned work (`azctl server maintenance <id> --for 30m`): nothing is counted out, writes
    /// use substitutes. The flag ends on its own at `until`, so a forgotten one cannot keep a
    /// dead server from being rebuilt.
    Maintenance {
        until: i64,
    },
}

/// Whether `subject` in state `state` counts out at `now`.
pub fn is_out(subject: Subject, state: Liveness, now: i64) -> bool {
    match state {
        Liveness::Up => false,
        Liveness::Maintenance { .. } => false,
        Liveness::Down { since, io_errors } => {
            let down_for = now.saturating_sub(since);
            match subject {
                Subject::Disk(_) => io_errors || down_for >= DISK_OUT_SECS.to_i64(),
                Subject::Server(_) => down_for >= SERVER_OUT_SECS.to_i64(),
                Subject::Dc(_) => false,
            }
        }
    }
}

/// Whether writes should skip `subject` (use substitutes) at `now`: anything down, and a server
/// under maintenance until its flag ends. A datacenter's writes switch only after
/// [`DC_SUBSTITUTE_SECS`], so a short blip does not send a whole datacenter's shards elsewhere.
pub fn writes_skip(subject: Subject, state: Liveness, now: i64) -> bool {
    match state {
        Liveness::Up => false,
        Liveness::Maintenance { until } => now < until,
        Liveness::Down { since, .. } => match subject {
            Subject::Dc(_) => now.saturating_sub(since) >= DC_SUBSTITUTE_SECS.to_i64(),
            _ => true,
        },
    }
}

/// Disks, servers and datacenters a placement leaves out (weight 0).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutSet {
    /// Whole datacenters left out.
    #[serde(default)]
    pub dcs: BTreeSet<DcId>,
    /// Whole servers left out.
    #[serde(default)]
    pub servers: BTreeSet<ServerId>,
    /// Single disks left out.
    #[serde(default)]
    pub disks: BTreeSet<DiskId>,
}

impl OutSet {
    pub fn is_empty(&self) -> bool {
        self.dcs.is_empty() && self.servers.is_empty() && self.disks.is_empty()
    }

    pub fn add(&mut self, s: Subject) {
        match s {
            Subject::Disk(d) => self.disks.insert(d),
            Subject::Server(s) => self.servers.insert(s),
            Subject::Dc(d) => self.dcs.insert(d),
        };
    }
}

/// The subject whose rules `subject` follows in `map`. A server that is the only one of its
/// datacenter (stage 1': three datacenters of one server each) is that datacenter: its outage
/// takes the datacenter's whole share of every group, so writes wait [`DC_SUBSTITUTE_SECS`]
/// before they use substitutes, and it is never counted out on its own.
pub fn rules_of(map: &ClusterMap, subject: Subject) -> Subject {
    let Subject::Server(id) = subject else {
        return subject;
    };
    match map.server(id) {
        // a removed server that the map goes on listing is no second one
        Some(s) if !map.members().any(|o| o.dc == s.dc && o.id != s.id) => Subject::Dc(s.dc),
        Some(_) | None => subject,
    }
}

/// The overlay's out set at `now` under `map`: what [`is_out`] counts out.
pub fn out_set<'a>(
    map: &ClusterMap,
    entries: impl IntoIterator<Item = &'a (Subject, Liveness)>,
    now: i64,
) -> OutSet {
    let mut out = OutSet::default();
    for (s, l) in entries {
        if is_out(rules_of(map, *s), *l, now) {
            out.add(*s);
        }
    }
    out
}

/// What writers skip at `now` under `map` ([`writes_skip`]).
pub fn skip_set<'a>(
    map: &ClusterMap,
    entries: impl IntoIterator<Item = &'a (Subject, Liveness)>,
    now: i64,
) -> OutSet {
    let mut out = OutSet::default();
    for (s, l) in entries {
        if writes_skip(rules_of(map, *s), *l, now) {
            out.add(*s);
        }
    }
    out
}
