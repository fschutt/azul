//! Entitlements: the payments key's signed plan facts, applied to `reg_account` (planning/
//! architecture.md section 2.4 "Entitlements come in signed", section 4.1 flows ("a payment ... what
//! makes a repeat harmless: the provider's event id; the entitlement's version (the higher wins)"),
//! section 5.11 "Entitlement v2", section 1.2 rule 7 "authority is a signature, never a row"; build
//! unit S9, lane W1-S9d).
//!
//! The payments service signs an entitlement (`azlin-entitlement-v3`) and submits it to the account's
//! metadata group with `entitlement_put`; [`apply_entitlement`] verifies it through the seam
//! [`EntitlementVerifier`] and applies it:
//!
//! - the FIRST put of an account makes it: state derived from the period, `meta_group` the group the
//!   entry runs in, the policy the defaults of its kind ([`PolicyDefaults`]), `policy_epoch` 0;
//! - a put with a HIGHER version replaces the plan facts the entitlement owns (kind, seats, quota,
//!   retention, features, period, regions) and the signed bytes, verbatim, and touches nothing else;
//! - a LOWER version is `Stale { current }`; the SAME version with the SAME claims is a repeat that
//!   changes nothing; the same version with other claims is `Conflict(entitlement_conflict)`;
//! - a put that would make the kind of the account smaller is `Conflict(kind_goes_down)`;
//! - when the key that signed the paper in the row was stolen before that day, the row still keeps its
//!   plan, but neither the version nor the kind of that paper holds anything back (`HeldPaper`);
//! - a put that does not verify, names another account than the command, or was issued on a day that
//!   has not begun changes nothing;
//! - an account that was erased takes no paper any more (`Conflict(erased)`), and this is asked first.
//!
//! The registry never computes money: the period is the payments service's, signed. What the period
//! means for the account's state is the lifecycle's (`lifecycle::derive_state`).
//!
//! # What an entitlement does not do
//!
//! - `state` (`Active` or `Lapsed`): recorded in the signed bytes and read by nobody here; the account
//!   lapses by `period_until` and the contract's timeline, never by a word (DRIFT X-DELTA-W1S9D-4);
//! - the unlinkability of payer and account (D37): the facts carry no payer, the log line of a put
//!   carries no amount, no currency and no payer, and the bytes are stored verbatim and never parsed
//!   by the registry beyond [`EntitlementFacts`].
//!
//! # The key's window and its revocation (coordinator note 0C, X-D-11)
//!
//! An entitlement signed by an OLD key stays valid ("entitlements signed by the old key stay valid
//! until they expire", section 2.4: the window is tested at the day it was issued), but a REVOKED key
//! is not a retired one: azlin-creds refuses an entitlement issued at or after the key's
//! `revoked_from`. This module therefore (1) hands the verifier the group's REPLICATED anchors
//! (`RegistryRead::anchors`, never a node's cached map: the apply must reach the same verdict on every
//! voter) and the leader's stamp of the put, (2) verifies EVERY put, also a byte-identical repeat (it
//! never keeps a verdict: a repeat of an entitlement whose key was revoked meanwhile is refused, not
//! taken for a repeat), and (3) answers a verifier's `KeyRevoked` with a refusal of its own,
//! `key_revoked` (an alarm: the dispatcher counts it and shows it to the operator), a day that has
//! not begun with `issued_in_the_future` and every other error with `bad_entitlement`. The anchors
//! carry `KeyWindow::revoked_from` (azlin-regbase, decision D-W1S9E3): whoever writes the anchors
//! writes the revocation, and this module reads it only through them. Where the revocation of a
//! payments key is written, and what becomes of an entitlement stored before it, is DRIFT
//! X-DELTA-W1S9D-5 and -6.

use core::cmp::Ordering;

use azlin_cluster_map::map::FreeAccount;
use azlin_creds::SignedEntitlement;
use azlin_keys::Span;
use azlin_regbase::{
    AccountId, AccountKind, AnchorSet, DayStart, EntitlementState, Features, LeaderTime,
    PolicyEpoch, RegionSet, SignedBytes,
};
use azlin_seams::{ByteCount, Hash48};

use super::held::noted;
use super::lifecycle::{settle, step_lines};
use super::refusal::{
    refused, stale, unchanged, AccountOutcome, AccountRefusal, AccountReply, AccountWrite,
};
use crate::apply::{Applied, ApplyCtx};
use crate::erase_rows::erased;
use crate::error::{ApplyError, StoreError};
use crate::policy::AccountPolicy;
use crate::rows::{AccountDoor, AccountRow, AccountState, Holds, InvitationRow, LogActor};
use crate::store::{Change, RegistryRead};

/// How far ahead of the leader's day the day of an entitlement may lie: one day (the payments
/// machine's clock may run a little ahead of the leader's at midnight).
const ISSUE_AHEAD: Span = Span::days(1);

/// The plan facts of an entitlement that was verified for one account (planning/architecture.md section 5.11: `kind`, `seats`, `quota_bytes`, `retention_days`, `features`, `period_until`, `state`,
/// `regions_allowed`, `issued_at`; `version` is DRIFT D-9 of the brief and R10 of the lanes' common
/// rules).
///
/// Implements planning/architecture.md section 5.11 and COMMON-W1R R10.
///
/// Seam: constructed by the S9i glue (`CredsEntitlementVerifier`) from azlin-creds'
/// `VerifiedEntitlement` (COMMON-W1R R5: a facts type of an iso crate is built by a glue unit);
/// read by `apply_entitlement`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntitlementFacts {
    /// The kind of account.
    pub kind: AccountKind,
    /// How many seats (members) the account has.
    pub seats: u32,
    /// The storage quota.
    pub quota: ByteCount,
    /// How long deleted data is kept: a whole number of days.
    pub retention: Span,
    /// The features (team, sso, lock, audit, residency_choice, escrow, requests...); words this
    /// build does not know are kept (section 5.1 principle 6).
    pub features: Features,
    /// The end of the paid period; `None`: an entitlement without a period never lapses.
    pub period_until: Option<DayStart>,
    /// Paid up, or lapsed (DRIFT X-DELTA-W1S9D-4: recorded, never read by this module).
    pub state: EntitlementState,
    /// The regions the account may choose.
    pub regions_allowed: RegionSet,
    /// The day the entitlement was issued (a day start: D37).
    pub issued_at: DayStart,
    /// A number that grows with every entitlement of the account: the higher wins.
    pub version: u64,
}

/// Why an entitlement gives this account no plan: the verifier's answer, which the apply turns into one
/// refusal (`NotYetIssued` is `issued_in_the_future`, `KeyRevoked` is `key_revoked`, `ForSomebodyElse` is
/// `wrong_account`, `Over` is `invitation_over`, every other is `bad_entitlement`).
///
/// Seam: constructed by the S9i glue from azlin-creds' `EntitlementError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EntitlementError {
    /// The bytes do not decode as an entitlement.
    #[error("the entitlement does not decode")]
    Malformed,
    /// The signing key is not a payments key of the anchors.
    #[error("the signing key is not a payments key of the anchors")]
    UnknownKey,
    /// No window of the signing key covers the day the entitlement was issued.
    #[error("no window of the signing key covers the day the entitlement was issued")]
    KeyWindow,
    /// The signing key is revoked from a time at or before the entitlement's issue day (a retired
    /// key is not a revoked one: X-D-11).
    #[error("the signing key is revoked")]
    KeyRevoked,
    /// The entitlement was issued on a day that has not begun at the leader's stamp.
    #[error("the entitlement was issued on a day that has not begun")]
    NotYetIssued,
    /// The signature does not verify.
    #[error("the signature does not verify")]
    BadSignature,
    /// It is good and made out for another account, or it is an invitation, which counts for the first who
    /// shows its secret.
    #[error("the entitlement is for somebody else")]
    ForSomebodyElse,
    /// It is an invitation, and its last day is over.
    #[error("the last day of the invitation is over")]
    Over,
}

/// The seam that verifies a signed entitlement: it decodes the bytes and checks the payments key's
/// signature against the group's anchors at the leader's stamp, and answers the facts, or why not.
///
/// The implementation must not keep a verdict between calls (a key can be revoked between two
/// puts of the same bytes), must use no clock but `now`, and must not read the anchors from
/// anywhere but its argument: the registry hands it the group's replicated anchors, so every voter
/// reaches the same verdict (X-D-08).
///
/// Implements planning/architecture.md section 2.4 ("the group verifies the payments key and applies
/// it to `reg_account`") and X-D-11.
///
/// Seam: implemented by the S9i glue over `azlin_creds::verify_entitlement` (0R of the brief); the
/// tests of this module use a double.
pub trait EntitlementVerifier {
    /// What `signed` gives to `account`, or the reason why it gives nothing.
    fn verify(
        &self,
        signed: &SignedBytes,
        account: &AccountId,
        anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError>;

    /// What `signed` gives to the first who shows the secret with this hash, or the reason why it gives nothing. The
    /// rules are those of [`EntitlementVerifier::verify`].
    ///
    /// A verifier that knows no invitations refuses every one of them.
    fn invitation(
        &self,
        _signed: &SignedBytes,
        _secret_hash: &Hash48,
        _anchors: &AnchorSet,
        _now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        Err(EntitlementError::ForSomebodyElse)
    }
}

/// The seam that gives a new account its policy: the defaults of its kind (section 5.10: the table is
/// azlin-policy's, COMMON-W1R R11, and the registry keeps no table of its own).
///
/// Implements planning/architecture.md section 5.10 and COMMON-W1R R11 (DRIFT X-DELTA-W1S9D-1: the
/// brief's `apply_entitlement` has no way to ask for `default_for(kind)`).
///
/// Seam: implemented by the S9-int glue over `azlin_policy` (`From<&azlin_policy::Policy> for
/// PolicyCore`, one test per kind that compares both); the tests of this module use a double.
pub trait PolicyDefaults {
    /// The policy of a new account of this kind (or of an account whose kind goes up while its
    /// policy was never set by an admin).
    fn policy_for(&self, kind: AccountKind) -> AccountPolicy;
}

/// The command `entitlement_put`: the account it is for and the signed entitlement, verbatim.
///
/// Implements planning/architecture.md section 5.11 (`entitlement_put`).
///
/// Caller: S9i's dispatcher (`Command::EntitlementPut`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntitlementPut {
    /// The account the put is for.
    pub account: AccountId,
    /// The signed entitlement (`azlin-entitlement-v3`), as the payments service signed it.
    pub signed: SignedBytes,
}

/// The rank of a kind in the order a plan can go up: personal, family, team, business. The kinds'
/// own `Ord` is declaration order for sorting and is no privilege order, so the plan's own sequence
/// is spelled out here.
fn kind_rank(kind: AccountKind) -> u8 {
    match kind {
        AccountKind::Personal => 0,
        AccountKind::Family => 1,
        AccountKind::Team => 2,
        AccountKind::Business => 3,
    }
}

/// Which way an entitlement moves an account's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KindMove {
    /// The same kind.
    Same,
    /// Up: personal, family, team, business.
    Up,
    /// Down.
    Down,
}

/// The move from one kind to another.
fn kind_move(from: AccountKind, to: AccountKind) -> KindMove {
    match kind_rank(to).cmp(&kind_rank(from)) {
        Ordering::Equal => KindMove::Same,
        Ordering::Greater => KindMove::Up,
        Ordering::Less => KindMove::Down,
    }
}

/// Whether the day on which an entitlement was issued, or an order was signed, lies more than one day ahead of the leader's day.
pub(super) fn issued_too_late(issued_at: DayStart, now: LeaderTime) -> bool {
    match DayStart::of(now).plus_days(ISSUE_AHEAD) {
        Some(latest) => issued_at > latest,
        None => false,
    }
}

/// Writes the plan facts the entitlement owns, and the signed bytes, into `row`. The chosen `region`
/// is not one of them, and nothing checks it against `regions_allowed` (DRIFT X-DELTA-W1S9D-16).
fn write_plan(row: &mut AccountRow, facts: &EntitlementFacts, signed: &SignedBytes) {
    row.seats = facts.seats;
    row.quota = facts.quota;
    row.retention = facts.retention;
    row.features = facts.features.clone();
    row.period_until = facts.period_until;
    row.regions_allowed = facts.regions_allowed.clone();
    row.entitlement = Some(signed.clone());
    row.entitlement_version = facts.version;
}

/// Applies a signed entitlement to the account's row (see the module documentation for the rules).
///
/// The order of the checks: an account that was erased takes no paper (`erased`); the group's anchors are read; the verifier answers (a failure is
/// `bad_entitlement`, a revoked key `key_revoked`, a day that has not begun
/// `issued_in_the_future`, a paper for somebody else `wrong_account`); its day may lie no more than one day ahead; then the account is read
/// and the versions compared. A failed read is an `Err`, never an absent account. The result commits
/// at most one row write and the state steps the put caused (a payment lifting a lapse writes an
/// `unlocked` line); it emits no event (no row of section 5.13 is about it) and no effect.
///
/// Implements planning/architecture.md section 2.4, section 4.1 flows, section 5.11 and section 1.2
/// rule 7; COMMON-W1R R10; X-D-11.
///
/// Caller: S9i's dispatcher (`entitlement_put`, S3d native verb, the leader's replay after a
/// restore: 2.17 "the payments service submits again every entitlement it issued after the
/// snapshot's time").
pub fn apply_entitlement<V, D>(
    view: &impl RegistryRead,
    ver: &V,
    defaults: &D,
    ctx: &ApplyCtx,
    cmd: &EntitlementPut,
) -> Result<Applied<AccountOutcome>, ApplyError>
where
    V: EntitlementVerifier + ?Sized,
    D: PolicyDefaults + ?Sized,
{
    if is_erased(view, &cmd.account)? {
        return Ok(refused(AccountRefusal::Erased));
    }
    let anchors = view.anchors()?;
    let facts = match begun(
        ver.verify(&cmd.signed, &cmd.account, &anchors, ctx.now),
        ctx.now,
    ) {
        Ok(facts) => facts,
        Err(why) => return Ok(refused(why)),
    };
    match view.account(&cmd.account)? {
        None => create(view, defaults, ctx, &cmd.account, &cmd.signed, &facts),
        Some(row) => update(view, defaults, ctx, cmd, &facts, &row),
    }
}

/// Whether the journal of deletions has a line about this account.
///
/// *Example:* Anna's account was erased in May. In June the payments service has to send every paper again that it
/// signed since April, because the registry came back from a copy. Without this question the paper would make an account
/// again under the number of the erased one.
fn is_erased(view: &impl RegistryRead, account: &AccountId) -> Result<bool, StoreError> {
    Ok(erased(view, *account)?.is_some())
}

/// The facts of a paper that counts now, or the refusal of one that does not.
pub(super) fn begun(
    verdict: Result<EntitlementFacts, EntitlementError>,
    now: LeaderTime,
) -> Result<EntitlementFacts, AccountRefusal> {
    let facts = verdict.map_err(|why| match why {
        EntitlementError::NotYetIssued => AccountRefusal::IssuedInTheFuture,
        EntitlementError::KeyRevoked => AccountRefusal::KeyRevoked,
        EntitlementError::ForSomebodyElse => AccountRefusal::WrongAccount,
        EntitlementError::Over => AccountRefusal::InvitationOver,
        EntitlementError::Malformed
        | EntitlementError::UnknownKey
        | EntitlementError::KeyWindow
        | EntitlementError::BadSignature => AccountRefusal::BadEntitlement,
    })?;
    if issued_too_late(facts.issued_at, now) {
        return Err(AccountRefusal::IssuedInTheFuture);
    }
    Ok(facts)
}

/// The account of somebody who has shown the secret of the invitation `row`: it gets the plan of the paper.
///
/// The paper is checked again, although it was good when the invitation came. *Example:* the operator invites Anna on
/// Monday, and on Tuesday it comes out that the payments key was stolen on Sunday. On Wednesday Anna opens her link, and
/// the paper counts for nothing: nobody can say any more who wrote it. The operator sends her a new one.
///
/// The caller has checked the secret, refuses a row that somebody has used, and writes the account into
/// [`InvitationRow::used_by`] in the same step.
///
/// # Errors
/// The store did not answer.
///
/// Caller: the order of the first entry of a team log.
pub(crate) fn open_invited<V, D>(
    view: &impl RegistryRead,
    ver: &V,
    defaults: &D,
    ctx: &ApplyCtx,
    account: &AccountId,
    row: &InvitationRow,
) -> Result<Applied<AccountOutcome>, ApplyError>
where
    V: EntitlementVerifier + ?Sized,
    D: PolicyDefaults + ?Sized,
{
    if is_erased(view, account)? {
        return Ok(refused(AccountRefusal::Erased));
    }
    // The row goes away on this day with the next regular work, which may come some minutes later.
    if row.over_from <= DayStart::of(ctx.now) {
        return Ok(refused(AccountRefusal::InvitationOver));
    }
    let anchors = view.anchors()?;
    let verdict = ver.invitation(&row.signed, &row.secret_hash, &anchors, ctx.now);
    let facts = match begun(verdict, ctx.now) {
        Ok(facts) => facts,
        Err(why) => return Ok(refused(why)),
    };
    match view.account(account)? {
        None => create(view, defaults, ctx, account, &row.signed, &facts),
        // Somebody has paid for this account already. An invitation never takes the place of what it has.
        Some(_) => Ok(refused(AccountRefusal::EntitlementConflict)),
    }
}

/// The account of somebody who opens one where the operator gives storage away: it gets what the signed map says.
///
/// No paper lies in the row. *Example:* Emil opens a free account, and in May he pays for more. His first paper has the
/// version 1 and takes the place of what the map gave him.
///
/// The caller has asked whether the account is there, and whether it was erased.
///
/// # Errors
/// The store did not answer.
///
/// Caller: the order of the first entry of a team log.
pub(crate) fn open_free<D: PolicyDefaults + ?Sized>(
    view: &impl RegistryRead,
    defaults: &D,
    ctx: &ApplyCtx,
    account: &AccountId,
    free: &FreeAccount,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let row = AccountRow {
        seats: free.seats,
        quota: ByteCount::new(free.bytes),
        ..without_a_plan(defaults, ctx, account, free.kind)
    };
    made(view, ctx, &row)
}

/// The first entitlement of an account: the account is made. The caller has asked [`is_erased`].
fn create<D: PolicyDefaults + ?Sized>(
    view: &impl RegistryRead,
    defaults: &D,
    ctx: &ApplyCtx,
    account: &AccountId,
    signed: &SignedBytes,
    facts: &EntitlementFacts,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let mut row = without_a_plan(defaults, ctx, account, facts.kind);
    write_plan(&mut row, facts, signed);
    made(view, ctx, &row)
}

/// A new account that has no storage and no seat yet.
fn without_a_plan<D: PolicyDefaults + ?Sized>(
    defaults: &D,
    ctx: &ApplyCtx,
    account: &AccountId,
    kind: AccountKind,
) -> AccountRow {
    // DRIFT X-DELTA-W1S9D-7: `meta_group` is the placement fact (S9g's AccountGroups reads it); it is set
    // here, from the group the entry runs in, and no put changes it
    AccountRow {
        account: *account,
        kind,
        meta_group: ctx.group,
        region: None,
        state: AccountState::Writable,
        holds: Holds::empty(),
        ban_until: None,
        links_disabled: false,
        door: AccountDoor::Open,
        opaque_setup: None,
        entitlement: None,
        entitlement_version: 0,
        period_until: None,
        quota: ByteCount::ZERO,
        held: None,
        seats: 0,
        retention: Span::ZERO,
        regions_allowed: RegionSet::empty(),
        features: Features::empty(),
        operator_seq: 0,
        step_due: None,
        policy: defaults.policy_for(kind),
        policy_epoch: PolicyEpoch::ZERO,
        genesis_hash: None,
        audit_pub: None,
        escrow_pub: None,
        min_client: None,
    }
}

/// Writes the row of a new account.
fn made(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    row: &AccountRow,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let after = noted(view, settle(row, ctx.now))?;
    // an account made already lapsed starts from a writable baseline, so its first lines say so
    let before = AccountRow {
        state: AccountState::Writable,
        holds: Holds::empty(),
        ..after.clone()
    };
    // DRIFT X-DELTA-W1S9D-3: no `entitlement` line: the closed set `LogAction` has no such word
    let lines = step_lines(&before, &after, ctx.now, LogActor::System)?;
    let reply = AccountReply::of(&after, AccountWrite::Created);
    let mut changes = vec![Change::PutAccount(after)];
    changes.extend(lines.into_iter().map(Change::AppendLog));
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountOutcome::Done(reply),
    })
}

/// Whether both papers say the same.
///
/// *Example:* the payments service signs Anna's version 7, stops before it writes the paper down, and signs
/// version 7 again after its restart. Each signature has random numbers in it, so the two papers have other
/// bytes and the same claims. The second one is a repeat and no other plan.
pub(super) fn same_claims(one: &SignedBytes, other: &SignedBytes) -> bool {
    if one == other {
        return true;
    }
    match (
        SignedEntitlement::decode(one.as_bytes()),
        SignedEntitlement::decode(other.as_bytes()),
    ) {
        (Ok(one), Ok(other)) => one.payload() == other.payload(),
        (Err(_), _) | (_, Err(_)) => false,
    }
}

/// Whether the paper in the row still holds an older version or a smaller kind back.
enum HeldPaper {
    /// Yes.
    Counts,
    /// No: it was signed after its key had been stolen.
    Over,
}

/// What the paper in the row is worth now.
///
/// *Example:* somebody steals the payments key and signs a plan for Anna with the highest version that a
/// number can say. The operator revokes the key. If that version still counted, no honest paper could ever be
/// newer, and Anna would keep the plan of the thief for good.
///
/// Until the payments service has sent its next paper, an older honest one counts again. *Example:* Anna had version 3,
/// went over to version 5, and the thief wrote version 6. Whoever still has version 3 can bring it once more, and she has
/// the plan of version 3 until the service sends version 7. The registry keeps one paper of an account and no list, so it
/// cannot know that there was a version 5.
///
/// The list beside the newest map is asked too: a key that was revoked and is in no map any more is still a
/// stolen one.
fn held_paper(view: &impl RegistryRead, row: &AccountRow) -> Result<HeldPaper, StoreError> {
    // A paper was checked before it came into the row. If one cannot be read, its version counts: that is
    // the stricter answer.
    let held = row.entitlement.as_ref();
    let Some(Ok(held)) = held.map(|held| SignedEntitlement::decode(held.as_bytes())) else {
        return Ok(HeldPaper::Counts);
    };
    let anchors = view.anchors()?;
    let taken = view.taken_map()?;
    let windows = anchors.payments.iter();
    let mut stolen = windows
        .filter(|window| window.id() == *held.key())
        .filter_map(|window| window.revoked_from)
        .chain(taken.and_then(|taken| taken.revoked.since(held.key())));
    Ok(
        if stolen.any(|from| DayStart::of(from) <= held.claims().issued_at) {
            HeldPaper::Over
        } else {
            HeldPaper::Counts
        },
    )
}

/// An entitlement for an account that exists: the versions decide.
fn update<D: PolicyDefaults + ?Sized>(
    view: &impl RegistryRead,
    defaults: &D,
    ctx: &ApplyCtx,
    cmd: &EntitlementPut,
    facts: &EntitlementFacts,
    row: &AccountRow,
) -> Result<Applied<AccountOutcome>, ApplyError> {
    let paper = held_paper(view, row)?;
    if let HeldPaper::Counts = paper {
        let current = row.entitlement_version;
        if facts.version < current {
            return Ok(stale(current));
        }
        if facts.version == current {
            match &row.entitlement {
                Some(held) if same_claims(held, &cmd.signed) => return Ok(unchanged(row)),
                Some(_) => return Ok(refused(AccountRefusal::EntitlementConflict)),
                // an account with no entitlement yet (made by another unit) takes its first one
                None => {}
            }
        }
    }
    let mut edited = row.clone();
    match (kind_move(row.kind, facts.kind), paper) {
        (KindMove::Down, HeldPaper::Counts) => {
            return Ok(refused(AccountRefusal::KindGoesDown));
        }
        (KindMove::Up, HeldPaper::Counts | HeldPaper::Over) | (KindMove::Down, HeldPaper::Over) => {
            edited.kind = facts.kind;
            // an admin who never set the policy (epoch 0) gets the defaults of the new kind; the
            // epoch stays, so no credential is invalidated by a plan change (X-DELTA-W1S9D-17)
            if row.policy_epoch == PolicyEpoch::ZERO {
                edited.policy = defaults.policy_for(facts.kind);
            }
        }
        (KindMove::Same, HeldPaper::Counts | HeldPaper::Over) => {}
    }
    write_plan(&mut edited, facts, &cmd.signed);
    // a smaller plan stops the files here, in the step in which it begins to count
    let after = noted(view, settle(&edited, ctx.now))?;
    let lines = step_lines(row, &after, ctx.now, LogActor::System)?;
    let reply = AccountReply::of(&after, AccountWrite::Updated);
    let mut changes = vec![Change::PutAccount(after)];
    changes.extend(lines.into_iter().map(Change::AppendLog));
    Ok(Applied {
        changes,
        events: Vec::new(),
        effects: Vec::new(),
        reply: AccountOutcome::Done(reply),
    })
}
