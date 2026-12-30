//! Whether somebody belongs to an account now, with a proof.

use azlin_chain::TeamHead;
use azlin_regbase::AccountId;
use azlin_seams::SpaceId;
use azlin_wire::{
    claimed::Claimed,
    limits::PROOF_MOST,
    values::Setting,
    verbs::{MemberGet, MemberProof, WhoIs},
};
use bytes::Bytes;

use super::odd;
use crate::{
    client::{Client, Unanswered},
    fault::NotDone,
    nodes::Whom,
};

/// Rows of the tree over an account, and the signed root of that tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhoIsThere {
    /// The signature is checked, and `state` is the root of the tree.
    pub head: TeamHead,
    /// The rows with their ways. They say something only when each way ends at `head.state`, and `azlin_teamlog` computes that.
    pub proof: Claimed<MemberProof>,
}

impl Client {
    /// Asks whether a device, a person, or a person in a group belongs to `account` now.
    ///
    /// A guest names the space in which he meets that person. Example: Anna's app checks that the laptop which signed a file still
    /// belongs to Bob, who works in another company.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or the root has no signature that counts here ([`NotDone::NoWord`]). A server that cannot read
    /// the team log refuses, and never says "no".
    pub async fn who_is_there(
        &self,
        account: AccountId,
        space: Setting<SpaceId>,
        who: WhoIs,
    ) -> Result<WhoIsThere, NotDone> {
        let make = |_| Ok(MemberGet { space, who });
        self.until_stopped(Box::pin(async {
            let answer = self
                .ask(make, Bytes::new(), PROOF_MOST, Whom::Anybody)
                .await
                .map_err(Unanswered::into_not_done)?;
            let proof = Claimed::<MemberProof>::read(&answer.body).map_err(odd)?;
            let head = answer.said.to_check().head;
            let head = self
                .says(account, head, move |head, by| {
                    head.check(account, by).map(|says| *says.says())
                })
                .await?;
            Ok(WhoIsThere { head, proof })
        }))
        .await
    }
}
