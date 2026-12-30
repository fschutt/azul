//! A pack on its way to the storage.
//!
//! 1. The client writes down that it begins ([`crate::journal`]).
//! 2. It sends the bytes to one node (`pack_put`), hears an id for this upload, and writes that down.
//! 3. It commits the upload under the name of the pack (`pack_commit`), and writes that down too.
//!
//! An object never changes. So whatever gets lost on the way, a repeat makes no second object: either the
//! first commit counted and the storage says that it is there already, or it did not.
//!
//! With the answer to the commit come the receipts of the servers that hold the parts. Only when enough of
//! them have signed the pack is [`Stored`], and a program may give up its own copy.
//!
//! Only a [`SealedPack`] goes out. There is no call that takes plain bytes, so a program cannot
//! send a file as it is by mistake.

use std::sync::Arc;

use azlin_content::{pack::SealedPack, PackId, PackName};
use azlin_contract::native::Status;
use azlin_known::Read;
use azlin_regbase::Again;
use azlin_seams::SpaceId;
use azlin_wire::{
    claimed::Claimed,
    ids::{Named, RepositoryName},
    refuse::{Conflict, Lost as LostTo, Missing, Refusal},
    values::{ObjectLength, ReadBytes},
    verbs::{HowMuch, MayLose, ObjectGet, PackCancel, PackCommit, PackPut, PackReceipts, Pieces},
};
use bytes::Bytes;

use crate::{
    client::{unwritable, Client, Unanswered},
    disk::{Name, Trouble},
    fault::{Lost, NoLink, NotDone},
    journal::{Note, Sent, Stage, Under},
    nodes::Whom,
    stored::{judge, worse_of, Stored, TooFewReceipts},
};

/// How often one call sends the bytes of a pack anew, after a node has lost them before the commit.
const SENT_ANEW: usize = 3;

/// Hears about the steps of the uploads, for a bar on the screen or for a log.
///
/// It is called after the step stands in the journal and before the next one begins, on a thread
/// that may wait: the upload goes on when the call returns.
pub trait Uploads: Send + Sync {
    fn step(&self, space: SpaceId, pack: PackId, step: Step);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// It is written down, and nothing was sent yet.
    Begun,
    /// A node has the bytes. Nobody else sees them yet.
    Sent,
    /// The pack is there for every device.
    Committed,
}

/// A pack that is in the storage by the word of the server that took it.
///
/// Another device can read it now. It is not enough to delete the only other copy: that takes a
/// [`Stored`](crate::Stored), which more than one server signs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Committed {
    pub pack: PackId,
    /// Its name in the space and the hash of its bytes: what a head names of it ([`NewHead`]).
    ///
    /// [`NewHead`]: crate::NewHead
    pub object: Named,
    /// Whether this call has brought it, or an earlier one. Both mean that it is there.
    pub again: Again,
    /// Where its parts lie, as the server says and as the receipts say. The one that says less counts.
    pub pieces: Pieces,
    /// Whether enough servers have signed that they hold it. Without that the caller keeps his copy, and
    /// the same call later asks again. A pack that the storage had before comes without receipts too.
    pub stored: Result<Stored, TooFewReceipts>,
}

/// What became of an upload that [`Client::resume`] found in the journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resumed {
    /// The pack is in the storage.
    Committed(Committed),
    /// The storage does not have it. The bytes have to be sent again, with [`Client::store`].
    Missing(PackId),
    /// Nobody knows yet, for example because the node that has the bytes does not answer. The note
    /// stays for the next try.
    NotKnown(PackId, NotDone),
}

/// What belongs to one upload.
#[derive(Clone)]
struct Parcel {
    space: SpaceId,
    pack: PackId,
    under: Under,
    name: PackName,
    length: u64,
}

impl Parcel {
    fn object(&self) -> Named {
        Named {
            name: self.under.object(self.pack),
            hash: self.name,
        }
    }

    fn note(&self, stage: Stage) -> Note {
        Note {
            name: self.name,
            under: self.under.clone(),
            length: self.length,
            stage,
        }
    }
}

/// The pack is in the storage, as a server says.
struct There {
    again: Again,
    /// The upload that brought it. None: the storage had it before, or it has forgotten the upload.
    by: Option<Sent>,
    pieces: Pieces,
    stored: Result<Stored, TooFewReceipts>,
}

/// What came of a commit.
enum Commit {
    Done(There),
    /// The node does not know the upload any more: it was started anew, or it has waited too long.
    Gone,
}

/// Whether this pack may have been committed before the commit that comes now.
#[derive(Clone, Copy)]
enum Before {
    NoCommit,
    /// By an earlier try, or before a restart of the program: the note of an upload does not say
    /// whether its commit was sent.
    PerhapsACommit,
}

impl Client {
    /// Stores a pack. When this returns, the storage has taken it, and no device knows of it yet: that
    /// comes with a head that names it.
    ///
    /// A pack that was stored before is not sent again, so after any fault, and after a crash, the
    /// same call goes on where it was.
    ///
    /// # Errors
    ///
    /// It is not stored, or nobody knows. The same call later goes on in both cases.
    ///
    /// A refusal with `quota_exceeded` is about this one pack. The storage still takes entries and
    /// heads from a full account, and the caller goes on with those: a person who deletes files to
    /// make room does it with an entry and a head.
    pub async fn store(&self, space: SpaceId, pack: SealedPack) -> Result<Committed, NotDone> {
        self.store_under(space, Under::Pack, pack).await
    }

    /// Stores a pack under a name in the repository of the space: an entry of its log, or a
    /// checkpoint. All the rest is as for [`Client::store`]. When other bytes have this name already,
    /// they stay, and the answer is [`NotDone::Refused`] with a `conflict`.
    ///
    /// # Errors
    ///
    /// It is not stored, or nobody knows. The same call later goes on in both cases.
    pub async fn store_object(
        &self,
        space: SpaceId,
        name: RepositoryName,
        pack: SealedPack,
    ) -> Result<Committed, NotDone> {
        self.store_under(space, Under::Repository(name), pack).await
    }

    async fn store_under(
        &self,
        space: SpaceId,
        under: Under,
        pack: SealedPack,
    ) -> Result<Committed, NotDone> {
        let parcel = Parcel {
            space,
            pack: pack.id(),
            under,
            name: pack.name(),
            length: u64::from(pack.len().get()),
        };
        let bytes = Bytes::from(pack.into_bytes());
        let storing = self.storing(&parcel, bytes);
        self.until_stopped(Box::pin(storing)).await
    }

    /// Goes on with every upload of a space that is written down here, without the bytes: after a
    /// start of the program, for example. What is stored on a node is committed, and for the rest
    /// the storage is asked whether it has it.
    ///
    /// # Errors
    ///
    /// The folder cannot be read, or the client was stopped. What happened to a single pack stands
    /// in its [`Resumed`].
    pub async fn resume(&self, space: SpaceId) -> Result<Vec<Resumed>, NotDone> {
        self.until_stopped(Box::pin(async {
            let mut all = Vec::new();
            for pack in self.on_disk(move |folder| folder.uploads(space)).await?? {
                let _turn = self.packs.take((space, pack)).await;
                match self.resuming(space, pack).await {
                    Ok(resumed) => all.extend(resumed),
                    Err(why @ (NotDone::Stopped | NotDone::Disk(_))) => return Err(why),
                    Err(why) => all.push(Resumed::NotKnown(pack, why)),
                }
            }
            Ok(all)
        }))
        .await
    }

    /// A head names these packs now, so their notes can go.
    ///
    /// # Errors
    ///
    /// The folder cannot be written, or the client was stopped.
    pub async fn settle(&self, space: SpaceId, packs: &[PackId]) -> Result<(), NotDone> {
        let packs = packs.to_vec();
        self.until_stopped(Box::pin(async {
            for pack in packs {
                let _turn = self.packs.take((space, pack)).await;
                self.forget(space, pack).await?;
            }
            Ok(())
        }))
        .await
    }

    /// Gives up an upload. What a node has of it is thrown away. A pack that is already in the
    /// storage stays there.
    ///
    /// # Errors
    ///
    /// The node could not be asked. The note stays then, and so does the upload, until the node
    /// itself throws it away.
    pub async fn cancel(&self, space: SpaceId, pack: PackId) -> Result<(), NotDone> {
        self.until_stopped(Box::pin(async {
            let _turn = self.packs.take((space, pack)).await;
            if let Read::Known(Note {
                stage: Stage::Sent(Sent { node, upload }),
                ..
            }) = self.note_of(space, pack).await?
            {
                let make = |_| Ok(PackCancel { upload });
                let answer = self.ask(make, Bytes::new(), 0, Whom::Only(node)).await;
                match answer {
                    Ok(_) => {}
                    Err(Unanswered::Refused { why, .. }) if is_status(&why, Status::NotFound) => {}
                    // The node was taken out of the storage, and the bytes went with it.
                    Err(Unanswered::Over(NotDone::NoNode(NoLink::NoneKnown))) => {}
                    Err(why) => return Err(why.into_not_done()),
                }
            }
            self.forget(space, pack).await
        }))
        .await
    }

    async fn storing(&self, parcel: &Parcel, bytes: Bytes) -> Result<Committed, NotDone> {
        let Parcel { space, pack, .. } = *parcel;
        // Two parts of a program may have cut the same content into the same pack.
        let _turn = self.packs.take((space, pack)).await;
        // It is closed never, so the only way to an error is a client that is gone.
        let _slot = self.slots.acquire().await.map_err(|_| NotDone::Stopped)?;
        let mut known = match self.note_of(space, pack).await? {
            Read::NotThere => None,
            Read::Known(note) if note.under == parcel.under => Some(note.stage),
            // It is about another name for the same bytes, or it cannot be read. The storage knows.
            Read::Known(_) | Read::NotKnown(_) => Some(Stage::Begun),
        };
        let mut before = match known {
            Some(Stage::Sent(_) | Stage::Committed(_)) => Before::PerhapsACommit,
            Some(Stage::Begun | Stage::There) | None => Before::NoCommit,
        };
        for _ in 0..SENT_ANEW {
            let there = match known.take() {
                None => None,
                // Also one that was committed before: there may have been too few receipts, and nobody may
                // have named it for so long that another device has cleared it away.
                Some(Stage::Sent(sent) | Stage::Committed(sent)) => {
                    let there = self.commit_or_find(parcel, sent, before).await?;
                    before = Before::PerhapsACommit;
                    there
                }
                Some(Stage::Begun | Stage::There) => self.find(parcel).await?,
            };
            if let Some(there) = there {
                return self.committed(parcel, there).await;
            }
            self.write(parcel, Stage::Begun).await?;
            let stage = Stage::Sent(self.put(parcel, bytes.clone()).await?);
            self.write(parcel, stage).await?;
            known = Some(stage);
        }
        // The last bytes that were sent have not been committed yet.
        match known {
            Some(Stage::Sent(sent) | Stage::Committed(sent)) => {
                match self.commit_or_find(parcel, sent, before).await? {
                    Some(there) => self.committed(parcel, there).await,
                    None => Err(NotDone::Unknown(Lost::Ended)),
                }
            }
            Some(Stage::Begun | Stage::There) | None => Err(NotDone::Unknown(Lost::Ended)),
        }
    }

    async fn resuming(&self, space: SpaceId, pack: PackId) -> Result<Option<Resumed>, NotDone> {
        let note = match self.note_of(space, pack).await? {
            Read::Known(note) => note,
            // Settled meanwhile.
            Read::NotThere => return Ok(None),
            // The name of the pack stood in it. Without it nothing can be compared, but the bytes
            // of the caller have it: he sends them again, and `store` finds out.
            Read::NotKnown(_) => return Ok(Some(Resumed::Missing(pack))),
        };
        let parcel = Parcel {
            space,
            pack,
            under: note.under,
            name: note.name,
            length: note.length,
        };
        let there = match note.stage {
            Stage::Sent(sent) | Stage::Committed(sent) => {
                let before = Before::PerhapsACommit;
                self.commit_or_find(&parcel, sent, before).await?
            }
            Stage::Begun | Stage::There => self.find(&parcel).await?,
        };
        Ok(Some(match there {
            Some(there) => Resumed::Committed(self.committed(&parcel, there).await?),
            None => Resumed::Missing(pack),
        }))
    }

    /// Sends the bytes to a node.
    async fn put(&self, parcel: &Parcel, bytes: Bytes) -> Result<Sent, NotDone> {
        let length = ObjectLength::new(parcel.length).ok_or_else(unwritable)?;
        let make = |map: Option<_>| {
            Ok(PackPut {
                space: parcel.space,
                pack: parcel.pack,
                length,
                hash: parcel.name,
                map: map.ok_or(NotDone::NoMapYet)?,
                class: parcel.under.object(parcel.pack).class(),
            })
        };
        let answer = self.ask(make, bytes, 0, Whom::Anybody).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        Ok(Sent {
            node: answer.from,
            upload: answer.said.to_ask_next().upload,
        })
    }

    /// Commits an upload, and asks the storage when that brings no clear answer. `None`: the pack
    /// is not there and the bytes have to be sent again.
    async fn commit_or_find(
        &self,
        parcel: &Parcel,
        sent: Sent,
        before: Before,
    ) -> Result<Option<There>, NotDone> {
        let of_commit = match self.commit(parcel, sent).await {
            Ok(Commit::Done(there)) => return Ok(Some(there)),
            // The upload can be gone because it was committed.
            Ok(Commit::Gone) => NotDone::Unknown(Lost::Earlier),
            Err(why) if why.is_final() => return Err(why),
            Err(why @ (NotDone::Unknown(_) | NotDone::NoNode(_))) => why,
            // No answer: to the question for a newer map, which this commit needed first.
            Err(
                why @ (NotDone::Later { .. }
                | NotDone::NoAnswer(_)
                | NotDone::NoMapYet
                | NotDone::Map(_)),
            ) => match before {
                Before::NoCommit => return Err(why),
                Before::PerhapsACommit => why,
            },
            Err(
                why @ (NotDone::Refused(_)
                | NotDone::NoRightAnyMore
                | NotDone::NoWord(_)
                | NotDone::Stopped
                | NotDone::Disk(_)),
            ) => return Err(why),
        };
        match self.find(parcel).await {
            Ok(Some(there)) => Ok(Some(there)),
            Ok(None) => match of_commit {
                // It can take long until this node is back, or it was taken out of the storage. Another
                // one takes the bytes now.
                NotDone::Unknown(_) | NotDone::NoNode(_) => Ok(None),
                // The node still has the bytes and only cannot commit them now.
                why => Err(why),
            },
            Err(of_find) => Err(could_not_look(of_commit, before, of_find)),
        }
    }

    async fn commit(&self, parcel: &Parcel, sent: Sent) -> Result<Commit, NotDone> {
        let make = |_| {
            Ok(PackCommit {
                space: parcel.space,
                upload: sent.upload,
                name: parcel.under.object(parcel.pack),
            })
        };
        let whom = Whom::Only(sent.node);
        match self.ask(make, Bytes::new(), 0, whom).await {
            Ok(answer) => {
                let (again, said) = {
                    let said = answer.said.to_show();
                    (said.again, said.pieces)
                };
                let judged = self.weighed(parcel, answer.body).await?;
                let (pieces, stored) = match judged {
                    Ok((stored, may_lose)) => (worse_of(said, may_lose), Ok(stored)),
                    Err(why) => (worse_of(said, MayLose::NoServer), Err(why)),
                };
                Ok(Commit::Done(There {
                    again,
                    by: Some(sent),
                    pieces,
                    stored,
                }))
            }
            Err(Unanswered::Refused { why, .. }) if is_status(&why, Status::NotFound) => {
                Ok(Commit::Gone)
            }
            Err(why) => Err(why.into_not_done()),
        }
    }

    /// Whether the receipts beside a commit are enough. A list that cannot be read is no receipt: the pack
    /// has its name all the same, and the copy here stays.
    async fn weighed(
        &self,
        parcel: &Parcel,
        body: Vec<u8>,
    ) -> Result<Result<(Stored, MayLose), TooFewReceipts>, NotDone> {
        let (holders, space, object) = (self.chart.holders(), parcel.space, parcel.object());
        let judging = self.tasks.blocking(move || {
            let holders = holders.ok_or(TooFewReceipts)?;
            let receipts = Claimed::<PackReceipts>::read(&body).map_err(|_| TooFewReceipts)?;
            let receipts = receipts.to_check().receipts;
            judge(&holders, space, &object, receipts.as_slice())
        });
        judging.await.map_err(|_| NotDone::Stopped)
    }

    /// Asks the storage whether it has these bytes under this name.
    async fn find(&self, parcel: &Parcel) -> Result<Option<There>, NotDone> {
        let make = |_| {
            Ok(ObjectGet {
                space: parcel.space,
                object: parcel.under.object(parcel.pack).into(),
                // From its end on there is nothing left, so no byte of it comes.
                from: ReadBytes::new(parcel.length).ok_or_else(unwritable)?,
                much: HowMuch::ToTheEnd,
            })
        };
        // The leading node: another one may not have heard yet of a commit that has just counted.
        match self.ask(make, Bytes::new(), 0, Whom::Leader).await {
            // Nobody signs that it holds the pack for this question, so this says the least that can be true.
            Ok(answer) if answer.said.to_ask_next().hash == parcel.name => Ok(Some(There {
                again: Again::Already,
                by: None,
                pieces: Pieces::NotHome {
                    may_lose: MayLose::NoServer,
                },
                stored: Err(TooFewReceipts),
            })),
            Ok(answer) => Err(match parcel.under {
                // The id is the beginning of the hash, so other bytes under it are no accident.
                Under::Pack => NotDone::Unknown(Lost::Odd),
                Under::Repository(_) => {
                    let hash = answer.said.to_show().hash;
                    let with = LostTo::OtherBytes { hash };
                    NotDone::Refused(Claimed::of(Conflict { with }.into()))
                }
            }),
            // "There is no such space" is another answer, and one for a person.
            Err(Unanswered::Refused { why, .. }) if is_no_object(&why) => Ok(None),
            Err(why) => Err(why.into_not_done()),
        }
    }

    async fn committed(&self, parcel: &Parcel, there: There) -> Result<Committed, NotDone> {
        let There {
            again,
            by,
            pieces,
            stored,
        } = there;
        self.write(parcel, by.map_or(Stage::There, Stage::Committed))
            .await?;
        Ok(Committed {
            pack: parcel.pack,
            object: parcel.object(),
            again,
            pieces,
            stored,
        })
    }

    async fn note_of(&self, space: SpaceId, pack: PackId) -> Result<Read<Note>, NotDone> {
        let read = self
            .on_disk(move |folder| folder.read(Name::Upload(space, pack)))
            .await?;
        Ok(read.and_then(|bytes| Note::from_bytes(&bytes)))
    }

    /// Writes a step down, and tells the program of it.
    async fn write(&self, parcel: &Parcel, stage: Stage) -> Result<(), NotDone> {
        let bytes = parcel
            .note(stage)
            .to_bytes()
            .map_err(Trouble::NotReadable)?;
        let watcher = self.watcher.as_ref().map(Arc::clone);
        let step = match stage {
            Stage::Begun => Step::Begun,
            Stage::Sent(_) => Step::Sent,
            Stage::Committed(_) | Stage::There => Step::Committed,
        };
        let Parcel { space, pack, .. } = *parcel;
        let written = self.on_disk(move |folder| {
            folder.write(Name::Upload(space, pack), &bytes)?;
            if let Some(watcher) = watcher {
                watcher.step(space, pack, step);
            }
            Ok::<_, Trouble>(())
        });
        Ok(written.await??)
    }

    pub(crate) async fn forget(&self, space: SpaceId, pack: PackId) -> Result<(), NotDone> {
        Ok(self
            .on_disk(move |folder| folder.remove(Name::Upload(space, pack)))
            .await??)
    }
}

fn is_status(why: &Claimed<Refusal>, status: Status) -> bool {
    why.to_ask_next().status() == status
}

fn is_no_object(why: &Claimed<Refusal>) -> bool {
    matches!(why.to_ask_next(), Refusal::NotFound(why) if why.what == Missing::Object)
}

/// What the caller hears when the commit brought no clear answer and the look for the pack failed too.
///
/// A look only reads. That it was refused or found no server says that the look has done nothing, and
/// says nothing of the commit. An example: the commit counts, its answer gets lost, and then too few
/// servers are there for the look.
fn could_not_look(of_commit: NotDone, before: Before, of_find: NotDone) -> NotDone {
    let is_true_anyhow = match &of_find {
        // The first three are about this device and its right in the space, and not about the commit.
        // With the last two the look has seen other bytes in the place of the pack.
        NotDone::Stopped | NotDone::Disk(_) | NotDone::NoRightAnyMore | NotDone::Unknown(_) => true,
        NotDone::Refused(why) => is_status(why, Status::Conflict),
        NotDone::NoNode(_)
        | NotDone::NoAnswer(_)
        | NotDone::Later { .. }
        | NotDone::NoMapYet
        | NotDone::NoWord(_)
        | NotDone::Map(_) => false,
    };
    if is_true_anyhow {
        return of_find;
    }
    match (of_commit, before) {
        (NotDone::Unknown(lost), _) => NotDone::Unknown(lost),
        // This commit never counted, and the note says "perhaps" at every call. Without this line a
        // person would never hear that he has to sign in again, as long as the node is away.
        (_, Before::PerhapsACommit) if of_find.is_final() => of_find,
        (_, Before::PerhapsACommit) => NotDone::Unknown(Lost::Earlier),
        (of_commit, Before::NoCommit) => match of_find {
            // With one node both fail for one reason, and the first one says more.
            NotDone::NoNode(_) | NotDone::NoAnswer(_) => of_commit,
            of_find => of_find,
        },
    }
}
