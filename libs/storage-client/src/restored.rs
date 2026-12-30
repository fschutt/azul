//! The signed notice of a restore: the one thing that takes this device back to an older state.
//!
//! An example. The storage burnt down on Friday, and the newest copy is of Thursday. A device has seen
//! entry 10 of a space, and the storage shows entry 6 now. That looks exactly like a server that hides
//! four entries. So the operator signs, with the key that signs the map, how far every space goes after
//! the restore, and a device takes the 6 only with that.
//!
//! The notice comes from a node, and nothing in it counts before the signature and the proof of each
//! row are checked. That happens here, so a caller never holds one that is not checked.

use std::sync::Arc;

use azlin_chain::{
    RestoreNotice, RestoreRecord, RestoreRefusal, RestoreSig, RestoreSigVerifier, VerifiedRestore,
};
use azlin_cluster_map::{
    keys::{MapTrust, RestoreSigRefusal},
    names::MapKeyId,
};
use azlin_seams::{RestoreEpoch, SpaceId, VerifyError};
use azlin_wire::{
    head::Header,
    verbs::{HowMuch, SignedRestore, Wanted},
};

use crate::{
    client::Client,
    fault::{Lost, NotDone},
    objects::Found,
};

/// Why there is no notice of a restore that counts.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoNotice {
    #[error(transparent)]
    NotDone(#[from] NotDone),
    /// The node has sent one, and it does not count. The operator has not signed it, or it was
    /// changed on the way.
    #[error("the notice of the restore is not to be believed: {0}")]
    Refused(RestoreRefusal),
}

/// The map key of the newest map that this device has. Whoever stole an older one sets nobody back
/// with it.
pub(crate) struct ByMapKey(pub(crate) MapTrust);

impl RestoreSigVerifier for ByMapKey {
    fn verify_signature(
        &self,
        record: &RestoreRecord,
        sig: &RestoreSig,
    ) -> Result<(), VerifyError> {
        let key = MapKeyId::from_bytes(*sig.key.as_bytes());
        // A key ends when another one follows it, and here there is only one. If there were two one
        // day, the last moment of all times would refuse the older one, whatever the clock says.
        let checked = self
            .0
            .check_restore(&key, &record.signed_bytes(), &sig.sig, i64::MAX);
        checked.map_err(|why| match why {
            RestoreSigRefusal::UnknownKey { .. }
            | RestoreSigRefusal::RetiredKey { .. }
            | RestoreSigRefusal::NotItsUse { .. } => VerifyError::BadKey,
            RestoreSigRefusal::BadSignature { .. } => VerifyError::BadSignature,
        })
    }
}

impl Client {
    /// Asks for the signed notice of the restore with this number, as far as it is about this space,
    /// and checks it. After [`BadHead::UnannouncedRestore`](crate::BadHead::UnannouncedRestore) the
    /// caller asks for it, and looks at the head again with it.
    ///
    /// When the storage has no notice with this number, or none that has a row for the space, the
    /// head stays refused, and a person has to know.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or what it sent does not count.
    pub async fn restore_record(
        &self,
        space: SpaceId,
        number: RestoreEpoch,
    ) -> Result<Found<VerifiedRestore>, NoNotice> {
        let work = Box::pin(async {
            let read = self.read(space, Wanted::Restore { number }, 0, HowMuch::ToTheEnd);
            let Found::Here(part) = Box::pin(read).await? else {
                return Ok(Ok(Found::NotThere));
            };
            let odd = NotDone::NoAnswer(Lost::Odd);
            let document = match SignedRestore::decode(&part.bytes) {
                Ok(document) if document.number == number => document,
                Ok(_) | Err(_) => return Err(odd),
            };
            let notice = Arc::new(RestoreNotice::from(document));
            let mut checked = self.checked(&notice).await?;
            if let Err(RestoreRefusal::BadSignature(_)) = checked {
                // The operator may have a new map key, and the map of this device is still by the one
                // before.
                Box::pin(self.fetch_map()).await?;
                checked = self.checked(&notice).await?;
            }
            Ok(checked.map(Found::Here))
        });
        self.until_stopped(work).await?.map_err(NoNotice::Refused)
    }

    /// Checks a notice by the newest map of this device.
    async fn checked(
        &self,
        notice: &Arc<RestoreNotice>,
    ) -> Result<Result<VerifiedRestore, RestoreRefusal>, NotDone> {
        let (check, notice) = (self.chart.checker(), Arc::clone(notice));
        let checked = self.tasks.blocking(move || check(&notice)).await;
        checked.map_err(|_| NotDone::Stopped)
    }
}
