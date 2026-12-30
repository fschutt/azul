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

use std::collections::{BTreeMap, BTreeSet};

use azlin_regbase::{Beside, Place};
use azlin_seams::{mutant, AccountId, ChainSeq, RestoreEpoch, SpaceId, Stamp};

use crate::entry::{Alarm, ChainId, Head, HeadVerifier, SignedHead};
use crate::heads::{SpaceHead, TeamHead};
use crate::link::RefusalClass;
use crate::restore::RestoreRecord;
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
    /// A position that the signed record of the restore with this number set: no signed head of it is held.
    Anchored(Head, RestoreEpoch),
}

impl Pinned {
    fn head(&self) -> Head {
        match self {
            Pinned::Signed(signed) => signed.head,
            Pinned::Team(signed) => signed.says.head(),
            Pinned::Space(signed) => signed.says.head(),
            Pinned::Anchored(head, _) => *head,
        }
    }

    /// The newest restore that whoever set this position knew.
    fn restores(&self) -> RestoreEpoch {
        match self {
            Pinned::Signed(signed) => signed.epoch,
            Pinned::Team(signed) => signed.says.place.restores,
            Pinned::Space(signed) => signed.says.place.restores,
            Pinned::Anchored(_, restores) => *restores,
        }
    }

    /// When the metadata group signed it; `None` for a position that a restore set.
    fn signed_at(&self) -> Option<Stamp> {
        match self {
            Pinned::Signed(signed) => Some(signed.signed_at),
            Pinned::Team(signed) => Some(signed.says.signed),
            Pinned::Space(signed) => Some(signed.says.signed),
            Pinned::Anchored(..) => None,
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
    /// The head knows a restore that this device has read no record of, or no row of it for this chain.
    /// Whether the head is right cannot be said yet, so nobody is accused. The device asks for the signed
    /// record and offers the head again.
    #[error("the head knows the restore {head}, and this device only {known}")]
    RestoreNotSeen {
        /// The newest restore that the head knows.
        head: RestoreEpoch,
        /// The newest restore that this device knows for the chain.
        known: RestoreEpoch,
    },
}

impl HeadRefusal {
    /// What to do about the refusal: a head of the lost timeline offered after the device accepted
    /// the restore is a replay of what the restore removed: an `Alarm`. A restore that this device has not
    /// seen yet is none.
    pub fn class(&self) -> RefusalClass {
        match self {
            HeadRefusal::BelowRestoreEpoch { .. } => RefusalClass::Alarm,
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
    /// The pinned head again: the position is unchanged.
    Unchanged,
    /// The head is older than the pinned one: refused, the pin stays. `newest` is the pinned
    /// position.
    RefusedOlder {
        /// The pinned position.
        newest: ChainSeq,
    },
    /// Another hash at the pinned position: refused and alarmed, the pin keeps the old head.
    Fork(Alarm),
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
            PinVerdict::Fork(alarm) => Some(*alarm),
            PinVerdict::Refused(refusal) => refusal.alarm(*chain),
            _ => None,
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
        if matches!(current, Pinned::Anchored(..)) && h.head.hash == have.hash {
            self.pinned.insert(chain, Pinned::Signed(h));
        }
        PinVerdict::Unchanged
    }

    /// Offers the head of the log of a team, the one of `account`: first whether it is about this account and
    /// signed, then the number of the newest restore, then its position (see the module).
    pub fn offer_team(
        &mut self,
        account: AccountId,
        head: Signed<TeamHead>,
        by: &dyn DocumentVerifier,
    ) -> PinVerdict {
        match head
            .check(account, by)
            .map(|says| (says.chain(), says.place))
        {
            Ok((chain, place)) => self.offer_place(chain, place, Pinned::Team(head)),
            Err(refusal) => refused(refusal),
        }
    }

    /// Offers the head of a space, as [`HeadPin::offer_team`]. Only the member list is pinned here. How far the
    /// files are is compared with the last entry that the device took, in libs/space-log.
    pub fn offer_space(
        &mut self,
        account: AccountId,
        space: SpaceId,
        head: Signed<SpaceHead>,
        by: &dyn DocumentVerifier,
    ) -> PinVerdict {
        match head
            .check(account, space, by)
            .map(|says| (says.chain(), says.place))
        {
            Ok((chain, place)) => self.offer_place(chain, place, Pinned::Space(head)),
            Err(refusal) => refused(refusal),
        }
    }

    /// A head whose signature was checked, against what is pinned.
    fn offer_place(&mut self, chain: ChainId, offered: Place, head: Pinned) -> PinVerdict {
        // A head from before a restore that this device has accepted. It holds for a chain that is not pinned yet
        // as well.
        if offered.restores < self.restore_epoch && !mutant!("chain_pin_place_floor_off") {
            return PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
                head: offered.restores,
                floor: self.restore_epoch,
            });
        }
        let Some(pinned) = self.pinned.get(&chain) else {
            if self.pinned.len() >= self.max_chains {
                return PinVerdict::Full;
            }
            self.pinned.insert(chain, head);
            return PinVerdict::Advanced;
        };
        let have = pinned.place();
        let newer = head.signed_at() >= pinned.signed_at();
        match offered.beside(&have) {
            Beside::After => {
                self.pinned.insert(chain, head);
                PinVerdict::Advanced
            }
            Beside::Same => {
                // A position that a restore set gets its signed head now. Of two heads of one position the
                // later one stays: the head of a space says how far the files are, too.
                if newer {
                    self.pinned.insert(chain, head);
                }
                PinVerdict::Unchanged
            }
            Beside::Before => PinVerdict::RefusedOlder { newest: have.seq },
            Beside::OtherHash => PinVerdict::Fork(Alarm::Fork {
                chain,
                seq: have.seq,
                have: have.hash,
                got: offered.hash,
            }),
            Beside::EarlierRestore => PinVerdict::Refused(HeadRefusal::BelowRestoreEpoch {
                head: offered.restores,
                floor: have.restores,
            }),
            Beside::LaterRestore => PinVerdict::Refused(HeadRefusal::RestoreNotSeen {
                head: offered.restores,
                known: have.restores,
            }),
        }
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
            Some(Pinned::Team(_) | Pinned::Space(_) | Pinned::Anchored(..)) | None => None,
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
            Some(Pinned::Signed(_) | Pinned::Space(_) | Pinned::Anchored(..)) | None => None,
        }
    }

    /// The newest signed head of this space, to hand to another device of the account.
    pub fn space_head(&self, space: SpaceId) -> Option<&Signed<SpaceHead>> {
        match self.pinned.get(&ChainId::space(space)) {
            Some(Pinned::Space(signed)) => Some(signed),
            Some(Pinned::Signed(_) | Pinned::Team(_) | Pinned::Anchored(..)) | None => None,
        }
    }

    /// The position of `chain` and the newest restore that its signed head knew; `None` when nothing is pinned
    /// or a restore set the position.
    pub(crate) fn signed_position(&self, chain: &ChainId) -> Option<(Head, RestoreEpoch)> {
        match self.pinned.get(chain) {
            Some(Pinned::Anchored(..)) | None => None,
            Some(pinned) => Some((pinned.head(), pinned.restores())),
        }
    }

    /// The signed heads the device holds, one per chain, in chain order: what it sends a peer when
    /// devices of one account meet.
    pub fn signed_heads(&self) -> impl Iterator<Item = &SignedHead> {
        self.pinned.values().filter_map(|pinned| match pinned {
            Pinned::Signed(signed) => Some(signed),
            Pinned::Team(_) | Pinned::Space(_) | Pinned::Anchored(..) => None,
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
        self.pinned
            .insert(head.chain, Pinned::Anchored(head, restore));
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

fn refused(why: DocumentRefusal) -> PinVerdict {
    match why {
        DocumentRefusal::OtherList => PinVerdict::OtherList,
        DocumentRefusal::BadSignature(_) => PinVerdict::BadSignature,
    }
}
