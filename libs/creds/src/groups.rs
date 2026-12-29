//! Which metadata group an account lives on (planning/architecture.md section 2.4: "Accounts map to a
//! metadata group through a field in the map"; decision D-W1S9E3, drift row X-DELTA-W1S9E-3).
//!
//! THE HOLE THIS CLOSES. Every metadata group has an identity key of its own and certifies the credential
//! keys of its own voters, and the anchors name every group's identity key. A credential or an assertion
//! that verifies under the anchors therefore proves that SOME group of the map vouches for it, not that
//! the group that OWNS the account does: a voter of group 2 holds a perfectly valid credential key and
//! could vouch for an account that lives on group 1. Nothing that is signed says which group an account is
//! placed on: the placement is the map's.
//!
//! THE SEAM. [`AccountGroups`] is how a verifier says where an account lives. `verify_credential`,
//! `verify_assertion` and their variants TAKE it as a required parameter, so that no caller can forget
//! the check: once the chain verified (two signatures), the group of the verified certificate must be the
//! group `group_of` names for the account, or the call refuses with `GroupMismatch`, which is an ALARM:
//! the chain is authentic and the voter has no right to vouch for the account. An account the verifier
//! does not know is `UnknownAccount`, a refusal and never a default group.
//!
//! There is NO implementation here that answers for every account, and none may be added outside
//! `#[cfg(test)]` and test support: [`InstalledAccount`] knows exactly one account. The answer must come
//! from the verifier's own state (the registry's placement, a service's install config), never from the
//! credential that is being verified.

use core::fmt;

use azlin_regbase::{AccountId, MetaGroupId};

use crate::canon::Short;
use crate::error::Placement;

/// The metadata group each account lives on, as the verifier knows it.
///
/// `None` means "this verifier does not know the account": the verification refuses
/// (`UnknownAccount`), it never falls back to a group. The answer is a fact of the verifier's OWN state,
/// the registry's placement or the install config of a service; an implementation that returns the group
/// of the credential being verified, or any group for an account it has not placed, switches the check
/// off. During an account's move to another group (planning/architecture.md section 2.4: "an account
/// moves to another group whole") the credentials of its old group meet `GroupMismatch` until the
/// registry's answer changes: when the answer changes is the registry's decision.
///
/// Implements planning/architecture.md section 2.4 ("Accounts map to a metadata group through a field in
/// the map") and decision D-W1S9E3 (drift row X-DELTA-W1S9E-3).
///
/// Seam: S9g's `check_connection` and the nodes' verb handlers (the registry's placement of accounts,
/// from the map), S9i; the services A2 to A5 through [`InstalledAccount`]; the tests through their own
/// fixed tables.
pub trait AccountGroups {
    /// The metadata group `account` lives on, or `None` when this verifier does not know the account.
    fn group_of(&self, account: &AccountId) -> Option<MetaGroupId>;
}

/// The one account a service was installed for, and the metadata group it lives on: the answer of a
/// service that knows its account from its install config (planning/architecture.md section 5.11:
/// services verify an assertion against "the account id set at install"; the group is set beside it).
///
/// It answers for exactly that account and for no other (`None`), so it is not a permissive
/// implementation: a credential of any other account is `UnknownAccount`. The group must be the one the
/// map places the account on; taking it from the assertion that is being verified would switch the check
/// off.
///
/// Implements planning/architecture.md sections 2.4 and 5.11 and decision D-W1S9E3 (drift row
/// X-DELTA-W1S9E-3).
///
/// Caller: the services A2 to A5 (meet in org mode, the mail sending relay, the identity service's
/// admin API) pass one to `verify_assertion`, built from their install config; the tests.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct InstalledAccount {
    account: AccountId,
    group: MetaGroupId,
}

/// Prints the account as four bytes and `..`: never the whole id.
impl fmt::Debug for InstalledAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InstalledAccount")
            .field("account", &Short(self.account.as_bytes()))
            .field("group", &self.group)
            .finish()
    }
}

impl InstalledAccount {
    /// The installation of `account`, which lives on metadata group `group`.
    pub const fn new(account: AccountId, group: MetaGroupId) -> InstalledAccount {
        InstalledAccount { account, group }
    }

    /// The account this service was installed for.
    pub const fn account(&self) -> AccountId {
        self.account
    }

    /// The metadata group the account lives on.
    pub const fn group(&self) -> MetaGroupId {
        self.group
    }
}

impl AccountGroups for InstalledAccount {
    fn group_of(&self, account: &AccountId) -> Option<MetaGroupId> {
        if *account == self.account {
            Some(self.group)
        } else {
            None
        }
    }
}

/// The last step of `verify_credential` and `verify_assertion`, after the chain and both signatures
/// verified: the account is known (`UnknownAccount`) and the group whose identity key certified the
/// credential key is the group the account lives on (`GroupMismatch`).
pub(crate) fn check_placement(
    groups: &dyn AccountGroups,
    account: &AccountId,
    certified: MetaGroupId,
) -> Result<(), Placement> {
    let Some(home) = groups.group_of(account) else {
        return Err(Placement::UnknownAccount);
    };
    if home != certified && !azlin_seams::mutant!("creds_group_comparison_dropped") {
        return Err(Placement::GroupMismatch);
    }
    Ok(())
}

#[cfg(test)]
#[path = "groups_test.rs"]
mod groups_test;
