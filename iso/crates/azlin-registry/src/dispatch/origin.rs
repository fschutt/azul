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
}
