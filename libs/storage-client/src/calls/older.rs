//! The older heads of a space, and the way back to one of them.

use azlin_regbase::Exporter;
use azlin_seams::SpaceId;
use azlin_wire::{
    body::Body,
    claimed::Claimed,
    head::Header,
    ids::HeadNumber,
    limits::HEADS_MOST,
    values::HeadCount,
    verbs::{
        HeadList, Heads, KeptHeads, PastHead, RestoreAsOf, Restored, Restoring, SignedRestore,
    },
};
use bytes::Bytes;

use super::{odd, written};
use crate::{
    client::{unwritable, Client, Unanswered},
    fault::NotDone,
    link::Sending,
    nodes::Whom,
};

/// A page of the older heads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OlderHeads {
    /// Which ones the storage still has. A number between two others that is missing here was deleted.
    pub kept: KeptHeads,
    /// Each with its value, as a device wrote it. The entry that it names is signed; the time and the writer beside it are the word of the
    /// server.
    pub heads: Vec<PastHead>,
    /// Where the next page begins. `None`: this was the last one.
    pub next: Option<HeadNumber>,
}

impl Client {
    /// Reads the heads of a space from the number `from` on, for a list of its versions.
    ///
    /// Somebody who wants yesterday's files back does not set the space back. He reads the old head here, and his device writes a new one
    /// with those files.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or what it sent is no page of this list.
    pub async fn older_heads(
        &self,
        space: SpaceId,
        from: HeadNumber,
    ) -> Result<Claimed<OlderHeads>, NotDone> {
        let most = HeadCount::new(u64::from(HEADS_MOST)).ok_or_else(unwritable)?;
        let asked = HeadList { space, from, most };
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(asked.clone());
            let answer = self
                .ask(make, Bytes::new(), Heads::MOST, Whom::Anybody)
                .await
                .map_err(Unanswered::into_not_done)?;
            let said = answer.said.to_check();
            let (heads, next) = match said.kept {
                // Such an answer has no body.
                KeptHeads::Never => (Vec::new(), None),
                KeptHeads::From { .. } => {
                    let page = Heads::read(&answer.body).map_err(odd)?;
                    let next = said.next(&asked, &page).map_err(odd)?;
                    (page.heads.into_vec(), next)
                }
            };
            Ok(Claimed::of(OlderHeads {
                kept: said.kept,
                heads,
                next,
            }))
        }))
        .await
    }

    /// Brings the storage the signed record of a restore, for the program of its operator. Nobody signs in for that: the record counts by its
    /// signatures, and the devices of the space take the new head only with it.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused. A record that does not belong to the question goes to nobody.
    pub async fn restore_as_of(
        &self,
        ask: RestoreAsOf,
        record: &SignedRestore,
    ) -> Result<Claimed<Restored>, NotDone> {
        match ask.what {
            Restoring::SetBack { .. } => {
                ask.entry(record).map_err(|_| unwritable())?;
            }
            Restoring::SignAgain => {}
        }
        let body = written(record)?;
        let bytes = body.len() as u64;
        let sending = Sending::new(ask, body).ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        self.until_stopped(Box::pin(async {
            let answer = self.ask_as_stranger(write, bytes, Whom::Leader).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said;
            Ok(Claimed::of(said.to_check().outcome))
        }))
        .await
    }
}
