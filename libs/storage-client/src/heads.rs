//! The head of a space, over the wire: look at it, and put a new one in its place.
//!
//! What a node shows goes the same way every time:
//!
//! 1. The entry that the head names is fetched and checked: hash, number, space, author, and
//!    whether a restore that the head speaks of was announced ([`azlin_space_log::check()`]).
//! 2. The number and the count of restores are measured against the note of what this device has
//!    accepted before ([`crate::memory`]).
//! 3. The entries before it are fetched and checked, back to the one that this device has accepted
//!    and to the one on which its files stand ([`azlin_space_log::walk`]). After a restore too: the
//!    history has to go on from the entry that the signed notice names. A device that is new in the
//!    space reads back to the newest checkpoint, so that it can say after a later restore what it
//!    has in common with the storage ([`azlin_space_log::LookBack`]).
//! 4. The note is written to the disk.
//! 5. The caller hears a step ([`crate::head`]).
//!
//! Whatever is refused on the way leaves every byte of the note as it was.

use std::{sync::Arc, time::Duration};

use azlin_chain::{LogEnd, NotFresh, Signed, SpaceHead, VerifiedRestore};
use azlin_known::Read;
use azlin_seams::{AccountId, Epoch, Hash48, RestoreEpoch, SpaceId};
use azlin_space_log::{
    self as log, check, Checked, Deletions, EntryNumber, EntryRef, FirstHad, GoesOn, LookBack,
    Part, Parting, PassedOver, Place, Remembered, ShownHead, Space, Taken, Waits, Walk,
};
use azlin_sync_node::{HeadValue, Served, Version};
use azlin_wire::{
    claimed::Claimed,
    ids::HeadNumber,
    refuse::{
        Conflict, Lost as LostTo, Missing as MissingIs, NotFound, ObjectNames, Refusal as Refused,
    },
    values::Setting,
    verbs::{Expected, HeadGet, HeadNow, HeadSet, Newest, Seen},
};
use azul_crypto::rng::OsRng;
use bytes::Bytes;

use crate::{
    client::{Answer, Client, Unanswered},
    disk::{Name, Trouble},
    fault::{Lost, NotDone},
    head::{
        step, Accepted, At, Base, Common, Fell, Halt, HeadStep, History, Misled, Moved, NewHead,
        NotReady, NotShown, Ours, Refusal, Stands, Theirs, Unsure,
    },
    memory::{Memory, Shown, Told, Tried, Weighed},
    never::{self, NoWord},
    node::NodeId,
    nodes::Whom,
    objects::Found,
    repeat::{Attempts, Next},
    restored::NoNotice,
    turns::held,
};

/// What came of one `head_set`.
enum Sent {
    /// It is the head now.
    Yes(Box<Base>),
    /// Another head is there.
    Other(Looked),
    /// The entry is sealed with a key that does not count any more. This one does.
    OldKey(Epoch),
    /// The storage does not have these objects.
    Lacks(Claimed<ObjectNames>),
    Lost(Lost),
}

/// A head that this device takes, or why it does not.
type Looked = Result<Box<Accepted>, Halt>;
/// The same before anything is written down, with the note as it is to be from then on.
type Measured = Result<(Box<Memory>, Box<Accepted>), Halt>;

/// Makes a large value and puts it into a box.
///
/// In a debug build every line that makes or copies a value has a place of its own for it on the stack
/// of its function, and the function keeps all of them while it waits. An answer for the caller has
/// 2 KiB, so ten lines with `return` were 20 KiB below everything that is waited for. Here the value lies
/// on the stack of this function, which ends at once.
fn boxed<T>(make: impl FnOnce() -> T) -> Box<T> {
    Box::new(make())
}

/// What a node sends for the head of a space.
struct Said {
    shown: Shown,
    /// For a space without a head: what the metadata group has signed about it.
    signed: Option<Arc<Signed<SpaceHead>>>,
}

/// What one node says about the head of a space.
struct Voice {
    from: NodeId,
    seen: Seen,
    looked: Measured,
}

/// The most earlier restores for which one look asks, the newest first.
const MOST_RESTORES: usize = 64;

/// What a caller gives for a look.
struct Beside<'a, H> {
    space: SpaceId,
    /// The newest restore.
    restore: Option<&'a VerifiedRestore>,
    /// The same one, with the earlier ones when they are needed.
    restores: &'a [&'a VerifiedRestore],
    /// Since when this device waits for places that entries of the space name.
    waits: &'a Waits,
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
            lists: self.history.lists(),
            restores: self.restores,
            waits: self.waits,
        }
    }

    /// Asks the caller for an entry. In a box, because nobody here knows how much his future holds.
    async fn opened(&self, entry: &EntryRef) -> Read<Vec<u8>> {
        Box::pin(self.history.opened(entry)).await
    }
}

impl Client {
    /// Begins with a space on this device: a person has added it, or this device has made it. From
    /// then on the device remembers the newest head that it has accepted there. When the space is known
    /// already, it goes on remembering that.
    ///
    /// Whoever takes a space off a device and adds it again later calls this again, before he puts files
    /// there. Then the client no longer goes by what it has sent. Example: an entry with `a.txt` was
    /// sent, and the answer got lost. The program begins anew without any file, and that `a.txt` is not
    /// there does not say that somebody has deleted it.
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
        self.joined(space, Memory::fresh(restore, space)).await
    }

    /// The same for a new device whose person has another one. `newest` is the newest head that the other device has seen, from the note
    /// that it wrote when it let this one in. An older head is refused from the first look on.
    ///
    /// # Errors
    ///
    /// As for [`Client::join`].
    pub async fn join_noted(
        &self,
        space: SpaceId,
        restore: Option<&VerifiedRestore>,
        newest: Served,
    ) -> Result<(), NotDone> {
        self.joined(space, Memory::noted(restore, space, newest))
            .await
    }

    /// The newest head of a space that this device has accepted, or that another device has told it ([`Client::join_noted`]). It goes into
    /// the note for a new device. `None`: this device never joined the space, or has seen no head there.
    ///
    /// # Errors
    ///
    /// The note of this device cannot be read, or the client was stopped.
    pub async fn newest_seen(&self, space: SpaceId) -> Result<Option<Served>, NotDone> {
        self.until_stopped(Box::pin(async {
            // Not in the middle of a look, which writes the note anew.
            let _turn = self.heads.take(space).await;
            match self.memory(space).await? {
                Read::Known(memory) => Ok(memory.newest_known()),
                Read::NotThere => Ok(None),
                Read::NotKnown(why) => Err(NotDone::Disk(Trouble::NotReadable(why))),
            }
        }))
        .await
    }

    async fn joined(&self, space: SpaceId, fresh: Memory) -> Result<(), NotDone> {
        self.until_stopped(Box::pin(async {
            let _turn = self.heads.take(space).await;
            match self.memory(space).await? {
                Read::Known(memory) => {
                    let settled = memory.settled(None);
                    if settled == memory {
                        return Ok(());
                    }
                    self.remember(space, &settled).await
                }
                Read::NotThere => self.remember(space, &fresh).await,
                Read::NotKnown(why) => Err(NotDone::Disk(Trouble::NotReadable(why))),
            }
        }))
        .await
    }

    /// Looks at the head of a space, and says what it means for this device.
    ///
    /// `restore` is the newest restore that the storage has announced with its signature, if there
    /// is one: the only reason for which a head may go back. The caller keeps it and gives it with
    /// every look, because a head from after a restore counts only together with it. Whoever does
    /// not have it hears [`BadHead::UnannouncedRestore`](crate::BadHead::UnannouncedRestore) and
    /// asks for it with [`Client::restore_record`]. A device that was off during several restores
    /// may need the earlier ones too, and the client asks for those itself.
    ///
    /// The caller reads the member list of the space before he calls this, and
    /// [`History::members`] answers from that list. An example: the list names entry 12, and the
    /// leading node shows entry 11. The list was there first, so the node had entry 12 already, and
    /// the answer is [`Unsure::Behind`](crate::Unsure::Behind). With a list that was read during the
    /// look, entry 12 may be newer than the answer of the node, and a sound storage is blamed.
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
        let waits = self.waits_of(space);
        let beside = Beside {
            space,
            restore,
            restores: restore.as_slice(),
            waits: &waits,
            history,
        };
        let looking = Box::pin(async {
            let _turn = self.heads.take(space).await;
            let ours = match Box::pin(history.ours()).await {
                Read::Known(ours) => Some(ours),
                Read::NotThere => None,
                Read::NotKnown(why) => {
                    return Ok(boxed(|| HeadStep::NotKnown(Unsure::Ours(why))));
                }
            };
            let looked = Box::pin(self.look_at(beside, ours.as_ref(), Whom::Anybody)).await?;
            Box::pin(self.step(space, looked)).await
        });
        self.until_stopped(looking).await.map(|step| *step)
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
    /// The storage could not be asked. After [`NotDone::Unknown`] the head may have been moved, and
    /// the next [`Client::look`] finds out: it says [`HeadStep::Same`] then, or [`HeadStep::Ahead`]
    /// when the person has gone on working meanwhile. After [`NotDone::NoRightAnyMore`] nothing is to
    /// be tried again, and the work stays on this device as it is.
    pub async fn move_head<H: History>(
        &self,
        base: &Base,
        new: &NewHead,
        restore: Option<&VerifiedRestore>,
        history: &H,
    ) -> Result<Moved, NotDone> {
        let waits = self.waits_of(base.space());
        let beside = Beside {
            space: base.space(),
            restore,
            restores: restore.as_slice(),
            waits: &waits,
            history,
        };
        let moving = self.moving(beside, base, new);
        let moved = self.until_stopped(Box::pin(moving)).await;
        moved.map(|moved| *moved)
    }

    /// The caller has made good a restore: whatever only this device had is offered to the storage
    /// again. `epoch` is the one of the [`HeadStep::Restored`] that he heard. When the storage was
    /// restored once more meanwhile, that one stays open.
    ///
    /// # Errors
    ///
    /// The folder cannot be read or written, or the client was stopped.
    pub async fn healed(&self, space: SpaceId, epoch: RestoreEpoch) -> Result<(), NotDone> {
        self.until_stopped(Box::pin(async {
            let _turn = self.heads.take(space).await;
            self.heal(space, epoch).await
        }))
        .await
    }

    async fn heal(&self, space: SpaceId, epoch: RestoreEpoch) -> Result<(), NotDone> {
        match self.memory(space).await? {
            Read::Known(memory) if memory.open() == Some(epoch) => {
                self.remember(space, &memory.healed(epoch)).await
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

    async fn remember(&self, space: SpaceId, memory: &Memory) -> Result<(), NotDone> {
        let bytes = memory.to_bytes().map_err(Trouble::NotReadable)?;
        self.on_disk(move |folder| folder.write(Name::Seen(space), &bytes))
            .await??;
        Ok(())
    }

    /// The note of a space, or the word for the caller when there is none.
    async fn known(&self, space: SpaceId) -> Result<Result<Box<Memory>, Halt>, NotDone> {
        Ok(match self.memory(space).await? {
            Read::Known(memory) => Ok(Box::new(memory)),
            Read::NotThere => Err(Halt::Unsure(Unsure::NeverJoined)),
            Read::NotKnown(why) => Err(Halt::Unsure(Unsure::Memory(why))),
        })
    }

    /// Asks for the head and accepts it or not. The caller has the turn of the space.
    ///
    /// Before a person hears of a refusal, other nodes are asked, until two have said the same: that the
    /// head is good, or that it is not. One server that lies is not to hold up a device that has two
    /// honest ones beside it. And it is not to hide itself: the note of this device may come from that
    /// very server, and then the honest one is refused and the liar still says that all is well. When
    /// nobody is left to ask, the refusal of a node that leads stays. That of a node that may be late
    /// does not count against a good head.
    ///
    /// The caller has read the member list before it looks, so a node that is not late has every entry
    /// that the list names.
    async fn look_at<H: History>(
        &self,
        beside: Beside<'_, H>,
        ours: Option<&Ours>,
        first: Whom,
    ) -> Result<Looked, NotDone> {
        let memory = match self.known(beside.space).await? {
            Ok(memory) => memory,
            Err(halt) => return Ok(Err(halt)),
        };
        let mut whom = first;
        let mut asked = Vec::new();
        // A node said that the space has no head, and that did not count. A second one is asked, and when it
        // has nothing better, this stays.
        let mut nothing: Option<Halt> = None;
        let mut refused: Option<(Halt, Seen)> = None;
        let mut is_good_once = false;
        loop {
            let voice = Box::pin(self.voice(beside, &memory, ours, whom)).await;
            let voice = match (voice, refused) {
                (Ok(voice), _) => voice,
                // Whatever is wrong with the other nodes, what the leading one shows is an alarm.
                (Err(why), Some((halt, Seen::Leader))) if !is_about_us(&why) => {
                    return Ok(Err(behind(halt)));
                }
                (Err(why), _) => {
                    return match nothing {
                        Some(halt) if !is_about_us(&why) => Ok(Err(halt)),
                        Some(_) | None => Err(why),
                    };
                }
            };
            asked.push(voice.from);
            whom = Whom::Others(asked.clone());
            match (voice.looked, refused) {
                (Err(halt @ Halt::Unsure(Unsure::NothingYet(_))), None) if nothing.is_none() => {
                    nothing = Some(halt);
                }
                (Err(halt @ Halt::Refused(_)), None) => refused = Some((halt, voice.seen)),
                (Err(Halt::Refused(_)), Some((halt, Seen::Leader)))
                | (Err(halt @ Halt::Refused(_)), Some((_, Seen::MaybeOld))) => {
                    return Ok(Err(behind(halt)));
                }
                (Ok(_), Some((_, Seen::Leader))) if !is_good_once => is_good_once = true,
                (Ok((after, accepted)), _) => {
                    self.keep(beside.space, &memory, &after).await?;
                    return Ok(Ok(accepted));
                }
                (Err(halt @ Halt::Unsure(_)), None | Some((_, Seen::MaybeOld))) => {
                    return Ok(Err(halt));
                }
                (Err(Halt::Unsure(_)), Some((halt, Seen::Leader)))
                    if asked.len() >= self.limits.attempts as usize =>
                {
                    return Ok(Err(behind(halt)));
                }
                // It cannot say anything about the head, so it does not count.
                (Err(Halt::Unsure(_)), Some((_, Seen::Leader))) => {}
            }
        }
    }

    /// What one node says about the head, measured and not written down.
    async fn voice<H: History>(
        &self,
        beside: Beside<'_, H>,
        memory: &Memory,
        ours: Option<&Ours>,
        whom: Whom,
    ) -> Result<Voice, NotDone> {
        let (said, seen, from) = Box::pin(self.head_get(beside.space, memory, whom)).await?;
        Ok(Voice {
            from,
            seen,
            looked: Box::pin(self.measured(beside, memory, &said, ours)).await?,
        })
    }

    /// Goes the five steps of this file, and writes nothing down before all of them are good.
    async fn accept<H: History>(
        &self,
        beside: Beside<'_, H>,
        memory: &Memory,
        said: &Said,
        ours: Option<&Ours>,
    ) -> Result<Looked, NotDone> {
        let measured = Box::pin(self.measured(beside, memory, said, ours)).await?;
        Ok(match measured {
            Ok((after, accepted)) => {
                self.keep(beside.space, memory, &after).await?;
                Ok(accepted)
            }
            Err(halt) => Err(halt),
        })
    }

    async fn keep(&self, space: SpaceId, before: &Memory, after: &Memory) -> Result<(), NotDone> {
        if after == before {
            return Ok(());
        }
        self.remember(space, after).await
    }

    /// The first three steps, with the notices of earlier restores when they are needed.
    async fn measured<H: History>(
        &self,
        beside: Beside<'_, H>,
        memory: &Memory,
        said: &Said,
        ours: Option<&Ours>,
    ) -> Result<Measured, NotDone> {
        let shown = &said.shown;
        let empty = match *shown {
            Shown::Nothing { restores } => {
                let account = beside.history.account();
                Box::pin(self.never_had_one(account, beside.space, restores, said)).await?
            }
            // Only a space without a head needs it.
            Shown::Head { .. } => Err(NoWord::Contradicts),
        };
        let earlier = match beside.restore {
            Some(newest) if needs_earlier_restores(newest, memory, shown, ours) => {
                Box::pin(self.earlier_restores(beside.space, newest)).await?
            }
            Some(_) | None => Vec::new(),
        };
        let restores: Vec<_> = beside.restore.into_iter().chain(&earlier).collect();
        let beside = Beside {
            space: beside.space,
            restore: beside.restore,
            restores: &restores,
            waits: beside.waits,
            history: beside.history,
        };
        let patience = self.limits.answer;
        let weighed = Box::pin(weigh(beside, memory, shown, empty, ours, patience)).await;
        if let Err(Halt::Unsure(Unsure::Entry { why, .. })) = &weighed {
            Box::pin(self.waits_for(beside.space, why)).await;
        }
        Ok(weighed)
    }

    /// Since when this device has the entries of the space that name a place which it has not read yet.
    fn waits_of(&self, space: SpaceId) -> Waits {
        held(&self.waits).get(&space).cloned().unwrap_or_default()
    }

    /// Notes since when this device has an entry that names a place which it has not read yet.
    ///
    /// Example: Eve writes an entry and names place 9,000 of the member list, which has 40. The devices cannot go past her entry before they know
    /// that there is no such place. The first list with a later signature than this moment says it.
    async fn waits_for(&self, space: SpaceId, why: &log::Unknown) {
        if !matches!(why, log::Unknown::NotReadYet { .. }) {
            return;
        }
        let now = match self.known_time() {
            Some(now) => Some(now),
            None => Box::pin(self.asked_time()).await.ok().and_then(Result::ok),
        };
        // Without a time the next look asks again.
        let now = now.map_or(FirstHad::NotKnown, |now| FirstHad::At(now.time()));
        held(&self.waits).entry(space).or_default().heard(why, now);
    }

    /// Whether a space never had a head: a node says so, and the metadata group has signed the same just now.
    async fn never_had_one(
        &self,
        account: AccountId,
        space: SpaceId,
        restores: RestoreEpoch,
        said: &Said,
    ) -> Result<Result<(), NoWord>, NotDone> {
        let Some(signed) = &said.signed else {
            return Ok(Err(NoWord::NotSigned));
        };
        let weigh = |now| {
            let (key, signed) = (self.group_key(), Arc::clone(signed));
            self.tasks.blocking(move || {
                let key = key();
                let by = never::Measure {
                    account,
                    space,
                    key: key.as_ref().map_err(|why| *why),
                    now,
                };
                never::counts(restores, Some(&signed), &by)
            })
        };
        // How old the signature is says a signed time, and never the clock of this computer.
        if let Some(now) = self.known_time() {
            let word = weigh(Some(now)).await.map_err(|_| NotDone::Stopped)?;
            // The clock of this computer may have stood still since it was told the time. Only a new answer says whether it is that, or
            // a clock of the servers that is wrong.
            if !matches!(word, Err(NoWord::NotFresh(NotFresh::Ahead { .. }))) {
                return Ok(word);
            }
        }
        let now = Box::pin(self.asked_time()).await?.ok();
        weigh(now).await.map_err(|_| NotDone::Stopped)
    }

    /// The notices of the restores before the newest one. The numbers go through all restores of the
    /// storage, and most of them can be about other spaces. So a number without a notice is no fault.
    /// A notice that does not count explains nothing, and is left out like one that is not there.
    async fn earlier_restores(
        &self,
        space: SpaceId,
        newest: &VerifiedRestore,
    ) -> Result<Vec<VerifiedRestore>, NotDone> {
        let mut earlier = Vec::new();
        for number in (1..newest.epoch().get()).rev().take(MOST_RESTORES) {
            let notice = self.restore_record(space, RestoreEpoch::new(number));
            match Box::pin(notice).await {
                Ok(Found::Here(notice)) => earlier.push(notice),
                Ok(Found::NotThere) | Err(NoNotice::Refused(_)) => {}
                Err(NoNotice::NotDone(why)) => return Err(why),
            }
        }
        Ok(earlier)
    }

    async fn head_get(
        &self,
        space: SpaceId,
        memory: &Memory,
        whom: Whom,
    ) -> Result<(Said, Seen, NodeId), NotDone> {
        // A server that has not come as far says so, and the question goes to the leading one.
        let newest = match memory
            .number()
            .and_then(|number| HeadNumber::new(number.get()))
        {
            Some(number) => Newest::Head { number },
            None => Newest::Never,
        };
        let make = |_| Ok(HeadGet { space, newest });
        let answer = self.ask(make, Bytes::new(), 0, whom).await;
        let answer = answer.map_err(Unanswered::into_not_done)?;
        let Answer { from, said, body } = answer;
        let (head, seen) = (said.to_ask_next().head, said.to_ask_next().seen);
        if seen == Seen::Leader {
            self.nodes.leads(Some(from));
        }
        let signed = match said.to_check().signed {
            Setting::Is(signed) => Some(Arc::new(signed)),
            Setting::Unset => None,
        };
        let shown = shown(head, body).map_err(NotDone::NoAnswer)?;
        Ok((Said { shown, signed }, seen, from))
    }

    /// Sends a new head once. The caller has the turn of the space.
    async fn head_set<H: History>(
        &self,
        attempts: &mut Attempts,
        beside: Beside<'_, H>,
        base: &Base,
        mine: &Mine,
        body: Bytes,
    ) -> Result<Sent, NotDone> {
        let space = beside.space;
        let Tries { before, now } = match Box::pin(self.noted(space, base, mine)).await? {
            Ok(tries) => tries,
            Err(halt) => return Ok(Sent::Other(Err(halt))),
        };
        if before.has_tried(mine.note.entry()) {
            attempts.sent_before();
        }
        let expected = match base.head() {
            None => Expected::Never,
            Some(head) => Expected::Head {
                // Neither the number of a version nor that of a head is ever 0.
                number: HeadNumber::new(head.number.get()).unwrap_or(HeadNumber::FIRST),
                hash: head.value,
            },
        };
        let key_epoch = mine.entry.body().key_epoch;
        let make = |_| {
            Ok(HeadSet {
                space,
                expected,
                key_epoch,
            })
        };
        let value = HeadValue::new(mine.note.entry().to_head_value());
        let asked = Box::pin(self.ask_with(attempts, make, body, 0, Whom::Leader)).await;
        match asked {
            Ok(answer) => {
                let said = answer.said.to_ask_next();
                let said = Landed {
                    number: said.number,
                    hash: said.hash,
                };
                Box::pin(self.has_landed(attempts, &now, beside, said, &value, mine)).await
            }
            Err(Unanswered::Refused { why, body, .. }) => match *why.to_ask_next() {
                Refused::Conflict(Conflict {
                    with: LostTo::Head { head },
                }) => {
                    let said = Said {
                        shown: shown(head, body).map_err(NotDone::Unknown)?,
                        signed: None,
                    };
                    let looked = Box::pin(self.accept(beside, &now, &said, Some(&mine.ours)));
                    let looked = looked.await.map_err(|why| after_lost(attempts, why))?;
                    Ok(Sent::Other(looked))
                }
                Refused::Conflict(Conflict {
                    with: LostTo::KeyEpoch { epoch },
                }) => {
                    self.take_back(attempts, space, &before).await;
                    Ok(Sent::OldKey(epoch))
                }
                Refused::NotFound(NotFound {
                    what: MissingIs::Object,
                }) => {
                    self.take_back(attempts, space, &before).await;
                    match Claimed::<ObjectNames>::read(&body) {
                        Ok(names) => Ok(Sent::Lacks(names)),
                        Err(_) => Err(NotDone::Refused(why)),
                    }
                }
                _ => {
                    self.take_back(attempts, space, &before).await;
                    Err(NotDone::Refused(why))
                }
            },
            Err(Unanswered::Look(lost)) => Ok(Sent::Lost(lost)),
            Err(why) => {
                self.take_back(attempts, space, &before).await;
                Err(why.into_not_done())
            }
        }
    }

    /// Writes down that this entry is sent. First the note, then the question: a crash in between costs
    /// a look, and the other way round nobody would know that this entry may have arrived.
    async fn noted(
        &self,
        space: SpaceId,
        base: &Base,
        mine: &Mine,
    ) -> Result<Result<Tries, Halt>, NotDone> {
        let before = match self.known(space).await? {
            Ok(memory) => memory,
            Err(halt) => return Ok(Err(halt)),
        };
        let now = boxed(|| {
            let tried = Tried {
                entry: mine.note.clone(),
                root: *mine.entry.root(),
                told: Told::Nothing,
            };
            before.trying(base.entry(), tried)
        });
        if now != before {
            self.remember(space, &now).await?;
        }
        Ok(Ok(Tries { before, now }))
    }

    /// The node has said no, or the question never left. When no other attempt got lost, nothing of
    /// the entry is on its way, and the note becomes again what it was before. When that cannot be
    /// written, a later look asks for an entry that is nowhere, and that does no harm.
    async fn take_back(&self, attempts: &Attempts, space: SpaceId, before: &Memory) {
        if attempts.lost().is_none() {
            // drop: a note that stays costs one look more, see above
            let _ = self.remember(space, before).await;
        }
    }

    /// "It is the head now" is measured like any other head: a server that gives it another number
    /// does not tell the truth. Then the next look says what stands there.
    async fn has_landed<H>(
        &self,
        attempts: &mut Attempts,
        memory: &Memory,
        beside: Beside<'_, H>,
        said: Landed,
        value: &HeadValue,
        mine: &Mine,
    ) -> Result<Sent, NotDone> {
        let body = mine.entry.body();
        let is_mine = said.number.get() == body.number.get() && said.hash == value.hash();
        let number = Version::new(body.number.get()).filter(|_| is_mine);
        let Some(number) = number else {
            return Ok(Sent::Lost(attempts.odd()));
        };
        let shown = Shown::Head {
            number,
            value: said.hash,
            restores: body.restore_epoch,
            head: ShownHead::from_server(body.number, body.restore_epoch, value.as_bytes()),
        };
        let Ok(weighed) = memory.weigh(&shown, beside.restore, beside.space) else {
            return Ok(Sent::Lost(attempts.odd()));
        };
        let head = At {
            number,
            value: said.hash,
            entry: mine.note.clone(),
        };
        let after = memory.after(weighed, Some(head.clone()));
        let after = after.told(mine.note.entry());
        self.remember(beside.space, &after).await?;
        let next = Taken::Newest(mine.entry.clone()).next();
        Ok(Sent::Yes(boxed(|| Base::at(beside.space, head, next))))
    }

    async fn moving<H: History>(
        &self,
        beside: Beside<'_, H>,
        base: &Base,
        new: &NewHead,
    ) -> Result<Box<Moved>, NotDone> {
        let body = match new.to_body() {
            Ok(body) => Bytes::from(body),
            Err(why) => return Ok(boxed(|| Moved::NotSent(why))),
        };
        let new = &new.entry;
        let Beside { space, history, .. } = beside;
        let mine = match Box::pin(prepared(beside, base, new)).await {
            Ok(mine) => mine,
            Err(moved) => return Ok(moved),
        };
        match Box::pin(history.ours()).await {
            Read::Known(known) if known.is_work(base.entry(), mine.entry.root()) => {}
            Read::Known(_) | Read::NotThere => {
                return Ok(boxed(|| Moved::NotSent(NotReady::NotOurs)));
            }
            Read::NotKnown(why) => {
                return Ok(boxed(|| Moved::No(HeadStep::NotKnown(Unsure::Ours(why)))));
            }
        }
        let mut attempts = Attempts::new(&self.limits);
        loop {
            let _turn = self.heads.take(space).await;
            let sent = self.head_set(&mut attempts, beside, base, &mine, body.clone());
            let sent = Box::pin(sent).await?;
            let (looked, not_yet) = match sent {
                Sent::Yes(base) => return Ok(boxed(|| Moved::Yes(*base))),
                Sent::OldKey(now) if attempts.lost().is_none() => {
                    return Ok(boxed(|| Moved::OldKey { now }));
                }
                // The entry may have arrived with an earlier attempt, before the key changed.
                Sent::OldKey(now) => (None, NotYet::OldKey(now)),
                Sent::Lacks(names) if attempts.lost().is_none() => {
                    return Ok(boxed(|| {
                        Moved::Lacks(Claimed::of(names.to_check().names.into_vec()))
                    }));
                }
                Sent::Lacks(names) => (None, NotYet::Lacks(names)),
                // It is not the head, and the one that is there is refused. The look asks for it
                // once more before a person hears of it. That there is no head at all needs the
                // signature that only an answer to the look has.
                Sent::Other(Err(Halt::Refused(_) | Halt::Unsure(Unsure::NothingYet(_)))) => {
                    (None, NotYet::OtherHead)
                }
                Sent::Other(looked) => (Some(looked), NotYet::OtherHead),
                // Nobody knows whether it was done. The head says it.
                Sent::Lost(lost) => (None, NotYet::Lost(lost)),
            };
            let looked = match looked {
                Some(looked) => looked,
                None => {
                    let look = self.look_at(beside, Some(&mine.ours), Whom::Leader);
                    let looked = Box::pin(look).await;
                    looked.map_err(|why| after_lost(&attempts, why))?
                }
            };
            let accepted = match looked {
                Ok(accepted) => accepted,
                Err(halt) => {
                    return Ok(boxed(|| match attempts.lost() {
                        Some(_) => Moved::NotKnown(halt.into()),
                        None => Moved::No(halt.into()),
                    }));
                }
            };
            // A restore that is still open does not change where the entry is, so this comes before
            // the step.
            if accepted.arrived == Some(*new) {
                return is_there(accepted, new);
            }
            match not_yet {
                NotYet::OldKey(now) => return Ok(boxed(|| Moved::OldKey { now })),
                NotYet::Lacks(names) => {
                    return Ok(boxed(|| {
                        Moved::Lacks(Claimed::of(names.to_check().names.into_vec()))
                    }));
                }
                // The head has not moved. The entry may still be on its way, and then the storage
                // takes the first of the two only: both expect the same head.
                NotYet::Lost(lost) if accepted.base.is_same_head(base) => {
                    match attempts.not_there(lost, &mut OsRng) {
                        Next::Again { wait, .. } => tokio::time::sleep(wait).await,
                        Next::Look(lost) => return Err(NotDone::Unknown(lost)),
                        Next::Over(why) => return Err(why),
                    }
                }
                NotYet::Lost(_) | NotYet::OtherHead => {
                    let step = Box::pin(self.step(space, Ok(accepted))).await?;
                    return Ok(boxed(|| Moved::No(*step)));
                }
            }
        }
    }

    /// The step for the caller, out of what came of a look. The caller has the turn of the space.
    async fn step(&self, space: SpaceId, looked: Looked) -> Result<Box<HeadStep>, NotDone> {
        let accepted = match looked {
            Ok(accepted) => accepted,
            Err(halt) => return Ok(boxed(|| halt.into())),
        };
        if let (None, Some(epoch)) = (&accepted.ours, accepted.open) {
            // A device that has nothing in this space has nothing to make good.
            self.heal(space, epoch).await?;
        }
        Ok(boxed(|| step(*accepted)))
    }
}

/// The entry has arrived: it is in the history of this head.
fn is_there(accepted: Box<Accepted>, new: &EntryRef) -> Result<Box<Moved>, NotDone> {
    let Accepted { base, theirs, .. } = *accepted;
    match theirs {
        Some(theirs) if theirs.entry().point == new.point => Ok(boxed(|| Moved::Yes(base))),
        Some(entry) => Ok(boxed(|| Moved::Under(Theirs { entry, base }))),
        None => Err(NotDone::Unknown(Lost::Odd)),
    }
}

/// The note of a space around one `head_set`.
struct Tries {
    /// Before the entry is sent.
    before: Box<Memory>,
    /// With the entry.
    now: Box<Memory>,
}

/// Why an entry of this device is not the head after a `head_set`, as far as the answer goes.
enum NotYet {
    /// Another head is there.
    OtherHead,
    /// The entry is sealed with a key that does not count any more. This one does.
    OldKey(Epoch),
    /// The storage does not have these objects.
    Lacks(Claimed<ObjectNames>),
    /// There was no answer.
    Lost(Lost),
}

/// What a node says about a `head_set` that it has done.
struct Landed {
    number: HeadNumber,
    hash: Hash48,
}

/// Fetches the entry of a head and checks it.
async fn fetched<H: History>(
    beside: Beside<'_, H>,
    entry: &EntryRef,
    head: Result<ShownHead, log::Unknown>,
) -> Result<Box<Taken>, Halt> {
    let head = head.map_err(|why| Halt::of(entry, why.into()))?;
    let opened = beside.opened(entry).await;
    check(opened.as_ref().map(Vec::as_slice), &beside.log(), &head)
        .map(Box::new)
        .map_err(|why| Halt::of(entry, why))
}

/// The entry that is to become the head.
struct Mine {
    entry: Checked,
    /// What this device writes down when it is the head.
    note: Remembered,
    /// What the caller has written down for it.
    ours: Ours,
}

/// Checks the entry that is to become the head as a stranger's would be. The other devices do the
/// same, and one that they refuse would hold them all up.
async fn prepared<H: History>(
    beside: Beside<'_, H>,
    base: &Base,
    new: &EntryRef,
) -> Result<Box<Mine>, Box<Moved>> {
    let not_sent = |why| Err(Box::new(Moved::NotSent(why)));
    let refused = |halt| match halt {
        Halt::Refused(Refusal::Entry(log::Refusal::OldKey { needed, .. })) => {
            Err(Box::new(Moved::OldKey { now: needed }))
        }
        // The base is older than the member list, or than a restore that was announced meanwhile.
        Halt::Refused(Refusal::Entry(
            log::Refusal::Behind { .. } | log::Refusal::BeforeTheRestore { .. },
        )) => not_sent(NotReady::OtherBase),
        Halt::Refused(Refusal::Entry(why)) => not_sent(NotReady::Entry(why)),
        halt => Err(Box::new(Moved::No(halt.into()))),
    };
    let Some(next) = base.next() else {
        return not_sent(NotReady::OtherBase);
    };
    let value = new.to_head_value();
    let head = ShownHead::from_server(new.number(), next.restore_epoch, &value);
    let entry = match Box::pin(fetched(beside, new, head)).await {
        Ok(taken) => taken.entry().clone(),
        Err(halt) => return refused(halt),
    };
    let body = entry.body();
    let is_next = body.number == next.number
        && body.before == next.before
        && body.restore_epoch == next.restore_epoch;
    if !is_next {
        return not_sent(NotReady::OtherBase);
    }
    let note = match base.entry() {
        None => entry.remember(),
        Some(before) => match Box::pin(walked(beside, before, &entry)).await {
            Ok(Walked::Yes(note)) => note,
            // The base itself does not count any more, or the storage has lost it.
            Ok(Walked::Not(_)) => return not_sent(NotReady::OtherBase),
            Err(halt) => return refused(halt),
        },
    };
    let ours = Ours::Unsent {
        after: base.entry().cloned(),
        root: *entry.root(),
    };
    Ok(Box::new(Mine { entry, note, ours }))
}

/// What an entry that this device knows is for the history of a newer one.
enum Walked {
    /// It is in there. This is the note about the newer one.
    Yes(Remembered),
    Not(Missing),
}

/// Why an entry that this device knows is not in the history of a newer one.
enum Missing {
    /// No restore is the reason. Whether it is false, or the storage hides something, says [`parted`].
    Unexplained,
    /// The storage lost it with this restore, which was announced, and the history of the newer one
    /// goes on from the copy.
    SetBack { epoch: RestoreEpoch },
}

/// Goes back from `to` until it meets `from`. Fetches the entries on the way and checks each.
async fn walked<H: History>(
    beside: Beside<'_, H>,
    from: &Remembered,
    to: &Checked,
) -> Result<Walked, Halt> {
    let mut walk = Walk::new(beside.log(), from, to);
    let mut last = *to.entry();
    let answer = loop {
        match walk.step() {
            log::Step::Done(answer) => break answer,
            log::Step::Open(entry) => {
                last = entry;
                let opened = beside.opened(&entry).await;
                walk.give(opened.as_ref().map(Vec::as_slice));
            }
        }
    };
    match answer {
        GoesOn::Yes => Ok(Walked::Yes(
            walk.remember().unwrap_or_else(|| to.remember()),
        )),
        GoesOn::No | GoesOn::OursFell(_) => Ok(Walked::Not(Missing::Unexplained)),
        GoesOn::SetBack { epoch } => Ok(Walked::Not(Missing::SetBack { epoch })),
        GoesOn::Refused(why) => Err(Halt::of(&last, why.into())),
        GoesOn::NotKnown(why) => Err(Halt::of(&last, why.into())),
    }
}

/// Where the history of this device and that of the storage part.
struct Parted {
    part: Part,
    /// The note about the newer entry.
    note: Remembered,
}

/// Finds out where the history of this device and that of the storage part.
async fn parted<H: History>(
    beside: Beside<'_, H>,
    ours: &Remembered,
    theirs: &Checked,
) -> Result<Box<Parted>, Halt> {
    let space = beside.log();
    let mut parting = boxed(|| Parting::new(space, ours, theirs));
    let mut last = *theirs.entry();
    loop {
        match next_of(&mut parting, &last, theirs) {
            log::Step::Done(parted) => return parted,
            log::Step::Open(entry) => {
                last = entry;
                let opened = beside.opened(&entry).await;
                parting.give(opened.as_ref().map(Vec::as_slice));
            }
        }
    }
}

/// The next entry that the search needs, or its end. `last` is the one that it has read last.
fn next_of(
    parting: &mut Parting<'_>,
    last: &EntryRef,
    theirs: &Checked,
) -> log::Step<Result<Box<Parted>, Halt>> {
    log::Step::Done(match parting.step() {
        log::Step::Open(entry) => return log::Step::Open(entry),
        log::Step::Done(Ok(part)) => {
            let note = parting.remember().unwrap_or_else(|| theirs.remember());
            Ok(Box::new(Parted { part, note }))
        }
        log::Step::Done(Err(why)) => Err(Halt::of(last, why)),
    })
}

/// How a newer entry stands to one that this device has taken.
struct Came {
    /// What this device writes down about the newer one. It keeps what the entries before have said
    /// about guests, as far as they still count. Example: a guest's account has taken an old laptop
    /// out. A device that forgets that with a restore would take an entry of the laptop again.
    note: Remembered,
    ours: Became,
}

/// What an entry of this device is for the head that a node shows now.
enum Became {
    /// It is in the history.
    There,
    /// It does not count any more.
    False(Fell),
    /// The storage lost it with this restore. It was announced, so it is no other history. `common`
    /// is the newest entry that both have.
    Lost {
        epoch: RestoreEpoch,
        common: Option<Checked>,
        deletions: Deletions,
    },
    /// The storage lost it with a restore, and it lies on another history than the one of the others.
    Misled(Misled),
}

/// Whether `theirs` goes on from an entry that this device has taken. When it does not, an entry of
/// this device counts that is not in there, and no restore explains it, the storage shows another
/// history than the one that it showed before.
///
/// A false entry on top is no reason for that. Example: this device has entries 2 and 3 of Anna, and
/// a hacked server has given it an entry 4 of Bob, who was taken out. Then the server shows entry 1
/// again. That entry 4 is gone is right, and Anna's work is gone too.
async fn came_from<H: History>(
    beside: Beside<'_, H>,
    ours: &Remembered,
    theirs: &Checked,
) -> Result<Box<Came>, Halt> {
    let missing = match Box::pin(walked(beside, ours, theirs)).await? {
        Walked::Yes(note) => {
            return Ok(boxed(|| Came {
                note,
                ours: Became::There,
            }));
        }
        Walked::Not(missing) => missing,
    };
    let parted = Box::pin(parted(beside, ours, theirs)).await?;
    became(parted, missing)
}

/// What an entry of this device is that is not in the history of the storage.
fn became(parted: Box<Parted>, missing: Missing) -> Result<Box<Came>, Halt> {
    let Parted { part, note } = *parted;
    let Part {
        common,
        ours: left,
        passed_over,
    } = part;
    let not_shown = match passed_over {
        Some(PassedOver::NotShown { entry, why }) => Some(NotShown { entry, why }),
        // The author of a false entry has named rubbish as the one before it. No entry is missing.
        Some(PassedOver::NoEntry(_)) | None => None,
    };
    let ours = match (left, missing) {
        // After a restore the entries of this device are not read, so none is passed over here.
        (log::Ours::Lost { epoch, deletions }, _) => Became::Lost {
            epoch,
            common,
            deletions,
        },
        // Nobody has looked whether the entry that both have is the last one of the copy. An entry that
        // is not shown needs no word here: this step takes no file away, and a restore loses entries.
        (log::Ours::Count | log::Ours::CountUpTo { .. }, Missing::SetBack { epoch }) => {
            Became::Lost {
                epoch,
                common,
                deletions: Deletions::NotOffered,
            }
        }
        (log::Ours::OnAnotherHistory { epoch, set_back_to }, _) => Became::Misled(Misled {
            epoch,
            set_back_to,
            common,
        }),
        (log::Ours::Fell(why), _) => Became::False(Fell {
            why,
            common,
            not_shown,
        }),
        (log::Ours::Count | log::Ours::CountUpTo { .. }, Missing::Unexplained) => {
            return Err(Halt::Refused(Refusal::OtherHistory));
        }
    };
    Ok(Box::new(Came { note, ours }))
}

/// The note of a device that has none, because it is new in the space or its folder was lost. It names
/// the entries before the newest one, back to the last checkpoint. Without them the device would have
/// nothing in common with the storage after a restore, and would offer everything again.
///
/// A person may be waiting for the first list of files. So this ends after `patience` at the latest,
/// and the note goes less far back then.
async fn looked_back<H: History>(
    beside: Beside<'_, H>,
    newest: &Checked,
    patience: Duration,
) -> Box<Remembered> {
    let mut look = LookBack::new(beside.log(), newest);
    let end = tokio::time::Instant::now() + patience;
    while let log::Step::Open(entry) = look.step() {
        let opened = beside.opened(&entry);
        match tokio::time::timeout_at(end, opened).await {
            Ok(opened) => look.give(opened.as_ref().map(Vec::as_slice)),
            Err(_) => break,
        }
    }
    boxed(|| look.remember())
}

/// The restore to a copy without any entry of this space, when the files of this device stand on an
/// entry from before it. An entry that names this restore was made after it, and no restore explains
/// that one is missing.
fn lost_with_all<H>(beside: Beside<'_, H>, ours: Option<&Ours>) -> Option<RestoreEpoch> {
    let (restore, on) = (beside.restore?, ours?.on()?);
    match restore.log(&beside.space)? {
        LogEnd::Empty => Some(restore.epoch()).filter(|epoch| on.restore_epoch() < *epoch),
        LogEnd::Entry { .. } => None,
    }
}

/// Whether the notices of earlier restores are needed: an entry of this device is from before the
/// newest restore, and the head points to another one.
///
/// They are asked for before anything is measured, because the answer without them does not always
/// show that one is missing. Example: restore 1 went back to entry 90, this device stands on 97 and
/// was off, and restore 2 went back to 99. The notice of restore 2 does not say why 97 is gone. When
/// the storage does not have 96 any more either, the answer would be "not known", for ever.
fn needs_earlier_restores(
    newest: &VerifiedRestore,
    memory: &Memory,
    shown: &Shown,
    ours: Option<&Ours>,
) -> bool {
    let Shown::Head { head: Ok(head), .. } = shown else {
        return false;
    };
    let seen = memory.newest().map(|newest| &newest.entry);
    let on = ours.and_then(Ours::on);
    let tried = memory.tried(on).iter().map(|tried| &tried.entry);
    let mut entries = seen.into_iter().chain(on).chain(tried);
    entries.any(|entry| entry.restore_epoch() < newest.epoch() && entry.entry() != head.entry())
}

/// An entry that this device has sent for its work and that is in the history of the storage.
struct Arrived {
    entry: EntryRef,
    /// What the device has when that is so.
    ours: Ours,
}

/// Whether an entry that this device has sent for its work is in the history of `theirs`.
///
/// Example: Anna adds `2.txt` after entry 1, and the answer to her entry 2 gets lost. Her program goes
/// on by entry 1. She deletes `2.txt`, and then the storage shows entry 2. Measured from entry 1 that
/// is a new file of somebody else, and it would come back. Her work stands on entry 2: she had the file,
/// and has deleted it.
///
/// Only what was sent after the same entry as the work of now can be meant. Without that question a
/// file is lost another way: Anna adds `2.txt`, Bob deletes it, she takes that, and puts the file back.
/// Her files are the same as in her entry 2, which has arrived long ago, and still nobody has the file.
///
/// And only an entry of which the caller has not heard that it is there. Example: Anna's program sends
/// entry 2 with `2.txt` and hears "yes". Then she gets the folder of the program back from the backup of
/// yesterday, and it goes on by entry 1 again. It has never had `2.txt` now, and a client that said "you
/// have deleted it" would delete it for everybody. Only when the files are those of the entry itself it
/// does not matter: then a crash has come between the answer and the disk.
async fn arrived<H: History>(
    beside: Beside<'_, H>,
    memory: &Memory,
    ours: Option<&Ours>,
    theirs: &Checked,
) -> Result<Option<Box<Arrived>>, Halt> {
    let Some(Ours::Unsent { after, root }) = ours else {
        return Ok(None);
    };
    for tried in memory.tried(after.as_ref()) {
        let Tried { entry, told, .. } = tried;
        let is_the_same_work = tried.root == *root;
        if *told == Told::ItIsThere && !is_the_same_work {
            continue;
        }
        if let Walked::Yes(_) = Box::pin(walked(beside, entry, theirs)).await? {
            return Ok(Some(boxed(|| Arrived {
                entry: *entry.entry(),
                ours: if is_the_same_work {
                    Ours::At(entry.clone())
                } else {
                    Ours::Unsent {
                        after: Some(entry.clone()),
                        root: *root,
                    }
                },
            })));
        }
    }
    Ok(None)
}

/// Measures what a node shows, and changes nothing: the note as it is to be from now on, and what
/// the head is for this device. `empty` says whether it counts that a space has no head.
/// `patience` is for the entries that a new device only notes.
///
/// It only fetches and compares. What comes out is put together by [`no_head`] and [`Measure::result`],
/// which wait for nothing.
async fn weigh<H: History>(
    beside: Beside<'_, H>,
    memory: &Memory,
    shown: &Shown,
    empty: Result<(), NoWord>,
    ours: Option<&Ours>,
    patience: Duration,
) -> Measured {
    let Beside { space, restore, .. } = beside;
    let memory = &*boxed(|| memory.settled(ours));
    let mut weighed = memory.weigh(shown, restore, space);
    let Shown::Head {
        number,
        value,
        head,
        ..
    } = *shown
    else {
        // First what this device knows by itself: a space that had a head has not become a new one.
        let weighed = weighed?;
        empty.map_err(|why| Halt::Unsure(Unsure::NothingYet(why)))?;
        return Ok(no_head(beside, memory, weighed, ours));
    };
    // When the note and the entry are both against it, the note is the better reason: it is what
    // this device knows by itself.
    let because = |halt| match weighed {
        Err(why) => Halt::from(why),
        Ok(_) => halt,
    };
    let named = match head {
        Ok(head) => *head.entry(),
        Err(why) => {
            let number = EntryNumber::new(number.get()).unwrap_or(EntryNumber::FIRST);
            return Err(because(Halt::Unsure(Unsure::Entry { number, why })));
        }
    };
    let taken = Box::pin(fetched(beside, &named, head)).await;
    let taken = taken.map_err(because)?;
    let theirs = taken.entry();

    // After an announced restore too. The head alone does not show whether the history goes on from
    // the copy, or leaves out what is in there.
    let newest = memory.newest();
    let newest_is = match newest {
        Some(newest) => {
            let came = Box::pin(came_from(beside, &newest.entry, theirs)).await;
            Some(came.map_err(because)?)
        }
        None => None,
    };
    let became = newest_is.as_ref().map(|came| &came.ours);
    if let Some(Became::False(_)) = became {
        // The number of a head whose entry does not count is no number to hold on to: honest people
        // may have written another entry with the same one. That of an entry that was lost still
        // counts, because after a restore the storage goes on above it.
        weighed = memory.without_newest().weigh(shown, restore, space);
    }
    let mut weighed = weighed?;
    if let Some(Became::Lost { epoch, .. } | Became::Misled(Misled { epoch, .. })) = became {
        weighed.open = weighed.open.max(Some(*epoch));
    }

    let arrived = Box::pin(arrived(beside, memory, ours, theirs)).await?;
    let ours = arrived.as_ref().map(|arrived| &arrived.ours).or(ours);
    let on = ours.and_then(Ours::on);
    let is_newest = |on: &Remembered| newest.is_some_and(|it| it.entry.entry() == on.entry());
    let older_is = match on {
        // The files of this device are older than its note, after a crash between the two. Or the
        // note was lost with the folder, and then what the program has written down stands for it.
        // Older files have nothing from a false entry in the note, and so the step does not name it.
        Some(on) if !is_newest(on) => Some(Box::pin(came_from(beside, on, theirs)).await?),
        Some(_) | None => None,
    };
    let note = match newest_is.as_ref().or(older_is.as_ref()) {
        Some(came) => boxed(|| came.note.clone()),
        None => Box::pin(looked_back(beside, theirs, patience)).await,
    };
    let measure = Measure {
        space,
        number,
        value,
        taken: &taken,
        note,
        weighed,
        on_is: on.and(older_is.or(newest_is)),
        ours,
        arrived: arrived.as_ref().map(|arrived| arrived.entry),
    };
    Ok(measure.result(memory))
}

/// What it is for this device that the space has no head.
fn no_head<H>(
    beside: Beside<'_, H>,
    memory: &Memory,
    mut weighed: Weighed,
    ours: Option<&Ours>,
) -> (Box<Memory>, Box<Accepted>) {
    if let Some(epoch) = lost_with_all(beside, ours) {
        weighed.open = Some(epoch);
    }
    let accepted = Accepted {
        base: Base::empty(beside.space, weighed.epoch),
        theirs: None,
        open: weighed.open,
        stands: Stands::Sound(Common::Nothing),
        ours: ours.cloned(),
        arrived: None,
        under_way: memory.under_way(ours),
    };
    let after = memory.after(weighed, None);
    (Box::new(after), Box::new(accepted))
}

/// All that was found out about a head that this device takes.
struct Measure<'a> {
    space: SpaceId,
    number: Version,
    value: Hash48,
    taken: &'a Taken,
    /// What this device writes down about its entry.
    note: Box<Remembered>,
    weighed: Weighed,
    /// The entry on which the files of this device stand. None: they stand on none.
    on_is: Option<Box<Came>>,
    ours: Option<&'a Ours>,
    arrived: Option<EntryRef>,
}

impl Measure<'_> {
    /// The note as it is to be from now on, and what the head is for this device.
    fn result(self, memory: &Memory) -> (Box<Memory>, Box<Accepted>) {
        let Measure {
            space,
            number,
            value,
            taken,
            note,
            mut weighed,
            on_is,
            ours,
            arrived,
        } = self;
        // The note may know of a restore already, and the files are from before it. So what the
        // storage lost was not offered again yet.
        let stands = match on_is.map(|came| came.ours) {
            None => Stands::Sound(Common::Nothing),
            Some(Became::There) => Stands::Sound(Common::Ours),
            Some(Became::False(fell)) => Stands::Fell(fell),
            Some(Became::Lost {
                epoch,
                common,
                deletions,
            }) => {
                weighed.open = weighed.open.max(Some(epoch));
                Stands::Sound(match common {
                    Some(entry) => Common::Entry { entry, deletions },
                    None => Common::Nothing,
                })
            }
            Some(Became::Misled(misled)) => {
                weighed.open = weighed.open.max(Some(misled.epoch));
                Stands::Misled(misled)
            }
        };
        let at = At {
            number,
            value,
            entry: *note,
        };
        let mut after = memory.after(weighed, Some(at.clone()));
        if let (Some(entry), Some(Ours::At(_))) = (&arrived, ours) {
            after = after.told(entry);
        }
        let accepted = Accepted {
            base: Base::at(space, at, taken.next()),
            theirs: Some(taken.entry().clone()),
            open: weighed.open,
            stands,
            ours: ours.cloned(),
            arrived,
            under_way: memory.under_way(ours),
        };
        (Box::new(after), Box::new(accepted))
    }
}

/// Whether this device is the reason, and not the storage.
fn is_about_us(why: &NotDone) -> bool {
    matches!(why, NotDone::Stopped | NotDone::Disk(_))
}

/// When the entry that the member list names is missing, nothing that was shown is false. It is only
/// old.
fn behind(halt: Halt) -> Halt {
    match halt {
        Halt::Refused(Refusal::Entry(log::Refusal::Behind { shown, named })) => {
            Halt::Unsure(Unsure::Behind { shown, named })
        }
        halt => halt,
    }
}

/// What the caller hears when the head cannot be looked at after a `head_set`. "No node" alone would
/// say that nothing was done, and so would a refusal: it is about the question for the head, and not
/// about the entry that got lost.
fn after_lost(attempts: &Attempts, why: NotDone) -> NotDone {
    match (attempts.lost(), why) {
        (Some(lost), NotDone::Refused(_)) => NotDone::Unknown(lost),
        (_, why) => attempts.over(why),
    }
}

/// The head of an answer. The hash that the node names has to be that of the bytes that it sent.
fn shown(head: HeadNow, body: Vec<u8>) -> Result<Shown, Lost> {
    let (number, hash, restores) = match head {
        HeadNow::Never { restores } => return Ok(Shown::Nothing { restores }),
        HeadNow::At {
            number,
            hash,
            restores,
        } => (number, hash, restores),
    };
    if HeadValue::new(body.clone()).hash() != hash {
        return Err(Lost::Odd);
    }
    let of_entry = EntryNumber::new(number.get()).ok_or(Lost::Odd)?;
    Ok(Shown::Head {
        number: Version::new(number.get()).ok_or(Lost::Odd)?,
        value: hash,
        restores,
        head: ShownHead::from_server(of_entry, restores, &body),
    })
}
