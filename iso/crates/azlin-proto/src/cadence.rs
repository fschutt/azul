//! A node's cadence: how often it does its periodic work (ARCH27 RF6, K1-7, K1-8). The node runs
//! by these, and every reader's "fresh", "down" and "stale" is derived from them here, never
//! restated: the freeze of a bucket move was "two polls of 10 s" while nodes polled every 30 s,
//! and every healthy disk showed stale for half of each hour against a row written hourly.

use crate::units::Secs;

/// How often a node sends its heartbeat to the control database.
pub const HEARTBEAT: Secs = Secs::new(30);
/// The heartbeat of a dev build (the local cluster's nodes).
pub const HEARTBEAT_DEV_BUILD: Secs = Secs::new(10);
/// How often a node polls the control database without node.toml's `[dev] poll_interval_secs`.
pub const POLL: Secs = Secs::new(30);
/// How old a node's copy of the control database may be before the node refuses writes (ENTERPRISE27
/// n24; node.toml's `[dev] cache_max_age_secs` overrides it). Reads go on from the cache whatever its
/// age, so a revocation made while the node cannot reach Turso counts from the node's first good
/// poll: a credential minted before it is served until it expires
/// ([`crate::creds::TEMP_LIFETIME_SECS`]), the longest a removed device keeps its access (E3 of the
/// audit of the owner's edge cases; the node's test
/// `auth_a_node_cut_off_from_turso_accepts_a_revoked_credential_only_until_its_expiry` pins it).
pub const CONTROL_CACHE_MAX_AGE: Secs = Secs::hours(24);
/// How often a node looks at its disks (on the image).
pub const DISK_LOOK: Secs = Secs::mins(10);
/// The longest a node leaves a disk's life row unwritten: it writes it when it changes, and at a
/// look once this much passed.
pub const DISK_ROW: Secs = Secs::hours(1);

/// A node whose last heartbeat is older than this is silent (paging, alerts). The apps that ask the nodes themselves go by
/// the same number. It is four of the intervals, which the test below holds.
pub const HEARTBEAT_DOWN: Secs = Secs::new(azlin_contract::silent::SILENT_AFTER.as_secs());
/// A heartbeat says what its node speaks (its Raft protocol) while no older than ten intervals.
pub const HEARTBEAT_FRESH: Secs = HEARTBEAT.saturating_mul(10);
/// A server's PG report says whether it settled while no older than twenty heartbeat intervals
/// ([`crate::pghealth::SETTLED_FRESH`]).
pub const SETTLED_FRESH: Secs = HEARTBEAT.saturating_mul(20);
/// A disk's life row is stale past its write interval and two looks: a healthy row is up to
/// [`DISK_ROW`] and a look old.
pub const DISK_ROW_STALE: Secs = DISK_ROW.saturating_add(DISK_LOOK.saturating_mul(2));
/// A bucket move's write freeze: past two polls of its nodes, so each of them refuses writes, and
/// the time a write that began before may take to commit.
pub const fn move_freeze(poll: Secs) -> Secs {
    poll.saturating_mul(2).saturating_add(Secs::new(10))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The derived bounds keep their slack over what they are derived from.
    #[test]
    fn every_bound_outlasts_the_cadence_it_reads() {
        const { assert!(HEARTBEAT_DOWN.get() == 4 * HEARTBEAT.get()) };
        const { assert!(HEARTBEAT_FRESH.get() > HEARTBEAT_DOWN.get()) };
        const { assert!(SETTLED_FRESH.get() > HEARTBEAT_FRESH.get()) };
        const { assert!(DISK_ROW_STALE.get() > DISK_ROW.get() + DISK_LOOK.get()) };
        assert!(move_freeze(POLL).get() > 2 * POLL.get());
        assert_eq!(HEARTBEAT_DOWN, Secs::new(120), "the page the runbooks name");
        assert_eq!(SETTLED_FRESH, Secs::mins(10));
    }
}
