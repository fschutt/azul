//! A paid plan for somebody whose account nobody knows yet.
//!
//! The operator signs a paper with the hash of a secret in it and brings it with `entitlement_put`, and
//! [`apply_invitation`] writes it down. He sends the secret to Anna in a link. When her device writes the first entry of
//! her team log, it shows the secret, and her account gets the plan ([`super::entitlement::open_invited`]).
//!
//! The registry has the hash and never the secret, so whoever reads the registry cannot use the invitation.

use azlin_regbase::{DayStart, SignedBytes};
use azlin_seams::Hash48;

use super::entitlement::{begun, same_claims, EntitlementVerifier};
use super::refusal::AccountRefusal;
use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::rows::InvitationRow;
use crate::store::{Change, RegistryRead};

/// The command: the paper, verbatim, and the hash in it.
///
/// Caller: `entitlement_put`, for a paper that names no account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvitationPut {
    /// The hash of the secret, as the paper has it. The verifier compares both.
    pub secret_hash: Hash48,
    pub signed: SignedBytes,
}

/// What became of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvitationOutcome {
    /// It waits now for the first who shows the secret.
    Open,
    /// It was brought before. Somebody may have used it since then.
    Already,
    /// Nothing changed.
    Refused(AccountRefusal),
}

/// Writes an invitation down.
///
/// The same paper can come any number of times, also after somebody has used it: nobody gets a second plan by that. Another
/// paper with the same secret is refused, as long as the first one counts. *Example:* the payments key was stolen at noon, and
/// the operator signs this morning's invitation again with the new key. The old paper counts for nothing now, so the new one
/// takes its place, and the link that Anna has goes on working.
///
/// # Errors
/// The store did not answer.
pub fn apply_invitation<V: EntitlementVerifier + ?Sized>(
    view: &impl RegistryRead,
    ver: &V,
    ctx: &ApplyCtx,
    cmd: &InvitationPut,
) -> Result<Applied<InvitationOutcome>, ApplyError> {
    let no = |why| Ok(Applied::nothing(InvitationOutcome::Refused(why)));
    let anchors = view.anchors()?;
    let checked = |signed: &SignedBytes| {
        let verdict = ver.invitation(signed, &cmd.secret_hash, &anchors, ctx.now);
        begun(verdict, ctx.now)
    };
    let facts = match checked(&cmd.signed) {
        Ok(facts) => facts,
        Err(why) => return no(why),
    };
    // Without a last day the row would stay for ever.
    let Some(over_from) = facts.period_until else {
        return no(AccountRefusal::BadEntitlement);
    };
    if over_from <= DayStart::of(ctx.now) {
        return no(AccountRefusal::InvitationOver);
    }
    if let Some(held) = view.invitation(&cmd.secret_hash)? {
        let is_used = held.used_by.is_some();
        // One whose key was revoked opens nothing any more. A new one takes its place, also one that says the same: the
        // operator signs the plan again with his new key.
        if is_used || checked(&held.signed).is_ok() {
            return if same_claims(&held.signed, &cmd.signed) {
                Ok(Applied::nothing(InvitationOutcome::Already))
            } else if is_used {
                no(AccountRefusal::InvitationUsed)
            } else {
                no(AccountRefusal::EntitlementConflict)
            };
        }
    }
    let row = InvitationRow {
        secret_hash: cmd.secret_hash,
        signed: cmd.signed.clone(),
        used_by: None,
        over_from,
    };
    Ok(Applied {
        changes: vec![Change::PutInvitation(row)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: InvitationOutcome::Open,
    })
}
