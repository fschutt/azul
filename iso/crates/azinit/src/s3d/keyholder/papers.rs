//! The four documents that the metadata group signs for everybody: the head of a team log, the head of a space, the time, and the ends of
//! the logs of a space.
//!
//! An example. A new laptop asks which files a folder has, and the server says "none". With only the word of this server the laptop would
//! begin an empty folder, although the server may have hidden the files. So the answer has a [`SpaceHead`] that the key of the group signed,
//! and it is at most ten minutes old.
//!
//! What stands in the document comes from the caller, who has read it from the rows of now. Its time has to be near the clock of this server
//! ([`super::clock`]). One function for each kind, and none for "some document": who may ask for the time cannot get the head of a team
//! with it.

use azlin_chain::{Signed, SignedEnds, SignedTime, SpaceHead, TeamHead};
use azlin_creds::{sign_ends, sign_space_head, sign_team_head, sign_time, DocumentError};
use azlin_keys::OsEntropy;
use azlin_regbase::LeaderTime;

use super::here::{For, Keys, Opened, GROUP};
use crate::s3d::meta::registry::issue::NotSigned;

impl Keys {
    /// The head of a team log, signed by the key that is active now.
    ///
    /// # Errors
    /// This server has no key, the account had too many heads in this hour, the head breaks a rule of its kind, or its time is not the one
    /// of now.
    pub async fn team_head(&self, says: TeamHead) -> Result<Signed<TeamHead>, NotSigned> {
        self.document(For::Head(says.account), says.signed, move |open| {
            sign_team_head(open.key.signer(), says, &mut OsEntropy)
        })
        .await
    }

    /// The head of a space, signed by the key that is active now.
    ///
    /// # Errors
    /// As [`Keys::team_head`].
    pub async fn space_head(&self, says: SpaceHead) -> Result<Signed<SpaceHead>, NotSigned> {
        self.document(For::Head(says.account), says.signed, move |open| {
            sign_space_head(open.key.signer(), says, &mut OsEntropy)
        })
        .await
    }

    /// Where the logs of a space end, signed by the key that is active now.
    ///
    /// # Errors
    /// As [`Keys::team_head`].
    pub async fn log_ends(&self, says: SignedEnds) -> Result<Signed<SignedEnds>, NotSigned> {
        self.document(For::Head(says.account), says.at, move |open| {
            sign_ends(open.key.signer(), says, &mut OsEntropy)
        })
        .await
    }

    /// The time for everybody whose question is in the tree, signed by the key that is active now.
    ///
    /// # Errors
    /// This server has no key, or the time is that of another group.
    pub async fn signed_time(&self, says: SignedTime) -> Result<Signed<SignedTime>, NotSigned> {
        if says.group != GROUP {
            return Err(NotSigned::Fault(format!(
                "the time of {:?}, and this server has the key of {GROUP:?}",
                says.group
            )));
        }
        self.document(For::Everybody, says.time, move |open| {
            sign_time(open.key.signer(), says, &mut OsEntropy)
        })
        .await
    }

    async fn document<T: Send + 'static>(
        &self,
        whom: For,
        at: LeaderTime,
        sign: impl FnOnce(&Opened) -> Result<T, DocumentError> + Send + 'static,
    ) -> Result<T, NotSigned> {
        let key = self.active().await?.id;
        self.sign(key, whom, at, |open| {
            sign(open).map_err(|why| why.to_string())
        })
        .await
    }
}

#[cfg(test)]
#[path = "papers_test.rs"]
mod tests;
