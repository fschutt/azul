//! The operator's word that a key is over: a payments key, or a key of the metadata group (planning/
//! architecture.md section 4.1 "Operator rows that take access away are signed too", section 1.2 rule 7
//! "authority is a signature, never a row", section 2.4 "entitlements signed by the old key stay valid until
//! they expire"; ARCH29 9.13 X-D-11; decision D-W1S9E3; build unit S9, lane W1-S9d).
//!
//! The word names the key by its id and says what kind of key it is ([`RevokedKind`]). Every voter checks the
//! signature itself, while it applies the order. [`apply_key_revocation`] is the one way in which a key ends
//! before its time:
//!
//! ```text
//!                       ┌─ Payments ─► the stored windows of the key get `revoked_from`
//!  the operator's word ─┤
//!                       └─ Group ────► the key signs no more from now on (`keys/life.rs`)
//! ```
//!
//! # A payments key
//!
//! An entitlement is the payments key's authority. A key that is RETIRED stays good for what it signed
//! while it was in service (`KeyWindow::not_after`); a key that is STOLEN is not good for what a thief
//! signs and dates back into its window. The registry's STORED ANCHORS (the operator-signed key windows
//! of azlin-regbase) are the record of that difference: a window's `revoked_from` is the first second
//! from which what the key signs is not trusted, and azlin-creds' `verify_entitlement` refuses an
//! entitlement of that day or a later one (`Revoked`, which `apply_entitlement` answers with the refusal
//! `key_revoked`). Three rules keep a revocation from being undone:
//!
//! - it only ever moves EARLIER: a row whose `from` is later than the stored one (a replayed old row)
//!   changes nothing, so no sequence number is needed and a replay cannot weaken a revocation; a
//!   mistaken revocation is repaired by a new key and entitlements signed again, never by lifting it
//!   (a lifted revocation is what a thief waits for);
//! - it names a key the anchors know: a row for a key that is in no payments window is refused
//!   (`no_such_key`), because such a key verifies nothing anyway;
//! - the anchors are REPLACED as a whole by the entry that installs a new signed map, so that entry must
//!   carry the revocations over: [`carry_revocations`] is the function it calls (a window of the new set
//!   that names a revoked key keeps the earliest `revoked_from` of the stored ones).
//!
//! # A key of the group
//!
//! The leader changes the credential key every 30 days, and the old one ends on its day. No word is needed for
//! that. Ending a key at once is another thing: with it, one server that is in the hands of somebody else
//! could end one key after the other, and nobody could sign in any more. So there is no order of the leader
//! for it, and only the operator's word does it.
//!
//! *Example:* a disk with a sealed copy was sold. The operator signs "the group's key 5f3c... is over", each
//! voter checks the signature, the key loses all its copies in this step, and the leader makes the next one.
//!
//! The coordinator's answer (2026-11-14) to drift row X-DELTA-W1S9D-5 confirmed the reading; the row
//! kind itself is DRIFT X-DELTA-W1S9D-21: S45d's `Row` has no payments-key revocation, and the signature
//! domain of the row is the glue's to register.

use azlin_regbase::{AnchorSet, DayStart, LeaderTime, SignedBytes, SignerId};

use super::operator::OperatorError;
use super::refusal::{AccountRefusal, AccountWrite};
use crate::apply::{Applied, ApplyCtx};
use crate::error::ApplyError;
use crate::keys::life::{self, Ended};
use crate::store::{Change, RegistryRead};

/// What the key is for that the operator ends.
///
/// It stands in the signed word. A word about a payments key never touches a key of the group, and the other
/// way round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevokedKind {
    /// A payments key, which signs the entitlements.
    Payments,
    /// The identity key or a credential key of a metadata group.
    Group,
}

/// What a verified key revocation row says: the key, what it is for, and the first second from which what it
/// signs is not trusted: the earliest second the key may have been in other hands (the window's
/// `not_before` when that is not known, which refuses every date of the window).
///
/// Implements planning/architecture.md section 4.1 and X-D-11 (decision D-W1S9E3).
///
/// Seam: constructed by the S45-INT-5 glue from the operator-signed row of `azlin-oprows` (DRIFT
/// X-DELTA-W1S9D-21: S45d has no such row kind yet); read by `apply_key_revocation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyRevocationFacts {
    /// What the key is for.
    pub of: RevokedKind,
    /// The key, by its id.
    pub key: SignerId,
    /// The first second from which what the key signs is not trusted.
    ///
    /// A key of the group ends as a whole and at once, whatever stands here: what it has signed lives for at
    /// most 12 hours, and nobody can tell which of it a thief has signed.
    pub from: LeaderTime,
    /// The day the operator signed the row (carried for azctl; no rule here reads it).
    pub signed_at: DayStart,
}

/// The seam that verifies a signed key revocation row against the group's anchors at the leader's
/// stamp: the operator key's windows decide, as for every operator row.
///
/// The implementation must not keep a verdict between calls, must use no clock but `now`, and must not
/// read the anchors from anywhere but its argument (X-D-08: every voter reaches the same verdict).
///
/// Implements planning/architecture.md section 4.1 and section 1.2 rule 7.
///
/// Seam: implemented by the S45-INT-5 glue over `azlin-oprows` and `azlin-keycert`; the tests of this
/// module use a double.
pub trait KeyRevocationVerifier {
    /// The facts of `signed`, or the reason it does not verify.
    fn verify(
        &self,
        signed: &SignedBytes,
        anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<KeyRevocationFacts, OperatorError>;
}

/// The command that carries a signed key revocation row to the metadata group (the same verb as the
/// other operator rows, `operator_row_put`, X-D-03).
///
/// Caller: S9i's dispatcher (`Command::KeyRevocation`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyRevocationCmd {
    /// The signed row, verbatim.
    pub signed: SignedBytes,
}

/// What an applied key revocation row did.
///
/// Caller: `apply_key_revocation`; S9i answers the operator with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyRevocationReply {
    /// The id of the key the row was about.
    pub key: SignerId,
    /// `Updated` when a stored window or a key of the group changed, `Unchanged` when the key was revoked
    /// from that second or from an earlier one already.
    pub write: AccountWrite,
}

/// How a key revocation row ended: applied (or a repeat that changed nothing), or refused.
///
/// Caller: `apply_key_revocation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyRevocationOutcome {
    /// Applied, or a repeat.
    Done(KeyRevocationReply),
    /// Refused (`bad_operator_row`, `no_such_key`); nothing changed.
    Refused(AccountRefusal),
}

/// A refusal as an apply's answer.
fn refused(refusal: AccountRefusal) -> Applied<KeyRevocationOutcome> {
    Applied::nothing(KeyRevocationOutcome::Refused(refusal))
}

/// The earlier of the stored `revoked_from` (if any) and `from`.
fn earliest(held: Option<LeaderTime>, from: LeaderTime) -> LeaderTime {
    match held {
        Some(held) if held <= from => held,
        _ => from,
    }
}

/// Applies the operator's word about a key.
///
/// - `Payments`: every payments window of the named key gets `revoked_from` = the earlier of its own and
///   the row's `from`. The result is one `PutAnchors` (the anchors as stored, with the windows changed).
/// - `Group`: the key of this group with this id ends: it loses its sealed copies, and every node hears that
///   it is revoked.
///
/// A row that does not verify is `Forbidden(bad_operator_row)`; a key that no window of this kind and no row
/// of this group names is `NotFound(no_such_key)`; a row that changes nothing is a repeat. No event and no
/// effect. A failed read is an `Err`.
///
/// Implements planning/architecture.md section 4.1 and section 1.2 rule 7; X-D-11; D-W1S9E3.
///
/// Caller: S9i's dispatcher (`operator_row_put` of a key revocation), the leader's replay of signed
/// `ctl` rows (S45).
pub fn apply_key_revocation<V>(
    view: &impl RegistryRead,
    ver: &V,
    ctx: &ApplyCtx,
    cmd: &KeyRevocationCmd,
) -> Result<Applied<KeyRevocationOutcome>, ApplyError>
where
    V: KeyRevocationVerifier + ?Sized,
{
    let anchors = view.anchors()?;
    let facts = match ver.verify(&cmd.signed, &anchors, ctx.now) {
        Ok(facts) => facts,
        Err(_) => return Ok(refused(AccountRefusal::BadOperatorRow)),
    };
    match facts.of {
        RevokedKind::Payments => Ok(end_payments_key(anchors, &facts)),
        RevokedKind::Group => end_group_key(view, ctx, facts.key),
    }
}

/// A key of this metadata group ends.
fn end_group_key(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    key: SignerId,
) -> Result<Applied<KeyRevocationOutcome>, ApplyError> {
    let done = |write| KeyRevocationOutcome::Done(KeyRevocationReply { key, write });
    Ok(match life::revoke(view, ctx, &key)? {
        Ended::Now(changes) => Applied {
            changes,
            events: Vec::new(),
            effects: Vec::new(),
            reply: done(AccountWrite::Updated),
        },
        Ended::Before => Applied::nothing(done(AccountWrite::Unchanged)),
        Ended::NoSuchKey => refused(AccountRefusal::NoSuchKey),
    })
}

/// A payments key ends, in every window of the stored anchors that names it.
fn end_payments_key(
    anchors: AnchorSet,
    facts: &KeyRevocationFacts,
) -> Applied<KeyRevocationOutcome> {
    let mut revoked = anchors;
    let mut named = false;
    let mut changed = false;
    for window in revoked.payments.iter_mut() {
        if window.id() != facts.key {
            continue;
        }
        named = true;
        let from = earliest(window.revoked_from, facts.from);
        if window.revoked_from != Some(from) {
            window.revoked_from = Some(from);
            changed = true;
        }
    }
    if !named {
        return refused(AccountRefusal::NoSuchKey);
    }
    let write = if changed {
        AccountWrite::Updated
    } else {
        AccountWrite::Unchanged
    };
    let reply = KeyRevocationOutcome::Done(KeyRevocationReply {
        key: facts.key,
        write,
    });
    if !changed {
        return Applied::nothing(reply);
    }
    Applied {
        changes: vec![Change::PutAnchors(revoked)],
        events: Vec::new(),
        effects: Vec::new(),
        reply,
    }
}

/// The anchors a new signed map installs, with the revocations of the STORED anchors carried over: a
/// payments window of `incoming` that names a key some stored window has revoked gets the earliest
/// `revoked_from` of the stored windows of that key and of its own. The rest of `incoming` (the other
/// windows, the operator and identity lists, the map epoch) is returned as it came.
///
/// The entry that installs a map REPLACES the anchors; without this a new map would forget a revocation
/// and the thief's entitlements would verify again. A key that is not in `incoming` at all verifies
/// nothing (`UnknownKey`). One that comes back in a later map, after a map that dropped it, is still
/// revoked: the list beside the newest map remembers it ([`crate::cluster_rows::RevokedKeys`]).
///
/// Implements planning/architecture.md section 2.4 and X-D-11; D-W1S9E3.
///
/// Caller: the order that takes a new signed map (`dispatch/map.rs`), with the anchors that the registry
/// holds and the ones that the map gives.
pub fn carry_revocations(stored: &AnchorSet, incoming: AnchorSet) -> AnchorSet {
    let mut carried = incoming;
    for window in carried.payments.iter_mut() {
        let mut from = window.revoked_from;
        for held in stored.payments.iter() {
            if held.id() != window.id() {
                continue;
            }
            if let Some(held_from) = held.revoked_from {
                from = Some(earliest(from, held_from));
            }
        }
        window.revoked_from = from;
    }
    carried
}
