//! An entitlement before it is signed (planning/architecture.md 5.11 "Entitlement v2", 4.1 "the entitlement's version
//! (the higher wins)", 5.3 `reg_account` "the latest entitlement, signed by the payments key"; build unit S13, lane
//! W1-S13a).
//!
//! [`EntitlementDraft`] has the fields of [`azlin_creds::EntitlementClaims`], counted the way the ledger counts: in
//! whole days since 1970. [`EntitlementDraft::claims`] turns one into the claims that are signed. Its `state` words are
//! `Active | Lapsed` and nothing else; the registry's `read-only` and `locked` are ITS derivation from the period, never
//! this crate's. No field names a payer (D37).

use azlin_creds::{Canonical, CanonicalError, EntitlementClaims, EntitlementFor};
use azlin_keys::Span;
use azlin_proto::units::{ByteSize, Days};
use azlin_regbase::{AccountKind, EntitlementState, Features, RegionSet};
use azlin_seams::ByteCount;

use crate::ids::{AccountId, Day};
use crate::plan::PlanFacts;

/// The state word an entitlement issued on `today` carries for a period that runs until `period_until`: `Lapsed` once
/// the period's day is past (`period_until < today`), `Active` otherwise, and for a period with no end.
///
/// This is the ONE derivation: every draft's `state` is this function at its `issued_at`, and the daily pass finds
/// the accounts whose last draft said `Active` while this says `Lapsed` (N8).
///
/// Caller: [`Ledger`](crate::Ledger) and [`AccountState`](crate::AccountState) in this crate.
#[must_use]
pub fn state_at(period_until: Option<Day>, today: Day) -> EntitlementState {
    match period_until {
        Some(end) if end < today => EntitlementState::Lapsed,
        _ => EntitlementState::Active,
    }
}

/// Why a draft is not one the payments key may sign.
///
/// Seam: the error of [`EntitlementDraft::check`]; first caller is [`sign`](crate::sign) in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum DraftError {
    /// Version 0 is "no entitlement yet": the first entitlement is version 1.
    #[error("an entitlement's version starts at 1")]
    VersionZero,
}

/// An entitlement before it is signed (5.11): exactly the fields of the plan plus `version`, which 4.1's "the
/// higher wins" needs and 5.11 does not list (drift row X-DELTA-W1S13A-1).
///
/// The struct is built by literal in the tests, so a field added or removed breaks them (N1, N21), and
/// [`EntitlementDraft::claims`] names every field of the claims, so a field added there breaks the build.
///
/// Seam: first caller is [`Ledger::apply`](crate::Ledger::apply) in this crate; S13-INT-3 hands the drafts on to
/// [`hand_over`](crate::hand_over).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntitlementDraft {
    /// The account the entitlement is for.
    pub account: AccountId,
    /// The kind of account (5.11 `kind`).
    pub kind: AccountKind,
    /// The seats (5.11 `seats`).
    pub seats: u32,
    /// The quota (5.11 `quota_bytes`).
    pub quota: ByteSize,
    /// The retention (5.11 `retention_days`).
    pub retention: Days,
    /// The features (5.11 `features`).
    pub features: Features,
    /// The day the paid period ends; none: no end (an invited account without a limit).
    pub period_until: Option<Day>,
    /// The state word.
    pub state: EntitlementState,
    /// The regions the account may store in (5.11 `regions_allowed`).
    pub regions_allowed: RegionSet,
    /// The day the entitlement was issued (a day start: D37, nothing links it to the moment of a payment).
    pub issued_at: Day,
    /// The version: monotone per account, the higher wins (4.1).
    pub version: u64,
}

/// Caller: the ledger and [`sign`](crate::sign) in this crate.
impl EntitlementDraft {
    /// The names of the fields, in the order of the struct: the plan's fields of 5.11 (with the typed names `quota` and
    /// `retention` for `quota_bytes` and `retention_days`) and `version`.
    pub const FIELDS: [&'static str; 11] = [
        "account",
        "kind",
        "seats",
        "quota",
        "retention",
        "features",
        "period_until",
        "state",
        "regions_allowed",
        "issued_at",
        "version",
    ];

    /// The draft of `account` under `plan`, with the period, state, issue day and version the ledger decided.
    #[must_use]
    pub fn of_plan(
        account: AccountId,
        plan: PlanFacts,
        period_until: Option<Day>,
        state: EntitlementState,
        issued_at: Day,
        version: u64,
    ) -> EntitlementDraft {
        let PlanFacts {
            kind,
            seats,
            quota,
            retention,
            features,
            regions_allowed,
        } = plan;
        EntitlementDraft {
            account,
            kind,
            seats,
            quota,
            retention,
            features,
            period_until,
            state,
            regions_allowed,
            issued_at,
            version,
        }
    }

    /// Whether the draft may be signed.
    ///
    /// # Errors
    ///
    /// [`DraftError::VersionZero`] for version 0.
    pub fn check(&self) -> Result<(), DraftError> {
        if self.version == 0 {
            return Err(DraftError::VersionZero);
        }
        Ok(())
    }

    /// The claims the payments key signs for this draft: made out for the account, every day as its first second.
    ///
    /// Example: `retention: 30` days is 2,592,000 seconds in the claims, and `period_until: Day 20,000` is the second
    /// 1,728,000,000.
    #[must_use]
    pub fn claims(&self) -> EntitlementClaims {
        EntitlementClaims {
            whom: EntitlementFor::Account(self.account),
            kind: self.kind,
            seats: self.seats,
            quota: ByteCount::new(self.quota.get()),
            retention: Span::days(self.retention.get()),
            features: self.features.clone(),
            period_until: self.period_until.map(Day::start),
            state: self.state,
            regions_allowed: self.regions_allowed.clone(),
            issued_at: self.issued_at.start(),
            version: self.version,
        }
    }

    /// The bytes of [`EntitlementDraft::claims`] that are signed, for a program that hands them to the one with the key.
    /// There `EntitlementClaims::decode_payload` reads them.
    ///
    /// # Errors
    ///
    /// [`CanonicalError`]: the claims are longer than a document may be.
    ///
    /// Caller: `azlin_token::settle`.
    pub fn to_sign(&self) -> Result<Vec<u8>, CanonicalError> {
        self.claims().canonical_bytes()
    }
}
