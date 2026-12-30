//! An entry of a member list, as a message carries it and as the rules read it.
//!
//! The message has the bytes that a device signed. Their first part says what they are for (the domain), so a signature under the entry of a
//! member list is never one under something else. `azlin_spaces` reads the rest and works the hash out itself, so nobody can send an entry
//! with the hash of another one.

use azlin_regbase::CosignedBy;
use azlin_spaces::{Cosig, SpaceEntry, SPACE_CHAIN_DOMAIN};
use azlin_wire::verbs::SpaceEntry as SentEntry;

/// Why the bytes of a message are no entry that this list can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotAnEntry {
    #[error("the bytes are no entry of a member list")]
    Text,
    /// The code on somebody's paper brings a new device into the team. In a space the new device signs, when it is there.
    #[error("a way back into the account signs nothing in a space")]
    SignedByAWayBack,
}

/// The entry in the words of the rules. Nobody has checked its signatures yet.
///
/// # Errors
///
/// See [`NotAnEntry`].
pub fn read(sent: &SentEntry) -> Result<SpaceEntry, NotAnEntry> {
    let text = sent
        .entry
        .as_bytes()
        .strip_prefix(SPACE_CHAIN_DOMAIN.as_str().as_bytes())
        .and_then(|rest| rest.strip_prefix(&[0]))
        .ok_or(NotAnEntry::Text)?;
    let cosigners = sent.cosigners.as_slice().iter();
    let cosigs = cosigners.map(|cosigner| match cosigner.by {
        CosignedBy::Device { device } => Ok(Cosig {
            device,
            sig: cosigner.signatures.as_bytes().to_vec(),
        }),
        CosignedBy::Recovery { .. } => Err(NotAnEntry::SignedByAWayBack),
    });
    SpaceEntry::read(
        text,
        sent.signatures.as_bytes().to_vec(),
        cosigs.collect::<Result<Vec<Cosig>, NotAnEntry>>()?,
        sent.passkeys.as_slice().to_vec(),
    )
    .map_err(|_| NotAnEntry::Text)
}

#[cfg(test)]
#[path = "sent_test.rs"]
mod tests;
