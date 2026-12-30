//! The four documents of azlin-chain that a metadata group signs with its credential key: the head of a team
//! log, the head of a space, the time, and the ends of the logs of a space (planning/architecture.md section
//! 5.9 and section 2.4).
//!
//! azlin-chain says what stands in them and checks them. Here they get their signatures. There is one function
//! for each of the four and none for "some document": a program that may sign the time cannot ask the same
//! function for the head of a team.
//!
//! ```compile_fail,E0308
//! // a head of a space is no head of a team
//! fn sign(key: &dyn azlin_creds::Signer, says: azlin_chain::SpaceHead, ent: &mut dyn azlin_keys::Entropy) {
//!     let _ = azlin_creds::sign_team_head(key, says, ent);
//! }
//! ```

use azlin_chain::{Document, NoDocument, Signed, SignedEnds, SignedTime, SpaceHead, TeamHead};
use azlin_keys::Entropy;

use crate::order::{SignFor, SignOrder};
use crate::signer::{sign_checked, SignError, SignFailure, Signer};

/// Why a document of a metadata group was not signed.
///
/// Caller: [`sign_team_head`], [`sign_space_head`], [`sign_time`], [`sign_ends`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum DocumentError {
    /// It breaks a rule of its kind, for example a head with a hash of zeros. The key was not asked.
    #[error("the document breaks a rule: {0}")]
    Document(#[from] NoDocument),
    /// The holder of the key refused or could not sign.
    #[error("the key's holder could not sign: {0}")]
    Sign(SignError),
    /// The signature that the holder gave does not verify under its own public key.
    #[error("the holder's signature does not verify under its own public key")]
    SignerFault,
}

/// The document with both signatures of `signer`, checked against the public key of `signer`.
fn sign<D: Document>(
    signer: &dyn Signer,
    what: SignFor,
    says: D,
    ent: &mut dyn Entropy,
) -> Result<Signed<D>, DocumentError> {
    let order = SignOrder::of_document(what, &says)?;
    let signatures = sign_checked(signer, &order, ent).map_err(|failure| match failure {
        SignFailure::Sign(why) => DocumentError::Sign(why),
        SignFailure::Fault => DocumentError::SignerFault,
    })?;
    let signer = signer.public().id();
    Ok(Signed::new(says, signer, signatures.as_bytes().to_vec())?)
}

/// The head of a team log, signed.
///
/// # Errors
///
/// [`DocumentError`].
///
/// Caller: the storage server that answers `team_log_get` and `member_get`, with the credential key of its
/// metadata group.
pub fn sign_team_head(
    signer: &dyn Signer,
    says: TeamHead,
    ent: &mut dyn Entropy,
) -> Result<Signed<TeamHead>, DocumentError> {
    let what = SignFor::TeamHead {
        account: says.account,
        place: says.place,
    };
    sign(signer, what, says, ent)
}

/// The head of a space, signed.
///
/// # Errors
///
/// [`DocumentError`].
///
/// Caller: the storage server that answers `space_chain_get` and `head_get`.
pub fn sign_space_head(
    signer: &dyn Signer,
    says: SpaceHead,
    ent: &mut dyn Entropy,
) -> Result<Signed<SpaceHead>, DocumentError> {
    let what = SignFor::SpaceHead {
        account: says.account,
        space: says.space,
        place: says.place,
    };
    sign(signer, what, says, ent)
}

/// The time, signed for everybody who asked at that moment.
///
/// # Errors
///
/// [`DocumentError`].
///
/// Caller: the storage server that answers `time`.
pub fn sign_time(
    signer: &dyn Signer,
    says: SignedTime,
    ent: &mut dyn Entropy,
) -> Result<Signed<SignedTime>, DocumentError> {
    let what = SignFor::Time {
        group: says.group,
        time: says.time,
    };
    sign(signer, what, says, ent)
}

/// The ends of the logs of a space, signed.
///
/// # Errors
///
/// [`DocumentError`].
///
/// Caller: the storage server that is asked where the logs end, before somebody makes a new key for a space.
pub fn sign_ends(
    signer: &dyn Signer,
    says: SignedEnds,
    ent: &mut dyn Entropy,
) -> Result<Signed<SignedEnds>, DocumentError> {
    let what = SignFor::LogEnds {
        account: says.account,
        space: says.space,
        at: says.at,
    };
    sign(signer, what, says, ent)
}
