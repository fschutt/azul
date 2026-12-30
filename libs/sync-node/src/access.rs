//! What the check of a `watch` subscription asks the registry: may a device read a space's head
//! (planning/architecture.md section 5.13 "The home node
//! checks each subscribed space against the registry, so events never tell a device more than
//! `head_get` would", section 2.4 "a replica ... `head_get`", section 5.11 "Access: credentials,
//! assertions"; build unit S16, lane W1-S16a).
//!
//! The answer is a fact of the registry. The trait is defined here and implemented only by the node's glue, which reads
//! the grants and the devices of `meta.db`: an azul crate names no registry type (COMMON-W1R R5).

use azlin_seams::{DeviceId, SpaceId};

/// The registry's view of one device and one space.
///
/// `may_head_get` is the rule for everything a device may LEARN about a space (`head_get`, a `watch`
/// subscription): it answers `false` both for a space that does not exist and for a space the device
/// has no access to, so that nothing a caller does with the answer can tell the two apart.
///
/// Implements planning/architecture.md section 5.13 (the registry check of a `watch` subscription) and section 5.11
/// (access: grants and devices).
///
/// Seam: the node's glue over the registry (`reg_grant`, `reg_device`) implements it; the tests use a table.
pub trait SpaceAccess {
    /// Whether `device` may read the head of `space` (and so be told of its changes).
    fn may_head_get(&self, device: DeviceId, space: SpaceId) -> bool;
}
