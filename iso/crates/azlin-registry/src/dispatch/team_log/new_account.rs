//! Where the row of a new account comes from. The first entry of its team log is taken only when somebody has said that it may have storage:
//!
//! | who says it | the row |
//! |---|---|
//! | somebody has paid | is there since the payments service signed for it (`entitlement_put`) |
//! | the operator has invited somebody | is made here, from the paper that lies under the hash of the invitation's secret |
//!
//! Example: the operator sends Anna a link with a secret, and the signed paper for it lies here since yesterday: a team, 1 TB, five seats.
//! Her laptop opens the account and shows the secret. In one step the account is there with this plan, its log has its first entry, and the
//! paper has the name of the account. Whoever got the link from Anna and tries it too hears that it was used.
//!
//! The secret stands in the order, and from then on in the log of every server. There it is worth nothing any more, because the same order
//! has used it up.

use azlin_creds::EntitlementFor;
use azlin_keys::Secret;
use azlin_regbase::AccountId;
use azlin_seams::Hash48;
use azlin_wire::ids::Voucher;

use super::refused::InvitationSays;
use super::{AddsAs, NotAdded, Stop};
use crate::account::entitlement::open_invited;
use crate::account::AccountOutcome;
use crate::apply::Applied;
use crate::dispatch::Entry;
use crate::rows::InvitationRow;
use crate::store::{Change, RegistryRead};

/// The row of the account, when this change makes it. `None`: it is there already.
///
/// # Errors
///
/// Nobody has said that this account may have storage, or the store did not answer.
pub(super) fn opened(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    account: &AccountId,
    by: &AddsAs,
) -> Result<Option<Applied<()>>, Stop> {
    let is_there = view.account(account)?.is_some();
    match (by, is_there) {
        (
            AddsAs::First {
                invitation: Some(secret),
            },
            false,
        ) => invited(view, entry, account, secret).map(Some),
        (
            AddsAs::Member
            | AddsAs::Invited { .. }
            | AddsAs::First { invitation: None }
            | AddsAs::Recovering,
            false,
        ) => Err(NotAdded::NoAccount.into()),
        (_, true) => Ok(None),
    }
}

/// The hash under which the paper lies for whoever shows this secret.
#[must_use]
pub fn lies_under(secret: &Voucher) -> Option<Hash48> {
    match EntitlementFor::who_shows(&Secret::from_bytes(*secret.as_bytes())) {
        EntitlementFor::FirstWhoShows(hash) => Some(hash),
        EntitlementFor::Account(_) => None,
    }
}

fn invited(
    view: &impl RegistryRead,
    entry: &Entry<'_>,
    account: &AccountId,
    secret: &Voucher,
) -> Result<Applied<()>, Stop> {
    let refused = |why| Stop::from(NotAdded::Invitation(why));
    let row = match lies_under(secret) {
        Some(hash) => view.invitation(&hash)?,
        None => None,
    };
    let row = row.ok_or_else(|| refused(InvitationSays::Unknown))?;
    if row.used_by.is_some() {
        return Err(refused(InvitationSays::Used));
    }
    // The paper is checked again: the key that signed it may be revoked since it came.
    let checks = entry.checks;
    let made = open_invited(
        view,
        checks.entitlement,
        checks.defaults,
        &entry.ctx,
        account,
        &row,
    )?;
    match &made.reply {
        AccountOutcome::Done(_) => {}
        AccountOutcome::Refused(why) => {
            return Err(refused(InvitationSays::DoesNotCount(*why)));
        }
        // Only an account that is there can have a newer paper.
        AccountOutcome::Stale { .. } => {
            return Err(super::broken("a_new_account_has_a_newer_paper").into());
        }
    }
    let mut made = made.map(|_| ());
    made.changes.push(Change::PutInvitation(InvitationRow {
        used_by: Some(*account),
        ..row
    }));
    Ok(made)
}
