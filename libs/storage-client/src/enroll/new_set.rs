//! New ways back for a person, with somebody beside her who stands above her.
//!
//! *Example.* Somebody has a copy of Anna's paper and tries to let himself in with it. Bob, the second owner, has stopped him
//! ([`stop()`](super::stop())). Before he can try again, Anna needs another paper. A set that she orders alone
//! ([`new_ways`](super::new_ways)) waits for 30 days, because whoever has found her phone could order one too. With Bob it is faster:
//!
//! 1. Anna's phone draws the new paper and signs the order ([`NewSet::make`]). It prints the paper and keeps the number of the order beside
//!    it ([`NewSet::hash`]).
//! 2. Bob's phone reads it ([`NewSet::read`]) and shows him whose ways these are. He asks Anna whether she did that a moment ago, and
//!    signs beside her ([`NewSet::sign_beside`]). When he also puts a finger on his passkey ([`NewSet::confirmed_by`]), the set
//!    counts at once. Without that it counts a day later, and until then every device of hers and her old paper can stop it.
//! 3. Anna's phone reads what Bob has signed, sees that it is the order of the paper that lies in her drawer, and sends it with her key,
//!    sealed to that paper ([`NewSet::to_send`]).
//!
//! Others write into the log while the order is on its way. Anna's phone carries it in then, as any other order that several people have signed
//! ([`AdminOrder`](super::AdminOrder)), and Bob is asked once.
//!
//! As soon as the set counts, the old paper is worth nothing, and the next key of the person is due ([`Renewed`](super::Renewed)).

use std::collections::{BTreeMap, BTreeSet};

use azlin_enroll::squares::{cut, What};
use azlin_keys::strong::recovery::WayPublic;
use azlin_regbase::{CosignedBy, PasskeyProof, Place, Way};
use azlin_seams::{DeviceId, Entropy, Hash48, MemberId, Stamp};
use azlin_teamlog::{entry_hash, Goes, IfSent, Op, Refusal, Signer, Standing, TooLong, WayKeys};
use azlin_wire::{
    body::Body,
    values::{List, Setting},
    verbs::{TeamChange, TeamEntry},
};

use super::{
    entry::{signed_beside, Inside, NoEntry, WithKey},
    person::only_entries,
    renew::{set_of, with_her_key},
    rules::{signed_beside_by, text_of, with_all_signatures, ToSend},
};

/// When a set of ways counts, by the signatures that it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetCounts {
    AtOnce,
    /// From this time on. The wait begins when the servers take the set, so the true end lies as much later as the person takes to
    /// send it.
    From {
        time: Stamp,
        sooner: SetSooner,
    },
    /// It stands in the log already. [`TeamLog::became`](crate::signed_in::TeamLog::became) says whether it counts.
    InTheLog {
        /// The entry with it.
        entry: Place,
    },
}

/// What makes the wait of a set shorter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetSooner {
    /// Somebody who stands above the person signs beside her: a second owner, or an admin for somebody who is neither. In an account
    /// that asks for two people it takes two.
    SomebodyAbove,
    /// Whoever has signed beside her puts a finger on his passkey.
    HisPasskey,
}

/// Why there is no such set, or why this device does nothing with it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoNewSet {
    /// [`NoEntry::Refused`] with [`Refusal::ChangedSince`]: something about her or about somebody who has signed was changed since. The set is
    /// made and signed again.
    #[error(transparent)]
    Entry(#[from] NoEntry),
    /// What came from somebody else is no set of ways, or there is something else beside it.
    #[error("this is no set of ways back")]
    NotASet,
    /// Nobody signs beside himself: another device of the same person makes no wait shorter.
    #[error("these are your own ways back")]
    Yourself,
    /// This person has signed beside her already, on this device or on another one.
    #[error("you have signed this already")]
    SignedAlready,
    /// Only the device that has made the set sends it.
    #[error("another device has made this set")]
    OtherDevice,
    /// The set is of another paper than the one that was printed last. See [`NewSet::to_send`].
    #[error("this belongs to another paper than the one that you have printed last")]
    OtherSet,
}

impl From<TooLong> for NoNewSet {
    fn from(why: TooLong) -> NoNewSet {
        NoNewSet::Entry(why.into())
    }
}

impl From<Refusal> for NoNewSet {
    fn from(why: Refusal) -> NoNewSet {
        NoNewSet::Entry(why.into())
    }
}

/// A set of ways back on its way between the person and those who sign beside her.
///
/// All of them sign the same bytes. Nothing in it is secret.
#[derive(Clone, Debug)]
pub struct NewSet {
    entry: TeamEntry,
    /// What `entry` says.
    member: MemberId,
    ways: BTreeMap<Way, WayKeys>,
    made_by: DeviceId,
}

impl NewSet {
    /// Signs the set on a device of the person. `ways` are all ways that she has from then on ([`ways_with`](super::ways_with)).
    ///
    /// # Errors
    ///
    /// This device is not in the account, or the rules do not take these ways.
    pub fn make(
        ways: &[WayPublic],
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<NewSet, NoNewSet> {
        let member = inside.own()?.member;
        let order = set_of(&inside.log, &member, ways)?;
        let set = NewSet::of(inside.sign_first(order, ent)?)?;
        set.counts(inside)?;
        Ok(set)
    }

    /// Reads a set that came from another device. The signatures in it are checked, and its place in the log.
    ///
    /// # Errors
    ///
    /// See [`NoNewSet`].
    pub fn read(sent: &TeamChange, inside: &Inside<'_>) -> Result<NewSet, NoNewSet> {
        let ([entry], [], Setting::Unset) =
            (sent.entries.as_slice(), sent.keys.as_slice(), &sent.note)
        else {
            return Err(NoNewSet::NotASet);
        };
        let set = NewSet::of(entry.clone())?;
        set.counts(inside)?;
        Ok(set)
    }

    fn of(entry: TeamEntry) -> Result<NewSet, NoNewSet> {
        let text = text_of(&entry)?;
        let (Op::RecoverySet { member, ways, .. }, Signer::Device(made_by)) =
            (text.op, text.signer)
        else {
            return Err(NoNewSet::NotASet);
        };
        Ok(NewSet {
            entry,
            member,
            ways,
            made_by,
        })
    }

    /// The set as it goes to another device: from the person to somebody who signs beside her, and back again. The servers do not take it
    /// like this, because her key is not with it.
    ///
    /// # Errors
    ///
    /// It has too many signatures for one message.
    pub fn for_another(&self) -> Result<TeamChange, NoNewSet> {
        Ok(only_entries(vec![self.entry.clone()])?)
    }

    /// The set as rows of text, as [`AdminOrder::squares`](super::AdminOrder::squares) gives them. [`SentOrder`](super::SentOrder) reads them.
    ///
    /// # Errors
    ///
    /// It has too many signatures for a row of squares.
    pub fn squares(&self) -> Result<Vec<String>, NoNewSet> {
        let sent = self.for_another()?.write().map_err(|_| TooLong)?;
        cut(What::Order, &sent).map_err(|_| TooLong.into())
    }

    /// Whose ways these are. The program shows it before somebody signs beside.
    #[must_use]
    pub const fn whose(&self) -> MemberId {
        self.member
    }

    /// The people who have signed it, the person herself too.
    #[must_use]
    pub fn signed_by(&self, inside: &Inside<'_>) -> BTreeSet<MemberId> {
        let beside = signed_beside_by(&self.entry, &inside.log);
        beside.chain([self.member]).collect()
    }

    /// The device of the person that has made the set. The program shows its name: when Anna has just used another one, it was not
    /// she.
    #[must_use]
    pub const fn made_by(&self) -> DeviceId {
        self.made_by
    }

    /// All ways that she has afterwards. A way that she has now and that is not in here ends.
    #[must_use]
    pub const fn ways(&self) -> &BTreeMap<Way, WayKeys> {
        &self.ways
    }

    /// What a passkey is asked about (the `challenge` of WebAuthn). With it [`shown`](super::shown) finds the set in the log.
    #[must_use]
    pub fn hash(&self) -> Hash48 {
        entry_hash(self.entry.entry.as_bytes())
    }

    /// When it counts, if it is sent now as it is. The rules of the log say that themselves, so the servers say the same.
    ///
    /// When the time is the same after somebody has signed beside, his signature does not count (he is an owner since yesterday), or
    /// one more is needed.
    ///
    /// # Errors
    ///
    /// The rules do not take the set.
    pub fn counts(&self, inside: &Inside<'_>) -> Result<SetCounts, NoEntry> {
        let after = match inside.if_sent(&self.entry) {
            Ok(IfSent { after, .. }) => after,
            Err(NoEntry::Refused(Refusal::CountedAlready { entry })) => {
                return Ok(SetCounts::InTheLog { entry });
            }
            Err(why) => return Err(why),
        };
        let hash = self.hash();
        let mut waiting = after.waiting();
        let Some(waiting) = waiting.find(|waiting| waiting.place.hash == hash) else {
            return Ok(SetCounts::AtOnce);
        };
        let sooner = match waiting.standing() {
            Standing::NobodySeen => SetSooner::HisPasskey,
            Standing::OneDevice | Standing::TwoContacts | Standing::PaperCode | Standing::Above => {
                SetSooner::SomebodyAbove
            }
        };
        Ok(SetCounts::From {
            time: waiting.counts_from,
            sooner,
        })
    }

    /// This person signs beside her.
    ///
    /// # Errors
    ///
    /// See [`NoNewSet`].
    pub fn sign_beside(
        &self,
        inside: &Inside<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<NewSet, NoNewSet> {
        let me = inside.own()?;
        if me.member == self.member {
            return Err(NoNewSet::Yourself);
        }
        let mut beside = self.entry.cosigners.as_slice().iter();
        let is_mine = |by: &CosignedBy| match by {
            CosignedBy::Device { device } => {
                let of = inside.log.device(device);
                of.is_some_and(|device| device.member == me.member)
            }
            CosignedBy::Recovery { .. } => false,
        };
        if beside.any(|cosigner| is_mine(&cosigner.by)) {
            return Err(NoNewSet::SignedAlready);
        }
        let key = inside.me.signing_key().map_err(NoEntry::from)?;
        let signed = NewSet {
            entry: signed_beside(&self.entry, (me.id, &key), ent)?,
            ..self.clone()
        };
        signed.counts(inside)?;
        Ok(signed)
    }

    /// The set with the signatures and passkeys of another copy as well, when two people who stand above her have to sign.
    ///
    /// # Errors
    ///
    /// `other` is a copy of another set ([`NoNewSet::OtherSet`]).
    pub fn together_with(&self, inside: &Inside<'_>, other: &NewSet) -> Result<NewSet, NoNewSet> {
        if self.entry.entry != other.entry.entry {
            return Err(NoNewSet::OtherSet);
        }
        let both = NewSet {
            entry: with_all_signatures(&self.entry, &other.entry)?,
            ..self.clone()
        };
        both.counts(inside)?;
        Ok(both)
    }

    /// The set with the answer of a passkey, which was asked about [`NewSet::hash`].
    ///
    /// # Errors
    ///
    /// The passkey belongs to nobody who has signed, or it has answered to something else ([`Refusal::Passkey`]).
    pub fn confirmed_by(
        &self,
        answer: PasskeyProof,
        inside: &Inside<'_>,
    ) -> Result<NewSet, NoNewSet> {
        let mut passkeys = self.entry.passkeys.as_slice().to_vec();
        passkeys.push(answer);
        let confirmed = NewSet {
            entry: TeamEntry {
                passkeys: List::new(passkeys).ok_or(TooLong)?,
                ..self.entry.clone()
            },
            ..self.clone()
        };
        confirmed.counts(inside)?;
        Ok(confirmed)
    }

    /// The set for the servers, with the key of the person sealed to everybody who has to have it afterwards. Only the device that has
    /// made the set does this: the key is sealed to ways that this device has drawn, and to nobody else's.
    ///
    /// `printed` is the [`NewSet::hash`] that this device has kept together with the paper that lies in her drawer. When others have written into
    /// the log since then, the set goes in as an entry of this device, as in [`AdminOrder::to_send`](super::AdminOrder::to_send).
    ///
    /// *Example.* Carol makes a set, the printer jams, and she throws the sheet away. She makes a second set and keeps that paper. Bob
    /// signs beside the first one by mistake. Without this check the paper in the bin would count, and the one in the drawer never.
    ///
    /// # Errors
    ///
    /// See [`NoNewSet`].
    pub fn to_send(
        &self,
        printed: &Hash48,
        inside: &WithKey<'_>,
        ent: &mut dyn Entropy,
    ) -> Result<ToSend, NoNewSet> {
        if inside.own()?.id != self.made_by {
            return Err(NoNewSet::OtherDevice);
        }
        if self.hash() != *printed {
            return Err(NoNewSet::OtherSet);
        }
        let signed = match inside.if_sent(&self.entry) {
            Err(NoEntry::Refused(Refusal::CountedAlready { entry })) => {
                return Ok(ToSend::InTheLog { entry });
            }
            Err(why) => return Err(why.into()),
            Ok(IfSent { goes, .. }) => match goes {
                Goes::ByItself => inside.tried(vec![self.entry.clone()])?,
                Goes::Carried => inside.carry(&self.entry, ent)?,
            },
        };
        Ok(ToSend::Change(with_her_key(inside, signed, ent)?))
    }
}

#[cfg(test)]
#[path = "new_set_test.rs"]
mod tests;
