//! What a server remembers about the group's keys OUTSIDE the database (planning/architecture.md section
//! 2.17 "a restore", section 1.4 rule 9; the storage plan's rule "counters never go back").
//!
//! The registry says which key is the active one. A database that was set back to an older day says so
//! too, and names the key of that day. An example: key 5 was stolen and revoked, key 6 took over, then
//! the database is restored from the copy of last week. In that copy key 5 is active and its sealed
//! copies are there. Whoever trusted the database alone would sign with the stolen key again.
//!
//! So each server keeps a [`KeyPins`] in a place of its own: for each kind of key the highest number that was
//! ever given out and the lowest number that may still sign; the lowest credential key whose credentials still
//! count; and the newest cluster map it has checked, its number and its hash. The numbers only grow. With them
//!
//! - a voter opens no key below the second number, and a leader gives a new key a number above the first one;
//! - every node refuses what such a key signed, although its row says that it is active
//!   ([`super::credential_key_standing`]);
//! - no key is opened or made by the anchors of a map that is older than the newest one, or of another map
//!   with the same number ([`KeyPins::check_anchors`]): they can name an identity key that was dropped since.
//!
//! A server that has no pins ([`Pinned::Missing`]) opens nothing and lets nobody in: a missing pin is a
//! refusal, never "everything is new".
//!
//! WHO KEEPS THEM: every server with a copy of the registry, not only a voter, because every node checks
//! credentials. The program that holds the node's keys has them in its own file, sealed to the node.
//!
//! WHEN THEY ARE STORED: they are on disk BEFORE an entry of this module counts as applied, and before an
//! installed snapshot counts as installed. An example of the other order: a voter applies "key 6 is revoked",
//! stops before it has stored the numbers, starts again on an old copy, and opens key 6.
//!
//! WHERE THEY COME FROM: the signed cluster map has the two numbers of each metadata group, and they never
//! fall from one map to the next. In the first map of a cluster they are zero. A server takes them from the
//! map that first names it ([`KeyPins::of`]) and raises them with each newer map ([`KeyPins::raised_to`]). It
//! also raises them after each entry of this module ([`KeyPins::raised_by`]), even while it only follows the
//! log: when a voter dies at night, a server that followed takes its place, and no new map is signed for it.
//!
//! The map alone is behind, because the credential key changes every 30 days without one. So a server that an
//! older map has named already, and whose file is gone, must NOT take the map's numbers as if it were new:
//! its pins are missing, and the operator is told.

use azlin_regbase::{AnchorSet, AnchorsFrom, KeyEpoch, MapBeside, MapMark, MetaGroupId};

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

/// The pins of one metadata group: what a server knows about its keys from outside the database.
///
/// Caller: the program that holds the node's keys (NODEKEYS) stores it ([`Canon`] is its byte form);
/// `plan_rotation`, `open_live`, `key_status` and `credential_key_standing` take it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyPins {
    /// The metadata group.
    group: MetaGroupId,
    /// The newest cluster map this server has checked.
    map: MapMark,
    /// The identity key's numbers.
    identity: EpochPin,
    /// The credential key's numbers.
    credential: EpochPin,
    /// The lowest credential key whose credentials still count. It is below the one that signs while the last
    /// credentials of the key before it live, and it rises when that key is revoked early.
    counts_from: KeyEpoch,
}

impl KeyPins {
    /// The pins with these numbers. They are the ones that the signed cluster map `map` names for the
    /// group: a server takes them once, when a map first names it. The map is checked before. It does
    /// not say whose credentials still count; the first look at the rows does ([`KeyPins::raised_by`]).
    ///
    /// Seam: NODEKEYS (the numbers of the map), the tests.
    pub const fn of(
        group: MetaGroupId,
        map: MapMark,
        identity: EpochPin,
        credential: EpochPin,
    ) -> KeyPins {
        KeyPins {
            group,
            map,
            identity,
            credential,
            counts_from: KeyEpoch::ZERO,
        }
    }

    /// The metadata group.
    pub const fn group(&self) -> MetaGroupId {
        self.group
    }

    /// The newest cluster map this server has checked.
    pub const fn map(&self) -> MapMark {
        self.map
    }

    /// Whether these anchors were taken from the newest map this server has, or from a newer one.
    ///
    /// Anchors of an older map are of yesterday: the registry was set back, or the newest map is not written
    /// into it yet. An identity key they name can be one that was dropped because it was stolen. And two maps
    /// can have the same number: two operators signed at the same time, or one of the map keys is in other
    /// hands. Then neither of them counts more than the other, and a number alone would not show it.
    ///
    /// # Errors
    ///
    /// [`AnchorsFault`] for anchors of an older map, of no map, and of another map with this number.
    ///
    /// This is for whoever opens, makes or seals a key: he can wait for the leader. The check of a connection does
    /// not ask it, or a new map would lock everybody out until the leader has written the new anchors. It takes
    /// the newer anchors of the two, those of the node's own newest map or those of the registry.
    ///
    /// Caller: `plan_rotation`, `open_live`, `open_identity`, `try_waiting_key`, `reseal_command`, `key_status`.
    pub fn check_anchors(&self, anchors: &AnchorSet) -> Result<(), AnchorsFault> {
        match anchors.from.beside(&self.map) {
            MapBeside::Same | MapBeside::Newer => Ok(()),
            MapBeside::Older => Err(AnchorsFault::Behind {
                stored: anchors.from,
                seen: self.map,
            }),
            MapBeside::AnotherWithThisNumber => Err(AnchorsFault::OfAnotherMap {
                stored: anchors.from,
                seen: self.map,
            }),
        }
    }

    /// The numbers of one kind of key.
    pub const fn pin(&self, kind: KeyKind) -> EpochPin {
        match kind {
            KeyKind::Identity => self.identity,
            KeyKind::Credential => self.credential,
        }
    }

    /// Whether the credentials of the key with this number still count, as far as this server remembers.
    ///
    /// Caller: `credential_key_standing`.
    pub fn counts(&self, epoch: KeyEpoch) -> bool {
        epoch >= self.counts_from
    }

    /// These pins after a look at the group's rows: each number is the higher one of what was known and
    /// what the rows say. Rows of an older day change nothing, and rows of another group change nothing.
    ///
    /// Caller: every server that follows the log, for each entry of this module, before the entry counts as
    /// applied.
    pub fn raised_by(&self, rows: &KeyRows) -> KeyPins {
        if rows.group() != self.group {
            return *self;
        }
        KeyPins {
            identity: self.identity.raised(rows.pin_of(KeyKind::Identity)),
            credential: self.credential.raised(rows.pin_of(KeyKind::Credential)),
            counts_from: self.counts_from.max(rows.counts_from()),
            ..*self
        }
    }

    /// These pins after a look at a newer map, which names `named` for the group. An example: after the loss
    /// of most servers the owner signs a map with numbers above everything that was ever given out, and a
    /// server that is left must not give out a lower one. Numbers of another group change nothing, and neither
    /// do those of another map with the number of the one this server has: only the root key says which one of
    /// the two counts.
    ///
    /// Seam: NODEKEYS, for each checked map that is newer than the last one.
    pub fn raised_to(&self, named: &KeyPins) -> KeyPins {
        if named.group != self.group {
            return *self;
        }
        let map = match named.map.beside(&self.map) {
            MapBeside::Newer => named.map,
            MapBeside::Same | MapBeside::Older => self.map,
            MapBeside::AnotherWithThisNumber => return *self,
        };
        KeyPins {
            group: self.group,
            map,
            identity: self.identity.raised(named.identity),
            credential: self.credential.raised(named.credential),
            counts_from: self.counts_from.max(named.counts_from),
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

/// Group, map (number and hash), identity, credential, the lowest key that counts: 78 bytes.
impl Canon for KeyPins {
    fn put(&self, w: &mut Writer) {
        self.group.put(w);
        self.map.put(w);
        self.identity.put(w);
        self.credential.put(w);
        self.counts_from.put(w);
    }

    fn get(r: &mut Reader<'_>) -> Result<KeyPins, CanonError> {
        Ok(KeyPins {
            group: <MetaGroupId as Canon>::get(r)?,
            map: <MapMark as Canon>::get(r)?,
            identity: EpochPin::get(r)?,
            credential: EpochPin::get(r)?,
            counts_from: <KeyEpoch as Canon>::get(r)?,
        })
    }
}

/// Why the anchors of the registry are not used.
///
/// Caller: `KeyError`, `PlanError`, `key_status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AnchorsFault {
    /// They are of an older map than the newest one this server has checked: after a restore, or for a moment
    /// after each new map. The leader writes the newest ones first, then the voters, then it goes on with the
    /// keys.
    #[error("the registry has the anchors of {stored}, and this server has seen map {seen}")]
    Behind {
        /// The map the registry's anchors are from.
        stored: AnchorsFrom,
        /// The newest map this server has.
        seen: MapMark,
    },
    /// They are of a map with the number of the one this server has, and it is another one. Waiting does not
    /// help: the operator has to sign with the root key which one of the two counts.
    #[error("the registry has the anchors of {stored}, and this server knows another one: {seen}")]
    OfAnotherMap {
        /// The map the registry's anchors are from.
        stored: AnchorsFrom,
        /// The map this server has.
        seen: MapMark,
    },
}

/// Whether this server has pins at all.
///
/// Caller: every function that opens a key, plans a new one or judges what a key signed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pinned {
    /// This server has no pins: its file is gone, or no map has given it any yet. It opens no key, makes none
    /// and lets nobody in.
    Missing,
    /// What it knows.
    Known(KeyPins),
}

/// Why a server's pins say nothing about a group.
///
/// Caller: `KeyError`, `PlanError`, `key_status`, `KeyStanding`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PinFault {
    /// There are none.
    #[error("this server does not know which keys were given out: it has no pins")]
    Missing,
    /// They are another group's.
    #[error("this server's pins belong to another metadata group")]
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
