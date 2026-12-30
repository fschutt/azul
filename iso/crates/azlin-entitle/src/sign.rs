//! Signing an entitlement with the payments key (planning/architecture.md 1.2 rule 7 "entitlements: the payments key",
//! 2.4 "Entitlements come in signed", 5.11; build unit S13, lane W1-S13a).
//!
//! What is signed, under which name and in which bytes, is [`azlin_creds`]' business: this module turns a draft into
//! its claims, calls [`azlin_creds::sign_entitlement`] and keeps the result beside the account it is for ([`Issued`]).
//! Whether the key that signed was a payments key at that time is the reader's question:
//! [`azlin_creds::verify_entitlement`] answers it from the keys of the signed map.
//!
//! WHO HOLDS THE KEY is an [`Issuer`]. [`PaymentsKey`] is one that has the key at hand (AzCtl's `account invite`, a
//! test). The payments service gives the ledger another one, which asks a program of its own that holds the key and has
//! no network: the program that reads the provider's answers never sees the key.

use azlin_creds::{EntitlementError, EntitlementFor, SignedEntitlement, Signer, WireError};
use azlin_keys::Entropy;

use crate::draft::{DraftError, EntitlementDraft};
use crate::ids::{AccountId, Day};

/// Why a draft was not signed.
///
/// Caller: [`hand_over`](crate::hand_over) leaves the draft owed; AzCtl's `account invite` shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    /// The draft may not be signed ([`EntitlementDraft::check`]).
    #[error("the draft cannot be signed: {0}")]
    Draft(#[from] DraftError),
    /// No entitlement was made: the holder of the key declined or was not there, its signature does not verify, or the
    /// claims do not fit.
    #[error("no entitlement was made: {0}")]
    Entitlement(#[from] EntitlementError),
}

/// Why a signed entitlement is none the ledger issued.
///
/// Caller: [`Issued::of`] and [`Issued::decode`]; the store of the queue, which reads its rows with them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotIssued {
    /// The bytes are no signed entitlement.
    #[error("the bytes are no signed entitlement: {0}")]
    Malformed(#[from] WireError),
    /// It is an invitation: it is good for the first account that shows its secret, so it goes to a person and never
    /// into the queue.
    #[error("the entitlement is for whoever shows its secret first, not for an account")]
    NotForAnAccount,
    /// Its day of issue is past the last day that fits.
    #[error("the day of issue is past the last day that fits")]
    Day,
}

/// A signed entitlement of one account: what the ledger issued, the queue holds and the registry stores.
///
/// The claims in it are not verified here: who made it with [`sign`] knows them, and the registry verifies them.
///
/// Caller: [`Outbox::enqueue`](crate::Outbox::enqueue); the `accounts` database keeps the latest one of each account for
/// [`Outbox::resubmit_since`](crate::Outbox::resubmit_since).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issued {
    account: AccountId,
    issued_at: Day,
    paper: SignedEntitlement,
}

/// Caller: the outbox of this crate, its stores and its sinks.
impl Issued {
    /// `paper` as one the queue can hold.
    ///
    /// # Errors
    ///
    /// [`NotIssued::NotForAnAccount`] for an invitation, [`NotIssued::Day`] for a day of issue that does not fit.
    pub fn of(paper: SignedEntitlement) -> Result<Issued, NotIssued> {
        let account = match paper.claims().whom {
            EntitlementFor::Account(account) => account,
            EntitlementFor::FirstWhoShows(_) => return Err(NotIssued::NotForAnAccount),
        };
        let issued_at = Day::from_start(paper.claims().issued_at).ok_or(NotIssued::Day)?;
        Ok(Issued {
            account,
            issued_at,
            paper,
        })
    }

    /// The entitlement of the bytes [`SignedEntitlement::encode`] wrote: how a store reads its row.
    ///
    /// # Errors
    ///
    /// [`NotIssued`].
    pub fn decode(bytes: &[u8]) -> Result<Issued, NotIssued> {
        Issued::of(SignedEntitlement::decode(bytes)?)
    }

    /// The account.
    #[must_use]
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The version (the higher wins).
    #[must_use]
    pub fn version(&self) -> u64 {
        self.paper.claims().version
    }

    /// The day it was issued.
    #[must_use]
    pub fn issued_at(&self) -> Day {
        self.issued_at
    }

    /// The entitlement itself: [`SignedEntitlement::encode`] has the bytes that `entitlement_put` carries.
    #[must_use]
    pub fn paper(&self) -> &SignedEntitlement {
        &self.paper
    }

    /// Whether the two say the same. A draft that is signed twice has the same claims and two different signatures (the
    /// post-quantum one takes random bytes), so the claims decide and the signatures do not.
    #[must_use]
    pub fn says_the_same(&self, other: &Issued) -> bool {
        self.paper.payload() == other.paper.payload()
    }
}

/// Who turns a draft into a signed entitlement.
///
/// Caller: [`hand_over`](crate::hand_over) and [`settle_fast_forwards`](crate::settle_fast_forwards).
pub trait Issuer {
    /// The signed entitlement of `draft`.
    ///
    /// # Errors
    ///
    /// [`SignError`]: nothing was signed.
    fn issue(&mut self, draft: &EntitlementDraft) -> Result<Issued, SignError>;
}

/// The issuer that has the payments key at hand.
///
/// Caller: the program that holds the key, AzCtl's `account invite`, the tests.
pub struct PaymentsKey<'a> {
    /// The key.
    pub signer: &'a dyn Signer,
    /// The random bytes of the post-quantum signature.
    pub random: &'a mut dyn Entropy,
}

impl Issuer for PaymentsKey<'_> {
    fn issue(&mut self, draft: &EntitlementDraft) -> Result<Issued, SignError> {
        sign(draft, self.signer, self.random)
    }
}

/// Signs `draft` with the payments key.
///
/// # Errors
///
/// [`SignError`]: a draft that may not be signed, or a key that made no signature that verifies.
///
/// Caller: [`PaymentsKey`].
pub fn sign(
    draft: &EntitlementDraft,
    signer: &dyn Signer,
    random: &mut dyn Entropy,
) -> Result<Issued, SignError> {
    draft.check()?;
    Ok(Issued {
        account: draft.account,
        issued_at: draft.issued_at,
        paper: azlin_creds::sign_entitlement(signer, draft.claims(), random)?,
    })
}
