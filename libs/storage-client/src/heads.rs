//! The head of a space, over the wire: look at it, and put a new one in its place.
//!
//! What a node shows goes the same way every time:
//!
//! 1. The number and the count of restores are measured against the note of what this device has
//!    accepted before ([`crate::memory`]).
//! 2. The entry that the head names is fetched and checked: hash, space, author ([`crate::entry`]).
//! 3. The entries before it are fetched and checked, back to the one that this device has accepted.
//! 4. The note is written to the disk.
//! 5. The caller hears a step ([`crate::head`]).
//!
//! Whatever is refused on the way leaves every byte of the note as it was.

use azlin_chain::VerifiedRestore;
use azlin_known::Read;
use azlin_seams::{Epoch, RestoreEpoch, SpaceId};
use azlin_sync_node::{HeadValue, Version};
use azlin_wire::{
    ids::HeadNumber,
    refuse::{Conflict, Lost as LostTo, Refusal as Refused},
    verbs::{Expected, HeadCas, HeadGet, HeadNow, Newest, Seen},
};
use azul_crypto::rng::OsRng;
use bytes::Bytes;

use crate::{
    client::{Client, Unanswered},
    disk::{Name, Trouble},
    entry::{Checked, EntryRef},
    fault::{Lost, NotDone},
    head::{
        agree, back, entry, step, At, Base, Halt, HeadStep, History, Moved, NotReady, Ours,
        Refusal, Theirs, Unsure,
    },
    memory::{Memory, Shown},
    nodes::Whom,
    repeat::{Attempts, Next},
};

/// A head that was accepted and written down.
struct Accepted {
    base: Base,
    /// Its entry and those before it, newest first. Empty for a space without a head.
    way: Vec<Checked>,
    /// A restore that is not made good yet.
    open: Option<RestoreEpoch>,
}

/// What came of one `head_cas`.
enum Sent {
    /// It is the head now.
    Yes(Base),
    /// Another head is there.
    Other(Result<Accepted, Halt>),
    /// The entry is sealed with a key that does not count any more. This one does.
    OldKey(Epoch),
    Lost(Lost),
}

/// What a caller gives for a look.
struct Beside<'a, H> {
    space: SpaceId,
    restore: Option<&'a VerifiedRestore>,
    history: &'a H,
}

impl<H> Clone for Beside<'_, H> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<H> Copy for Beside<'_, H> {}

impl Client {
    /// Begins with a space on this device: a person has added it, or this device has made it. From
    /// then on the device remembers the newest head that it has accepted there. For a space that is
    /// known already nothing changes.
    ///
    /// It is not a call for each start of the program. A device whose folder was lost would forget
    /// what it has seen, and would take an old state of the storage for the newest. Without this
    /// call [`Client::look`] says [`Unsure::NeverJoined`], and a person decides.
    ///
    /// `restore` is the newest restore that the storage has announced with its signature, if there
    /// is one.
    ///
    /// # Errors
    ///
    /// The folder cannot be read or written, or the client was stopped.
    pub async fn join(
        &self,
        space: SpaceId,
        restore: Option<&VerifiedRestore>,
    ) -> Result<(), NotDone> {
        self.until_stopped(async {
            let _turn = self.heads.take(space).await;
            match self.memory(space).await? {
                Read::Known(_) => Ok(()),
                Read::NotThere => self.remember(space, Memory::fresh(restore, space)).await,
                Read::NotKnown(why) => Err(NotDone::Disk(Trouble::NotReadable(why))),
            }
        })
        .await
    }

    /// Looks at the head of a space, and says what it means for this device.
    ///
    /// `restore` is the newest restore that the storage has announced with its signature, if there
    /// is one: the only reason for which a head may go back.
    ///
    /// # Errors
    ///
    /// The storage could not be asked. That a head is not to be believed is no error, it is
    /// [`HeadStep::Refused`].
    pub async fn look<H: History>(
        &self,
        space: SpaceId,
        restore: Option<&VerifiedRestore>,
        history: &H,
    ) -> Result<HeadStep, NotDone> {
        let beside = Beside {
            space,
            restore,
            history,
        };
        self.until_stopped(async {
            let _turn = self.heads.take(space).await;
            let ours = match history.ours().await {
                Read::Known(ours) => Some(ours),
                Read::NotThere => None,
                Read::NotKnown(why) => return Ok(HeadStep::NotKnown(Unsure::Ours(why))),
            };
            let stands = ours.and_then(|ours| ours.on()).map(|on| on.number);
            let looked = self.look_at(beside, stands, Whom::Anybody).await?;
            self.step(space, ours, looked).await
        })
        .await
    }

    /// Puts a new head in the place of `base`: the one that names `new`, the entry that this device
    /// has made for its work. The entry is stored before ([`Client::store_object`]), and
    /// [`History::ours`] names the work already.
    ///
    /// When the answer gets lost, the client looks at the head before it sends anything again, so
    /// one call makes one head at most.
    ///
    /// # Errors
    ///
    /// The storage could not be asked. After [`NotDone::Unknown`] the head may have been moved: the
    /// next [`Client::look`] says [`HeadStep::Same`] then. After [`NotDone::NoRightAnyMore`] nothing
    /// is to be tried again, and the work stays on this device as it is.
    pub async fn move_head<H: History>(
        &self,
        base: &Base,
        new: &EntryRef,
        restore: Option<&VerifiedRestore>,
        history: &H,
    ) -> Result<Moved, NotDone> {
        let beside = Beside {
            space: base.space,
            restore,
            history,
        };
        self.until_stopped(self.moving(beside, base, new)).await
    }

    /// The caller has made good a restore: whatever only this device had is offered to the storage
    /// again. `epoch` is the one of the [`HeadStep::Restored`] that he heard. When the storage was
    /// restored once more meanwhile, that one stays open.
    ///
    /// # Errors
    ///
    /// The folder cannot be read or written, or the client was stopped.
    pub async fn healed(&self, space: SpaceId, epoch: RestoreEpoch) -> Result<(), NotDone> {
        self.until_stopped(async {
            let _turn = self.heads.take(space).await;
            self.heal(space, epoch).await
        })
        .await
    }

    async fn heal(&self, space: SpaceId, epoch: RestoreEpoch) -> Result<(), NotDone> {
        match self.memory(space).await? {
            Read::Known(memory) if memory.open() == Some(epoch) => {
                self.remember(space, memory.healed(epoch)).await
            }
            Read::Known(_) | Read::NotThere => Ok(()),
            Read::NotKnown(why) => Err(NotDone::Disk(Trouble::NotReadable(why))),
        }
    }

    async fn memory(&self, space: SpaceId) -> Result<Read<Memory>, NotDone> {
        let read = self
            .on_disk(move |folder| folder.read(Name::Seen(space)))
            .await?;
        Ok(read.and_then(|bytes| Memory::from_bytes(&bytes)))
    }

    async fn remember(&self, space: SpaceId, memory: Memory) -> Result<(), NotDone> {
        let bytes = memory.to_bytes().map_err(Trouble::NotReadable)?;
        self.on_disk(move |folder| folder.write(Name::Seen(space), &bytes))
            .await??;
        Ok(())
    }

    /// The note of a space, or the word for the caller when there is none.
    async fn known(&self, space: SpaceId) -> Result<Result<Memory, Halt>, NotDone> {
        Ok(match self.memory(space).await? {
            Read::Known(memory) => Ok(memory),
            Read::NotThere => Err(Halt::Unsure(Unsure::NeverJoined)),
            Read::NotKnown(why) => Err(Halt::Unsure(Unsure::Memory(why))),
        })
    }

    /// Asks for the head and accepts it or not. The caller has the turn of the space. `stands` is
    /// the number of the entry on which this device stands: the way back goes at least as far.
    async fn look_at<H: History>(
        &self,
        beside: Beside<'_, H>,
        stands: Option<Version>,
        first: Whom,
    ) -> Result<Result<Accepted, Halt>, NotDone> {
        let memory = match self.known(beside.space).await? {
            Ok(memory) => memory,
            Err(halt) => return Ok(Err(halt)),
        };
        let (shown, seen) = self.head_get(beside.space, &memory, first).await?;
        let looked = self.accept(beside, &memory, shown, stands).await?;
        match (&looked, seen) {
            // Another server than the leading one may be late. That is no reason to alarm a person,
            // so the one that cannot be late is asked before.
            (Err(Halt::Refused(Refusal::Head(_))), Seen::MaybeOld) => {
                let (shown, _) = self.head_get(beside.space, &memory, Whom::Leader).await?;
                self.accept(beside, &memory, shown, stands).await
            }
            _ => Ok(looked),
        }
    }

    /// Goes the five steps of this file, and writes nothing down before all of them are good.
    async fn accept<H: History>(
        &self,
        beside: Beside<'_, H>,
        memory: &Memory,
        shown: Shown,
        stands: Option<Version>,
    ) -> Result<Result<Accepted, Halt>, NotDone> {
        let Beside {
            space,
            restore,
            history,
        } = beside;
        let after = match memory.weigh(&shown, restore, space) {
            Ok(after) => after,
            Err(why) => return Ok(Err(Halt::Refused(why.into()))),
        };
        let (head, way) = match shown {
            Shown::Nothing => (None, Vec::new()),
            Shown::Head { at, restores } => {
                // After a restore the storage does not have to know what this device had accepted:
                // that is what a restore is.
                let accepted = memory.newest().filter(|_| after.epoch() == memory.epoch());
                let stands = stands.filter(|_| after.open().is_none());
                let until = [accepted.map(|head| head.entry.number), stands];
                let way = way(
                    history,
                    space,
                    &at,
                    restores,
                    until.into_iter().flatten().min(),
                );
                let way = match way.await {
                    Ok(way) => way,
                    Err(halt) => return Ok(Err(halt)),
                };
                if let Some(accepted) = accepted {
                    if !way.iter().any(|entry| *entry.entry() == accepted.entry) {
                        return Ok(Err(Halt::Refused(Refusal::OtherHistory)));
                    }
                }
                (Some(at), way)
            }
        };
        if after != *memory {
            self.remember(space, after).await?;
        }
        Ok(Ok(Accepted {
            base: Base {
                space,
                head,
                restores: after.epoch(),
            },
            way,
            open: after.open(),
        }))
    }

    async fn head_get(
        &self,
        space: SpaceId,
        memory: &Memory,
        whom: Whom,
    ) -> Result<(Shown, Seen), NotDone> {
        // A server that has not come as far says so, and the question goes to the leading one.
        let newest = match memory
            .newest()
            .and_then(|head| HeadNumber::new(head.number.get()))
        {
            Some(number) => Newest::Head { number },
            None => Newest::Never,
        };
        let make = |_| Ok(HeadGet { space, newest });
        let answer = self.ask(make, Bytes::new(), 0, whom).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        if answer.said.seen == Seen::Leader {
            self.nodes.leads(Some(answer.from));
        }
        Ok((shown(answer.said.head, answer.body)?, answer.said.seen))
    }

    /// Sends a new head once. The caller has the turn of the space.
    async fn head_cas<H: History>(
        &self,
        attempts: &mut Attempts,
        beside: Beside<'_, H>,
        base: &Base,
        mine: &Checked,
    ) -> Result<Sent, NotDone> {
        let space = beside.space;
        let memory = match self.known(space).await? {
            Ok(memory) => memory,
            Err(halt) => return Ok(Sent::Other(Err(halt))),
        };
        let expected = match &base.head {
            None => Expected::Never,
            Some(head) => Expected::Head {
                // Neither the number of a version nor that of a head is ever 0.
                number: HeadNumber::new(head.number.get()).unwrap_or(HeadNumber::FIRST),
                hash: head.value,
            },
        };
        let key_epoch = mine.key();
        let make = |_| {
            Ok(HeadCas {
                space,
                expected,
                key_epoch,
            })
        };
        let value = mine.entry().value();
        let body = Bytes::copy_from_slice(value.as_bytes());
        match self.ask_with(attempts, make, body, 0, Whom::Leader).await {
            Ok(answer) => {
                // "It is the head now" is measured like any other head: a server that gives it
                // another number does not tell the truth.
                let head = HeadNow::At {
                    number: answer.said.number,
                    hash: answer.said.hash,
                    restores: answer.said.restores,
                };
                self.has_landed(&memory, beside, head, value, mine).await
            }
            Err(Unanswered::Refused(
                Refused::Conflict(Conflict {
                    with: LostTo::Head { head },
                }),
                body,
            )) => {
                let shown = shown(head, body)?;
                let mine = Some(mine.entry().number);
                Ok(Sent::Other(
                    self.accept(beside, &memory, shown, mine).await?,
                ))
            }
            Err(Unanswered::Refused(
                Refused::Conflict(Conflict {
                    with: LostTo::KeyEpoch { epoch },
                }),
                _,
            )) => Ok(Sent::OldKey(epoch)),
            Err(Unanswered::Look(lost)) => Ok(Sent::Lost(lost)),
            Err(why) => Err(why.into_not_done()),
        }
    }

    async fn has_landed<H>(
        &self,
        memory: &Memory,
        beside: Beside<'_, H>,
        head: HeadNow,
        value: HeadValue,
        mine: &Checked,
    ) -> Result<Sent, NotDone> {
        let halt = |why: Refusal| Ok(Sent::Other(Err(Halt::Refused(why))));
        let space = beside.space;
        let shown = shown(head, value.as_bytes().to_vec())?;
        let Shown::Head { at, restores } = shown else {
            return Err(NotDone::Unknown(Lost::Odd));
        };
        if let Err(why) = agree(&at, restores, mine) {
            return halt(why.into());
        }
        match memory.weigh(&shown, beside.restore, space) {
            Ok(after) => {
                self.remember(space, after).await?;
                Ok(Sent::Yes(Base {
                    space,
                    head: Some(at),
                    restores: after.epoch(),
                }))
            }
            Err(why) => halt(why.into()),
        }
    }

    async fn moving<H: History>(
        &self,
        beside: Beside<'_, H>,
        base: &Base,
        new: &EntryRef,
    ) -> Result<Moved, NotDone> {
        let Beside { space, history, .. } = beside;
        // The entry is checked as a stranger's would be. The other devices do the same, and one
        // that they refuse would hold them all up.
        let mine = match entry(history, space, new).await {
            Ok(mine) => mine,
            Err(Halt::Refused(Refusal::Entry(why))) => {
                return Ok(Moved::NotSent(NotReady::Entry(why)));
            }
            Err(halt) => return Ok(Moved::No(halt.into())),
        };
        let is_next = mine.after().copied() == base.entry()
            && Some(new.number) == base.next_number()
            && mine.restores() == base.restores;
        if !is_next {
            return Ok(Moved::NotSent(NotReady::OtherBase));
        }
        let ours = Ours::Unsent {
            after: base.entry(),
            root: *mine.root(),
        };
        match history.ours().await {
            Read::Known(known) if known == ours => {}
            Read::Known(_) | Read::NotThere => return Ok(Moved::NotSent(NotReady::NotOurs)),
            Read::NotKnown(why) => return Ok(Moved::No(HeadStep::NotKnown(Unsure::Ours(why)))),
        }
        let mut attempts = Attempts::new(&self.limits);
        loop {
            let _turn = self.heads.take(space).await;
            let (looked, lost) = match self.head_cas(&mut attempts, beside, base, &mine).await? {
                Sent::Yes(base) => return Ok(Moved::Yes(base)),
                Sent::OldKey(now) => return Ok(Moved::OldKey { now }),
                Sent::Other(looked) => (looked, None),
                // Nobody knows whether it was done. The head says it.
                Sent::Lost(lost) => {
                    let looked = self.look_at(beside, Some(new.number), Whom::Leader).await;
                    (looked.map_err(|why| after_lost(lost, why))?, Some(lost))
                }
            };
            let accepted = match looked {
                Ok(accepted) => accepted,
                Err(halt) => return Ok(Moved::No(halt.into())),
            };
            if let Some(lost) = lost.filter(|_| accepted.base == *base) {
                // The head has not moved. It may still be on its way, and then the storage takes
                // the first of the two only: both expect the same head.
                match attempts.not_there(lost, &mut OsRng) {
                    Next::Again { wait, .. } => tokio::time::sleep(wait).await,
                    Next::Look(lost) => return Err(NotDone::Unknown(lost)),
                    Next::Over(why) => return Err(why),
                }
                continue;
            }
            // Is ours in there? A restore that is still open does not change the answer, so this
            // comes before the step.
            return Ok(
                match accepted.way.iter().position(|entry| entry.entry() == new) {
                    Some(0) => Moved::Yes(accepted.base),
                    Some(_) => match accepted.way.into_iter().next() {
                        Some(entry) => Moved::Under(Theirs {
                            entry,
                            base: accepted.base,
                        }),
                        None => return Err(NotDone::Unknown(Lost::Odd)),
                    },
                    None => Moved::No(self.step(space, Some(ours), Ok(accepted)).await?),
                },
            );
        }
    }

    /// The step for the caller, out of what came of a look. The caller has the turn of the space.
    async fn step(
        &self,
        space: SpaceId,
        ours: Option<Ours>,
        looked: Result<Accepted, Halt>,
    ) -> Result<HeadStep, NotDone> {
        let accepted = match looked {
            Ok(accepted) => accepted,
            Err(halt) => return Ok(halt.into()),
        };
        if let (None, Some(epoch)) = (ours, accepted.open) {
            // A device that has nothing in this space has nothing to make good.
            self.heal(space, epoch).await?;
        }
        Ok(step(ours, accepted.base, &accepted.way, accepted.open))
    }
}

/// The entry of a head, and those before it back to the number `until`.
async fn way<H: History>(
    history: &H,
    space: SpaceId,
    at: &At,
    restores: RestoreEpoch,
    until: Option<Version>,
) -> Result<Vec<Checked>, Halt> {
    let newest = entry(history, space, &at.entry).await?;
    agree(at, restores, &newest).map_err(|why| Halt::Refused(why.into()))?;
    back(history, space, &newest, until).await
}

/// What the caller hears when a new head got lost and the look after it failed too. "No node" alone
/// would say that nothing was done.
fn after_lost(lost: Lost, why: NotDone) -> NotDone {
    match why {
        NotDone::NoNode(_) | NotDone::Later { .. } | NotDone::NoMapYet => NotDone::Unknown(lost),
        why => why,
    }
}

/// The head of an answer. The hash that the node names has to be that of the bytes that it sent.
fn shown(head: HeadNow, body: Vec<u8>) -> Result<Shown, NotDone> {
    let (number, hash, restores) = match head {
        HeadNow::Never => return Ok(Shown::Nothing),
        HeadNow::At {
            number,
            hash,
            restores,
        } => (number, hash, restores),
    };
    let odd = || NotDone::Unknown(Lost::Odd);
    let value = HeadValue::new(body);
    if value.hash() != hash {
        return Err(odd());
    }
    Ok(Shown::Head {
        at: At {
            number: Version::new(number.get()).ok_or_else(odd)?,
            value: value.hash(),
            entry: EntryRef::of(&value).ok_or_else(odd)?,
        },
        restores,
    })
}
