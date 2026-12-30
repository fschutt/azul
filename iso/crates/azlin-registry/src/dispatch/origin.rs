//! Who sends an order that does not come from a person: a service, or the cluster itself.

/// A service that has a key in the signed map.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ServiceKey {
    /// It says what an account has paid for.
    Payments,
    /// The operator of the cluster.
    Operator,
}

/// A job of the cluster.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Job {
    /// The keys of the metadata group.
    Keys,
    /// The regular work.
    Tick,
    /// The downloads and bytes of the links. Every server counts what it sent, and the leader
    /// writes the sum of many links in one order.
    LinkCounts,
    /// The signed map: the leader sends one that is newer than that of the registry.
    Map,
    /// A storage that comes back from its copy: the leader writes the files back, and says when a space has all of them.
    Restore,
}
