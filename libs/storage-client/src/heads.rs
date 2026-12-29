//! The head of a space, over the wire: look at it, and put a new one in its place.
//!
//! What a node shows goes the same way every time:
//!
//! 1. The entry that the head names is fetched and checked: hash, number, space, author, and
//!    whether a restore that the head speaks of was announced ([`azlin_space_log::check()`]).
//! 2. The number and the count of restores are measured against the note of what this device has
//!    accepted before ([`crate::memory`]).
//! 3. The entries before it are fetched and checked, back to the one that this device has accepted
//!    and to the one on which its files stand ([`azlin_space_log::walk`]).
//! 4. The note is written to the disk.
//! 5. The caller hears a step ([`crate::head`]).
//!
//! Whatever is refused on the way leaves every byte of the note as it was.

use azlin_chain::VerifiedRestore;
use azlin_known::Read;
use azlin_seams::{Epoch, Hash48, RestoreEpoch, SpaceId};
use azlin_space_log::{
    self as log, check, Checked, EntryNumber, EntryRef, GoesOn, Place, Remembered, ShownHead,
    Space, Taken, Walk,
};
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
    fault::{Lost, NotDone},
    head::{
        step, Accepted, At, Base, Halt, HeadStep, History, Moved, NotReady, Ours, Refusal, Theirs,
        Unsure,
    },
    memory::{Memory, Shown},
    nodes::Whom,
    repeat::{Attempts, Next},
};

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

impl<H: History> Beside<'_, H> {
    /// What the check of an entry has to know of the space.
    fn log(&self) -> Space<'_> {
        Space {
            id: self.space,
            place: Place::OneAfterTheOther,
            members: self.history.members(),
            restores: self.restore.as_slice(),
        }
    }
}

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
    /// is one: the only reason for which a head may go back. The caller keeps it and gives it with
    /// every look, because a head from after a restore counts only together with it. Whoever does
    /// not have it hears [`BadHead::UnannouncedRestore`](crate::BadHead::UnannouncedRestore) and
    /// asks for it with [`Client::restore_record`].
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
            let looked = self.look_at(beside, ours, Whom::Anybody).await?;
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

    /// Asks for the head and accepts it or not. The caller has the turn of the space.
    async fn look_at<H: History>(
        &self,
        beside: Beside<'_, H>,
        ours: Option<Ours>,
        first: Whom,
    ) -> Result<Result<Accepted, Halt>, NotDone> {
        let memory = match self.known(beside.space).await? {
            Ok(memory) => memory,
            Err(halt) => return Ok(Err(halt)),
        };
        let (shown, seen) = self.head_get(beside.space, &memory, first).await?;
        let looked = self.accept(beside, &memory, shown, ours).await?;
        let Err(Halt::Refused(why)) = looked else {
            return Ok(looked);
        };
        // Before a person is alarmed, the leading node is asked once more: another one may be late.
        // And when the space got its new key after the head was read, the next answer is newer.
        let may_be_early = matches!(why, Refusal::Entry(log::Refusal::Behind { .. }));
        if seen == Seen::Leader && !may_be_early {
            return Ok(looked);
        }
        let (shown, _) = self.head_get(beside.space, &memory, Whom::Leader).await?;
        self.accept(beside, &memory, shown, ours).await
    }

    /// Goes the five steps of this file, and writes nothing down before all of them are good.
    async fn accept<H: History>(
        &self,
        beside: Beside<'_, H>,
        memory: &Memory,
        shown: Shown,
        ours: Option<Ours>,
    ) -> Result<Result<Accepted, Halt>, NotDone> {
        let (after, accepted) = match weigh(beside, memory, &shown, ours).await {
            Ok(good) => good,
            Err(halt) => return Ok(Err(halt)),
        };
        if after != *memory {
            self.remember(beside.space, after).await?;
        }
        Ok(Ok(accepted))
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
        ours: Ours,
    ) -> Result<Sent, NotDone> {
        let space = beside.space;
        let known = match self.known(space).await? {
            Ok(memory) => memory,
            Err(halt) => return Ok(Sent::Other(Err(halt))),
        };
        // First the note, then the question: a crash in between costs a look, and the other way
        // round nobody would know that this entry may have arrived.
        let memory = known.trying(mine);
        if memory != known {
            self.remember(space, memory).await?;
        }
        let expected = match base.head() {
            None => Expected::Never,
            Some(head) => Expected::Head {
                // Neither the number of a version nor that of a head is ever 0.
                number: HeadNumber::new(head.number.get()).unwrap_or(HeadNumber::FIRST),
                hash: head.value,
            },
        };
        let key_epoch = mine.body().key_epoch;
        let make = |_| {
            Ok(HeadCas {
                space,
                expected,
                key_epoch,
            })
        };
        let value = HeadValue::new(mine.entry().to_head_value());
        let body = Bytes::copy_from_slice(value.as_bytes());
        match self.ask_with(attempts, make, body, 0, Whom::Leader).await {
            Ok(answer) => {
                let said = Landed {
                    number: answer.said.number,
                    hash: answer.said.hash,
                    restores: answer.said.restores,
                };
                self.has_landed(&memory, beside, said, &value, mine).await
            }
            Err(Unanswered::Refused(
                Refused::Conflict(Conflict {
                    with: LostTo::Head { head },
                }),
                body,
            )) => {
                let shown = shown(head, body)?;
                let looked = self.accept(beside, &memory, shown, Some(ours)).await?;
                Ok(Sent::Other(looked))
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

    /// "It is the head now" is measured like any other head: a server that gives it another number
    /// does not tell the truth. Then the next look says what stands there.
    async fn has_landed<H>(
        &self,
        memory: &Memory,
        beside: Beside<'_, H>,
        said: Landed,
        value: &HeadValue,
        mine: &Checked,
    ) -> Result<Sent, NotDone> {
        let body = mine.body();
        let is_mine = said.number.get() == body.number.get()
            && said.hash == value.hash()
            && said.restores == body.restore_epoch;
        let number = Version::new(body.number.get()).filter(|_| is_mine);
        let Some(number) = number else {
            return Ok(Sent::Lost(Lost::Odd));
        };
        let shown = Shown::Head {
            number,
            value: said.hash,
            restores: said.restores,
            head: ShownHead::from_server(body.number, said.restores, value.as_bytes()),
        };
        let weighed = match memory.weigh(&shown, beside.restore, beside.space) {
            Ok(weighed) => weighed,
            Err(why) => return Ok(Sent::Other(Err(why.into()))),
        };
        let head = At {
            number,
            value: said.hash,
            entry: mine.remember(),
        };
        self.remember(beside.space, memory.after(weighed, Some(head)))
            .await?;
        let next = Taken::Newest(mine.clone()).next();
        Ok(Sent::Yes(Base::at(beside.space, head, next)))
    }

    async fn moving<H: History>(
        &self,
        beside: Beside<'_, H>,
        base: &Base,
        new: &EntryRef,
    ) -> Result<Moved, NotDone> {
        let Beside { space, history, .. } = beside;
        let Some(next) = base.next() else {
            return Ok(Moved::NotSent(NotReady::OtherBase));
        };
        // The entry is checked as a stranger's would be. The other devices do the same, and one
        // that they refuse would hold them all up.
        let value = new.to_head_value();
        let head = ShownHead::from_server(new.number(), next.restore_epoch, &value);
        let mine = match fetched(beside, new, head).await {
            Ok(taken) => taken.entry().clone(),
            Err(Halt::Refused(Refusal::Entry(log::Refusal::OldKey { needed, .. }))) => {
                return Ok(Moved::OldKey { now: needed });
            }
            Err(Halt::Refused(Refusal::Entry(why))) => {
                return Ok(Moved::NotSent(NotReady::Entry(why)));
            }
            Err(halt) => return Ok(Moved::No(halt.into())),
        };
        let body = mine.body();
        let is_next = body.number == next.number
            && body.before == next.before
            && body.restore_epoch == next.restore_epoch;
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
            let sent = self
                .head_cas(&mut attempts, beside, base, &mine, ours)
                .await?;
            let (looked, lost) = match sent {
                Sent::Yes(base) => return Ok(Moved::Yes(base)),
                Sent::OldKey(now) => return Ok(Moved::OldKey { now }),
                // It is not the head, and the one that is there is refused. The look asks for it
                // once more before a person hears of it.
                Sent::Other(Err(Halt::Refused(_))) => {
                    (self.look_at(beside, Some(ours), Whom::Leader).await?, None)
                }
                Sent::Other(looked) => (looked, None),
                // Nobody knows whether it was done. The head says it.
                Sent::Lost(lost) => {
                    let looked = self.look_at(beside, Some(ours), Whom::Leader).await;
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
            // A restore that is still open does not change where the entry is, so this comes before
            // the step.
            if !accepted.has_arrived {
                let step = self.step(space, Some(ours), Ok(accepted)).await?;
                return Ok(Moved::No(step));
            }
            let base = accepted.base;
            return match accepted.theirs {
                Some(theirs) if theirs.entry().point == new.point => Ok(Moved::Yes(base)),
                Some(entry) => Ok(Moved::Under(Theirs { entry, base })),
                None => Err(NotDone::Unknown(Lost::Odd)),
            };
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
        Ok(step(ours, accepted))
    }
}

/// What a node says about a `head_cas` that it has done.
struct Landed {
    number: HeadNumber,
    hash: Hash48,
    restores: RestoreEpoch,
}

/// Fetches the entry of a head and checks it.
async fn fetched<H: History>(
    beside: Beside<'_, H>,
    entry: &EntryRef,
    head: Result<ShownHead, log::Unknown>,
) -> Result<Taken, Halt> {
    let head = head.map_err(|why| Halt::of(entry, why.into()))?;
    let opened = beside.history.opened(entry).await;
    check(opened.as_ref().map(Vec::as_slice), &beside.log(), &head)
        .map_err(|why| Halt::of(entry, why))
}

/// What an entry that this device knows is for the history of a newer one.
enum Follows {
    Yes,
    No,
    /// The entry that this device knows does not count any more.
    Fell(log::Refusal),
}

/// Whether `from` is in the history of `theirs`. Fetches the entries on the way and checks each.
async fn follows<H: History>(
    beside: Beside<'_, H>,
    from: &Remembered,
    theirs: &Checked,
) -> Result<Follows, Halt> {
    let mut walk = Walk::new(beside.log(), from, theirs);
    let mut last = *theirs.entry();
    loop {
        match walk.step() {
            log::Step::Open(entry) => {
                last = entry;
                let opened = beside.history.opened(&entry).await;
                walk.give(opened.as_ref().map(Vec::as_slice));
            }
            log::Step::Done(answer) => {
                return match answer {
                    GoesOn::Yes => Ok(Follows::Yes),
                    GoesOn::No => Ok(Follows::No),
                    GoesOn::OursFell(why) => Ok(Follows::Fell(why)),
                    GoesOn::Refused(why) => Err(Halt::of(&last, why.into())),
                    GoesOn::NotKnown(why) => Err(Halt::of(&last, why.into())),
                };
            }
        }
    }
}

/// Whether the entry of `from` has stopped to count. Fetches nothing.
fn fell<H: History>(beside: Beside<'_, H>, from: &Remembered, theirs: &Checked) -> bool {
    let step = Walk::new(beside.log(), from, theirs).step();
    matches!(step, log::Step::Done(GoesOn::OursFell(_)))
}

/// Measures what a node shows, and changes nothing: the note as it is to be from now on, and what
/// the head is for this device.
async fn weigh<H: History>(
    beside: Beside<'_, H>,
    memory: &Memory,
    shown: &Shown,
    ours: Option<Ours>,
) -> Result<(Memory, Accepted), Halt> {
    let Beside { space, restore, .. } = beside;
    let weighed = memory.weigh(shown, restore, space);
    let Shown::Head {
        number,
        value,
        head,
        ..
    } = *shown
    else {
        let weighed = weighed?;
        let accepted = Accepted {
            base: Base::empty(space, weighed.epoch),
            theirs: None,
            open: weighed.open,
            fell: None,
            has_arrived: false,
        };
        return Ok((memory.after(weighed, None), accepted));
    };
    let named = match head {
        Ok(head) => *head.entry(),
        Err(why) => {
            weighed?;
            let number = EntryNumber::new(number.get()).unwrap_or(EntryNumber::FIRST);
            return Err(Halt::Unsure(Unsure::Entry { number, why }));
        }
    };
    let taken = match (fetched(beside, &named, head).await, &weighed) {
        (Ok(taken), _) => taken,
        // Both are against it. What this device knows by itself is the better reason.
        (Err(_), Err(why)) => return Err((*why).into()),
        (Err(halt), Ok(_)) => return Err(halt),
    };
    let theirs = taken.entry();
    let weighed = match (weighed, memory.newest()) {
        // The head that this device took last had an entry that does not count. So its number does
        // not count either: honest people may have written another entry with the same one.
        (Err(_), Some(newest)) if fell(beside, &newest.entry, theirs) => {
            memory.without_newest().weigh(shown, restore, space)?
        }
        (weighed, _) => weighed?,
    };

    // After a restore the storage does not have to know what this device had accepted: that is what
    // a restore is.
    let accepted = memory.newest().map(|newest| newest.entry);
    let accepted = accepted.filter(|_| weighed.epoch == memory.epoch());
    let stands = ours.and_then(|ours| ours.on());
    let stands = stands.filter(|_| weighed.open.is_none());
    let mut fell_away = None;
    if let Some(on) = accepted.filter(|on| Some(*on) != stands) {
        if let Follows::No = follows(beside, &on, theirs).await? {
            return Err(Halt::Refused(Refusal::OtherHistory));
        }
    }
    if let Some(on) = stands {
        match follows(beside, &on, theirs).await? {
            Follows::Yes => {}
            Follows::No => return Err(Halt::Refused(Refusal::OtherHistory)),
            Follows::Fell(why) => fell_away = Some(why),
        }
    }
    let has_arrived = match (ours, memory.tried()) {
        (Some(Ours::Unsent { root, .. }), Some(tried)) if tried.root == root => {
            matches!(follows(beside, &tried.entry, theirs).await?, Follows::Yes)
        }
        _ => false,
    };

    let at = At {
        number,
        value,
        entry: theirs.remember(),
    };
    let accepted = Accepted {
        base: Base::at(space, at, taken.next()),
        theirs: Some(theirs.clone()),
        open: weighed.open,
        fell: fell_away,
        has_arrived,
    };
    Ok((memory.after(weighed, Some(at)), accepted))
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
    if HeadValue::new(body.clone()).hash() != hash {
        return Err(odd());
    }
    let of_entry = EntryNumber::new(number.get()).ok_or_else(odd)?;
    Ok(Shown::Head {
        number: Version::new(number.get()).ok_or_else(odd)?,
        value: hash,
        restores,
        head: ShownHead::from_server(of_entry, restores, &body),
    })
}
