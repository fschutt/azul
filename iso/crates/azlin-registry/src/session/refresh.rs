//! The refresh: "device key or token -> short-lived credentials" as a pure transition every voter
//! runs (planning/architecture.md section 2.4 "The metadata group and the session plane", section
//! 5.3 `reg_family` "Devices use rotating families. App principals never do", section 5.10
//! `credential_ttl_s` and `sso_required`, section 5.11 "Credential v2" and "SSO attestation";
//! build unit S9, lane W1-S9b; the specification is the token server's `drives.rs`:
//! `authenticate_as`, `rotation`, `refresh_checks`, `issue_creds`).
//!
//! [`apply_refresh`] is `fn(registry view, entry context, command) -> changes, events and a reply`
//! and touches nothing else: no clock (the entry's stamp is the only time), no randomness (the
//! leader drew the new token's hash, the family id and the nonce before it logged the entry:
//! `prepare_refresh`), no I/O. A REFUSAL is the reply, an `Ok(Applied)`; only a broken invariant
//! or a failed read is an `Err`. A refusal that spent nothing has NO changes (the token is kept
//! and presented again); the one with effects, a REUSE, revokes the family.
//!
//! The order of the checks (the token server's, and each refusal before the rotation spends
//! nothing):
//!
//! 1. the command's shape (what the leader must have drawn for this kind of proof);
//! 2. who: by TOKEN, the family (unknown, another account's or another device's: `Unauthorized`),
//!    revoked or lapsed (`CredentialsRevoked`), then the classification of the presented hash: the
//!    current token and the one a lost answer would have replaced rotate the family; an OLDER one
//!    is a reuse and REVOKES it (a reuse is found before anything else about the account is
//!    read); one the family does not know is `Unauthorized`. By device KEY, the signature over the
//!    connection under the device's registered key (`Unauthorized` when it does not hold,
//!    whatever the state). By APP key, the same under the principal's key;
//! 3. the standing of the subject: the device (revoked, pending), the member (not active), the app
//!    principal (not active, expired) and, for an app with an attestation policy, the facts;
//! 4. the standing of the account: a ban whose grace is over, a lock, the client's version, the
//!    single sign-on attestation (a device only);
//! 5. the rotation and the grant.
//!
//! The GRANT is the facts of the credential the group will sign ([`GrantFacts`]: S9i's
//! `claims_of` maps them to azlin-creds' claims and the issuer stamps the key epoch) and what the
//! device needs besides it (the generation, the day its family runs out, the account's access). The
//! facts name the key of the ROW, whatever the refresh was proved with: a stolen token gives a
//! credential that only the device itself can use.
//!
//! The credential also names the newest entry of the account's team log ([`GrantFacts::place`]), read from the
//! same state as the rows. A server that has not read so far yet says so and does not answer with older
//! rights.
//!
//! The device-key path (DRIFT X-D-07) never triggers a reuse revocation (it presents no token) and
//! never revives a family: it continues the device's LIVE family (not revoked, not lapsed) with a
//! new token (`token_reanchored` in the log), and when the device has none (its family was revoked
//! by a reuse) it makes a NEW family, so that the credentials of the revoked family stay cut.

use azlin_contract::{DriveAccess, ReadOnlyWhy};
use azlin_regbase::{
    AccountId, ClientVersion, CredentialNonce, DayStart, DeviceId, FamilyId, Generation,
    HardwareKey, LeaderTime, MemberId, MemberKind, Place, PolicyEpoch, ProofPurpose, SignerId,
    StrongColumns, TokenHash,
};
use azlin_seams::RestoreEpoch;

use crate::apply::{Applied, ApplyCtx};
use crate::entries::team_place;
use crate::error::{ApplyError, FamilyError, Invariant, StoreError};
use crate::events::{Audience, DerivedEvent, EventKind, EventSubject};
use crate::family::{self, Match};
use crate::policy::PolicyCore;
use crate::rows::{
    AccountRow, AccountState, AppScopes, DeviceRow, DeviceState, FamilyRow, Holds, LogAction,
    LogActor, LogLine, MemberRow, MemberState, ProofOnConnection, RevocationRow, RevocationSubject,
    RevokeReason,
};
use crate::store::{Change, RegistryRead};

use super::expiry::{credential_ttl, family_expires_at, lapse_of, BANNED_CREDENTIAL_TTL};
use super::refusal::RefreshRefusal;
use super::subject::{AppProof, AttestationFacts, DeviceProof, RefreshSubject, SsoFacts};

/// A refresh as the entry carries it: everything the leader decided before it logged the entry, so
/// that every voter applies the same entry to the same state. No secret: a token travels as its
/// hash.
///
/// What the leader must have done before (the apply cannot): verified the single sign-on attestation and the app
/// attestation, drawn `new_hash`, `new_family` and `nonce` from its entropy
/// (`prepare_refresh`), and checked the request id (a request sent twice is applied once).
///
/// - a device's TOKEN proof carries `new_hash` and no `new_family`;
/// - a device's KEY proof carries both (`new_family` is used only when the device has no live
///   family);
/// - an app principal carries neither: nothing rotates.
///
/// A command that breaks this shape is a proposer's bug, an `Err(Invariant)` of the apply (the
/// leader's dry run turns it into `bad_request`), never a refusal and never a repair.
///
/// Implements planning/architecture.md section 2.4 and section 1.4 rule 3 (a pure function of the
/// entry).
///
/// Caller: S9i's `Command::Refresh`; `prepare_refresh` makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshCmd {
    /// The account the refresh is for.
    pub account: AccountId,
    /// Who refreshes and what they prove.
    pub subject: RefreshSubject,
    /// The hash of the NEW token (a device: nothing rotates for an app principal).
    pub new_hash: Option<TokenHash>,
    /// The id of a NEW family, drawn by the leader; used only when a valid device-key proof meets
    /// a device with no live family.
    pub new_family: Option<FamilyId>,
    /// The nonce of the credential this refresh grants (the leader's draw: a duplicate is a
    /// proposer's bug that the apply does not hide).
    pub nonce: CredentialNonce,
    /// The version of the app that asks (the account's `min_client` rule).
    pub client: ClientVersion,
    /// The number of the newest restore, from the operator's signed records. The leader knows it from outside the
    /// database: a registry that was set back to last week does not know that it was.
    pub restores: RestoreEpoch,
    /// The verified single sign-on attestation, if one came (a device only).
    pub sso: Option<SsoFacts>,
    /// The verified attestation evidence of an app principal, if any came.
    pub attestation: Option<AttestationFacts>,
}

/// The facts of the credential a refresh grants: what S9i's `claims_of` turns into azlin-creds'
/// `CredentialClaims` (the key epoch is the signer's).
///
/// DRIFT X-DELTA-W1S9B-2: `scopes` is the principal's stored scopes as the registry holds them
/// (`AppScopes`, canonical bytes), because azlin-creds has no public decoder of them yet.
///
/// Implements planning/architecture.md section 5.11 ("Credential v2").
///
/// Caller: `Grant::facts`; S9i's `claims_of`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantFacts {
    /// The account.
    pub account: AccountId,
    /// The member.
    pub member: MemberId,
    /// The device; `None` for an app principal.
    pub device: Option<DeviceId>,
    /// The family whose token the refresh spent; the credential names it so that a revoked family
    /// cuts exactly its credentials (DRIFT D-1c, X-D-06). `None` for an app principal.
    pub family: Option<FamilyId>,
    /// The account's policy epoch: a newer epoch invalidates the credential.
    pub policy_epoch: PolicyEpoch,
    /// When the credential is issued: the entry's stamp.
    pub issued_at: LeaderTime,
    /// The first second it is no longer valid.
    pub expires_at: LeaderTime,
    /// The nonce a revocation of this one credential names: the command's.
    pub nonce: CredentialNonce,
    /// What the credential may do at most: `None` for a device ("a device credential has none:
    /// nodes check grants in the registry"), the principal's scopes for an app principal.
    pub scopes: Option<AppScopes>,
    /// The single sign-on fact, when the account requires one.
    pub sso: Option<SsoFacts>,
    /// The id of the key in the device's or the app principal's row: `Holder::Key` of the claims. The
    /// credential is worth nothing without a signature of this key.
    pub holder: SignerId,
    /// The device's hardware key, from its row; `None` for an app principal.
    pub hardware: Option<HardwareKey>,
    /// The newest entry of the account's team log when the credential was given out.
    pub place: Place,
}

/// A granted refresh: the credential's facts and what the device needs besides.
///
/// Caller: `RefreshOutcome::Granted`; S9i's `finish_refresh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    /// The facts of the credential.
    pub facts: GrantFacts,
    /// The generation of the family after the rotation; `None` for an app principal.
    pub generation: Option<Generation>,
    /// The day the family runs out ([`family_expires_at`]); `None` for an app principal.
    pub family_expires_at: Option<DayStart>,
    /// What the account's state lets the credential do (the contract's table).
    pub access: DriveAccess,
}

/// What a refresh came to: a grant, or a refusal (a REUSE among them: it has effects).
///
/// Caller: `Applied::reply` of `apply_refresh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// Credentials are granted.
    Granted(Grant),
    /// The refresh is refused.
    Refused(RefreshRefusal),
}

/// What stops a refresh before its grant: a refusal (the reply) or a failure (the `Err`).
enum Halt {
    Refused(RefreshRefusal),
    Failed(ApplyError),
}

impl From<RefreshRefusal> for Halt {
    fn from(refusal: RefreshRefusal) -> Halt {
        Halt::Refused(refusal)
    }
}

impl From<StoreError> for Halt {
    fn from(error: StoreError) -> Halt {
        Halt::Failed(ApplyError::Store(error))
    }
}

impl From<Invariant> for Halt {
    fn from(invariant: Invariant) -> Halt {
        Halt::Failed(ApplyError::Invariant(invariant))
    }
}

/// The account's side of a grant, once its standing is checked.
struct Terms {
    access: DriveAccess,
    expires_at: LeaderTime,
    sso: Option<SsoFacts>,
}

/// The refresh, as the entry applies it: see the module for the order of the checks.
///
/// Implements planning/architecture.md section 2.4 ("refresh: device key or token -> short-lived
/// credentials"), section 5.3 and section 5.11.
///
/// Seam: S9i's `apply_command` (`Command::Refresh`); S9h's protocol test runs it as the server
/// model.
pub fn apply_refresh(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
) -> Result<Applied<RefreshOutcome>, ApplyError> {
    match refresh(view, ctx, cmd) {
        Ok(applied) => Ok(applied),
        Err(Halt::Refused(refusal)) => Ok(Applied::nothing(RefreshOutcome::Refused(refusal))),
        Err(Halt::Failed(error)) => Err(error),
    }
}

/// The refresh with a refusal and a failure both on the error side.
fn refresh(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
) -> Result<Applied<RefreshOutcome>, Halt> {
    check_shape(cmd)?;
    match &cmd.subject {
        RefreshSubject::Device {
            device,
            proof: DeviceProof::Token { family, hash },
        } => by_token(view, ctx, cmd, device, family, hash),
        RefreshSubject::Device {
            device,
            proof: DeviceProof::Key(proof),
        } => by_device_key(view, ctx, cmd, device, proof),
        RefreshSubject::App { member, proof } => by_app_key(view, ctx, cmd, member, proof),
        // The registry has no keys of recovery ways yet, so none of them can be checked.
        RefreshSubject::Recovering { .. } => Err(RefreshRefusal::Unauthorized.into()),
    }
}

/// What the leader must have drawn for this kind of proof (see [`RefreshCmd`]).
fn check_shape(cmd: &RefreshCmd) -> Result<(), Invariant> {
    let (rotates, may_start_a_family) = match &cmd.subject {
        RefreshSubject::Device {
            proof: DeviceProof::Token { .. },
            ..
        } => (true, false),
        RefreshSubject::Device {
            proof: DeviceProof::Key(_),
            ..
        } => (true, true),
        RefreshSubject::App { .. } | RefreshSubject::Recovering { .. } => (false, false),
    };
    if cmd.new_hash.is_some() != rotates {
        return Err(Invariant::new("refresh_new_hash_misplaced"));
    }
    if cmd.new_family.is_some() != may_start_a_family {
        return Err(Invariant::new("refresh_new_family_misplaced"));
    }
    Ok(())
}

// ---- a device with its token ---------------------------------------------------------------------

/// A device refreshes with its token: the family rotates, the credential is granted.
fn by_token(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    device_id: &DeviceId,
    family_id: &FamilyId,
    presented: &TokenHash,
) -> Result<Applied<RefreshOutcome>, Halt> {
    let today = DayStart::of(ctx.now);
    // the caller first: a request without a token of this account hands nothing over
    let family = view
        .family(family_id)?
        .ok_or(RefreshRefusal::Unauthorized)?;
    if family.account != cmd.account || family.device != *device_id {
        return Err(RefreshRefusal::Unauthorized.into());
    }
    if family.revoked_at.is_some() {
        return Err(RefreshRefusal::CredentialsRevoked.into());
    }
    let account = view
        .account(&cmd.account)?
        .ok_or(Invariant::new("family_without_account"))?;
    if lapse_of(&family, &account, today)?.is_some() {
        return Err(RefreshRefusal::CredentialsRevoked.into());
    }
    // the classification: a reuse is found and cut before anything else about the account is read
    let matched = match family::classify(&family, presented) {
        Match::Current => Match::Current,
        Match::LostAnswer => Match::LostAnswer,
        // an old token again, or the previous one once the current one was presented: the token
        // leaked (the token server accepted the previous one only for a read: no read presents a
        // token any more, DRIFT X-DELTA-W1S9B-7)
        Match::Reused | Match::Previous => return Ok(reuse(ctx, &family, today)),
        Match::Unknown => return Err(RefreshRefusal::Unauthorized.into()),
    };
    let device = view
        .device(device_id)?
        .ok_or(Invariant::new("family_without_device"))?;
    if device.account != cmd.account || device.member != family.member {
        return Err(Invariant::new("family_names_another_member_than_its_device").into());
    }
    let member = view
        .member(&cmd.account, &family.member)?
        .ok_or(Invariant::new("device_without_member"))?;
    check_device(&device)?;
    check_member(&member)?;
    let terms = account_terms(&account, ctx, cmd, true)?;
    // everything that can fail ran before the rotation: a refusal above spent nothing
    let new_hash = cmd
        .new_hash
        .ok_or(Invariant::new("refresh_new_hash_misplaced"))?;
    ensure_new_hash(&family, &new_hash)?;
    let rotated = family::rotate(&family, matched, new_hash, today).map_err(rotation_failed)?;
    let runs_out = family_expires_at(rotated.last_used, account.period_until)
        .ok_or(Invariant::new("family_dates_overflow"))?;
    let place = place_of(view, cmd)?;
    let grant = device_grant(
        ctx, cmd, &account, &device, &rotated, terms, runs_out, place,
    )?;
    Ok(Applied {
        changes: vec![Change::PutFamily(rotated)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: RefreshOutcome::Granted(grant),
    })
}

/// A reuse: the family is revoked WITH a revocation row (the credentials it issued are cut at
/// once), one line in the account's log and an event to the admins and the member's devices, in one
/// entry; the member's other families are untouched. The refusal is the reply, and the token IS
/// spent.
fn reuse(ctx: &ApplyCtx, family: &FamilyRow, today: DayStart) -> Applied<RefreshOutcome> {
    Applied {
        changes: vec![
            Change::PutFamily(family::revoke(family, today, RevokeReason::Reuse)),
            Change::PutRevocation(RevocationRow {
                subject: RevocationSubject::Family(family.family),
                at: today,
                reason: RevokeReason::Reuse,
                prune_after: None,
            }),
            Change::AppendLog(LogLine {
                account: family.account,
                at: today,
                action: LogAction::TokenReuse,
                by: Some(LogActor::Member(family.member)),
                detail: azlin_regbase::SmallText::empty(),
            }),
        ],
        events: vec![DerivedEvent {
            kind: EventKind::Revoked,
            account: family.account,
            subject: EventSubject::Family(family.family),
            audience: Audience::AdminsAndMemberDevices(family.member),
            index: ctx.index,
        }],
        effects: Vec::new(),
        reply: RefreshOutcome::Refused(RefreshRefusal::TokenReuse),
    }
}

// ---- a device with its key -----------------------------------------------------------------------

/// A device that lost its token refreshes with its key (DRIFT X-D-07): the signature over the
/// connection under the device's registered key. The device's LIVE family goes on with a new
/// token; with none (the last one was revoked by a reuse, or lapsed) a NEW family is made. A key
/// proof presents no token, so it can never be a reuse, and it never revives a family.
fn by_device_key(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    device_id: &DeviceId,
    proof: &ProofOnConnection,
) -> Result<Applied<RefreshOutcome>, Halt> {
    let today = DayStart::of(ctx.now);
    let device = view
        .device(device_id)?
        .ok_or(RefreshRefusal::Unauthorized)?;
    if device.account != cmd.account {
        return Err(RefreshRefusal::Unauthorized.into());
    }
    // the signature before anything about the device's state: a stranger learns nothing
    device
        .check_proof(ProofPurpose::Refresh, proof)
        .map_err(|_| RefreshRefusal::Unauthorized)?;
    if device.state == DeviceState::Revoked {
        return Err(RefreshRefusal::Unauthorized.into());
    }
    check_device(&device)?;
    let account = view
        .account(&cmd.account)?
        .ok_or(Invariant::new("device_without_account"))?;
    let member = view
        .member(&cmd.account, &device.member)?
        .ok_or(Invariant::new("device_without_member"))?;
    check_member(&member)?;
    let terms = account_terms(&account, ctx, cmd, true)?;
    let new_hash = cmd
        .new_hash
        .ok_or(Invariant::new("refresh_new_hash_misplaced"))?;
    let families = view.families_of_device(device_id)?;
    let mut live: Vec<&FamilyRow> = Vec::new();
    for family in &families {
        if family.account != cmd.account || family.member != device.member {
            return Err(Invariant::new("family_names_another_member_than_its_device").into());
        }
        if family.revoked_at.is_none() && lapse_of(family, &account, today)?.is_none() {
            live.push(family);
        }
    }
    // the most recently used live family goes on (a device has one: the rule is only a total order)
    let best = live
        .into_iter()
        .max_by_key(|family| (family.last_used, family.generation, family.family));
    let (row, detail) = match best {
        Some(family) => {
            ensure_new_hash(family, &new_hash)?;
            let rotated =
                family::rotate(family, Match::Current, new_hash, today).map_err(rotation_failed)?;
            (rotated, "continued")
        }
        None => {
            let id = cmd
                .new_family
                .ok_or(Invariant::new("refresh_new_family_misplaced"))?;
            if view.family(&id)?.is_some() {
                return Err(Invariant::new("refresh_new_family_exists").into());
            }
            let first = family::first(
                cmd.account,
                device.member,
                device.device,
                id,
                new_hash,
                today,
            );
            (first, "new_family")
        }
    };
    let runs_out = family_expires_at(row.last_used, account.period_until)
        .ok_or(Invariant::new("family_dates_overflow"))?;
    let place = place_of(view, cmd)?;
    let grant = device_grant(ctx, cmd, &account, &device, &row, terms, runs_out, place)?;
    let line = LogLine {
        account: cmd.account,
        at: today,
        action: LogAction::TokenReanchored,
        by: Some(LogActor::Member(device.member)),
        detail: azlin_regbase::SmallText::new(detail)
            .map_err(|_| Invariant::new("log_detail_is_not_text"))?,
    };
    Ok(Applied {
        changes: vec![Change::PutFamily(row), Change::AppendLog(line)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: RefreshOutcome::Granted(grant),
    })
}

// ---- an app principal ----------------------------------------------------------------------------

/// An app principal refreshes with its key (section 5.3): NOTHING rotates, nothing is written, so
/// any number of concurrent instances refresh at once and none trips reuse detection.
fn by_app_key(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    member_id: &MemberId,
    proof: &AppProof,
) -> Result<Applied<RefreshOutcome>, Halt> {
    let today = DayStart::of(ctx.now);
    let member = view
        .member(&cmd.account, member_id)?
        .ok_or(RefreshRefusal::Unauthorized)?;
    if member.kind != MemberKind::App {
        return Err(RefreshRefusal::Unauthorized.into());
    }
    member
        .check_proof(ProofPurpose::AppRefresh, proof)
        .map_err(|_| RefreshRefusal::Unauthorized)?;
    let app = member
        .app
        .as_ref()
        .ok_or(Invariant::new("app_member_without_facts"))?;
    if member.state != MemberState::Active {
        return Err(RefreshRefusal::AppNotActive.into());
    }
    // the principal works through the day it expires on; one without an end works until it is taken out
    if app.expires_at.is_some_and(|end| today > end) {
        return Err(RefreshRefusal::AppExpired.into());
    }
    if let Some(policy) = &app.attestation_policy {
        match &cmd.attestation {
            Some(facts) if facts.policy == *policy => {}
            _ => return Err(RefreshRefusal::Unauthorized.into()),
        }
    }
    let keys = member.keys.as_ref().ok_or(RefreshRefusal::Unauthorized)?;
    let account = view
        .account(&cmd.account)?
        .ok_or(Invariant::new("member_without_account"))?;
    let terms = account_terms(&account, ctx, cmd, false)?;
    let grant = Grant {
        facts: GrantFacts {
            account: cmd.account,
            member: member.member,
            device: None,
            family: None,
            policy_epoch: account.policy_epoch,
            issued_at: ctx.now,
            expires_at: terms.expires_at,
            nonce: cmd.nonce,
            scopes: Some(app.apps.clone()),
            sso: None,
            holder: holder_of(keys)?,
            hardware: None,
            place: place_of(view, cmd)?,
        },
        generation: None,
        family_expires_at: None,
        access: terms.access,
    };
    Ok(Applied::nothing(RefreshOutcome::Granted(grant)))
}

// ---- the standing of the subject and of the account ----------------------------------------------

/// A device that is revoked gets nothing; one in its enrollment hold keeps its token and is told
/// when the hold ends.
fn check_device(device: &DeviceRow) -> Result<(), RefreshRefusal> {
    match device.state {
        DeviceState::Active => Ok(()),
        DeviceState::Revoked => Err(RefreshRefusal::CredentialsRevoked),
        DeviceState::Pending => Err(RefreshRefusal::DevicePending {
            hold_until: device.hold_until,
        }),
    }
}

/// A member who is not active (removed, suspended, or one who never joined) gets no credential.
fn check_member(member: &MemberRow) -> Result<(), RefreshRefusal> {
    match member.state {
        MemberState::Active => Ok(()),
        MemberState::Pending
        | MemberState::Invited
        | MemberState::Suspended
        | MemberState::Removed => Err(RefreshRefusal::CredentialsRevoked),
    }
}

/// What the account lets this refresh have: a ban whose grace is over refuses, a locked account
/// refuses, an old client refuses, a device must bring the single sign-on attestation the policy
/// asks for; then the credential's access and its end.
///
/// A ban within its grace reads only: its credentials end within [`BANNED_CREDENTIAL_TTL`] and never
/// after the grace (the token server's `issue_creds`).
fn account_terms(
    account: &AccountRow,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    person: bool,
) -> Result<Terms, Halt> {
    let policy = &account.policy.core;
    // `ban_until` is the end of the grace (DRIFT X-DELTA-W1S9B-3): reads until then, nothing after
    let grace = match account.ban_until {
        Some(until) if ctx.now >= until.start() => {
            return Err(RefreshRefusal::AccountBanned { until }.into())
        }
        other => other,
    };
    let locked = matches!(account.state, AccountState::Locked | AccountState::Archived)
        || account.holds.contains(ReadOnlyWhy::Archived);
    if locked {
        return Err(RefreshRefusal::AccountLocked.into());
    }
    if let Some(min) = account.min_client {
        if cmd.client < min {
            return Err(RefreshRefusal::ClientTooOld { min }.into());
        }
    }
    let sso = if person {
        sso_terms(policy, ctx.now, cmd.sso.as_ref())?
    } else {
        None
    };
    let mut expires_at = ctx
        .now
        .checked_add(credential_ttl(policy))
        .ok_or(Invariant::new("credential_expiry_overflows"))?;
    let access = match grace {
        Some(until) => {
            let cap = ctx
                .now
                .checked_add(BANNED_CREDENTIAL_TTL)
                .ok_or(Invariant::new("credential_expiry_overflows"))?;
            expires_at = expires_at.min(cap).min(until.start());
            DriveAccess::Banned
        }
        None => account_access(account),
    };
    Ok(Terms {
        access,
        expires_at,
        sso,
    })
}

/// The single sign-on rule (section 5.11: "With `sso_required`, a refresh needs one younger than
/// `sso_max_age_s`"): an account that does not require it ignores the attestation; one that does
/// refuses a refresh without one (`SsoRequired`) and one older than `sso_max_age` (`SsoStale`: an
/// attestation from the future is stale too); with no max age any attestation will do. The
/// attestation's facts go into the credential.
fn sso_terms(
    policy: &PolicyCore,
    now: LeaderTime,
    offered: Option<&SsoFacts>,
) -> Result<Option<SsoFacts>, RefreshRefusal> {
    if !policy.sso_required {
        return Ok(None);
    }
    let facts = offered.ok_or(RefreshRefusal::SsoRequired)?;
    if let Some(max_age) = policy.sso_max_age {
        match now.elapsed_since(facts.auth_time) {
            Some(age) if age <= max_age => {}
            Some(_) | None => return Err(RefreshRefusal::SsoStale),
        }
    }
    Ok(Some(facts.clone()))
}

/// The holds that decide the label of a read-only credential, the strictest first: a pending
/// lockdown and a closing take no change, a move takes no index commit, the operator's hold and an unpaid
/// account take no write.
const HOLD_PRECEDENCE: [ReadOnlyWhy; 5] = [
    ReadOnlyWhy::LockdownPending,
    ReadOnlyWhy::Closing,
    ReadOnlyWhy::Moving,
    ReadOnlyWhy::Operator,
    ReadOnlyWhy::Unpaid,
];

/// The strictest hold of a set, if any.
fn strictest_hold(holds: Holds) -> Option<ReadOnlyWhy> {
    HOLD_PRECEDENCE
        .iter()
        .copied()
        .find(|why| holds.contains(*why))
}

/// What the account's stored state lets a credential do: writable, or read-only for the strictest
/// hold; a deleting account (the 14-day cool-off) reads but cannot write; a read-only account with
/// no hold on record is read-only "for now" (`Unknown`: reads, no change), never a payment.
///
/// DUPLICATE of check::account_access: remove at S9i (S9g's one derivation, which also reads the
/// ban); DRIFT X-DELTA-W1S9B-13.
fn account_access(account: &AccountRow) -> DriveAccess {
    let hold = strictest_hold(account.holds);
    match account.state {
        AccountState::Writable => match hold {
            None => DriveAccess::Writable,
            Some(why) => DriveAccess::ReadOnly(why),
        },
        AccountState::ReadOnly | AccountState::Deleting => {
            DriveAccess::ReadOnly(hold.unwrap_or(ReadOnlyWhy::Unknown))
        }
        // a locked or archived account is refused before this is asked
        AccountState::Locked | AccountState::Archived => DriveAccess::Closed,
    }
}

// ---- the rotation and the grant ------------------------------------------------------------------

/// A hash the family already knows (its current one or a spent one) is no new token: it would make
/// a spent hash current. The leader draws 32 random bytes, so this is a proposer's bug.
fn ensure_new_hash(family: &FamilyRow, new_hash: &TokenHash) -> Result<(), Invariant> {
    if family::classify(family, new_hash) == Match::Unknown {
        Ok(())
    } else {
        Err(Invariant::new("refresh_new_hash_known"))
    }
}

/// A rotation the classification should have made impossible is a broken invariant, never a
/// refusal.
fn rotation_failed(error: FamilyError) -> Invariant {
    match error {
        FamilyError::NotRotatable => Invariant::new("refresh_family_not_rotatable"),
        FamilyError::AlreadyUsed => Invariant::new("refresh_family_already_used"),
        FamilyError::Revoked => Invariant::new("refresh_family_revoked"),
        FamilyError::GenerationOverflow => Invariant::new("family_generation_exhausted"),
    }
}

/// The id of the signing key of a row, which the credential names. A row whose suite has been withdrawn
/// has no key to name: the device or the app has to be enrolled again, like a revoked one.
fn holder_of(keys: &StrongColumns) -> Result<SignerId, RefreshRefusal> {
    match keys.signer() {
        Ok(public) => Ok(public.id()),
        Err(_) => Err(RefreshRefusal::CredentialsRevoked),
    }
}

/// The newest entry of the account's team log. An account without one has no devices either.
fn place_of(view: &impl RegistryRead, cmd: &RefreshCmd) -> Result<Place, Halt> {
    let place = team_place(view, &cmd.account, cmd.restores)?;
    Ok(place.ok_or(Invariant::new("account_without_team_log"))?)
}

/// The grant of a device: its credential names the family and the device's keys, has no scopes, and the
/// answer says when the family runs out.
#[allow(
    clippy::too_many_arguments,
    reason = "each of them is a fact of the credential"
)]
fn device_grant(
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    account: &AccountRow,
    device: &DeviceRow,
    family: &FamilyRow,
    terms: Terms,
    runs_out: DayStart,
    place: Place,
) -> Result<Grant, RefreshRefusal> {
    Ok(Grant {
        facts: GrantFacts {
            account: cmd.account,
            member: family.member,
            device: Some(family.device),
            family: Some(family.family),
            policy_epoch: account.policy_epoch,
            issued_at: ctx.now,
            expires_at: terms.expires_at,
            nonce: cmd.nonce,
            scopes: None,
            sso: terms.sso,
            holder: holder_of(&device.keys)?,
            hardware: device.hardware,
            place,
        },
        generation: Some(family.generation),
        family_expires_at: Some(runs_out),
        access: terms.access,
    })
}
