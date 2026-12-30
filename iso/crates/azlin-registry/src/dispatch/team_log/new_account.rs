//! Where the row of a new account comes from. The first entry of its team log is taken only when somebody has said that it may have storage:
//!
//! | who says it | the row |
//! |---|---|
//! | somebody has paid | is there since the payments service signed for it (`entitlement_put`) |
//! | the operator has invited somebody | is made here, from the paper that lies under the hash of the invitation's secret |
//! | the operator gives storage away | is made here, and it gets what the newest signed map says for everybody |
//!
//! Example: the operator sends Anna a link with a secret, and the signed paper for it lies here since yesterday: a team, 1 TB, five seats.
//! Her laptop opens the account and shows the secret. In one step the account is there with this plan, its log has its first entry, and the
//! paper has the name of the account. Whoever got the link from Anna and tries it too hears that it was used.
//!
//! The secret stands in the order, and from then on in the log of every server. There it is worth nothing any more, because the same order
//! has used it up.
//!
//! What everybody gets for nothing stands in the map and in no setting of a server. With a setting, somebody who has broken into the leader
//! could give storage away, and no other server of the group could say that it is wrong.

use azlin_cluster_map::map::{FreeAccount, SignUp};
use azlin_creds::EntitlementFor;
use azlin_keys::Secret;
use azlin_policy::{check_tightens, Policy};
use azlin_regbase::AccountId;
use azlin_seams::{AccountKind, Hash48};
use azlin_teamlog::Op;
use azlin_wire::ids::Voucher;

use super::refused::InvitationSays;
use super::{AddsAs, NotAdded, Stop};
use crate::account::entitlement::{open_free, open_invited};
use crate::account::AccountOutcome;
use crate::apply::Applied;
use crate::check::AccountSays;
use crate::dispatch::Entry;
use crate::erase_rows::erased;
use crate::error::StoreError;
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
        (AddsAs::First { invitation: None }, false) => {
            let free = given_away(view, account)??;
            let made = open_free(view, entry.checks.defaults, &entry.ctx, account, &free)?;
            Ok(Some(made.map(|_| ())))
        }
        (AddsAs::Member | AddsAs::Invited { .. } | AddsAs::Recovering, false) => {
            Err(NotAdded::NoAccount.into())
        }
        (_, true) => Ok(None),
    }
}

/// What this account gets although nobody has paid for it, or why it gets nothing. The caller has seen that it has no row.
///
/// Example: Anna's free account was erased in May, and her old laptop still has the first entry. It opens no second account with this
/// number, because the devices that have kept the old log would take the new one for a forged one.
pub(super) fn given_away(
    rows: &(impl RegistryRead + ?Sized),
    account: &AccountId,
) -> Result<Result<FreeAccount, NotAdded>, StoreError> {
    if erased(rows, *account)?.is_some() {
        return Ok(Err(NotAdded::Account(AccountSays::Closed)));
    }
    Ok(match rows.taken_map()?.map(|taken| taken.sign_up) {
        Some(SignUp::Free(free)) => Ok(free),
        Some(SignUp::Paid | SignUp::Invited) | None => Err(NotAdded::NoAccount),
    })
}

/// Whether the first entry of an account has at least the rules with which an account of this kind begins. Stricter ones are fine.
///
/// Example: the operator has invited a company, and the app draws the account of a private person. One admin alone could do everything in it,
/// files could leave the company, and nobody would write down who did what. No one would notice, because each of these rules is a choice that an
/// account may have.
///
/// The rules come from the same table as those in the row of the account ([`ByKind`](crate::policy::of_team::ByKind)). For four of them nothing is
/// stricter than another choice (who manages new people, how many admins sign, who updates the apps, how sizes are hidden), so they have to be
/// the same.
///
/// # Errors
///
/// [`NotAdded::SofterRules`]. It names the kind, so the app can draw the account again.
pub(super) fn has_the_rules_of<'e>(
    kind: AccountKind,
    ops: impl IntoIterator<Item = &'e Op>,
) -> Result<(), NotAdded> {
    let begins = Policy::defaults(kind);
    for op in ops {
        if let Op::Genesis { policy, .. } = op {
            check_tightens(&begins, policy).map_err(|_| NotAdded::SofterRules { kind })?;
        }
    }
    Ok(())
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
