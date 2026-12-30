//! Paid plans that wait for the first who shows their secret ([`InvitationRow`]).
//!
//! | step | who |
//! |---|---|
//! | the payments service signs a paper with the hash of a secret in it, and `entitlement_put` writes the row | [`super::entitlement`] |
//! | the first entry of a new team log brings the secret; the account gets the plan, and the row keeps its name | the order of the first entry |
//! | the last day is over, and the row goes away | [`sweep_invitations`] |

use azlin_regbase::DayStart;

use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::store::{Change, PageLimit, RegistryRead};

#[cfg(doc)]
use crate::rows::InvitationRow;

/// What one pass over the invitations did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvitationSweep {
    /// How many invitations are gone, used or not.
    pub gone: usize,
    /// Whether the pass took as many as it may: then the next tick goes on.
    pub more: bool,
}

/// Takes the invitations away whose last day is over, the oldest first and at most `limit`.
///
/// # Errors
/// The store did not answer.
pub fn sweep_invitations(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    limit: PageLimit,
) -> Result<Applied<InvitationSweep>, ApplyError> {
    let over = view.invitations_over(DayStart::of(ctx.now), limit)?;
    let gone = over.len();
    Ok(Applied {
        changes: over.into_iter().map(Change::DeleteInvitation).collect(),
        events: Vec::new(),
        effects: Vec::new(),
        reply: InvitationSweep {
            gone,
            more: gone >= limit.get(),
        },
    })
}
