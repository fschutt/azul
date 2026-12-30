//! The helpers of the checks of lane W1-S9d: the doubles of the four seams (a verifier of
//! entitlements, a verifier of operator rows, a verifier of key revocation rows, the policy defaults),
//! a registry that applies and commits what the functions return, and the builders of rows and times.
//!
//! The doubles teach a signed blob (a tag's bytes) to answer a fixed verdict: the registry never looks
//! inside the bytes, and neither do the tests (S9D-17).

use std::cell::RefCell;
use std::collections::BTreeMap;

use azlin_cluster_map::fixture;
use azlin_cluster_map::keys::{key_trust, MapTrust};
use azlin_creds::{sign_entitlement, EntitlementClaims, EntitlementFor, SeedSigner};
use azlin_erasure::Erased;
use azlin_keys::{Span, UnixTime};
use azlin_regbase::{
    AccountId, AccountKind, AnchorSet, DayStart, EntitlementState, Features, LeaderTime, LogIndex,
    MetaGroupId, PolicyEpoch, RegionSet, SignedBytes,
};
use azlin_seams::ByteCount;
use azlin_teamlog::EntitlementVersion;

use crate::account::{
    apply_delete, apply_entitlement, apply_key_revocation, apply_operator, derive_state, settle,
    sweep_accounts, AccountOutcome, AccountReply, AccountSweep, AccountWrite, DeleteFacts,
    EntitlementError, EntitlementFacts, EntitlementPut, EntitlementVerifier, KeyRevocationCmd,
    KeyRevocationFacts, KeyRevocationOutcome, KeyRevocationVerifier, OperatorAction, OperatorError,
    OperatorFacts, OperatorRowCmd, OperatorVerifier, PolicyDefaults,
};
use crate::apply::{Applied, ApplyCtx, Sure};
use crate::erase_rows::EraseRow;
use crate::policy::{
    AccountPolicy, AuditLevel, DeviceApproval, ExternalSharing, PolicyCore, PolicyRest,
};
use crate::rows::{AccountRow, AccountState, Holds, LogAction, LogLine};
use crate::store::{Change, MemRegistry, PageLimit, RegistryRead, RegistryStore};
use crate::testkit::{log_of, Fixture, SeededEntropy};

/// A day start the checks count from: 2027-01-15 (86,400 divides it).
pub const BASE: u64 = 1_799_971_200;

/// The day `n` days after [`BASE`].
pub fn day(n: u64) -> DayStart {
    DayStart::of(UnixTime::from_secs(BASE + n * 86_400))
}

/// The leader's stamp `secs` seconds into the day `n` days after [`BASE`].
pub fn at(n: u64, secs: u64) -> LeaderTime {
    UnixTime::from_secs(BASE + n * 86_400 + secs)
}

/// The account of the number `n`.
pub fn account_id(n: u8) -> AccountId {
    AccountId::from_bytes([n; 16])
}

/// The context of an entry of the first group at this stamp.
pub fn ctx_at(index: u64, now: LeaderTime) -> ApplyCtx {
    ApplyCtx::new(MetaGroupId::FIRST, LogIndex::new(index), now, Sure::Agreed)
}

/// The policy of a kind in the checks: the rank of the kind is in `max_devices_per_member`, so a check
/// can tell which kind's defaults an account was given.
pub fn policy_of(kind: AccountKind) -> AccountPolicy {
    let rank = AccountKind::ALL
        .iter()
        .position(|candidate| *candidate == kind)
        .unwrap();
    AccountPolicy {
        core: PolicyCore {
            credential_ttl: Span::hours(12),
            device_approval: DeviceApproval::SelfOnly,
            max_devices_per_member: 10 + u8::try_from(rank).unwrap(),
            managed_default: false,
            sso_required: false,
            sso_max_age: None,
            escrow_open_wait: Span::hours(72),
            audit_level: AuditLevel::None,
            admin_quorum: 1,
            browser_devices: true,
            external_sharing: ExternalSharing::Allowed,
        },
        rest: PolicyRest::empty(),
    }
}

/// The double of [`PolicyDefaults`]: the policy of a kind in the checks.
pub struct FakeDefaults;

impl PolicyDefaults for FakeDefaults {
    fn policy_for(&self, kind: AccountKind) -> AccountPolicy {
        policy_of(kind)
    }
}

/// A writable account row of this kind with no entitlement: epoch 0, the checks' policy.
pub fn row_of(account: AccountId, kind: AccountKind) -> AccountRow {
    let mut row = Fixture::new().account_row(account, kind);
    row.policy = policy_of(kind);
    row.policy_epoch = PolicyEpoch::ZERO;
    row
}

/// A row paid until `period` (settled at the day before it, so its state is writable).
pub fn paid_row(account: AccountId, kind: AccountKind, period: DayStart) -> AccountRow {
    let mut row = row_of(account, kind);
    row.period_until = Some(period);
    settle(&row, at(0, 0))
}

/// An entitlement as the doubles know it: for which account it is, and what it gives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paper {
    /// Whose it is.
    pub whom: AccountId,
    /// What it gives.
    pub facts: EntitlementFacts,
}

impl Paper {
    /// The answer of azlin-creds: somebody else gets no facts out of it.
    pub fn shown_by(self, account: &AccountId) -> Result<EntitlementFacts, EntitlementError> {
        if self.whom == *account {
            Ok(self.facts)
        } else {
            Err(EntitlementError::ForSomebodyElse)
        }
    }
}

impl core::ops::Deref for Paper {
    type Target = EntitlementFacts;

    fn deref(&self) -> &EntitlementFacts {
        &self.facts
    }
}

impl core::ops::DerefMut for Paper {
    fn deref_mut(&mut self) -> &mut EntitlementFacts {
        &mut self.facts
    }
}

/// An entitlement of this version for this account: a personal plan paid until day 100.
pub fn facts(account: AccountId, version: u64) -> Paper {
    let facts = EntitlementFacts {
        kind: AccountKind::Personal,
        seats: 1,
        quota: ByteCount::gib(10),
        retention: Span::days(30),
        features: Features::empty(),
        period_until: Some(day(100)),
        state: EntitlementState::Active,
        regions_allowed: RegionSet::empty(),
        issued_at: day(0),
        version,
    };
    Paper {
        whom: account,
        facts,
    }
}

/// `paper` with a signature of `payments`. Each `random` gives another signature.
pub fn paper_of(payments: &SeedSigner, paper: &Paper, random: u64) -> SignedBytes {
    let EntitlementFacts {
        kind,
        seats,
        quota,
        retention,
        features,
        period_until,
        state,
        regions_allowed,
        issued_at,
        version,
    } = paper.facts.clone();
    let claims = EntitlementClaims {
        whom: EntitlementFor::Account(paper.whom),
        kind,
        seats,
        quota,
        retention,
        features,
        period_until,
        state,
        regions_allowed,
        issued_at,
        version,
    };
    let signed = sign_entitlement(payments, claims, &mut SeededEntropy::new(random)).unwrap();
    SignedBytes::new(signed.encode().unwrap()).unwrap()
}

/// The signed bytes of a tag, as the doubles know them.
pub fn signed(tag: &str) -> SignedBytes {
    SignedBytes::from_slice(tag.as_bytes()).unwrap()
}

/// The double of [`EntitlementVerifier`]: a table from signed bytes to a verdict, and a record of the
/// anchors and the stamp of every call.
#[derive(Default)]
pub struct FakeVerifier {
    table: RefCell<BTreeMap<Vec<u8>, Result<Paper, EntitlementError>>>,
    calls: RefCell<Vec<(AnchorSet, LeaderTime)>>,
}

impl FakeVerifier {
    /// A verifier that knows nothing: every bytes is malformed.
    pub fn new() -> FakeVerifier {
        FakeVerifier::default()
    }

    /// Teaches the bytes of `tag` to verify as this paper, and returns them as signed bytes.
    pub fn teach(&self, tag: &str, paper: Paper) -> SignedBytes {
        self.teach_bytes(signed(tag), paper)
    }

    /// The same for bytes that are more than a tag.
    pub fn teach_bytes(&self, signed: SignedBytes, paper: Paper) -> SignedBytes {
        self.table
            .borrow_mut()
            .insert(signed.as_bytes().to_vec(), Ok(paper));
        signed
    }

    /// Teaches the bytes of `tag` to be refused for this reason.
    pub fn refuse(&self, tag: &str, error: EntitlementError) -> SignedBytes {
        self.table
            .borrow_mut()
            .insert(tag.as_bytes().to_vec(), Err(error));
        signed(tag)
    }

    /// The anchors and the stamp of every call so far.
    pub fn calls(&self) -> Vec<(AnchorSet, LeaderTime)> {
        self.calls.borrow().clone()
    }
}

impl EntitlementVerifier for FakeVerifier {
    fn verify(
        &self,
        signed: &SignedBytes,
        account: &AccountId,
        anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        self.calls.borrow_mut().push((anchors.clone(), now));
        match self.table.borrow().get(signed.as_bytes()) {
            Some(verdict) => verdict.clone()?.shown_by(account),
            None => Err(EntitlementError::Malformed),
        }
    }
}

/// A verifier that is a function of its arguments, for a verdict that depends on the stamp.
pub struct FnVerifier<F>(pub F);

impl<F> EntitlementVerifier for FnVerifier<F>
where
    F: Fn(&SignedBytes, &AnchorSet, LeaderTime) -> Result<Paper, EntitlementError>,
{
    fn verify(
        &self,
        signed: &SignedBytes,
        account: &AccountId,
        anchors: &AnchorSet,
        now: LeaderTime,
    ) -> Result<EntitlementFacts, EntitlementError> {
        (self.0)(signed, anchors, now)?.shown_by(account)
    }
}

/// The double of [`OperatorVerifier`].
#[derive(Default)]
pub struct FakeOperator {
    table: RefCell<BTreeMap<Vec<u8>, Result<OperatorFacts, OperatorError>>>,
    calls: RefCell<Vec<(MapTrust, LeaderTime)>>,
}

impl FakeOperator {
    /// A verifier that knows nothing.
    pub fn new() -> FakeOperator {
        FakeOperator::default()
    }

    /// Teaches the bytes of `tag` to verify as these facts.
    pub fn teach(&self, tag: &str, facts: OperatorFacts) -> SignedBytes {
        self.table
            .borrow_mut()
            .insert(tag.as_bytes().to_vec(), Ok(facts));
        signed(tag)
    }

    /// Teaches the bytes of `tag` to be refused for this reason.
    pub fn refuse(&self, tag: &str, error: OperatorError) -> SignedBytes {
        self.table
            .borrow_mut()
            .insert(tag.as_bytes().to_vec(), Err(error));
        signed(tag)
    }

    /// The map keys and the stamp of every call so far.
    pub fn calls(&self) -> Vec<(MapTrust, LeaderTime)> {
        self.calls.borrow().clone()
    }
}

impl OperatorVerifier for FakeOperator {
    fn verify(
        &self,
        signed: &SignedBytes,
        trust: &MapTrust,
        now: LeaderTime,
    ) -> Result<OperatorFacts, OperatorError> {
        self.calls.borrow_mut().push((trust.clone(), now));
        match self.table.borrow().get(signed.as_bytes()) {
            Some(verdict) => *verdict,
            None => Err(OperatorError::Malformed),
        }
    }
}

/// The double of [`KeyRevocationVerifier`].
#[derive(Default)]
pub struct FakeKeyRevocations {
    table: RefCell<BTreeMap<Vec<u8>, Result<KeyRevocationFacts, OperatorError>>>,
    calls: RefCell<Vec<(MapTrust, LeaderTime)>>,
}

impl FakeKeyRevocations {
    /// Teaches the bytes of `tag` to verify as these facts.
    pub fn teach(&self, tag: &str, facts: KeyRevocationFacts) -> SignedBytes {
        self.table
            .borrow_mut()
            .insert(tag.as_bytes().to_vec(), Ok(facts));
        signed(tag)
    }

    /// Teaches the bytes of `tag` to be refused for this reason.
    pub fn refuse(&self, tag: &str, error: OperatorError) -> SignedBytes {
        self.table
            .borrow_mut()
            .insert(tag.as_bytes().to_vec(), Err(error));
        signed(tag)
    }

    /// The map keys and the stamp of every call so far.
    pub fn calls(&self) -> Vec<(MapTrust, LeaderTime)> {
        self.calls.borrow().clone()
    }
}

impl KeyRevocationVerifier for FakeKeyRevocations {
    fn verify(
        &self,
        signed: &SignedBytes,
        trust: &MapTrust,
        now: LeaderTime,
    ) -> Result<KeyRevocationFacts, OperatorError> {
        self.calls.borrow_mut().push((trust.clone(), now));
        match self.table.borrow().get(signed.as_bytes()) {
            Some(verdict) => *verdict,
            None => Err(OperatorError::Malformed),
        }
    }
}

/// The facts of an operator row.
pub fn op_facts(account: AccountId, action: OperatorAction, seq: u64) -> OperatorFacts {
    OperatorFacts {
        account,
        action,
        seq,
        signed_at: day(0),
    }
}

/// The same row, signed on this day.
pub fn signed_on(facts: OperatorFacts, signed_at: DayStart) -> OperatorFacts {
    OperatorFacts { signed_at, ..facts }
}

/// A registry that has taken a map: it knows the root key and two map keys. It gives also what every check of a
/// word of the operator gets of it.
pub fn with_map_keys(reg: &mut MemRegistry) -> MapTrust {
    let rows = [0, 1].map(|gen| fixture::vouched(&fixture::map_key(gen), 0));
    let [first, second] = rows.clone();
    reg.seed(&[
        Change::PutIssuer(fixture::issuer()),
        Change::AddMapKey(first),
        Change::AddMapKey(second),
    ]);
    let trust = key_trust(Some(&fixture::issuer()), &rows, &[]);
    assert_eq!(trust.trusted().len(), 2);
    trust
}

/// A registry with the doubles of the four seams, that commits what each function returns.
#[derive(Default)]
pub struct World {
    /// The registry the checks apply to.
    pub reg: MemRegistry,
    /// The double of the entitlement verifier.
    pub ver: FakeVerifier,
    /// The double of the operator verifier.
    pub ops: FakeOperator,
    /// The double of the key revocation verifier.
    pub keys: FakeKeyRevocations,
    /// The next Raft index.
    pub index: u64,
}

/// The line in the journal of deletions about this account.
pub fn erased_line(account: AccountId) -> Change {
    Change::PutEraseRow(EraseRow::Line(Erased {
        account,
        paper: EntitlementVersion(1),
        day: day(0),
    }))
}

impl World {
    /// An empty registry.
    pub fn new() -> World {
        World::default()
    }

    /// A registry holding this account row as it is (no settling, no checks).
    pub fn with_account(row: &AccountRow) -> World {
        let mut world = World::new();
        world.reg.seed(&[Change::PutAccount(row.clone())]);
        world
    }

    /// The journal of deletions gets a line about this account.
    pub fn erase(&mut self, account: AccountId) {
        self.reg.seed(&[erased_line(account)]);
    }

    /// The context of the next entry at this stamp.
    pub fn ctx(&mut self, now: LeaderTime) -> ApplyCtx {
        self.index += 1;
        ctx_at(self.index, now)
    }

    /// Teaches the verifier the tag, applies the put, commits it and answers what the apply returned.
    pub fn put_applied(
        &mut self,
        tag: &str,
        paper: Paper,
        now: LeaderTime,
    ) -> Applied<AccountOutcome> {
        let account = paper.whom;
        let signed = self.ver.teach(tag, paper);
        self.put_signed(account, signed, now)
    }

    /// Applies a put of these signed bytes and commits it.
    pub fn put_signed(
        &mut self,
        account: AccountId,
        signed: SignedBytes,
        now: LeaderTime,
    ) -> Applied<AccountOutcome> {
        let ctx = self.ctx(now);
        let cmd = EntitlementPut { account, signed };
        let applied = apply_entitlement(&self.reg, &self.ver, &FakeDefaults, &ctx, &cmd).unwrap();
        self.reg.commit(&applied.changes).unwrap();
        applied
    }

    /// [`World::put_applied`], answering the outcome only.
    pub fn put(&mut self, tag: &str, paper: Paper, now: LeaderTime) -> AccountOutcome {
        self.put_applied(tag, paper, now).reply
    }

    /// Teaches the operator verifier the tag, applies the row, commits it and answers what the apply
    /// returned.
    pub fn op_applied(
        &mut self,
        tag: &str,
        facts: OperatorFacts,
        now: LeaderTime,
    ) -> Applied<AccountOutcome> {
        let signed = self.ops.teach(tag, facts);
        self.op_signed(signed, now)
    }

    /// Applies an operator row of these signed bytes and commits it.
    pub fn op_signed(&mut self, signed: SignedBytes, now: LeaderTime) -> Applied<AccountOutcome> {
        let ctx = self.ctx(now);
        let cmd = OperatorRowCmd { signed };
        let applied = apply_operator(&self.reg, &self.ops, &ctx, &cmd).unwrap();
        // whatever a row says that changes nothing or is refused: the account keeps its number, and no more
        if let AccountOutcome::Refused(_)
        | AccountOutcome::Done(AccountReply {
            write: AccountWrite::Unchanged,
            ..
        }) = applied.reply
        {
            for change in &applied.changes {
                let Change::PutAccount(after) = change else {
                    panic!("it wrote {change:?}");
                };
                let mut before = self.account(&after.account);
                before.operator_seq = after.operator_seq;
                assert_eq!(*after, before);
            }
        }
        self.reg.commit(&applied.changes).unwrap();
        applied
    }

    /// [`World::op_applied`], answering the outcome only.
    pub fn op(&mut self, tag: &str, facts: OperatorFacts, now: LeaderTime) -> AccountOutcome {
        self.op_applied(tag, facts, now).reply
    }

    /// Teaches the key revocation verifier the tag, applies the row, commits it and answers what the
    /// apply returned.
    pub fn revoke_applied(
        &mut self,
        tag: &str,
        facts: KeyRevocationFacts,
        now: LeaderTime,
    ) -> Applied<KeyRevocationOutcome> {
        let signed = self.keys.teach(tag, facts);
        self.revoke_signed(signed, now)
    }

    /// Applies a key revocation row of these signed bytes and commits it.
    pub fn revoke_signed(
        &mut self,
        signed: SignedBytes,
        now: LeaderTime,
    ) -> Applied<KeyRevocationOutcome> {
        let ctx = self.ctx(now);
        let cmd = KeyRevocationCmd { signed };
        let applied = apply_key_revocation(&self.reg, &self.keys, &ctx, &cmd).unwrap();
        self.reg.commit(&applied.changes).unwrap();
        applied
    }

    /// [`World::revoke_applied`], answering the outcome only.
    pub fn revoke(
        &mut self,
        tag: &str,
        facts: KeyRevocationFacts,
        now: LeaderTime,
    ) -> KeyRevocationOutcome {
        self.revoke_applied(tag, facts, now).reply
    }

    /// Applies the facts of a deletion and commits them.
    pub fn delete_applied(
        &mut self,
        facts: DeleteFacts,
        now: LeaderTime,
    ) -> Applied<AccountOutcome> {
        let ctx = self.ctx(now);
        let applied = apply_delete(&self.reg, &ctx, &facts).unwrap();
        self.reg.commit(&applied.changes).unwrap();
        applied
    }

    /// [`World::delete_applied`], answering the outcome only.
    pub fn delete(&mut self, facts: DeleteFacts, now: LeaderTime) -> AccountOutcome {
        self.delete_applied(facts, now).reply
    }

    /// One pass of the tick at this stamp, committed.
    pub fn sweep_applied(&mut self, now: LeaderTime, limit: usize) -> Applied<AccountSweep> {
        let ctx = self.ctx(now);
        let applied = sweep_accounts(&self.reg, &ctx, PageLimit::new(limit).unwrap()).unwrap();
        self.reg.commit(&applied.changes).unwrap();
        applied
    }

    /// [`World::sweep_applied`], answering the pass's report.
    pub fn sweep(&mut self, now: LeaderTime, limit: usize) -> AccountSweep {
        self.sweep_applied(now, limit).reply
    }

    /// The account's row.
    pub fn account(&self, id: &AccountId) -> AccountRow {
        self.reg.account(id).unwrap().unwrap()
    }

    /// The account's log, oldest first, as `(action, detail)`.
    pub fn lines(&self, id: &AccountId) -> Vec<(LogAction, String)> {
        log_of(&self.reg, id)
            .unwrap()
            .into_iter()
            .map(|logged| (logged.line.action, logged.line.detail.as_str().to_string()))
            .collect()
    }

    /// The account's log lines, whole.
    pub fn log(&self, id: &AccountId) -> Vec<LogLine> {
        log_of(&self.reg, id)
            .unwrap()
            .into_iter()
            .map(|logged| logged.line)
            .collect()
    }
}

/// The outcome of an applied request: the reply of this account.
pub fn done(
    account: AccountId,
    write: AccountWrite,
    state: AccountState,
    holds: Holds,
) -> AccountOutcome {
    AccountOutcome::Done(AccountReply {
        account,
        write,
        state,
        holds,
    })
}

/// The state and holds the lifecycle derives for a row at a stamp.
pub fn derived(row: &AccountRow, now: LeaderTime) -> (AccountState, Holds) {
    let d = derive_state(row, now);
    (d.state, d.holds)
}

/// The holds with exactly these reasons.
pub fn holds_of(reasons: &[azlin_contract::ReadOnlyWhy]) -> Holds {
    let mut holds = Holds::empty();
    for why in reasons {
        holds = holds.with(*why).unwrap();
    }
    holds
}
