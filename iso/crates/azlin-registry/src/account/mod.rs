//! The account's life: entitlements, the unpaid timeline, the ban, the operator's rows and the
//! deletion's cool-off (planning/architecture.md section 2.4 "Entitlements come in signed", section
//! 4.1 "Operator rows that take access away are signed too", section 5.3 `reg_account`, section 5.11
//! "Entitlement v2", section 5.17 "Deleting an account on request", section 6.10 V7; build unit S9,
//! lane W1-S9d).
//!
//! Pure functions over [`crate::RegistryRead`], like every unit of the registry: they read, they
//! return the changes of their entry (an [`crate::Applied`]), they touch nothing, and they know no
//! clock but the leader's stamp of the entry ([`crate::ApplyCtx::now`]).
//!
//! | file | what |
//! |---|---|
//! | [`refusal`] | [`AccountRefusal`] (the status codes and words), [`AccountOutcome`], [`AccountReply`] |
//! | [`lifecycle`] | [`derive_state`], the ONE derivation of an account's state; [`settle`]; the tick [`sweep_accounts`]; the closed words of the log lines |
//! | [`notices`] | [`notice`]: what the people of an account hear about it, for example that its paid time ends |
//! | [`entitlement`] | [`apply_entitlement`]: a payments-key-signed entitlement applied to `reg_account`; the seams [`EntitlementVerifier`] and [`PolicyDefaults`] |
//! | [`ban`] | the ban's rules, [`MAX_BAN_GRACE`] |
//! | [`operator`] | [`apply_operator`]: lock, unlock, ban, unban, public links, the archive mark, each a row SIGNED by the operator and ordered by a per-account sequence number; the seam [`OperatorVerifier`] |
//! | [`keyrev`] | [`apply_key_revocation`]: the operator's signed row that ends a key: a payments key (`revoked_from` in its stored window, which only moves earlier) or a key of the metadata group, and [`carry_revocations`] for the entry that installs a new map; the seam [`KeyRevocationVerifier`] |
//! | [`delete`] | [`apply_delete`]: the state facts of the 14-day cool-off, and when a purge is due |
//!
//! # The model in one paragraph
//!
//! An account's stored state follows its FACTS: the paid period (`period_until`: writable for 14 days
//! after it, read-only for 90 more, locked on day 104), a ban (`ban_until`: reads until the day, then
//! locked), the operator's hold, an archive mark and a deletion's cool-off. [`derive_state`] says what
//! the state is at the leader's stamp; every write of an account row stores it ([`settle`]) and the
//! tick brings the accounts whose next step is due up to date, so the credential checks of S9b and S9g
//! read a stored state that does not lag. A payment lifts exactly the lapse and nothing else; nothing
//! here deletes anything.
//!
//! # Seams, and the units that implement them
//!
//! - [`EntitlementVerifier`]: the S9i glue over `azlin_creds::verify_entitlement`;
//! - [`PolicyDefaults`]: the S9-int glue over `azlin-policy`;
//! - [`OperatorVerifier`] and [`KeyRevocationVerifier`]: azinit, over `azlin-oprows` and `azlin-keycert`;
//! - [`DeleteFacts`]: built by S46's glue after it verified the signed `account_delete` entry.
//!
//! The drift rows of this unit are in `notes/audits/closeout-2026-11/delta/W1S9D.tsv`.

pub mod ban;
pub mod delete;
pub mod entitlement;
pub mod held;
pub mod invitation;
pub mod invited;
pub mod keyrev;
pub mod lifecycle;
pub mod notices;
pub mod operator;
pub mod refusal;

#[cfg(test)]
mod tests;

pub use ban::MAX_BAN_GRACE;
pub use delete::{apply_delete, purge_day, purge_is_due, DeleteFacts, DELETE_COOLOFF};
pub use entitlement::{
    apply_entitlement, EntitlementError, EntitlementFacts, EntitlementPut, EntitlementVerifier,
    PolicyDefaults,
};
pub use held::{files, note, Files};
pub use invitation::{sweep_invitations, InvitationSweep};
pub use invited::{apply_invitation, InvitationOutcome, InvitationPut};
pub use keyrev::{
    apply_key_revocation, carry_revocations, KeyRevocationCmd, KeyRevocationFacts,
    KeyRevocationOutcome, KeyRevocationReply, KeyRevocationVerifier, RevokedKind,
};
pub use lifecycle::{
    derive_state, settle, sweep_accounts, AccountSweep, Derived, Detail, LOCK_AFTER, PURGE_DUE_MAX,
    READ_ONLY_SPAN, WRITABLE_GRACE,
};
pub use notices::{notice, ENDS_SOON};
pub use operator::{
    apply_operator, OperatorAction, OperatorError, OperatorFacts, OperatorRowCmd, OperatorVerifier,
    ORDER_AHEAD_MOST,
};
pub use refusal::{AccountOutcome, AccountRefusal, AccountReply, AccountWrite};
