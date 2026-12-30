//! What the state machines ask the registry: may a device read a space's head, and may the author of a record
//! write into a log of the space (planning/architecture.md section 5.13 "The home node
//! checks each subscribed space against the registry, so events never tell a device more than
//! `head_get` would", section 2.4 "a replica ... `head_get`", section 5.11 "Access: credentials,
//! assertions"; build unit S16, lane W1-S16a).
//!
//! The answers are facts of the registry at the entry being applied (the node applies the same entry
//! to the same registry state on every voter), so the same call gives the same answer on every
//! replica. The trait is defined here and implemented only by the node's glue (SYNC-APPLY, which reads
//! the grants and the devices of `meta.db`): an azul crate names no registry type (COMMON-W1R R5).

use azlin_seams::{DeviceId, SpaceId, VerifyError};

use crate::record::SignedRecord;

/// The registry's view of one device and one space.
///
/// `may_head_get` is the rule for everything a device may LEARN about a space (`head_get`, a `watch`
/// subscription): it answers `false` both for a space that does not exist and for a space the device
/// has no access to, so that nothing a caller does with the answer can tell the two apart.
/// `check_record` is the write rule of the space's append logs. The one who answers looks the author up in the
/// signed lists of the team and of the space, at the places that the record names, takes his key from there,
/// and gives it to `SignedRecord::check`. A visitor of a link brings his key along, and the link says whether
/// he may write.
///
/// Implements planning/architecture.md section 5.13 (the registry check of a `watch` subscription and
/// the author of a log record) and section 5.11 (access: grants and devices).
///
/// Seam: SYNC-APPLY (the node's glue over the registry: `reg_grant`, `reg_device`) implements it; the
/// tests use a table.
pub trait SpaceAccess {
    /// Whether `device` may read the head of `space` (and so be told of its changes).
    fn may_head_get(&self, device: DeviceId, space: SpaceId) -> bool;

    /// Whether the author of this record may write into the log that it names, and whether he signed it.
    ///
    /// # Errors
    ///
    /// [`RecordRefused`].
    fn check_record(&self, record: &SignedRecord) -> Result<(), RecordRefused>;
}

/// Why the author of a record is refused.
///
/// Implements planning/architecture.md section 5.13 (every record carries its author and a signature).
///
/// Caller: `SpaceAccess::check_record`, `AppendRefusal::Author`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RecordRefused {
    /// He may not write into this log, or is not known (the two are one answer).
    #[error("the author may not append to this log")]
    NotAllowed,
    /// The key that belongs to him did not sign this text.
    #[error("the author's signature does not verify: {0}")]
    BadSignature(VerifyError),
}
