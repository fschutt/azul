//! The head a device pins and never lets go backwards (planning/architecture.md section 5.9 "each
//! device remembers the newest head it has seen and refuses an older one, so history cannot be
//! rolled back"; section 5.13 "A head never goes backwards. A device refuses a space head older than
//! the newest it has seen. The only way back is a restore"; section 6.10 S15 and V3 "a restore is
//! announced"; build unit S17, lane W1-S17a).
//!
//! [`HeadPin`] is a device's memory of the chains it follows: per chain, the newest validly signed
//! head it was offered, and the newest restore epoch it accepted (the FLOOR). [`HeadPin::offer`] is
//! the one door for a head: it checks the signature through the [`HeadVerifier`], then the head's
//! restore epoch against the floor, then the position.
//!
//! | what is offered | verdict | the pin |
//! |---|---|---|
//! | a head whose signature does not verify | `BadSignature` | unchanged |
//! | a head signed in a restore epoch below the floor | `Refused(BelowRestoreEpoch)`, an alarm | unchanged |
//! | a head of a chain not pinned yet | `Advanced` | pins it |
//! | a head above the pinned position | `Advanced` | moves up |
//! | the pinned head again | `Unchanged` | unchanged |
//! | another hash at the pinned position | `Fork(alarm)` | KEEPS the old head |
//! | a head below the pinned position | `RefusedOlder` | unchanged |
//!
//! The only way down is a restore announcement: [`crate::reanchor`] sets the pins its signed record
//! lists (the spec is `azul-storage/src/restore.rs`, a drive's counter against the restore epoch) and
//! raises the floor to the record's epoch. THE FLOOR is what makes the way down one way: after a
//! restore, the heads of the lost timeline (signed in an older epoch, validly, before the restore)
//! can no longer advance a re-anchored pin (X-DELTA-W1S17A-3). A head of a HIGHER epoch than the
//! floor is an ordinary head (the device has not been announced that restore yet): it is judged by
//! its position, and the floor does not move until the record arrives. A device born after a
//! restore starts at the current epoch ([`HeadPin::starting_at`]) so that an old announcement
//! never excuses a later unannounced rollback.
//!
//! THE TWO NEW HEADS ([`HeadPin::offer_team`], [`HeadPin::offer_space`]) go by one stricter rule: numbers and
//! hashes are compared only when both heads know the same newest restore. An example. The storage was set back
//! from entry 10 to entry 6, and four people have written since. The head says 10 again, with another hash. That
//! is no fork: the device has not seen the record of the restore yet, asks for it, and moves when it is there.
//!
//! THE NUMBER OF A RESTORE counts only when this device has read its record, which the map key signed. That holds
//! for the first head of a list too. Otherwise somebody with the key of the metadata group alone could write the
//! number 2^64 into one head, and every honest head after it would be refused for good.
//!
//! THE HEAD OF A SPACE says two things: where its member list is, and where its files are. Both have to go
//! forward, each with its own numbers.
//!
//! | list | files | verdict of `offer_space` | the pin |
//! |---|---|---|---|
//! | – | one number after one restore, two hashes | `FilesFork(alarm)` | unchanged |
//! | – | a restore whose record says that it set back another space | `Refused(RestoreOfAnotherList)`, an alarm | unchanged |
//! | refused, see above | – | as above | unchanged |
//! | the same or later | a restore of the space whose record was not read | `Refused(RestoreNotSeen)` | unchanged |
//! | the same or later | earlier | `OlderFiles`, no alarm | unchanged |
//! | later | the same or later | `Advanced` | moves up |
//! | the same | later | `FilesAdvanced` | moves up |
//! | the same | the same | `Unchanged` | keeps the head that was signed last |

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{Beside, Place};
use azlin_seams::{mutant, AccountId, ChainSeq, RestoreEpoch, SpaceId, Stamp};

use crate::entry::{Alarm, ChainId, Head, HeadVerifier, SignedHead};
use crate::heads::{LastEntry, SpaceHead, SpaceLog, TeamHead};
use crate::link::RefusalClass;
use crate::restore::{LogEnd, RestoreRecord, RowName};
use crate::restores::Restores;
use crate::signed::{DocumentRefusal, DocumentVerifier, Signed};

/// The most chains one pin follows unless it is given another bound (a device follows its
/// account's team log and its spaces: the limit of watched spaces is 20,000).
///
/// Implements planning/architecture.md section 1.4 rule 4 (everything has a limit, stated up front).
///
/// Caller: `HeadPin::new`.
pub const MAX_PINNED_CHAINS: usize = 100_000;

/// What the pin holds of one chain.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Pinned {
    /// The newest validly signed head offered.
    Signed(SignedHead),
    /// The newest head of a team log.
    Team(Signed<TeamHead>),
    /// The newest head of a space.
    Space(Signed<SpaceHead>),
    /// A position that a restore set: no signed head of it is held.
    Anchored {
        /// The position.
        head: Head,
        /// The number of the restore.
        restore: RestoreEpoch,
        /// Where the files were in the head that was held before; `None` for a team log. A server gains nothing
        /// by a restore of the lists: it still cannot show older files.
        files: Option<SpaceLog>,
    },
}

impl Pinned {
    fn head(&self) -> Head {
        match self {
            Pinned::Signed(signed) => signed.head,
            Pinned::Team(signed) => signed.told().head(),
            Pinned::Space(signed) => signed.told().head(),
            Pinned::Anchored { head, .. } => *head,
        }
    }

    /// The newest restore that whoever set this position knew.
    fn restores(&self) -> RestoreEpoch {
        match self {
            Pinned::Signed(signed) => signed.epoch,
            Pinned::Team(signed) => signed.told().place.restores,
            Pinned::Space(signed) => signed.told().place.restores,
            Pinned::Anchored { restore, .. } => *restore,
        }
    }

    /// Where the files are; `None` for a team log, and when no head of the space has said it yet.
    fn files(&self) -> Option<SpaceLog> {
        match self {
            Pinned::Space(signed) => Some(signed.told().log),
            Pinned::Anchored { files, .. } => *files,
            Pinned::Signed(_) | Pinned::Team(_) => None,
        }
    }

    /// When the metadata group signed it; `None` for a position that a restore set.
    fn signed_at(&self) -> Option<Stamp> {
        match self {
            Pinned::Signed(signed) => Some(signed.signed_at),
            Pinned::Team(signed) => Some(signed.told().signed),
            Pinned::Space(signed) => Some(signed.told().signed),
            Pinned::Anchored { .. } => None,
        }
    }

    fn place(&self) -> Place {
        let head = self.head();
        Place {
            seq: head.seq,
            hash: head.hash,
            restores: self.restores(),
        }
    }
}

/// How a list or the files of a head that is not refused lie to what is pinned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// At the same place.
    Same,
    /// Further on, or nothing was known yet.
    Up,
}

/// The restore that raised the floor to where it is, and the chains whose row the pin has had since.
/// The rows of a restore can come one after the other, and each of them counts once.
#[derive(Clone, Debug)]
pub(crate) struct Followed {
    record: RestoreRecord,
    chains: BTreeSet<ChainId>,
}

impl Followed {
    /// The record of the restore.
    pub(crate) fn record(&self) -> &RestoreRecord {
        &self.record
    }

    /// Whether the row of `chain` was there already.
    pub(crate) fn has(&self, chain: &ChainId) -> bool {
        self.chains.contains(chain)
    }
}

/// Why a head is refused on grounds other than its signature and its position.
///
/// Implements planning/architecture.md section 6.10 V3 (a restore is announced)
/// and section 5.13 (the only way back is a restore).
///
/// Caller: `PinVerdict::Refused`; the sync client reacts to its class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
pub enum HeadRefusal {
    /// The head was signed in a restore epoch below the newest restore this device accepted: a head
    /// of the lost timeline, however validly it is signed.
    #[error("the head is of restore epoch {head}, below the epoch {floor} this device accepted")]
    BelowRestoreEpoch {
        /// The restore epoch the head was signed in.
        head: RestoreEpoch,
        /// The newest restore epoch this device accepted.
        floor: RestoreEpoch,
    },
    /// The head knows a restore, of the list or of the files, that this device has read no record of, or no row
    /// of it for this list. Whether the head is right cannot be said yet, so nobody is accused. The device asks
    /// for the signed record and offers the head again.
    #[error("the head knows the restore {head}, and this device only {known}")]
    RestoreNotSeen {
        /// The newest restore that the head knows.
        head: RestoreEpoch,
        /// The newest restore that this device knows for them.
        known: RestoreEpoch,
    },
    /// The head knows a restore of the list or of the files, and the signed record of it, which this device has read,
    /// says that it set back another space. Whoever wrote the head has the key of the metadata group and lies. There is
    /// no other record to ask for.
    #[error("the head knows the restore {head}, which set back another space")]
    RestoreOfAnotherList {
        /// The restore that the head names.
        head: RestoreEpoch,
    },
}

impl HeadRefusal {
    /// What to do about the refusal: a head of the lost timeline offered after the device accepted
    /// the restore is a replay of what the restore removed: an `Alarm`. So is a restore that was one of another list.
    /// A restore that this device has not seen yet is none.
    pub fn class(&self) -> RefusalClass {
        match self {
            HeadRefusal::BelowRestoreEpoch { .. } | HeadRefusal::RestoreOfAnotherList { .. } => {
                RefusalClass::Alarm
            }
            HeadRefusal::RestoreNotSeen { .. } => RefusalClass::Refuse,
        }
    }

    /// The alarm to raise for this refusal on `chain`, if it is one.
    pub fn alarm(&self, chain: ChainId) -> Option<Alarm> {
        match *self {
            HeadRefusal::BelowRestoreEpoch { head, floor } => Some(Alarm::BelowRestoreEpoch {
                chain,
                got: head,
                floor,
            }),
            HeadRefusal::RestoreOfAnotherList { head } => Some(Alarm::RestoreOfAnotherList {
                chain,
                restore: head,
            }),
            HeadRefusal::RestoreNotSeen { .. } => None,
        }
    }
}

/// What the pin decided about an offered head.
///
/// Implements planning/architecture.md section 5.9 and section 5.13 (a head never goes backwards;
/// a fork is refused and alarmed) and section 6.10 V3 (a restore is announced).
///
/// Caller: `HeadPin::offer`; S16a's head guard and the sync client react to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PinVerdict {
    /// The head is newer than the pinned one (or the first of its chain): it is pinned now.
    Advanced,
    /// The member list is where it was, and the files are further on: the head is pinned now.
    FilesAdvanced,
    /// The pinned head again: the position is unchanged.
    Unchanged,
    /// The head is older than the pinned one: refused, the pin stays. `newest` is the pinned
    /// position.
    RefusedOlder {
        /// The pinned position.
        newest: ChainSeq,
    },
    /// The files in the head lie before the ones that this device knows: refused, the pin stays. Nobody is
    /// accused, because a server that is a minute behind has such a head too. The device asks another one.
    OlderFiles {
        /// Where the files are in the offered head.
        got: SpaceLog,
    },
    /// Another hash at the pinned position: refused and alarmed, the pin keeps the old head.
    Fork(Alarm),
    /// The files in the head and the ones that this device knows are two histories: refused and alarmed, the pin
    /// keeps the old head.
    FilesFork(Alarm),
    /// The head's signature does not verify (or the verifier cannot check it): refused, ignored.
    BadSignature,
    /// The head is about another account or space than the one that was asked for: refused, ignored.
    OtherList,
    /// The head is refused for its restore epoch: the lost timeline, or a restore that this device has not
    /// seen. The pin stays.
    Refused(HeadRefusal),
    /// The pin follows as many chains as it may and this head is of another one.
    Full,
}

impl PinVerdict {
    /// The alarm to raise for the head of `chain`, if the verdict is one: a fork, or a head of the
    /// lost timeline.
    pub fn alarm(&self, chain: &ChainId) -> Option<Alarm> {
        match self {
            PinVerdict::Fork(alarm) | PinVerdict::FilesFork(alarm) => Some(*alarm),
            PinVerdict::Refused(refusal) => refusal.alarm(*chain),
            PinVerdict::Advanced
            | PinVerdict::FilesAdvanced
            | PinVerdict::Unchanged
            | PinVerdict::RefusedOlder { .. }
            | PinVerdict::OlderFiles { .. }
            | PinVerdict::BadSignature
            | PinVerdict::OtherList
            | PinVerdict::Full => None,
        }
    }
}

/// A device's memory of the heads it has seen. It never goes backwards: the pinned position of a
/// chain is the largest position of the validly signed heads offered (of the epochs it accepts),
/// until a signed restore record re-anchors it; and it never goes back into the lost timeline of a
/// restore: the floor is the newest restore epoch accepted.
///
/// Implements planning/architecture.md section 5.9 ("each device remembers the newest head it has
/// seen and refuses an older one"), section 5.13 (a head never goes backwards) and section 6.10 V3
/// (a restore is announced).
///
/// One pin follows the chains of one metadata group. The number of a restore belongs to that group: a guest
/// whose own account lies with another group keeps a second pin for the spaces that he visits there.
///
/// Caller: the device's sync and team-log clients (CHAIN-GLUE), `compare_peer`, `reanchor`.
#[derive(Clone, Debug)]
pub struct HeadPin {
    pinned: BTreeMap<ChainId, Pinned>,
    restore_epoch: RestoreEpoch,
    /// None before the first restore, and for a device that was born after the newest one.
    followed: Option<Followed>,
    max_chains: usize,
}

impl Default for HeadPin {
    fn default() -> HeadPin {
        HeadPin::new()
    }
}

impl HeadPin {
    /// An empty memory with the default bound ([`MAX_PINNED_CHAINS`]), at the restore epoch 0.
    pub fn new() -> HeadPin {
        HeadPin::with_limit(MAX_PINNED_CHAINS)
    }

    /// An empty memory that follows at most `max_chains` chains.
    pub fn with_limit(max_chains: usize) -> HeadPin {
        HeadPin {
            pinned: BTreeMap::new(),
            restore_epoch: RestoreEpoch::ZERO,
            followed: None,
            max_chains,
        }
    }

    /// An empty memory of a device born (or reset) after the restore announced with `restore_epoch`:
    /// it starts at that epoch, so an older announcement never excuses a later unannounced
    /// rollback, and a head of the lost timeline is refused from the first.
    pub fn starting_at(restore_epoch: RestoreEpoch) -> HeadPin {
        HeadPin {
            restore_epoch,
            ..HeadPin::new()
        }
    }

    /// Offers a head: its signature is checked by `v`, then its restore epoch against the floor,
    /// then its position against the pin (see the module).
    pub fn offer(&mut self, h: SignedHead, v: &dyn HeadVerifier) -> PinVerdict {
        if !mutant!("chain_pin_skips_signature_check") && v.verify_head(&h).is_err() {
            return PinVerdict::BadSignature;
        }
        // The lost timeline: a head signed before the restore this device accepted. It may be
        // newer than the position the restore re-anchored to; it is no way forward.
        if h.epoch < self.restore_epoch && !mutant!("chain_pin_epoch_floor_off") {
            return PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
                head: h.epoch,
                floor: self.restore_epoch,
            });
        }
        let chain = h.head.chain;
        let Some(current) = self.pinned.get(&chain) else {
            if self.pinned.len() >= self.max_chains {
                return PinVerdict::Full;
            }
            self.pinned.insert(chain, Pinned::Signed(h));
            return PinVerdict::Advanced;
        };
        let have = current.head();
        if h.head.seq > have.seq {
            self.pinned.insert(chain, Pinned::Signed(h));
            return PinVerdict::Advanced;
        }
        if h.head.seq < have.seq {
            if mutant!("chain_pin_accepts_older") {
                self.pinned.insert(chain, Pinned::Signed(h));
                return PinVerdict::Advanced;
            }
            return PinVerdict::RefusedOlder { newest: have.seq };
        }
        // The same position.
        if h.head.hash != have.hash && !mutant!("chain_pin_fork_unchecked") {
            return PinVerdict::Fork(Alarm::Fork {
                chain,
                seq: have.seq,
                have: have.hash,
                got: h.head.hash,
            });
        }
        // The same head again. A position a restore record set gains its signed copy; the pinned
        // position is unchanged either way.
        if matches!(current, Pinned::Anchored { .. }) && h.head.hash == have.hash {
            self.pinned.insert(chain, Pinned::Signed(h));
        }
        PinVerdict::Unchanged
    }

    /// Offers the head of the log of a team, the one of `account`: first whether it is about this account and
    /// signed, then the number of the newest restore, then its position (see the module).
    ///
    /// `known` holds the records of the restores that this device has read, of the metadata group of this pin.
    pub fn offer_team(
        &mut self,
        account: AccountId,
        head: Signed<TeamHead>,
        known: &Restores,
        by: DocumentVerifier<'_>,
    ) -> PinVerdict {
        let (chain, place) = match head.check(account, by) {
            Ok(says) => (says.chain(), says.place),
            Err(refusal) => return refused(refusal),
        };
        let list = self.judge_place(chain, place, known);
        self.take(chain, list, Ok(Step::Same), Pinned::Team(head))
    }

    /// Offers the head of a space, as [`HeadPin::offer_team`]: its member list and its files (see the module).
    pub fn offer_space(
        &mut self,
        account: AccountId,
        space: SpaceId,
        head: Signed<SpaceHead>,
        known: &Restores,
        by: DocumentVerifier<'_>,
    ) -> PinVerdict {
        let (chain, place, log) = match head.check(account, space, by) {
            Ok(says) => (says.chain(), says.place, says.log),
            Err(refusal) => return refused(refusal),
        };
        let list = self.judge_place(chain, place, known);
        let files = self.judge_files(space, log, known);
        self.take(chain, list, files, Pinned::Space(head))
    }

    /// The place of a list in a head whose signature was checked, against the pinned one.
    fn judge_place(
        &self,
        chain: ChainId,
        offered: Place,
        known: &Restores,
    ) -> Result<Step, PinVerdict> {
        // A head from before a restore that this device has accepted. It holds for a chain that is not pinned yet
        // as well.
        if offered.restores < self.restore_epoch && !mutant!("chain_pin_place_floor_off") {
            return Err(PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
                head: offered.restores,
                floor: self.restore_epoch,
            }));
        }
        let list = RowName::Chain(chain);
        let Some(pinned) = self.pinned.get(&chain) else {
            // The first head of a list. The record of its restore needs no row for the list: a space that was made
            // after the restore has none.
            let read = offered.restores <= self.restore_epoch
                || known.is_about(&list, offered.restores)
                || mutant!("chain_pin_first_head_sets_the_restore");
            return if read {
                Ok(Step::Up)
            } else {
                Err(not_followed(
                    known,
                    &list,
                    offered.restores,
                    self.restore_epoch,
                ))
            };
        };
        let have = pinned.place();
        match offered.beside(&have) {
            Beside::After => Ok(Step::Up),
            Beside::Same => Ok(Step::Same),
            Beside::Before => Err(PinVerdict::RefusedOlder { newest: have.seq }),
            Beside::OtherHash => Err(PinVerdict::Fork(Alarm::Fork {
                chain,
                seq: have.seq,
                have: have.hash,
                got: offered.hash,
            })),
            Beside::EarlierRestore => Err(PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
                head: offered.restores,
                floor: have.restores,
            })),
            Beside::LaterRestore => {
                Err(not_followed(known, &list, offered.restores, have.restores))
            }
        }
    }

    /// The files in a head whose signature was checked, against the newest state of them that this device knows:
    /// the one in the pinned head, or the one that a later restore has a row for.
    fn judge_files(
        &self,
        space: SpaceId,
        got: SpaceLog,
        known: &Restores,
    ) -> Result<Step, PinVerdict> {
        if mutant!("chain_pin_files_not_compared") {
            return Ok(Step::Same);
        }
        let list = RowName::Log(space);
        let held = self.files(space);
        let held_after = held.map(|files| files.restores());
        // `None` is below every number.
        let later = known
            .newest(&list)
            .filter(|restore| Some(restore.epoch()) > held_after);
        let (have, after) = match later {
            Some(restore) => {
                let number = restore.epoch();
                let row = match restore.log(&space) {
                    Some(LogEnd::Entry {
                        number: entry,
                        hash,
                    }) => Some(SpaceLog::At {
                        entry: LastEntry {
                            number: entry,
                            hash,
                        },
                        restores: number,
                    }),
                    // The restore left no entry. The row does not say which number the next one gets.
                    Some(LogEnd::Empty) | None => None,
                };
                (row, Some(number))
            }
            None => (held, held_after),
        };
        let Some(have) = have else {
            let says = got.restores();
            return match after {
                Some(after) if says < after => Err(PinVerdict::OlderFiles { got }),
                Some(after) if says == after => Ok(Step::Up),
                Some(after) => Err(not_followed(known, &list, says, after)),
                // Nothing is known of the files yet.
                None if says == RestoreEpoch::ZERO
                    || known.is_about(&list, says)
                    || mutant!("chain_pin_first_files_set_the_restore") =>
                {
                    Ok(Step::Up)
                }
                None => Err(not_followed(known, &list, says, RestoreEpoch::ZERO)),
            };
        };
        match got.beside(&have) {
            Beside::Same => Ok(Step::Same),
            Beside::After => Ok(Step::Up),
            Beside::Before | Beside::EarlierRestore => Err(PinVerdict::OlderFiles { got }),
            Beside::OtherHash => Err(PinVerdict::FilesFork(Alarm::FilesFork { space, have, got })),
            Beside::LaterRestore => {
                Err(not_followed(known, &list, got.restores(), have.restores()))
            }
        }
    }

    /// Pins the head, when neither its list nor its files are refused.
    fn take(
        &mut self,
        chain: ChainId,
        list: Result<Step, PinVerdict>,
        files: Result<Step, PinVerdict>,
        head: Pinned,
    ) -> PinVerdict {
        // Two histories of the files are proven by the two heads alone, and a restore of another space by its record,
        // wherever the list is.
        if let Err(refusal) = files {
            if refusal.alarm(&chain).is_some() {
                return refusal;
            }
        }
        let (list, files) = match (list, files) {
            (Ok(list), Ok(files)) => (list, files),
            (Err(refusal), _) | (Ok(_), Err(refusal)) => return refusal,
        };
        let pinned = self.pinned.get(&chain);
        if pinned.is_none() && self.pinned.len() >= self.max_chains {
            return PinVerdict::Full;
        }
        // Of two heads that say the same the one that was signed last stays. A position that a restore set gets its
        // signed head now.
        let newer = pinned.is_none_or(|pinned| head.signed_at() >= pinned.signed_at());
        let (verdict, moves) = match (list, files) {
            (Step::Up, Step::Same | Step::Up) => (PinVerdict::Advanced, true),
            (Step::Same, Step::Up) => (PinVerdict::FilesAdvanced, true),
            (Step::Same, Step::Same) => (PinVerdict::Unchanged, newer),
        };
        if moves {
            self.pinned.insert(chain, head);
        }
        verdict
    }

    /// The pinned head of `chain`.
    pub fn head(&self, chain: &ChainId) -> Option<Head> {
        self.pinned.get(chain).map(Pinned::head)
    }

    /// The pinned position of `chain`.
    pub fn seq(&self, chain: &ChainId) -> Option<ChainSeq> {
        self.head(chain).map(|head| head.seq)
    }

    /// The newest signed head of `chain` the device holds, to hand to a peer; `None` when the
    /// chain is not pinned or its position was set by a restore record only.
    pub fn signed_head(&self, chain: &ChainId) -> Option<&SignedHead> {
        match self.pinned.get(chain) {
            Some(Pinned::Signed(signed)) => Some(signed),
            Some(Pinned::Team(_) | Pinned::Space(_) | Pinned::Anchored { .. }) | None => None,
        }
    }

    /// The pinned place of `chain`: its position, and the newest restore that whoever set it knew.
    pub fn place(&self, chain: &ChainId) -> Option<Place> {
        self.pinned.get(chain).map(Pinned::place)
    }

    /// The newest signed head of the log of this team, to hand to another device of the account.
    pub fn team_head(&self, account: AccountId) -> Option<&Signed<TeamHead>> {
        match self.pinned.get(&ChainId::team_log(account)) {
            Some(Pinned::Team(signed)) => Some(signed),
            Some(Pinned::Signed(_) | Pinned::Space(_) | Pinned::Anchored { .. }) | None => None,
        }
    }

    /// The newest signed head of this space, to hand to another device of the account.
    pub fn space_head(&self, space: SpaceId) -> Option<&Signed<SpaceHead>> {
        match self.pinned.get(&ChainId::space(space)) {
            Some(Pinned::Space(signed)) => Some(signed),
            Some(Pinned::Signed(_) | Pinned::Team(_) | Pinned::Anchored { .. }) | None => None,
        }
    }

    /// Where the files of this space are, as far as a head has said it.
    pub(crate) fn files(&self, space: SpaceId) -> Option<SpaceLog> {
        self.pinned
            .get(&ChainId::space(space))
            .and_then(Pinned::files)
    }

    /// The position of `chain` and the newest restore that its signed head knew; `None` when nothing is pinned
    /// or a restore set the position.
    pub(crate) fn signed_position(&self, chain: &ChainId) -> Option<(Head, RestoreEpoch)> {
        match self.pinned.get(chain) {
            Some(Pinned::Anchored { .. }) | None => None,
            Some(pinned) => Some((pinned.head(), pinned.restores())),
        }
    }

    /// The signed heads the device holds, one per chain, in chain order: what it sends a peer when
    /// devices of one account meet.
    pub fn signed_heads(&self) -> impl Iterator<Item = &SignedHead> {
        self.pinned.values().filter_map(|pinned| match pinned {
            Pinned::Signed(signed) => Some(signed),
            Pinned::Team(_) | Pinned::Space(_) | Pinned::Anchored { .. } => None,
        })
    }

    /// The newest restore epoch this device accepted: the floor of the heads it takes.
    pub fn restore_epoch(&self) -> RestoreEpoch {
        self.restore_epoch
    }

    /// How many chains are pinned.
    pub fn len(&self) -> usize {
        self.pinned.len()
    }

    /// Whether no chain is pinned.
    pub fn is_empty(&self) -> bool {
        self.pinned.is_empty()
    }

    /// The most chains this pin follows.
    pub fn limit(&self) -> usize {
        self.max_chains
    }

    /// Sets the position of a chain from a signed restore record (the one way a pin goes back).
    pub(crate) fn anchor(&mut self, head: Head, restore: RestoreEpoch) {
        let files = self.pinned.get(&head.chain).and_then(Pinned::files);
        self.pinned.insert(
            head.chain,
            Pinned::Anchored {
                head,
                restore,
                files,
            },
        );
    }

    /// The restore that raised the floor to where it is.
    pub(crate) fn followed(&self) -> Option<&Followed> {
        self.followed.as_ref()
    }

    /// Raises the floor to the number of a verified restore, and notes that the rows of these chains
    /// were there.
    pub(crate) fn follow(
        &mut self,
        record: &RestoreRecord,
        chains: impl IntoIterator<Item = ChainId>,
    ) {
        let mut all = match self.followed.take() {
            Some(followed) if followed.record.epoch == record.epoch => followed.chains,
            Some(_) | None => BTreeSet::new(),
        };
        all.extend(chains);
        self.restore_epoch = record.epoch;
        self.followed = Some(Followed {
            record: record.clone(),
            chains: all,
        });
    }
}

/// The refusal of a head that knows the restore `head` of this list, of which this device follows only `follows`.
fn not_followed(
    known: &Restores,
    list: &RowName,
    head: RestoreEpoch,
    follows: RestoreEpoch,
) -> PinVerdict {
    if known.is_about_another(list, head) && !mutant!("chain_restore_of_another_space_is_asked_for")
    {
        return PinVerdict::Refused(HeadRefusal::RestoreOfAnotherList { head });
    }
    PinVerdict::Refused(HeadRefusal::RestoreNotSeen {
        head,
        known: follows,
    })
}

fn refused(why: DocumentRefusal) -> PinVerdict {
    match why {
        DocumentRefusal::OtherList => PinVerdict::OtherList,
        DocumentRefusal::NotSigned(_) => PinVerdict::BadSignature,
    }
}
