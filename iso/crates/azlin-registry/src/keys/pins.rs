//! What a voter remembers about the group's keys OUTSIDE the database (planning/architecture.md section
//! 2.17 "a restore", section 1.4 rule 9; the storage plan's rule "counters never go back").
//!
//! The registry says which key is the active one. A database that was set back to an older day says so
//! too, and names the key of that day. An example: key 5 was stolen and revoked, key 6 took over, then
//! the database is restored from the copy of last week. In that copy key 5 is active and its sealed
//! copies are there. Whoever trusted the database alone would sign with the stolen key again.
//!
//! So each voter keeps two numbers for each kind of key in a place of its own, a [`KeyPins`]: the highest
//! number that was ever given out, and the lowest number that may still sign. They only grow. A key below
//! the second number is not opened, a new key gets a number above the first one, and a voter that has no
//! pins ([`Pinned::Missing`]) opens nothing: a missing pin is a refusal, never "everything is new".
//!
//! WHERE THEY COME FROM: the signed cluster map has the two numbers of each metadata group, and they never
//! fall from one map to the next. In the first map of a cluster they are zero. A server takes them from the
//! map that first names it as one that may vote ([`KeyPins::of`]) and raises them with each newer map
//! ([`KeyPins::raised_to`]). It also raises them after each entry of this module ([`KeyPins::raised_by`]),
//! even while it only follows the log: when a voter dies at night, a server that followed takes its place,
//! and no new map is signed for it. The map alone would be behind, because the credential key changes every
//! 30 days without one. There is no other way to get pins, so a server that lost its file cannot begin again
//! at zero by mistake.
//!
//! WHO KEEPS THEM: the program that holds the node's keys, in its own file, sealed to the node. It stores
//! the raised numbers before it signs anything with a key it has not used before.

use azlin_regbase::{KeyEpoch, MetaGroupId};

use super::custody::KeyRows;
use crate::canon::{Canon, Reader, Writer};
use crate::error::CanonError;
use crate::rows::KeyKind;

/// The two numbers for one kind of key. Neither ever goes back.
///
/// Caller: [`KeyPins`]; `KeyCmd::InstallIdentity` and `KeyCmd::StageCredential` carry the one of the
/// leader, so that every voter gives the new key a number above it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EpochPin {
    /// The highest number that was ever given to a key of this kind.
    given_out: KeyEpoch,
    /// The lowest number that may still sign.
    signs_from: KeyEpoch,
}

impl EpochPin {
    /// No key of this kind was ever made.
    pub const NONE_YET: EpochPin = EpochPin {
        given_out: KeyEpoch::ZERO,
        signs_from: KeyEpoch::ZERO,
    };

    /// The pin of these two numbers.
    pub const fn new(given_out: KeyEpoch, signs_from: KeyEpoch) -> EpochPin {
        EpochPin {
            given_out,
            signs_from,
        }
    }

    /// The highest number that was ever given out.
    pub const fn given_out(self) -> KeyEpoch {
        self.given_out
    }

    /// The lowest number that may still sign.
    pub const fn signs_from(self) -> KeyEpoch {
        self.signs_from
    }

    /// Whether a key with this number may still sign.
    pub fn may_sign(self, epoch: KeyEpoch) -> bool {
        epoch >= self.signs_from
    }

    /// Both numbers, each the higher one of the two pins.
    fn raised(self, other: EpochPin) -> EpochPin {
        EpochPin {
            given_out: self.given_out.max(other.given_out),
            signs_from: self.signs_from.max(other.signs_from),
        }
    }
}

/// The pins of one metadata group: what a voter knows about its keys from outside the database.
///
/// Caller: the program that holds the node's keys (NODEKEYS) stores it ([`Canon`] is its byte form);
/// `plan_rotation`, `open_live` and `key_status` take it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyPins {
    /// The metadata group.
    group: MetaGroupId,
    /// The identity key's numbers.
    identity: EpochPin,
    /// The credential key's numbers.
    credential: EpochPin,
}

impl KeyPins {
    /// The pins with these numbers. They are the ones that the signed cluster map names for the group: a
    /// server takes them once, when a map first names it as one that may vote. The map is checked before,
    /// and it is not older than the newest map the server has seen.
    ///
    /// Seam: NODEKEYS (the numbers of the map), the tests.
    pub const fn of(group: MetaGroupId, identity: EpochPin, credential: EpochPin) -> KeyPins {
        KeyPins {
            group,
            identity,
            credential,
        }
    }

    /// The metadata group.
    pub const fn group(&self) -> MetaGroupId {
        self.group
    }

    /// The numbers of one kind of key.
    pub const fn pin(&self, kind: KeyKind) -> EpochPin {
        match kind {
            KeyKind::Identity => self.identity,
            KeyKind::Credential => self.credential,
        }
    }

    /// These pins after a look at the group's rows: each number is the higher one of what was known and
    /// what the rows say. Rows of an older day change nothing, and rows of another group change nothing.
    ///
    /// Caller: each server that may vote, after each applied entry of this module.
    pub fn raised_by(&self, rows: &KeyRows) -> KeyPins {
        if rows.group() != self.group {
            return *self;
        }
        KeyPins {
            group: self.group,
            identity: self.identity.raised(rows.pin_of(KeyKind::Identity)),
            credential: self.credential.raised(rows.pin_of(KeyKind::Credential)),
        }
    }

    /// These pins after a look at a newer map, which names `named` for the group. An example: after the loss
    /// of most servers the owner signs a map with numbers above everything that was ever given out, and a
    /// server that is left must not give out a lower one. Numbers of another group change nothing.
    ///
    /// Seam: NODEKEYS, for each checked map that is newer than the last one.
    pub fn raised_to(&self, named: &KeyPins) -> KeyPins {
        if named.group != self.group {
            return *self;
        }
        KeyPins {
            group: self.group,
            identity: self.identity.raised(named.identity),
            credential: self.credential.raised(named.credential),
        }
    }
}

impl Canon for EpochPin {
    fn put(&self, w: &mut Writer) {
        self.given_out.put(w);
        self.signs_from.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<EpochPin, CanonError> {
        Ok(EpochPin {
            given_out: <KeyEpoch as Canon>::get(r)?,
            signs_from: <KeyEpoch as Canon>::get(r)?,
        })
    }
}

/// Group, identity, credential: 18 bytes.
impl Canon for KeyPins {
    fn put(&self, w: &mut Writer) {
        self.group.put(w);
        self.identity.put(w);
        self.credential.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<KeyPins, CanonError> {
        Ok(KeyPins {
            group: <MetaGroupId as Canon>::get(r)?,
            identity: EpochPin::get(r)?,
            credential: EpochPin::get(r)?,
        })
    }
}

/// Whether this voter has pins at all.
///
/// Caller: every function that opens a key or plans a new one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pinned {
    /// This voter has no pins: its file is gone, or no map has given it any yet. It opens no key and makes
    /// none.
    Missing,
    /// What it knows.
    Known(KeyPins),
}

/// Why a voter's pins say nothing about a group.
///
/// Caller: `KeyError`, `PlanError`, `key_status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PinFault {
    /// There are none.
    #[error("this voter does not know which keys were given out: it has no pins")]
    Missing,
    /// They are another group's.
    #[error("this voter's pins belong to another metadata group")]
    OtherGroup,
}

impl Pinned {
    /// The pins, when they are there and are this group's.
    ///
    /// # Errors
    ///
    /// [`PinFault`] otherwise: a refusal, never "nothing was given out yet".
    pub fn of_group(&self, group: MetaGroupId) -> Result<KeyPins, PinFault> {
        match self {
            Pinned::Missing => Err(PinFault::Missing),
            Pinned::Known(pins) if pins.group != group => Err(PinFault::OtherGroup),
            Pinned::Known(pins) => Ok(*pins),
        }
    }
}
