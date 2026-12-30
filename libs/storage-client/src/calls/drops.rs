//! A sealed file for a file request, for example a mail that the server of the address puts into the space of its reader.

use azlin_known::Read;
use azlin_regbase::Exporter;
use azlin_seams::SpaceId;
use azlin_wire::{
    claimed::Claimed,
    ids::{Named, ObjectName},
    values::List,
    verbs::{DropReceipts, Dropped, PackReceipts, RequestUpload},
};
use bytes::Bytes;

use crate::{
    client::{unwritable, Client, Unanswered},
    disk::{Folder, Name},
    fault::NotDone,
    link::Sending,
    nodes::Whom,
    stored::{paper_of, Stored},
};

/// What became of a file that this program sent into a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Handed {
    /// Enough servers have signed that they hold it. `paper` is the proof for somebody else, who checks it with [`Stored::from_paper`].
    Stored {
        stored: Stored,
        paper: Vec<u8>,
    },
    /// It is there, and too few servers have signed for it yet. The sender keeps his copy and makes the same call again later.
    ///
    /// Somebody who has only the link of the request always hears this: the storage does not name its servers to him.
    TooFew,
    /// It came before, and a device of the space has taken it out since. This is the word of one server and no proof that it was stored, and the same call
    /// brings none later. Whoever still has the only copy sends it again under a new id.
    ///
    /// Example: a mail server sends a mail and the answer gets lost. Before it sends the mail again, the phone of its reader has filed it.
    TakenOut,
    /// Another file with this id is there.
    IdTaken,
    /// The request is over.
    Over,
    TooManyFiles,
    TooManyBytes,
    /// The request takes files from one sender only, and he has not signed this one.
    OtherSender,
    /// The first piece that this one names is not there.
    NoFirst,
}

impl Client {
    /// Puts a sealed file, or one piece of a long one, into a request. `space` is the one that the request belongs to.
    ///
    /// The sender draws the id of the file, and signs it together with the hash. So the same call can be made again after a lost answer,
    /// and the file is there once.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused.
    pub async fn upload_to_request(
        &self,
        space: SpaceId,
        ask: RequestUpload,
        sealed: Bytes,
    ) -> Result<Handed, NotDone> {
        let object = Named {
            name: ObjectName::Drop {
                request: ask.request,
                drop: ask.drop,
            },
            hash: ask.hash,
        };
        self.until_stopped(Box::pin(async {
            let make = |_| Ok(ask.clone());
            let answer = self.ask(make, sealed, 0, Whom::Leader).await;
            let answer = answer.map_err(Unanswered::into_not_done)?;
            match answer.said.to_ask_next().outcome {
                Dropped::Now { .. } | Dropped::Already { .. } => {
                    self.handed(space, object, answer.body).await
                }
                Dropped::IdTaken => Ok(Handed::IdTaken),
                Dropped::Over => Ok(Handed::Over),
                Dropped::TooManyFiles => Ok(Handed::TooManyFiles),
                Dropped::TooManyBytes => Ok(Handed::TooManyBytes),
                Dropped::OtherSender => Ok(Handed::OtherSender),
                Dropped::NoFirst => Ok(Handed::NoFirst),
                Dropped::TakenOut => Ok(Handed::TakenOut),
            }
        }))
        .await
    }

    /// The same for a visitor who sends a file back through a link. The storage does not hear who he is, also when this program is signed in.
    /// It names no servers to a stranger, so there is no proof that the file is stored, only its word.
    ///
    /// # Errors
    ///
    /// The storage could not be asked, or it refused.
    pub async fn upload_as_nobody(
        &self,
        ask: RequestUpload,
        sealed: Bytes,
    ) -> Result<Claimed<Dropped>, NotDone> {
        let bytes = sealed.len() as u64;
        let sending = Sending::new(ask, sealed).ok_or_else(unwritable)?;
        let write = move |_: &Exporter| Ok(sending.clone());
        self.until_stopped(Box::pin(async {
            let answer = self.ask_as_stranger(write, bytes, Whom::Leader).await;
            let said = answer.map_err(Unanswered::into_not_done)?.said;
            Ok(Claimed::of(said.to_ask_next().outcome))
        }))
        .await
    }

    /// Makes the proof out of the receipts, and reads it as the other side will. What does not pass here is not handed out.
    async fn handed(
        &self,
        space: SpaceId,
        object: Named,
        receipts: Vec<u8>,
    ) -> Result<Handed, NotDone> {
        let (anchors, seen) = self.chart.by_what();
        self.on_disk(move |folder: &Folder| {
            let paper = || {
                let receipts = Claimed::<DropReceipts>::read(&receipts).ok()?;
                let receipts = receipts.to_check().receipts.into_vec();
                let receipts = PackReceipts {
                    receipts: List::new(receipts)?,
                };
                let Read::Known(map) = folder.read(Name::Map) else {
                    return None;
                };
                paper_of(&map, &receipts)
            };
            let Some(paper) = paper() else {
                return Handed::TooFew;
            };
            match Stored::from_paper(&paper, &anchors, &seen, space, &object) {
                Ok((stored, _)) => Handed::Stored { stored, paper },
                Err(_) => Handed::TooFew,
            }
        })
        .await
    }
}
