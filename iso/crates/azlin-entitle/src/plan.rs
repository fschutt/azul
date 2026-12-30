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
use azlin_regbase::{AccountKind, Features, RegionSet};

use crate::ids::TierId;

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

/// Why a tier was not put into the table.
///
/// Seam: the error of the constructors below; first caller is S13g's `PlanBook` builder (S13-INT-3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PlanError {
    /// More than [`MAX_PLANS`] tiers.
    #[error("more than 64 tiers in the plan table")]
    TooManyPlans,
    /// The tier is already in the table: a tier has one plan.
    #[error("the tier is already in the plan table")]
    DuplicateTier,
}

/// What a plan gives (5.11): the price table's tier, resolved.
///
/// Seam: built over the price table by S13g's `PlanBook` builder at S13-INT-3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFacts {
    /// What kind of account the plan is for.
    pub kind: AccountKind,
    /// How many members the plan seats.
    pub seats: u32,
    /// The quota (`quota_bytes` of 5.3 and 5.11).
    pub quota: ByteSize,
    /// How long deleted and old versions are kept (`retention_days` of 5.11).
    pub retention: Days,
    /// The features the plan switches on.
    pub features: Features,
    /// The regions the plan may store in.
    pub regions_allowed: RegionSet,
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
