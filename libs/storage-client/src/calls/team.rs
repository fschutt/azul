//! The team log of an account: who belongs to it, with which devices.

use azlin_chain::{Signed, TeamHead};
use azlin_regbase::{AccountId, Exporter};
use azlin_seams::ChainSeq;
use azlin_wire::{
    claimed::Claimed,
    values::EntryCount,
    verbs::{
        Adding, DeviceRemove, EntryAdded, Reading, Rest, TeamChange, TeamLogAppend, TeamLogGet,
        TeamRow,
    },
};
use bytes::Bytes;

use super::{checked, most_of, row};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::NotDone,
    link::Sending,
    nodes::Whom,
    teller::Teller,
};

/// How many entries one question asks for. The storage would give 256, but each can be long, and a phone reads them into memory.
const ENTRIES: u64 = 64;

/// A part of the team log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TeamPart {
    /// The end of the log, as the metadata group has signed it. The signature is checked. Whether it lies behind what this device has
    /// accepted before is the question of `azlin_chain::HeadPin::offer_team`.
    pub head: TeamHead,
    /// The same with its signature. The entries have a signature each, and the time of an entry is only the word of this one server. The team that
    /// the metadata group has signed (`TeamHead::state`) says whether these times are right: `azlin_guest_proof::compare` takes the whole log and
    /// this. When they give two teams, this is the proof.
    pub signed: Signed<TeamHead>,
    /// The entries as the server gave them. `azlin_teamlog` checks each one, and that the last one is the end that `head` names.
    pub rows: Vec<TeamRow>,
    pub rest: Rest,
}

impl Client {
    /// Adds entries to the team log.
    ///
    /// The first entry of an account and that of somebody who was invited go over a connection of their own, on which this device is a
    /// stranger: whoever writes them has no credential yet.
    ///
    /// The same change can be sent again after a lost answer. Then the answer says [`Again::Already`](azlin_wire::ids::Again), and the
    /// entry stands there once.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused: `conflict` when another entry stands at this place.
    pub async fn add_to_team(
        &self,
        ask: TeamLogAppend,
        change: &TeamChange,
    ) -> Result<Claimed<EntryAdded>, NotDone> {
        let body = checked(change)?;
        self.until_stopped(Box::pin(async {
            match ask.adding {
                Adding::Member | Adding::Recovering => self.add(ask, body).await,
                Adding::Invited { .. } | Adding::First { .. } => {
                    let bytes = body.len() as u64;
                    let sending = Sending::new(ask, body).ok_or_else(unwritable)?;
                    let write = move |_: &Exporter| Ok(sending.clone());
                    let answer = self.ask_as_stranger(write, bytes, Whom::Leader).await;
                    Ok(answer.map_err(Unanswered::into_not_done)?.said)
                }
            }
        }))
        .await
    }

    /// Takes devices away from a person, with the signed entry `device_remove`. It counts as soon as the answer is here.
    ///
    /// # Errors
    ///
    /// As for [`Client::add_to_team`].
    pub async fn remove_devices(
        &self,
        change: &TeamChange,
    ) -> Result<Claimed<EntryAdded>, NotDone> {
        let body = checked(change)?;
        self.until_stopped(Box::pin(self.add(DeviceRemove {}, body)))
            .await
    }

    /// Reads the team log from the entry `from` on.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or the end of the log has no signature that counts here ([`NotDone::NoWord`]).
    pub async fn team_log(
        &self,
        account: AccountId,
        from: ChainSeq,
        reading: Reading,
    ) -> Result<TeamPart, NotDone> {
        self.team_log_by(account, from, reading, &mut Teller::default())
            .await
    }

    /// The same for a caller who finds out only now whether the answer is right, and who asks another server when it is not
    /// ([`Teller::doubt`]).
    ///
    /// # Errors
    ///
    /// As for [`Client::team_log`].
    pub async fn team_log_by(
        &self,
        account: AccountId,
        from: ChainSeq,
        reading: Reading,
        teller: &mut Teller,
    ) -> Result<TeamPart, NotDone> {
        self.until_stopped(Box::pin(async {
            loop {
                let asked = Box::pin(self.team_part(account, from, reading, teller)).await;
                match asked {
                    Err(why) if teller.asks_another(&why) => {}
                    done => return done,
                }
            }
        }))
        .await
    }

    async fn team_part(
        &self,
        account: AccountId,
        from: ChainSeq,
        reading: Reading,
        teller: &mut Teller,
    ) -> Result<TeamPart, NotDone> {
        let most = EntryCount::new(ENTRIES).ok_or_else(unwritable)?;
        let make = |_| {
            Ok(TeamLogGet {
                from,
                most,
                reading,
            })
        };
        let length = most_of::<TeamRow>(ENTRIES);
        let answer = self.ask(make, Bytes::new(), length, teller.whom()).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        teller.has_answered(answer.from);
        let said = answer.said.to_check();
        let rows = row::<TeamRow>(&answer.body, said.rows)?;
        let signed = self
            .says(account, said.head, move |head, by| {
                head.check(account, by).map(|_says| head.clone())
            })
            .await?;
        Ok(TeamPart {
            head: *signed.told(),
            signed,
            rows,
            rest: said.rest,
        })
    }
}
