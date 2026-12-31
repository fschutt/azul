//! The four documents that the metadata group signs for everybody: the head of a team log, the head of a space, the time, and the ends of
//! the logs of a space.
//!
//! An example. A new laptop asks which files a folder has, and the server says "none". With only the word of this server the laptop would
//! begin an empty folder, although the server may have hidden the files. So the answer has a [`SpaceHead`] that the key of the group signed,
//! and it is at most ten minutes old.
//!
//! What stands in the document comes from the caller, who has read it from the rows of now. The keeper looks whether its time is near the
//! clock of this server ([`super::clock`]) and gives the signature, which is put to the document here. One question for each kind, and none
//! for "some document": who may ask for the time cannot get the head of a team with it.

use azlin_chain::{Document, Signed, SignedEnds, SignedTime, SpaceHead, TeamHead};

use super::keys::Keys;
use super::words::{SignLogEnds, SignSpaceHead, SignTeamHead, SignTheTime, Signature};
use crate::s3d::meta::registry::issue::NotSigned;

impl Keys {
    /// The head of a team log, signed by the key that is active now.
    ///
    /// # Errors
    /// This server has no key, the account had too many heads in this hour, the head breaks a rule of its kind, or its time is not the one
    /// of now.
    pub async fn team_head(&self, says: TeamHead) -> Result<Signed<TeamHead>, NotSigned> {
        let key = self.active().await?;
        whole(says, self.signed(key, SignTeamHead { key, says }).await?)
    }

    /// The head of a space, signed by the key that is active now.
    ///
    /// # Errors
    /// As [`Keys::team_head`].
    pub async fn space_head(&self, says: SpaceHead) -> Result<Signed<SpaceHead>, NotSigned> {
        let key = self.active().await?;
        whole(says, self.signed(key, SignSpaceHead { key, says }).await?)
    }

    /// Where the logs of a space end, signed by the key that is active now.
    ///
    /// # Errors
    /// As [`Keys::team_head`].
    pub async fn log_ends(&self, says: SignedEnds) -> Result<Signed<SignedEnds>, NotSigned> {
        let key = self.active().await?;
        let asked = SignLogEnds {
            key,
            says: says.clone(),
        };
        whole(says, self.signed(key, asked).await?)
    }

    /// The time for everybody whose question is in the tree, signed by the key that is active now.
    ///
    /// # Errors
    /// This server has no key, or the time is that of another group.
    pub async fn signed_time(&self, says: SignedTime) -> Result<Signed<SignedTime>, NotSigned> {
        let key = self.active().await?;
        whole(says, self.signed(key, SignTheTime { key, says }).await?)
    }
}

/// The document with its signature.
fn whole<T: Document>(says: T, by: Signature) -> Result<Signed<T>, NotSigned> {
    let signed = Signed::new(says, by.signer, by.signatures);
    signed.map_err(|why| NotSigned::Fault(why.to_string()))
}

#[cfg(test)]
#[path = "papers_test.rs"]
mod tests;
