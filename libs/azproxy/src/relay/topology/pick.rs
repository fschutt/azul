//! Which server one statement goes to: a function of what is known about the servers, with no clock, no socket and no lock.

use super::{
    config::{Kind, Role, Topology},
    position::Position,
};

/// What the last look at a server found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// It answered the last look, and no statement has failed on the wire since.
    pub up: bool,
    /// It takes writes (`read_only` is off).
    pub writable: bool,
    /// It is a member of a cluster that has its majority (multi-primary only).
    pub member: bool,
    /// How far it is behind its primary; `None` when it does not tell.
    pub lag_ms: Option<u64>,
    /// What it has applied; `None` when it does not tell.
    pub position: Option<Position>,
    /// The statements that run on it now, sent by this proxy.
    pub busy: usize,
    /// How long a statement takes on it, a moving mean in microseconds.
    pub pace_us: u64,
}

/// What a visitor must see: the last write of that visitor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Floor {
    /// The position after the write; `None` when the primary does not tell one, and then `until_ms` counts.
    pub position: Option<Position>,
    pub until_ms: u64,
    /// The server that took the write.
    pub node: usize,
}

/// Why no server takes the statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nowhere {
    /// The primary does not answer.
    PrimaryDown,
    /// The primary answers and is closed for writes: a switch to another primary is on, or it is set to read only.
    PrimaryClosed,
    /// No server of the cluster has a majority.
    NoMember,
    /// The primary is down and no replica has what this visitor wrote.
    Behind,
    /// The statement has no shard key and the site has no router.
    NoKey,
}

impl Nowhere {
    /// A word for the health screen and the tests.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Nowhere::PrimaryDown => "primary-down",
            Nowhere::PrimaryClosed => "primary-closed",
            Nowhere::NoMember => "no-member",
            Nowhere::Behind => "behind",
            Nowhere::NoKey => "no-shard-key",
        }
    }
}

/// Where the statement of one visitor goes.
pub struct Ask<'a> {
    pub write: bool,
    /// The shard the key belongs to; `None` when there is no key.
    pub shard: Option<&'a str>,
    pub floor: Option<&'a Floor>,
    pub now_ms: u64,
    /// A random number: the two candidates that are compared come from it.
    pub random: u64,
}

/// The better of two servers taken at random (fewer statements waiting, then the faster one). Taking the best of all would send
/// every reader to the same quiet server at once.
fn better_of_two(from: &[usize], seen: &[Seen], random: u64) -> Option<usize> {
    let count = u64::try_from(from.len()).ok().filter(|count| *count > 0)?;
    let first = usize::try_from(random % count).ok()?;
    let step = if count > 1 { 1 + (random >> 32) % (count - 1) } else { 0 };
    let second = usize::try_from((random % count + step) % count).ok()?;
    let load = |at: usize| seen.get(from[at]).map_or((usize::MAX, u64::MAX), |one| (one.busy, one.pace_us));
    Some(from[if load(second) < load(first) { second } else { first }])
}

/// The servers of `role` in `shard`.
fn group(topology: &Topology, shard: &str, role: Role) -> Vec<usize> {
    topology.nodes.iter().enumerate().filter(|(_, node)| node.role == role && node.shard == shard).map(|(at, _)| at).collect()
}

/// Whether `one` has what the visitor wrote. A floor with no position counts for its time, and then only the server that took the write has it for sure.
fn has_own_writes(at: usize, one: &Seen, floor: Option<&Floor>, now_ms: u64) -> bool {
    match floor {
        None => true,
        Some(floor) if floor.node == at => true,
        Some(Floor { position: Some(need), .. }) => one.position.as_ref().is_some_and(|have| have.covers(need)),
        Some(floor) => now_ms >= floor.until_ms,
    }
}

/// Picks the server.
///
/// # Errors
///
/// [`Nowhere`]: no server may take the statement now. A write is never sent to a second choice.
pub fn pick(topology: &Topology, seen: &[Seen], ask: &Ask<'_>) -> Result<usize, Nowhere> {
    let state = |at: usize| seen.get(at).cloned().unwrap_or_default();
    if topology.kind == Kind::MultiPrimary {
        let ready: Vec<usize> = (0..topology.nodes.len()).filter(|at| { let one = state(*at); one.up && one.member && (one.writable || !ask.write) }).collect();
        // A visitor stays on the server that took the last write: the others get it a moment later.
        if let Some(floor) = ask.floor.filter(|floor| ask.now_ms < floor.until_ms && ready.contains(&floor.node)) {
            return Ok(floor.node);
        }
        return better_of_two(&ready, seen, ask.random).ok_or(Nowhere::NoMember);
    }
    let shard = match (topology.kind, ask.shard) {
        (Kind::Sharded, Some(shard)) => shard,
        (Kind::Sharded, None) => {
            let router = topology.nodes.iter().position(|node| node.role == Role::Router).ok_or(Nowhere::NoKey)?;
            return if state(router).up { Ok(router) } else { Err(Nowhere::PrimaryDown) };
        }
        _ => "",
    };
    let primary = *group(topology, shard, Role::Primary).first().ok_or(Nowhere::NoKey)?;
    let head = state(primary);
    if ask.write {
        return match (head.up, head.writable) {
            (false, _) => Err(Nowhere::PrimaryDown),
            (true, false) => Err(Nowhere::PrimaryClosed),
            (true, true) => Ok(primary),
        };
    }
    let most = topology.max_lag_s.saturating_mul(1_000);
    let replicas = group(topology, shard, Role::Replica);
    let fresh: Vec<usize> = replicas.iter().copied().filter(|at| { let one = state(*at); one.up && one.lag_ms.is_some_and(|lag| lag <= most) && has_own_writes(*at, &one, ask.floor, ask.now_ms) }).collect();
    if let Some(at) = better_of_two(&fresh, seen, ask.random) {
        return Ok(at);
    }
    if head.up {
        return Ok(primary);
    }
    Err(if replicas.iter().any(|at| state(*at).up) { Nowhere::Behind } else { Nowhere::PrimaryDown })
}

#[cfg(test)]
#[path = "pick_test.rs"]
mod tests;
