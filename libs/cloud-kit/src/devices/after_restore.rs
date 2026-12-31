//! What a computer asks about the restores of the storage before it is in an account.
//!
//! Example: the storage burned down in March and came back from a copy. Since then each entry of a team log has to name this restore. Bob opens
//! his account in April. He has read no log yet, so his computer asks the storage for the record that the operator has signed.
//!
//! What a restore has left of the lists of an account is read by `azlin_client::signed_in`.

use azlin_client::{Client, Found, NoNotice};
use azlin_regbase::Place;
use azlin_seams::RestoreEpoch;
use azul_storage::runtime::block_on;

use super::fault::{Fault, NotByInvitation};

/// The restore that the first entry of a new account has to name.
///
/// Only when the storage says that it was never set back, it is 0. When no server answers, that is no answer: with the 0 the entry would be
/// refused, and the person would hear a reason that has nothing to do with her.
///
/// # Errors
///
/// Nobody answers, or the operator has not signed what the server shows ([`Fault::NoRestore`]).
pub(super) fn newest(client: &Client) -> Result<RestoreEpoch, Fault> {
    match block_on(client.newest_restore())? {
        Ok(Found::Here(record)) => Ok(record.epoch()),
        Ok(Found::NotThere) => Ok(RestoreEpoch::ZERO),
        Err(NoNotice::NotDone(why)) => Err(why.into()),
        Err(NoNotice::Refused(why)) => Err(Fault::NoRestore(why)),
    }
}

/// Why the servers refuse somebody whose text names a place at which another entry stands. `behind` is that place.
///
/// A text from before a restore brings nobody in: the entry that has invited him can be lost, and whoever is in the account sees that. When
/// nobody says whether there was a restore, it is the usual reason: somebody has changed the account since.
pub(super) fn too_old(client: &Client, behind: &Place) -> NotByInvitation {
    match newest(client) {
        Ok(newest) if newest > behind.restores => NotByInvitation::BeforeTheRestore,
        Ok(_) | Err(_) => NotByInvitation::TooOld,
    }
}
