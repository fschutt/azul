//! The keys that the members ever had, and whether the newest one may still be used
//! (planning/architecture.md section 5.5 and section 7.5).
//!
//! Example: Anna's phone is stolen. Her laptop takes it out and makes her next key in the same change. An
//! older key goes on to exist: whoever opens a file from before compares its key with what the log said then.
//!
//! The older keys belong to the past of the log (`past.rs`), so the root that the metadata group signs does
//! not cover them. A device that has read the log knows them from the entries.

use std::collections::BTreeMap;

use azlin_regbase::Way;
use azlin_seams::{ChainSeq, DeviceId, Epoch, MemberId, Stamp};

use crate::devices::PublicKeys;
use crate::members::{KeyStands, Member, MemberState};
use crate::ops::{NextMemberKeys, Op, WayKeys};
use crate::past::LostBy;
use crate::state::TeamState;

/// A key of a member, and the entry that named it.
///
/// Implements planning/architecture.md section 5.5.
///
/// Caller: `TeamState::keys_of`, the code that seals the next key and opens an older one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NamedMemberKey {
    /// Its number.
    pub epoch: Epoch,
    /// The public keys.
    pub keys: PublicKeys,
    /// The entry that named it.
    pub at: ChainSeq,
    /// The leader's time of that entry.
    pub stamp: Stamp,
}

/// All keys that the members ever had, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct MemberKeys(BTreeMap<MemberId, Vec<NamedMemberKey>>);

impl MemberKeys {
    /// Notes the key of a member's row, if it is another one than before.
    pub(crate) fn note(&mut self, at: ChainSeq, stamp: Stamp, member: &Member) {
        let Some(keys) = &member.keys else {
            return;
        };
        let line = self.0.entry(member.id).or_default();
        if line.last().is_none_or(|last| last.keys != *keys) {
            line.push(NamedMemberKey {
                epoch: member.key_epoch,
                keys: keys.clone(),
                at,
                stamp,
            });
        }
    }

    fn of(&self, member: &MemberId) -> &[NamedMemberKey] {
        self.0.get(member).map(Vec::as_slice).unwrap_or_default()
    }
}

/// Why the next key of a member is due.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `MemberKeyNow::Due`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemberKeyReason {
    /// This device had the key and was taken out.
    DeviceOut {
        /// The leader's time of the entry.
        since: Stamp,
        /// Which device.
        device: DeviceId,
    },
    /// The member has other ways back in now. Somebody may have the old paper, and with it the key.
    NewWays {
        /// From when on the new ways counted.
        since: Stamp,
    },
}

/// Whether somebody may seal something to a member now.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `TeamState::member_key_now`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MemberKeyNow<'a> {
    /// Yes, with this key.
    Good {
        /// Its number.
        epoch: Epoch,
        /// The public keys.
        keys: &'a PublicKeys,
        /// The entry that named it.
        at: ChainSeq,
    },
    /// No. A device of the member makes the next key first. Whoever began to read after the loss does not know
    /// the reasons, and the list is empty.
    Due(Vec<MemberKeyReason>),
    /// No: this is no active member with a key of his own.
    NobodyThere,
}

/// Whether a set of ways back in counts already.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `WaysNow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaysStand {
    /// It counts.
    Counts,
    /// It counts from this time on, if nobody stops it.
    Waits(Stamp),
}

/// One set of ways back in of a member.
///
/// Implements planning/architecture.md section 7.5.
///
/// Caller: `TeamState::ways_of`: the next key of the member is sealed to each way of each of these sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaysNow<'a> {
    /// The `recovery_set` entry. Two sets that wait can have the same number, so the entry names the set.
    pub at: ChainSeq,
    /// The number of the set.
    pub number: Epoch,
    /// The keys of the ways.
    pub ways: &'a BTreeMap<Way, WayKeys>,
    /// Whether it counts.
    pub stands: WaysStand,
}

/// Why keys are not the next ones of a member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotTheNextKeys {
    /// They have another number.
    Number,
    /// The member has one of them already, so whoever has the old one could open what is new.
    HasIt,
}

impl NotTheNextKeys {
    pub(crate) const fn words(self) -> &'static str {
        match self {
            NotTheNextKeys::Number => {
                "the number of a member's key is one more than the one before"
            }
            NotTheNextKeys::HasIt => "the member has one of these keys already",
        }
    }
}

impl TeamState {
    /// Every key that a member ever had, oldest first.
    ///
    /// Implements planning/architecture.md section 5.5.
    ///
    /// Caller: the code that seals an older key to the newer one, and that opens an older file.
    pub fn keys_of(&self, member: &MemberId) -> &[NamedMemberKey] {
        self.past.member_keys.of(member)
    }

    /// Whether somebody may seal something to this member now, and why not.
    ///
    /// Example: two contacts have locked Anna's stolen laptop. Until a new device of hers is in and has made
    /// a key, the answer is `Due`.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: everybody who seals a key of a group or a space to a member.
    pub fn member_key_now(&self, id: &MemberId) -> MemberKeyNow<'_> {
        let member = match self.member(id) {
            Some(member) if member.state == MemberState::Active => member,
            Some(_) | None => return MemberKeyNow::NobodyThere,
        };
        let Some(keys) = &member.keys else {
            return MemberKeyNow::NobodyThere;
        };
        match member.key_stands {
            KeyStands::InUse => {
                return MemberKeyNow::Good {
                    epoch: member.key_epoch,
                    keys,
                    at: member.key_seq,
                }
            }
            KeyStands::Due { .. } => {}
        }
        let since = self.past.losses_after(member.key_seq);
        let reasons = since.filter_map(|loss| match loss.by {
            LostBy::Device { member, device } if member == *id => {
                let since = loss.since;
                Some(MemberKeyReason::DeviceOut { since, device })
            }
            LostBy::Ways(member) if member == *id => {
                Some(MemberKeyReason::NewWays { since: loss.since })
            }
            LostBy::Device { .. }
            | LostBy::Ways(_)
            | LostBy::Member(_)
            | LostBy::InGroups(_)
            | LostBy::Below(_) => None,
        });
        MemberKeyNow::Due(reasons.collect())
    }

    /// The number that the next key of this member has.
    ///
    /// Implements planning/architecture.md section 5.5.
    ///
    /// Caller: the device that makes the key, `admit` (`member_rekey`).
    pub fn next_member_key_number(&self, id: &MemberId) -> Option<Epoch> {
        let member = self.member(id)?;
        match member.keys {
            Some(_) => member.key_epoch.next(),
            None => Some(Epoch::FIRST),
        }
    }

    /// The sets of ways back in of a member: the one that counts, and each one that waits.
    ///
    /// Implements planning/architecture.md section 7.5.
    ///
    /// Caller: the device that makes the next key of the member and seals it to every way.
    pub fn ways_of(&self, id: &MemberId) -> Vec<WaysNow<'_>> {
        let counts = self.member(id).and_then(|member| member.recovery.as_ref());
        let counts = counts.map(|set| WaysNow {
            at: set.log_seq,
            number: set.number,
            ways: &set.ways,
            stands: WaysStand::Counts,
        });
        let waits = self.waiting().filter_map(|waiting| match &waiting.order {
            Op::RecoverySet {
                member,
                number,
                ways,
            } if member == id => Some(WaysNow {
                at: waiting.place.seq,
                number: *number,
                ways,
                stands: WaysStand::Waits(waiting.counts_from),
            }),
            _ => None,
        });
        counts.into_iter().chain(waits).collect()
    }

    /// Whether these are the next keys of the member: the next number, and another key than the one that he has.
    /// An older key of his is not refused: whoever began to read later does not know it, and two readers must
    /// come to the same answer.
    pub(crate) fn check_next_member_keys(
        &self,
        id: &MemberId,
        next: &NextMemberKeys,
    ) -> Result<(), NotTheNextKeys> {
        if self.next_member_key_number(id) != Some(next.epoch) {
            return Err(NotTheNextKeys::Number);
        }
        let now = self.member(id).and_then(|member| member.keys.as_ref());
        let has = now.is_some_and(|keys| {
            keys.signer_id() == next.keys.signer_id() || keys.has_the_same_seal_key(&next.keys)
        });
        if has {
            return Err(NotTheNextKeys::HasIt);
        }
        Ok(())
    }
}
