//! The chain of a space: who may do what in it, and which keys count.

use azlin_chain::SpaceHead;
use azlin_regbase::AccountId;
use azlin_seams::{ChainSeq, SpaceId};
use azlin_wire::{
    claimed::Claimed,
    question::Ask,
    values::EntryCount,
    verbs::{
        EntryAdded, GrantRevoke, GrantSet, RequestCreate, RequestRevoke, Rest, RetentionSet,
        SpaceChainGet, SpaceChange, SpaceCreate, SpaceHistorySet, SpaceKeyRotate, SpaceRow,
    },
};
use bytes::Bytes;

use super::{checked, most_of, row};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::NotDone,
    teller::Teller,
};

/// How many entries one question asks for, see `team.rs`.
const ENTRIES: u64 = 128;

/// A question that adds an entry to the chain of a space. They all have a [`SpaceChange`] as their body.
pub trait AddsToSpace: Ask<Answer = EntryAdded> + Clone + Send + Sync + 'static {}

impl AddsToSpace for SpaceCreate {}
impl AddsToSpace for SpaceKeyRotate {}
impl AddsToSpace for SpaceHistorySet {}
impl AddsToSpace for GrantSet {}
impl AddsToSpace for GrantRevoke {}
impl AddsToSpace for RetentionSet {}
impl AddsToSpace for RequestCreate {}
impl AddsToSpace for RequestRevoke {}

/// A part of the chain of a space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpacePart {
    /// The end of the chain, as the metadata group has signed it. The signature is checked. Whether it lies behind what this device has
    /// accepted before is the question of `azlin_chain::HeadPin::offer_space`.
    pub head: SpaceHead,
    /// The entries as the server gave them. `azlin_spaces` checks each one, and that the last one is the end that `head` names.
    pub rows: Vec<SpaceRow>,
    pub rest: Rest,
}

impl Client {
    /// Adds an entry to the chain of a space: the first one, a right, a new key.
    ///
    /// The same change can be sent again after a lost answer, as for [`Client::add_to_team`].
    ///
    /// ```no_run
    /// # use azlin_client::{Client, NotDone};
    /// # use azlin_wire::verbs::{GrantSet, SpaceChange};
    /// # async fn example(client: &Client, space: azlin_seams::SpaceId, change: &SpaceChange) -> Result<(), NotDone> {
    /// client.change_space(GrantSet { space }, change).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused: `conflict` when another entry stands at this place, or when a new key goes by an
    /// end of a log that is not the last one any more.
    pub async fn change_space<Q: AddsToSpace>(
        &self,
        ask: Q,
        change: &SpaceChange,
    ) -> Result<Claimed<EntryAdded>, NotDone> {
        let body = checked(change)?;
        self.until_stopped(Box::pin(self.add(ask, body))).await
    }

    /// Reads the chain of a space from the entry `from` on. `account` is the one that the space belongs to: for a guest it is not his own.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or the end of the chain has no signature that counts here ([`NotDone::NoWord`]).
    pub async fn space_chain(
        &self,
        account: AccountId,
        space: SpaceId,
        from: ChainSeq,
    ) -> Result<SpacePart, NotDone> {
        self.space_chain_by(account, space, from, &mut Teller::default())
            .await
    }

    /// The same for a caller who finds out only now whether the answer is right, and who asks another server when it is not
    /// ([`Teller::doubt`]).
    ///
    /// # Errors
    ///
    /// As for [`Client::space_chain`].
    pub async fn space_chain_by(
        &self,
        account: AccountId,
        space: SpaceId,
        from: ChainSeq,
        teller: &mut Teller,
    ) -> Result<SpacePart, NotDone> {
        self.until_stopped(Box::pin(async {
            loop {
                let asked = Box::pin(self.space_part(account, space, from, teller)).await;
                match asked {
                    Err(why) if teller.asks_another(&why) => {}
                    done => return done,
                }
            }
        }))
        .await
    }

    async fn space_part(
        &self,
        account: AccountId,
        space: SpaceId,
        from: ChainSeq,
        teller: &mut Teller,
    ) -> Result<SpacePart, NotDone> {
        let most = EntryCount::new(ENTRIES).ok_or_else(unwritable)?;
        let make = |_| Ok(SpaceChainGet { space, from, most });
        let length = most_of::<SpaceRow>(ENTRIES);
        let answer = self.ask(make, Bytes::new(), length, teller.whom()).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        teller.has_answered(answer.from);
        let said = answer.said.to_check();
        let rows = row::<SpaceRow>(&answer.body, said.rows)?;
        let head = self
            .says(account, said.head, move |head, by| {
                head.check(account, space, by).map(|says| *says.says())
            })
            .await?;
        Ok(SpacePart {
            head,
            rows,
            rest: said.rest,
        })
    }
}
