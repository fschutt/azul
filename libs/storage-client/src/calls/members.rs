//! Whether somebody belongs to an account now, with a proof.

use azlin_chain::{Signed, TeamHead};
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
    teller::Teller,
};

/// Rows of the tree over an account, and the signed root of that tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhoIsThere {
    /// The signature is checked, and `state` is the root of the tree. The account in it is the one that the answer is about, and it can be
    /// another one than the caller expects: two people can have the same number. It comes with its signature, because a guest shows the head
    /// to others, and a head that lies is kept.
    pub head: Signed<TeamHead>,
    /// The rows with their ways, and the entries that brought these people in. They say something only after
    /// `azlin_guest_proof::Account::take` has taken them.
    pub proof: Claimed<MemberProof>,
}

impl Client {
    /// Asks whether a device, a person, or a person in a group belongs to an account now.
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
        space: Setting<SpaceId>,
        who: WhoIs,
    ) -> Result<WhoIsThere, NotDone> {
        self.who_is_there_by(space, who, &mut Teller::default())
            .await
    }

    /// The same for a caller who finds out only now whether the answer is right, and who asks another server when it is not
    /// ([`Teller::doubt`]).
    ///
    /// # Errors
    ///
    /// As for [`Client::who_is_there`].
    pub async fn who_is_there_by(
        &self,
        space: Setting<SpaceId>,
        who: WhoIs,
        teller: &mut Teller,
    ) -> Result<WhoIsThere, NotDone> {
        self.until_stopped(Box::pin(async {
            loop {
                match Box::pin(self.asked_who(space, who, teller)).await {
                    Err(why) if teller.asks_another(&why) => {}
                    done => return done,
                }
            }
        }))
        .await
    }

    async fn asked_who(
        &self,
        space: Setting<SpaceId>,
        who: WhoIs,
        teller: &mut Teller,
    ) -> Result<WhoIsThere, NotDone> {
        let make = |_| Ok(MemberGet { space, who });
        let answer = self
            .ask(make, Bytes::new(), PROOF_MOST, teller.whom())
            .await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        teller.has_answered(answer.from);
        let proof = Claimed::<MemberProof>::read(&answer.body).map_err(odd)?;
        let head = answer.said.to_check().head;
        let account = head.told().account;
        let head = self
            .says(account, head, move |head, by| {
                head.check(account, by).map(|_says| head.clone())
            })
            .await?;
        Ok(WhoIsThere { head, proof })
    }
}
