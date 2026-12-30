//! Orders that stand in the log and do not count yet (planning/architecture.md section 7.5 "Notice and
//! hold").
//!
//! Example: somebody with Anna's paper code brings in a new laptop. The entry is in the log at once, so
//! all devices of Anna show it, and it counts 48 hours later. Until then Anna can end it with a `stop`
//! entry, if she stands higher than a paper code.
//!
//! What waits is a row of the state, and the root that the metadata group signs covers it. So a server
//! that names another end of the wait signs a lie that everybody can show.

use azlin_regbase::{CosignedBy, Place};
use azlin_seams::Stamp;

use crate::apply::Actor;
use crate::ops::Op;

/// An order that waits.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `TeamState::waiting`, `RegistryDelta::Waiting`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The entry with the order. A `stop` names it by this place.
    pub place: Place,
    /// The order.
    pub order: Op,
    /// Who signed the entry.
    pub by: Actor,
    /// Whose signature beside the signer's counted: a way back in of the member, or the devices of enough people
    /// who stand above him. The signature of another device of the same person changes nothing and is not here,
    /// and the one of a single admin is not here when two are asked for.
    pub helpers: Vec<CosignedBy>,
    /// The leader's time of the entry.
    pub asked_at: Stamp,
    /// From this time on it counts, if nobody stopped it.
    pub counts_from: Stamp,
    /// The sealed names of the entry, for example the name of the new laptop.
    pub sealed: Option<Vec<u8>>,
}

/// When an order counts that was let into the log.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `Admitted::when`, `apply`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// With its entry.
    AtOnce,
    /// From this time on, if nobody stops it.
    From(Stamp),
}

/// How a wait ended.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `RegistryDelta::WaitingOver`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WaitEnd {
    /// The time was over, and the order counts now.
    Counts,
    /// A `stop` entry ended it.
    Stopped,
    /// The device that had begun it alone was taken out.
    DeviceOut,
    /// The time was over, and the rules of today do not allow the order any more. Example: the member
    /// for whom the new laptop was meant is no member now.
    NotAllowedAnyMore,
    /// A later entry took its place. Example: Anna sends her list of passkeys a second time.
    Replaced,
}
