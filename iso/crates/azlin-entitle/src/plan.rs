//! What a plan gives: the kind of account, the seats, the quota, the retention, the feature names and the regions
//! (planning/architecture.md 5.11 "Entitlement v2" fields, 5.3 `quota_bytes` and `seats` "from the entitlement"; build
//! unit S13, lane W1-S13a).
//!
//! The plan is the price table's tier, RESOLVED: the ledger keeps only a [`TierId`] per account and asks the
//! [`PlanBook`] for the facts whenever it builds a draft (N7: quota, seats, retention, features and regions come from
//! the book; an unknown tier is an error, never a default plan). The book is a seam of the integration (S13g's builder
//! fills a [`PlanTable`] from the signed price ladder); this crate reads no price.

use std::collections::BTreeMap;

use azlin_proto::units::{ByteSize, Days};

use crate::ids::TierId;

/// The most feature names a plan lists: 5.11 names seven, and unknown names are KEPT (5.1 principle 6).
///
/// Caller: [`Features::new`] in this crate.
pub const MAX_FEATURES: usize = 32;

/// The most bytes of a feature name.
///
/// Caller: [`Features::new`] in this crate.
pub const MAX_FEATURE_NAME: usize = 32;

/// The most regions a plan allows.
///
/// Caller: [`Regions::new`] in this crate.
pub const MAX_REGIONS: usize = 64;

/// The most tiers a [`PlanTable`] holds: the price ladder's own bound is 32 (`prices::MAX_TIERS`); retired tiers stay
/// in the table for the accounts that still hold them, so the bound is twice that.
///
/// Caller: [`PlanTable::insert`] in this crate.
pub const MAX_PLANS: usize = 64;

/// The feature names 5.11 lists (`team, sso, lock, audit, residency_choice, escrow, requests...`). A name that is not
/// here is KEPT all the same (5.1 principle 6: "unknown fields ignored" means ignored by the reader, never dropped by
/// the copier).
///
/// Seam: first caller is S13g's `PlanBook` builder (S13-INT-3), which names the features a tier switches on.
pub const KNOWN_FEATURES: [&str; 7] = [
    "team",
    "sso",
    "lock",
    "audit",
    "residency_choice",
    "escrow",
    "requests",
];

/// Why a plan, a feature set, a region set or a table is not valid.
///
/// Seam: the error of the constructors below; first caller is S13g's `PlanBook` builder (S13-INT-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// A feature name is 1 to [`MAX_FEATURE_NAME`] bytes: a lower-case letter, then lower-case letters, digits and `_`.
    #[error("a feature name is 1 to 32 bytes: a lower-case letter, then lower-case letters, digits and '_'")]
    FeatureName,
    /// More than [`MAX_FEATURES`] distinct feature names.
    #[error("more than 32 distinct feature names")]
    TooManyFeatures,
    /// More than [`MAX_REGIONS`] distinct regions.
    #[error("more than 64 distinct regions")]
    TooManyRegions,
    /// More than [`MAX_PLANS`] tiers.
    #[error("more than 64 tiers in the plan table")]
    TooManyPlans,
    /// The tier is already in the table: a tier has one plan.
    #[error("the tier is already in the plan table")]
    DuplicateTier,
}

/// What kind of account a plan is for (5.11 `kind`). The registry reads it as `AccountKind`
/// (`azlin_seams::vocab`, COMMON-W1R R3 b); this crate's manifest has no `azlin-seams`, so the kind is local and the
/// integration maps the four words (drift row X-DELTA-W1S13A-9).
///
/// Seam: first caller is S13g's `PlanBook` builder (S13-INT-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// One person.
    Personal,
    /// A household.
    Family,
    /// A team.
    Team,
    /// A company: the one kind whose entitlement is linkable to its payer by design (5.11).
    Business,
}

/// Caller: [`ProvisionalCanon`](crate::ProvisionalCanon) in this crate; the words are the integration's.
impl Kind {
    /// Every kind.
    pub const ALL: [Kind; 4] = [Kind::Personal, Kind::Family, Kind::Team, Kind::Business];

    /// The word: `personal`, `family`, `team` or `business`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Kind::Personal => "personal",
            Kind::Family => "family",
            Kind::Team => "team",
            Kind::Business => "business",
        }
    }

    /// The kind of a word; none for any other text.
    #[must_use]
    pub fn parse(text: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.as_str() == text)
    }

    /// The one byte the provisional canonical form writes for it.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Kind::Personal => 0,
            Kind::Family => 1,
            Kind::Team => 2,
            Kind::Business => 3,
        }
    }
}

fn feature_name_ok(name: &str) -> bool {
    let mut bytes = name.bytes();
    let first_ok = bytes.next().is_some_and(|b| b.is_ascii_lowercase());
    first_ok
        && name.len() <= MAX_FEATURE_NAME
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The features a plan switches on: a sorted, duplicate-free, bounded set of names. Unknown names are KEPT (5.1
/// principle 6); the sort makes two spellings of one set one value, so the signed bytes do not depend on the order a
/// price table listed them in.
///
/// Seam: first caller is S13g's `PlanBook` builder (S13-INT-3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Features(Vec<String>);

/// Caller: [`PlanTable`] callers and [`ProvisionalCanon`](crate::ProvisionalCanon) in this crate.
impl Features {
    /// The set of `names`, sorted and without repeats.
    ///
    /// # Errors
    ///
    /// [`PlanError::FeatureName`] for a name that is not valid, [`PlanError::TooManyFeatures`] for more than
    /// [`MAX_FEATURES`] distinct names.
    pub fn new<'a>(names: impl IntoIterator<Item = &'a str>) -> Result<Features, PlanError> {
        let mut set: Vec<String> = Vec::new();
        for name in names {
            if !feature_name_ok(name) {
                return Err(PlanError::FeatureName);
            }
            if let Err(at) = set.binary_search_by(|have| have.as_str().cmp(name)) {
                if set.len() >= MAX_FEATURES {
                    return Err(PlanError::TooManyFeatures);
                }
                set.insert(at, name.to_owned());
            }
        }
        Ok(Features(set))
    }

    /// The names, in order.
    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// How many names.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `name` is in the set.
    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        self.0
            .binary_search_by(|have| have.as_str().cmp(name))
            .is_ok()
    }
}

/// A region a plan may store in (5.11 `regions_allowed`): a number, as `azlin-regbase`'s `RegionSet` holds them
/// (S9a). What a number means is the map's and the price table's, not this crate's.
///
/// Seam: first caller is S13g's `PlanBook` builder (S13-INT-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RegionId(pub u16);

/// The regions a plan allows: a sorted, duplicate-free, bounded set. An empty set is an empty set: whether it means
/// "every region" or "none" is the registry's rule (S9d), the ledger copies it.
///
/// Seam: first caller is S13g's `PlanBook` builder (S13-INT-3).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Regions(Vec<RegionId>);

/// Caller: [`PlanTable`] callers and [`ProvisionalCanon`](crate::ProvisionalCanon) in this crate.
impl Regions {
    /// The set of `ids`, sorted and without repeats.
    ///
    /// # Errors
    ///
    /// [`PlanError::TooManyRegions`] for more than [`MAX_REGIONS`] distinct regions.
    pub fn new(ids: impl IntoIterator<Item = u16>) -> Result<Regions, PlanError> {
        let mut set: Vec<RegionId> = Vec::new();
        for id in ids {
            let id = RegionId(id);
            if let Err(at) = set.binary_search(&id) {
                if set.len() >= MAX_REGIONS {
                    return Err(PlanError::TooManyRegions);
                }
                set.insert(at, id);
            }
        }
        Ok(Regions(set))
    }

    /// The regions, in order.
    pub fn iter(&self) -> impl Iterator<Item = RegionId> + '_ {
        self.0.iter().copied()
    }

    /// How many regions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the set is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// What a plan gives (5.11): the price table's tier, resolved.
///
/// Seam: built over the price table by S13g's `PlanBook` builder at S13-INT-3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFacts {
    /// What kind of account the plan is for.
    pub kind: Kind,
    /// How many members the plan seats.
    pub seats: u32,
    /// The quota (`quota_bytes` of 5.3 and 5.11).
    pub quota: ByteSize,
    /// How long deleted and old versions are kept (`retention_days` of 5.11).
    pub retention: Days,
    /// The features the plan switches on.
    pub features: Features,
    /// The regions the plan may store in.
    pub regions_allowed: Regions,
}

/// Where the ledger finds a tier's facts: the price table, resolved. `None` is an unknown tier, never a default plan
/// (N7).
///
/// Seam: implemented over the signed price ladder by S13g's builder at S13-INT-3; [`PlanTable`] is the in-memory
/// implementation the tests and the builder use.
pub trait PlanBook {
    /// The facts of `tier`, or none when the book does not know it.
    fn plan(&self, tier: &TierId) -> Option<PlanFacts>;
}

/// A bounded in-memory [`PlanBook`].
///
/// Seam: first caller is S13g's `PlanBook` builder (S13-INT-3), which fills it from the price ladder; the tests of
/// this crate use it too.
#[derive(Debug, Clone, Default)]
pub struct PlanTable {
    plans: BTreeMap<TierId, PlanFacts>,
}

/// Seam: first caller is S13g's builder (S13-INT-3) and the tests of this crate.
impl PlanTable {
    /// An empty table: every tier is unknown.
    #[must_use]
    pub fn new() -> PlanTable {
        PlanTable::default()
    }

    /// Adds `tier` with `facts`.
    ///
    /// # Errors
    ///
    /// [`PlanError::DuplicateTier`] when the tier is in the table, [`PlanError::TooManyPlans`] at [`MAX_PLANS`] tiers;
    /// nothing is replaced and nothing is evicted.
    pub fn insert(&mut self, tier: TierId, facts: PlanFacts) -> Result<(), PlanError> {
        if self.plans.contains_key(&tier) {
            return Err(PlanError::DuplicateTier);
        }
        if self.plans.len() >= MAX_PLANS {
            return Err(PlanError::TooManyPlans);
        }
        self.plans.insert(tier, facts);
        Ok(())
    }

    /// How many tiers the table holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.plans.len()
    }

    /// Whether the table is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.plans.is_empty()
    }
}

impl PlanBook for PlanTable {
    fn plan(&self, tier: &TierId) -> Option<PlanFacts> {
        self.plans.get(tier).cloned()
    }
}
