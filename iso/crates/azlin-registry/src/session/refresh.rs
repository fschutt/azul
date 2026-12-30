//! The refresh: a signature over the connection for a short-lived credential, as a pure transition that every
//! voter runs (planning/architecture.md section 2.4 "The metadata group and the session plane", section
//! 5.10 `credential_ttl_s` and `sso_required`, section 5.11 "Credential v2" and "SSO attestation";
//! build unit S9, lane W1-S9b).
//!
//! [`apply_refresh`] is `fn(registry view, entry context, command) -> changes, events and a reply`
//! and touches nothing else: no clock (the entry's stamp is the only time), no randomness (the
//! leader drew the number of the credential before it logged the entry: `prepare_refresh`), no I/O. A
//! REFUSAL is the reply, an `Ok(Applied)` without a change; only a broken invariant or a failed read is
//! an `Err`. So a row that cannot be read is never a yes.
//!
//! The answer comes from the rows as they are at this entry, and from nothing that the one who asks shows:
//! his old credential may be good for hours and his connection open. The order of the checks:
//!
//! 1. who: the signature over the connection, under the key in the row of the device or of the app
//!    principal, or under the key of the recovery way. Whoever cannot make it hears `Unauthorized`,
//!    whatever the state of the row is, and also when there is no such row;
//! 2. the standing of the subject: the device (taken out, still waiting), the member (not active), the app
//!    principal (not active, expired) and, for an app with an attestation policy, the facts;
//! 3. the standing of the account: whether it is being erased, a ban whose grace is over, a lock, the
//!    client's version. In the 14 days before an account is erased its people still read. After them it is
//!    closed, except for the spaces of it that have to stay for a while;
//! 4. for a device, the sign-in at the company. It does not hold an owner back: when that sign-in is down,
//!    somebody has to be able to change the rule.
//!
//! The GRANT is the facts of the credential that the group will sign ([`GrantFacts`]). They name the key of
//! the row, so the credential is worth nothing without that key. They also name the newest entry of the
//! account's team log ([`GrantFacts::place`]), read from the same state as the rows: a server that has not
//! read so far yet says so and does not answer with older rights.
//!
//! A device gets the list of its person's devices with it ([`Grant::own`]). When two computers seem to
//! have the key of one of them, that list says since when. It is no refusal: see [`super::last`].
//!
//! A question that comes to the group after a later one of the same device is the only one that is neither
//! granted nor refused: [`RefreshOutcome::NotTheNewest`].

use std::cmp::Reverse;

use azlin_contract::{DriveAccess, ReadOnlyWhy};
use azlin_creds::{OwnDevice, MAX_OWN, RECOVERY_LIFETIME};
use azlin_regbase::{
    verify_key_proof, AccountId, AccountRole, AsksFrom, ClientVersion, CredentialNonce, DayStart,
    DeviceId, HardwareKey, LeaderTime, MemberId, MemberKind, Place, PolicyEpoch, ProofKeys,
    SignerId, StrongColumns, Way,
};
use azlin_seams::RestoreEpoch;

use crate::apply::{Applied, ApplyCtx};
use crate::entries::team_place;
use crate::erase_rows::{open_to, OpenTo};
use crate::error::{ApplyError, Invariant, StoreError};
use crate::policy::PolicyCore;
use crate::rows::{
    AccountRow, AccountState, AppScopes, DeviceRow, DeviceState, Holds, MemberRow, MemberState,
    ProofOnConnection,
};
use crate::store::{Change, RegistryRead};
use crate::team_rows::{TeamFact, TeamRowKey};

use super::expiry::{credential_ttl, BANNED_CREDENTIAL_TTL};
use super::last::{self, After, Asked};
use super::refusal::RefreshRefusal;
use super::subject::{AttestationFacts, RefreshSubject, SsoFacts};

/// A refresh as the entry carries it: everything the leader decided before it logged the entry, so
/// that every voter applies the same entry to the same state.
///
/// What the leader must have done before (the apply cannot): verified the single sign-on attestation and the app
/// attestation, and drawn `nonce` from its entropy (`prepare_refresh`).
///
/// Implements planning/architecture.md section 2.4 and section 1.4 rule 3 (a pure function of the
/// entry).
///
/// Caller: `Command::Refresh`; `prepare_refresh` makes one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshCmd {
    /// The account the refresh is for.
    pub account: AccountId,
    /// Who refreshes and what they prove.
    pub subject: RefreshSubject,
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

/// What a credential is good for.
///
/// Caller: [`GrantFacts::reaches`]; whoever makes the claims of the credential.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reaches {
    /// Whatever its person may do. The credential names no scopes: the nodes look the rights up in the
    /// registry.
    AllOfThePerson,
    /// The apps for which an app principal signs, by their names.
    Apps(AppScopes),
    /// The scope `Recovering` alone: it lets the next device of the person in.
    Recovering,
}

/// The facts of the credential a refresh grants: what `claims_of` turns into azlin-creds'
/// `CredentialClaims` (the key epoch is the signer's).
///
/// Implements planning/architecture.md section 5.11 ("Credential v2").
///
/// Caller: `Grant::facts`; `claims_of`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantFacts {
    /// The account.
    pub account: AccountId,
    /// The member.
    pub member: MemberId,
    /// The device; `None` for an app principal and for a recovery way.
    pub device: Option<DeviceId>,
    /// The account's policy epoch: a newer epoch invalidates the credential.
    pub policy_epoch: PolicyEpoch,
    /// When the credential is issued: the entry's stamp.
    pub issued_at: LeaderTime,
    /// The first second it is no longer valid.
    pub expires_at: LeaderTime,
    /// The nonce a revocation of this one credential names: the command's.
    pub nonce: CredentialNonce,
    /// See [`Reaches`].
    pub reaches: Reaches,
    /// The single sign-on fact, when the account requires one.
    pub sso: Option<SsoFacts>,
    /// The id of the key that has signed the question: `Holder::Key` of the claims. The credential is worth
    /// nothing without a signature of this key.
    pub holder: SignerId,
    /// The device's hardware key, from its row.
    pub hardware: Option<HardwareKey>,
    /// The newest entry of the account's team log when the credential was given out.
    pub place: Place,
}

/// A granted refresh: the credential's facts and what goes beside it.
///
/// Caller: `RefreshOutcome::Granted`; the leader's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    /// The facts of the credential.
    pub facts: GrantFacts,
    /// The devices of the person, for the answer to a device: the ones that count now, at most
    /// [`MAX_OWN`]. The ones with a day in `twice_on` stand first, then the ones that were seen last. Empty
    /// for an app principal and for a recovery way.
    pub own: Vec<OwnDevice>,
    /// What the account's state lets the credential do (the contract's table).
    pub access: DriveAccess,
}

/// What a refresh came to.
///
/// Caller: `Applied::reply` of `apply_refresh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// Credentials are granted.
    Granted(Grant),
    /// The refresh is refused.
    Refused(RefreshRefusal),
    /// The device has asked again since, and that question was answered first. This one changes nothing and
    /// gets no credential.
    NotTheNewest {
        /// The number of the question that was answered. The next one of the device has to be higher.
        attempt: u32,
    },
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

/// The account for which somebody asks.
struct Account {
    row: AccountRow,
    left: Left,
}

/// What is left of an account.
enum Left {
    All,
    /// It is being erased, and some of its spaces have to stay for a while. They are read and not written.
    KeptSpaces,
}

/// The account's side of a grant, once its standing is checked.
struct Terms {
    access: DriveAccess,
    expires_at: LeaderTime,
}

/// The refresh, as the entry applies it: see the module for the order of the checks.
///
/// # Errors
///
/// [`ApplyError`]: a row could not be read, or two rows contradict each other. Nothing is granted then.
///
/// Implements planning/architecture.md section 2.4 ("refresh"), section 5.3 and section 5.11.
///
/// Caller: `Command::Refresh`; the leader's look before it logs the entry; the protocol tests.
pub fn apply_refresh(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
) -> Result<Applied<RefreshOutcome>, ApplyError> {
    let done = match &cmd.subject {
        RefreshSubject::Device {
            device,
            proof,
            last,
            attempt,
        } => by_device(view, ctx, cmd, device, proof, Asked::new(*last, *attempt)),
        RefreshSubject::App { member, proof } => by_app(view, ctx, cmd, member, proof),
        RefreshSubject::Recovering { member, way, proof } => {
            by_recovery_way(view, ctx, cmd, member, *way, proof)
        }
    };
    match done {
        Ok(applied) => Ok(applied),
        Err(Halt::Refused(refusal)) => Ok(Applied::nothing(RefreshOutcome::Refused(refusal))),
        Err(Halt::Failed(error)) => Err(error),
    }
}

// ---- a device ------------------------------------------------------------------------------------

/// A device refreshes with its key. Its row remembers which credential it named and which one it got, and
/// the day.
fn by_device(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    device_id: &DeviceId,
    proof: &ProofOnConnection,
    asked: Asked,
) -> Result<Applied<RefreshOutcome>, Halt> {
    let device = view
        .device(device_id)?
        .ok_or(RefreshRefusal::Unauthorized)?;
    if device.account != cmd.account {
        return Err(RefreshRefusal::Unauthorized.into());
    }
    // the signature before anything about the device's state: a stranger learns nothing
    device
        .check_question(asked.named, asked.attempt, proof)
        .map_err(|_| RefreshRefusal::Unauthorized)?;
    check_device(&device)?;
    let account = account_of(view, cmd, Invariant::new("device_without_account"))?;
    let member = view
        .member(&cmd.account, &device.member)?
        .ok_or(Invariant::new("device_without_member"))?;
    check_member(&member)?;
    let terms = account_terms(&account, ctx, cmd)?;
    let sso = sso_terms(
        &account.row.policy.core,
        member.role,
        ctx.now,
        cmd.sso.as_ref(),
    )?;
    let facts = GrantFacts {
        account: cmd.account,
        member: device.member,
        device: Some(device.device),
        policy_epoch: account.row.policy_epoch,
        issued_at: ctx.now,
        expires_at: terms.expires_at,
        nonce: cmd.nonce,
        reaches: Reaches::AllOfThePerson,
        sso,
        holder: holder_of(&device.keys)?,
        hardware: device.hardware,
        place: place_of(view, cmd)?,
    };
    let today = DayStart::of(ctx.now);
    let device = match last::after(device, asked, cmd.nonce, cmd.restores, today) {
        After::Gives(device) => device,
        After::NotTheNewest { attempt } => {
            return Ok(Applied::nothing(RefreshOutcome::NotTheNewest { attempt }))
        }
    };
    let grant = Grant {
        facts,
        own: own_devices(view, &device)?,
        access: terms.access,
    };
    Ok(Applied {
        changes: vec![Change::PutDevice(device)],
        events: Vec::new(),
        effects: Vec::new(),
        reply: RefreshOutcome::Granted(grant),
    })
}

/// The devices of the person of `asks` that count now, `asks` as it is after this refresh.
fn own_devices(view: &impl RegistryRead, asks: &DeviceRow) -> Result<Vec<OwnDevice>, StoreError> {
    let rows = view.devices_of_member(&asks.account, &asks.member)?;
    let mut own: Vec<OwnDevice> = rows
        .iter()
        .map(|row| if row.device == asks.device { asks } else { row })
        .filter(|row| row.state == DeviceState::Active)
        .map(|row| OwnDevice {
            device: row.device,
            last_seen: row.last_seen,
            twice_on: row.twice_on,
        })
        .collect();
    own.sort_by_key(|row| (Reverse(row.twice_on), Reverse(row.last_seen), row.device));
    own.truncate(MAX_OWN);
    Ok(own)
}

// ---- an app principal ----------------------------------------------------------------------------

/// An app principal refreshes with its key (section 5.3). Nothing is written, so any number of copies of
/// the app refresh at once.
fn by_app(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    member_id: &MemberId,
    proof: &ProofOnConnection,
) -> Result<Applied<RefreshOutcome>, Halt> {
    let today = DayStart::of(ctx.now);
    let member = view
        .member(&cmd.account, member_id)?
        .ok_or(RefreshRefusal::Unauthorized)?;
    if member.kind != MemberKind::App {
        return Err(RefreshRefusal::Unauthorized.into());
    }
    member
        .check_question(proof)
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
    let account = account_of(view, cmd, Invariant::new("member_without_account"))?;
    let terms = account_terms(&account, ctx, cmd)?;
    let grant = Grant {
        facts: GrantFacts {
            account: cmd.account,
            member: member.member,
            device: None,
            policy_epoch: account.row.policy_epoch,
            issued_at: ctx.now,
            expires_at: terms.expires_at,
            nonce: cmd.nonce,
            reaches: Reaches::Apps(app.apps.clone()),
            sso: None,
            holder: holder_of(keys)?,
            hardware: None,
            place: place_of(view, cmd)?,
        },
        own: Vec::new(),
        access: terms.access,
    };
    Ok(Applied::nothing(RefreshOutcome::Granted(grant)))
}

// ---- somebody without a working device -----------------------------------------------------------

/// Somebody comes back with the code from his paper, or with the help of two contacts. He signs with the key
/// that comes out of it, and gets a credential for ten minutes that lets his next device in and does
/// nothing else.
///
/// The registry has the keys of the newest set of ways that counts, and of no other one. So the code on the
/// old paper stops working with the entry that makes the new one count.
fn by_recovery_way(
    view: &impl RegistryRead,
    ctx: &ApplyCtx,
    cmd: &RefreshCmd,
    member_id: &MemberId,
    way: Way,
    proof: &ProofOnConnection,
) -> Result<Applied<RefreshOutcome>, Halt> {
    let key = TeamRowKey::Way {
        member: *member_id,
        way,
    };
    let row = view.team_row(&cmd.account, &key)?;
    // the same word for a way that is not there and for a wrong signature: nobody learns who has a paper
    let public = match row.ok_or(RefreshRefusal::Unauthorized)?.fact {
        TeamFact::Way(row) => row.keys.sign,
        TeamFact::Key(_) | TeamFact::Note(..) => {
            return Err(Invariant::new("way_key_with_another_row").into())
        }
    };
    let keys = ProofKeys {
        public: &public,
        hardware: None,
    };
    let from = AsksFrom::Recovery(*member_id);
    verify_key_proof(&from, &cmd.account, &proof.exporter, &keys, &proof.proof)
        .map_err(|_| RefreshRefusal::Unauthorized)?;
    let member = view
        .member(&cmd.account, member_id)?
        .ok_or(Invariant::new("way_without_member"))?;
    check_member(&member)?;
    let account = account_of(view, cmd, Invariant::new("member_without_account"))?;
    let terms = account_terms(&account, ctx, cmd)?;
    let soon = ctx
        .now
        .checked_add(RECOVERY_LIFETIME)
        .ok_or(Invariant::new("credential_expiry_overflows"))?;
    let grant = Grant {
        facts: GrantFacts {
            account: cmd.account,
            member: member.member,
            device: None,
            policy_epoch: account.row.policy_epoch,
            issued_at: ctx.now,
            expires_at: terms.expires_at.min(soon),
            nonce: cmd.nonce,
            reaches: Reaches::Recovering,
            sso: None,
            holder: public.id(),
            hardware: None,
            place: place_of(view, cmd)?,
        },
        own: Vec::new(),
        access: terms.access,
    };
    Ok(Applied::nothing(RefreshOutcome::Granted(grant)))
}

// ---- the standing of the subject and of the account ----------------------------------------------

/// A device that was taken out hears the same as one that never was there. One in its enrollment hold is
/// told when the hold ends.
fn check_device(device: &DeviceRow) -> Result<(), RefreshRefusal> {
    match device.state {
        DeviceState::Active => Ok(()),
        DeviceState::Revoked => Err(RefreshRefusal::Unauthorized),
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

/// The account that `cmd` names. One that is being erased is closed for everybody, and may have no row any
/// more, so that is asked first.
fn account_of(
    view: &impl RegistryRead,
    cmd: &RefreshCmd,
    missing: Invariant,
) -> Result<Account, Halt> {
    let left = match open_to(view, cmd.account)? {
        OpenTo::All => Left::All,
        OpenTo::KeptSpaces => Left::KeptSpaces,
        OpenTo::Nobody => return Err(RefreshRefusal::AccountLocked.into()),
    };
    let row = view.account(&cmd.account)?.ok_or(missing)?;
    Ok(Account { row, left })
}

/// What the account lets this refresh have: a ban whose grace is over refuses, a locked account
/// refuses, an old client refuses; then the credential's access and its end.
///
/// A ban within its grace reads only: its credentials end within [`BANNED_CREDENTIAL_TTL`] and never
/// after the grace (the token server's `issue_creds`).
fn account_terms(account: &Account, ctx: &ApplyCtx, cmd: &RefreshCmd) -> Result<Terms, Halt> {
    let Account { row: account, left } = account;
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
        None => match (account_access(account), left) {
            (DriveAccess::Writable, Left::KeptSpaces) => {
                DriveAccess::ReadOnly(ReadOnlyWhy::Closing)
            }
            (access, Left::All | Left::KeptSpaces) => access,
        },
    };
    Ok(Terms { access, expires_at })
}

/// The single sign-on rule (section 5.11: "With `sso_required`, a refresh needs one younger than
/// `sso_max_age_s`"): an account that does not require it ignores the attestation; one that does
/// refuses a refresh without one (`SsoRequired`) and one older than `sso_max_age` (`SsoStale`: an
/// attestation from the future is stale too); with no max age any attestation will do. The
/// attestation's facts go into the credential.
///
/// It holds back everybody but the owners. Example: the sign-in service of the company is down for a day.
/// The owner still gets in and switches the rule off, and the company goes on working.
fn sso_terms(
    policy: &PolicyCore,
    role: AccountRole,
    now: LeaderTime,
    offered: Option<&SsoFacts>,
) -> Result<Option<SsoFacts>, RefreshRefusal> {
    if !policy.sso_required {
        return Ok(None);
    }
    match (fresh_sso(policy, now, offered), role) {
        (Ok(facts), _) => Ok(Some(facts.clone())),
        (Err(_), AccountRole::Owner) => Ok(None),
        (
            Err(refusal),
            AccountRole::Admin
            | AccountRole::GroupAdmin
            | AccountRole::Helpdesk
            | AccountRole::Member
            | AccountRole::Guest,
        ) => Err(refusal),
    }
}

/// The attestation, when it is one that the policy takes.
fn fresh_sso<'a>(
    policy: &PolicyCore,
    now: LeaderTime,
    offered: Option<&'a SsoFacts>,
) -> Result<&'a SsoFacts, RefreshRefusal> {
    let facts = offered.ok_or(RefreshRefusal::SsoRequired)?;
    let Some(max_age) = policy.sso_max_age else {
        return Ok(facts);
    };
    match now.elapsed_since(facts.auth_time) {
        Some(age) if age <= max_age => Ok(facts),
        Some(_) | None => Err(RefreshRefusal::SsoStale),
    }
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

// ---- the grant -----------------------------------------------------------------------------------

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
