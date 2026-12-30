//! The keys a verifier of the metadata group trusts, with their time windows (planning/
//! architecture.md section 2.4 "Credentials are verifiable on every node", "the map names the
//! group's long-lived identity key", section 2.11 anchors; build unit S9, lane W1-S9a).
//!
//! DRIFT D-5 / X-D-08 (accepted by the coordinator): an apply that verifies a signature must reach
//! the same verdict on every voter, but voters hold different map epochs at the same log index, so
//! the keys an apply verifies with are REPLICATED STATE of the group, not a node's cached map: an
//! [`AnchorSet`] is installed by an entry that carries the signed map (S9i) and is read back
//! through `RegistryRead::anchors`.
//!
//! A [`KeyWindow`] is valid from `not_before` (inclusive) to `not_after` (exclusive; `None` never
//! ends), the convention of azlin-keycert. Windows may overlap (a rotation's overlap verifies both
//! keys) and a list may be empty: an empty set returns NO key, and a caller refuses when it gets
//! none: an empty anchor set is never "no check" (COMMON-r30 rule 18).

use core::fmt;

use azlin_cluster_map::map::MAX_KEYS;
use azlin_cluster_map::mark::{Beside as MapBeside, MapMark};

use crate::document::{SignerId, SignerPublic};
use crate::error::BoundError;
use crate::ids::MetaGroupId;
use crate::time::{DayStart, LeaderTime};

/// The most windows of one list of an [`AnchorSet`]: as many as a signed map may have. With a smaller number
/// there could be a map that is good and that no metadata group can take.
pub const ANCHOR_WINDOWS_MAX: usize = MAX_KEYS;

/// One trusted public key and when it is trusted: `not_before <= t < not_after`, with `None`
/// meaning "until it is replaced". Both times are exact leader stamps. A key that is RETIRED
/// (`not_after`) is not the same as a key that is REVOKED (`revoked_from`): what a retired key signed on
/// a day inside its window stays valid, what a revoked key signed from its revocation on does not
/// (decision D-W1S9E3, drift row X-DELTA-W1S9E-5).
///
/// Implements planning/architecture.md section 2.4 (the map names the identity key, which certifies
/// each credential key) and section 2.11 (anchors).
///
/// Caller: [`AnchorSet`], S9e (certificate and entitlement verification), S9f (the identity key
/// must be the one the map names), S42b (`anchors_from_map`), S9d and S9i (fill `revoked_from` from
/// their revocation rows).
///
/// The window holds the whole public key (2,626 bytes under the suite of today). What was signed with
/// it, such as a certificate, names the key by [`KeyWindow::id`] (48 bytes), and the verifier takes the
/// key from here.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyWindow {
    /// The public key.
    pub public: SignerPublic,
    /// The first second the key is trusted (inclusive).
    pub not_before: LeaderTime,
    /// The first second it is no longer trusted (exclusive); `None`: until replaced.
    pub not_after: Option<LeaderTime>,
    /// The first second from which what this key signs is NOT trusted any more, because the key is
    /// revoked (stolen or lost), from the registry's revocation row; `None`: not revoked. A verifier
    /// refuses what a revoked key signed when the day of the signed claim (an entitlement's issue day) is
    /// the day of `revoked_from` or a later one, whatever `not_after` says: azlin-creds'
    /// `verify_entitlement` answers `Revoked`. A claim dated before `revoked_from` is out of this
    /// field's reach, so the registry sets it to the earliest second the key may have been in other
    /// hands (the window's `not_before` when that is unknown, which refuses every date of the window).
    /// [`KeyWindow::contains`] does not read it, and azlin-creds reads it for the payments key only.
    pub revoked_from: Option<LeaderTime>,
}

impl KeyWindow {
    /// The name of the key: what a certificate or an entitlement says about its signer.
    pub fn id(&self) -> SignerId {
        self.public.id()
    }

    /// Whether the key is trusted at `t`: `not_before <= t < not_after`.
    pub fn contains(&self, t: LeaderTime) -> bool {
        self.not_before <= t && self.not_after.is_none_or(|end| t < end)
    }

    /// Whether the key may have signed a paper that has only a day on it.
    ///
    /// *Example:* a new payments key counts from Tuesday 14:00 on. A paper that it signs at 15:00 has the
    /// date "Tuesday", and this is midnight as a second. It counts: the key was there on this day. On the
    /// other side the start of the day decides, as in [`KeyWindow::contains`].
    pub fn covers_day(&self, day: DayStart) -> bool {
        DayStart::of(self.not_before) <= day && self.not_after.is_none_or(|end| day.start() < end)
    }
}

/// Which signed map an [`AnchorSet`] was taken from.
///
/// The number alone does not say it: two operators can sign two maps with the number 7 at the same time,
/// and one of them can name an identity key that the other one has dropped.
///
/// Caller: [`AnchorSet::from`], azlin-registry's `KeyPins`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum AnchorsFrom {
    /// No map was ever read. This is older than every map.
    #[default]
    NoMap,
    /// This one.
    Map(MapMark),
}

/// For a person: `no map` or `map 7 (3fa94c01)`.
impl fmt::Display for AnchorsFrom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AnchorsFrom::NoMap => f.write_str("no map"),
            AnchorsFrom::Map(mark) => write!(f, "map {mark}"),
        }
    }
}

impl AnchorsFrom {
    /// What the map of these anchors is to the map `known`, the newest one that a server has checked.
    pub fn beside(&self, known: &MapMark) -> MapBeside {
        match self {
            AnchorsFrom::NoMap => MapBeside::Older,
            AnchorsFrom::Map(mark) => mark.beside(known),
        }
    }
}

/// The keys the voters of one metadata group verify with: the payments key (entitlements), the
/// operator key (operator rows) and the identity key of each metadata group (certificates of
/// credential keys), each with its window, plus the map they came from.
///
/// Implements planning/architecture.md section 2.4 and section 2.11; DRIFT D-5.
///
/// Caller: `RegistryRead::anchors` and `Change::PutAnchors` (azlin-registry), S9e, S9f, S9g, S9i
/// (`MapAnchors` glue), S42b (`anchors_from_map` builds one).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Default)]
pub struct AnchorSet {
    /// The payments key's windows (it signs entitlements).
    pub payments: Vec<KeyWindow>,
    /// The operator key's windows (it signs operator rows).
    pub operator: Vec<KeyWindow>,
    /// The identity keys' windows, per metadata group.
    pub identity: Vec<(MetaGroupId, KeyWindow)>,
    /// The cluster map these anchors were taken from.
    pub from: AnchorsFrom,
}

impl AnchorSet {
    /// The set with no key at all: every lookup answers nothing, and a caller refuses.
    pub fn empty() -> AnchorSet {
        AnchorSet::default()
    }

    /// Whether no list holds a window.
    pub fn is_empty(&self) -> bool {
        self.payments.is_empty() && self.operator.is_empty() && self.identity.is_empty()
    }

    /// The identity-key windows of metadata group `g` that are valid at `t`, in list order.
    pub fn identity_at(&self, g: MetaGroupId, t: LeaderTime) -> Vec<&KeyWindow> {
        self.identity
            .iter()
            .filter(|(group, window)| *group == g && window.contains(t))
            .map(|(_, window)| window)
            .collect()
    }

    /// The payments-key windows valid at `t`, in list order.
    pub fn payments_at(&self, t: LeaderTime) -> Vec<&KeyWindow> {
        self.payments
            .iter()
            .filter(|window| window.contains(t))
            .collect()
    }

    /// The operator-key windows valid at `t`, in list order.
    pub fn operator_at(&self, t: LeaderTime) -> Vec<&KeyWindow> {
        self.operator
            .iter()
            .filter(|window| window.contains(t))
            .collect()
    }

    /// Whether every list is within [`ANCHOR_WINDOWS_MAX`] (refused, never truncated), and whether the keys have
    /// the map that names them. Keys come out of a signed map and from no other place, so keys of no map are a
    /// fault: a server that kept them would take every map for a newer one.
    ///
    /// # Errors
    ///
    /// [`BoundError::TooMany`], [`BoundError::KeysWithoutMap`].
    pub fn check(&self) -> Result<(), BoundError> {
        for (what, count) in [
            ("AnchorSet.payments", self.payments.len()),
            ("AnchorSet.operator", self.operator.len()),
            ("AnchorSet.identity", self.identity.len()),
        ] {
            if count > ANCHOR_WINDOWS_MAX {
                return Err(BoundError::TooMany {
                    what,
                    count,
                    max: ANCHOR_WINDOWS_MAX,
                });
            }
        }
        match self.from {
            AnchorsFrom::NoMap if !self.is_empty() => Err(BoundError::KeysWithoutMap),
            AnchorsFrom::NoMap | AnchorsFrom::Map(_) => Ok(()),
        }
    }
}
