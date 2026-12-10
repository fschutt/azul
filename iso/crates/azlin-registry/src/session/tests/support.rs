//! Helpers of the checks of lane W1-S9b: a clock in days, command builders, entropy doubles, device
//! and app keys, the plan reader (COMMON-W1R R7) and the SCENARIOS every cross-cutting check runs
//! over (determinism, failed reads, day-start rows, events).

use std::env::VarError;
use std::fs;
use std::path::PathBuf;

use azlin_keys::{Entropy, EntropyError, Secret, SignKeypair, Span, UnixTime};
use azlin_regbase::{
    sign_key_proof, AccountRole, Challenge, ClientVersion, CredentialNonce, DayStart, DeviceId,
    FamilyId, KeyProof, LeaderTime, MemberId, MemberKind, ProofPurpose, SmallText, TokenHash,
};

use crate::apply::Applied;
use crate::family;
use crate::rows::{
    AccountRow, AccountState, AppFacts, AppScopes, DeviceRow, DeviceState, FamilyRow, MemberRow,
    MemberState, RevokeReason,
};
use crate::session::{
    apply_refresh, DeviceProof, Grant, RefreshCmd, RefreshOutcome, RefreshRefusal, RefreshSubject,
};
use crate::store::{Change, RegistryRead};
use crate::testkit::{Fixture, SeededRng, TestToken};

/// Seconds in a day.
pub const DAY: u64 = 86_400;

/// The first second of the day every fixture starts on (the fixture's `today`).
pub const TODAY: u64 = 1_799_971_200;

/// The day start of `unix` seconds.
pub fn day_of(unix: u64) -> DayStart {
    DayStart::of(UnixTime::from_secs(unix))
}

/// The day start `n` days after the fixture's day (`n` may be negative).
pub fn day(n: i64) -> DayStart {
    let secs = if n >= 0 {
        TODAY + n.unsigned_abs() * DAY
    } else {
        TODAY - n.unsigned_abs() * DAY
    };
    day_of(secs)
}

/// The time `secs` seconds after the fixture's day starts.
pub fn at(days: u64, secs: u64) -> u64 {
    TODAY + days * DAY + secs
}

/// A leader time.
pub fn stamp(unix: u64) -> LeaderTime {
    UnixTime::from_secs(unix)
}

/// A credential nonce of one repeated byte.
pub fn nonce(byte: u8) -> CredentialNonce {
    CredentialNonce::from_bytes([byte; 16])
}

/// The first client version the fixtures send.
pub fn client() -> ClientVersion {
    ClientVersion::new(1, 0, 0)
}

// ---- commands ----------------------------------------------------------------------------------------

/// A refresh of `family` with the token whose hash is `presented`, asking for `new` as the next token.
pub fn token_cmd(
    fx: &Fixture,
    family: FamilyId,
    presented: TokenHash,
    new: &TestToken,
) -> RefreshCmd {
    token_cmd_of(fx, fx.device, family, presented, new.hash, 1)
}

/// The same with every part named: the device, the new hash and the nonce byte.
pub fn token_cmd_of(
    fx: &Fixture,
    device: DeviceId,
    family: FamilyId,
    presented: TokenHash,
    new_hash: TokenHash,
    nonce_byte: u8,
) -> RefreshCmd {
    RefreshCmd {
        account: fx.account,
        subject: RefreshSubject::Device {
            device,
            proof: DeviceProof::Token {
                family,
                hash: presented,
            },
        },
        new_hash: Some(new_hash),
        new_family: None,
        nonce: nonce(nonce_byte),
        client: client(),
        sso: None,
        attestation: None,
    }
}

/// A refresh by the device key: the proof, the next token and the family the leader drew.
pub fn key_cmd(
    fx: &Fixture,
    device: DeviceId,
    proof: KeyProof,
    new: &TestToken,
    new_family: FamilyId,
) -> RefreshCmd {
    RefreshCmd {
        account: fx.account,
        subject: RefreshSubject::Device {
            device,
            proof: DeviceProof::Key(proof),
        },
        new_hash: Some(new.hash),
        new_family: Some(new_family),
        nonce: nonce(2),
        client: client(),
        sso: None,
        attestation: None,
    }
}

/// A refresh by an app principal's key.
pub fn app_cmd(fx: &Fixture, member: MemberId, proof: KeyProof) -> RefreshCmd {
    RefreshCmd {
        account: fx.account,
        subject: RefreshSubject::App { member, proof },
        new_hash: None,
        new_family: None,
        nonce: nonce(3),
        client: client(),
        sso: None,
        attestation: None,
    }
}

/// Applies a command at `unix` seconds (the entry's index is 7), failing the test on an `Err`.
pub fn run(
    reg: &impl RegistryRead,
    fx: &Fixture,
    unix: u64,
    cmd: &RefreshCmd,
) -> Applied<RefreshOutcome> {
    match apply_refresh(reg, &fx.ctx(7, unix), cmd) {
        Ok(applied) => applied,
        Err(error) => panic!("the refresh failed: {error}"),
    }
}

/// The grant of an applied refresh; the test fails when it was refused.
pub fn grant_of(applied: &Applied<RefreshOutcome>) -> &Grant {
    match &applied.reply {
        RefreshOutcome::Granted(grant) => grant,
        RefreshOutcome::Refused(refusal) => panic!("refused: {refusal:?}"),
    }
}

/// The refusal of an applied refresh; the test fails when it was granted.
pub fn refusal_of(applied: &Applied<RefreshOutcome>) -> RefreshRefusal {
    match &applied.reply {
        RefreshOutcome::Refused(refusal) => *refusal,
        RefreshOutcome::Granted(grant) => panic!("granted: {grant:?}"),
    }
}

/// Whether an applied refresh changed nothing at all: no change, no event, no effect.
pub fn changes_nothing<R>(applied: &Applied<R>) -> bool {
    applied.changes.is_empty() && applied.events.is_empty() && applied.effects.is_empty()
}

/// A family row as the registry holds it.
pub fn family_row(fx: &Fixture, id: FamilyId) -> FamilyRow {
    match fx.reg.family(&id) {
        Ok(Some(row)) => row,
        other => panic!("no family {id:?}: {other:?}"),
    }
}

/// Rewrites the family's row with `edit`.
pub fn edit_family(fx: &mut Fixture, id: FamilyId, edit: impl FnOnce(&mut FamilyRow)) {
    let mut row = family_row(fx, id);
    edit(&mut row);
    fx.reg.seed(&[Change::PutFamily(row)]);
}

/// Rewrites the device's row with `edit`.
pub fn edit_device(fx: &mut Fixture, id: DeviceId, edit: impl FnOnce(&mut DeviceRow)) {
    let mut row = match fx.reg.device(&id) {
        Ok(Some(row)) => row,
        other => panic!("no device {id:?}: {other:?}"),
    };
    edit(&mut row);
    fx.reg.seed(&[Change::PutDevice(row)]);
}

/// Rewrites the member's row with `edit`.
pub fn edit_member(fx: &mut Fixture, id: MemberId, edit: impl FnOnce(&mut MemberRow)) {
    let mut row = match fx.reg.member(&fx.account, &id) {
        Ok(Some(row)) => row,
        other => panic!("no member {id:?}: {other:?}"),
    };
    edit(&mut row);
    fx.reg.seed(&[Change::PutMember(row)]);
}

/// Rewrites the primary account's row with `edit`.
pub fn edit_account(fx: &mut Fixture, edit: impl FnOnce(&mut AccountRow)) {
    let account = fx.account;
    assert!(fx.set_account(account, edit), "no such account");
}

/// Commits the changes of an apply into the fixture's registry.
pub fn commit<R>(fx: &mut Fixture, applied: &Applied<R>) {
    if let Err(error) = fx.commit(applied) {
        panic!("the commit failed: {error}");
    }
}

/// A second token of the fixture's generator.
pub fn next_token(fx: &mut Fixture) -> TestToken {
    TestToken::new(&mut fx.rng)
}

/// A fresh family id.
pub fn next_family(fx: &mut Fixture) -> FamilyId {
    FamilyId::from_bytes(fx.rng.bytes::<16>())
}

// ---- keys, proofs, apps ------------------------------------------------------------------------------

/// A signing key of one repeated seed byte.
pub fn key_of(seed: u8) -> SignKeypair {
    SignKeypair::from_seed(&Secret::from_bytes([seed; 32]))
}

/// Registers `key` as the device's `sign_pub`.
pub fn give_device_key(fx: &mut Fixture, device: DeviceId, key: &SignKeypair) {
    let public = key.verify_key();
    edit_device(fx, device, |row| row.sign_pub = public);
}

/// The device's key proof for a challenge of one repeated byte.
pub fn device_proof(fx: &Fixture, device: DeviceId, key: &SignKeypair, challenge: u8) -> KeyProof {
    sign_key_proof(
        ProofPurpose::Refresh,
        &fx.account,
        device.as_bytes(),
        &Challenge::from_bytes([challenge; 16]),
        key,
    )
}

/// The app principal's key proof for a challenge of one repeated byte.
pub fn app_proof(fx: &Fixture, member: MemberId, key: &SignKeypair, challenge: u8) -> KeyProof {
    sign_key_proof(
        ProofPurpose::AppRefresh,
        &fx.account,
        member.as_bytes(),
        &Challenge::from_bytes([challenge; 16]),
        key,
    )
}

/// Adds an app principal of the primary account with `key`, expiring on `expires`.
pub fn add_app(
    fx: &mut Fixture,
    key: &SignKeypair,
    expires: DayStart,
    state: MemberState,
    attestation: Option<&str>,
) -> MemberId {
    let account = fx.account;
    let member = fx.add_member(account, AccountRole::Member, state);
    let public = key.verify_key();
    edit_member(fx, member, |row| {
        row.kind = MemberKind::App;
        row.sign_pub = public;
        row.app = Some(AppFacts {
            app_name: text("ci"),
            scopes: scopes(&[1, 2, 3]),
            expires_at: expires,
            attestation_policy: attestation.map(text),
        });
    });
    member
}

/// A small text.
pub fn text(word: &str) -> SmallText {
    match SmallText::new(word) {
        Ok(text) => text,
        Err(error) => panic!("not a small text: {error}"),
    }
}

/// App scopes of these bytes.
pub fn scopes(bytes: &[u8]) -> AppScopes {
    match AppScopes::new(bytes.to_vec()) {
        Ok(scopes) => scopes,
        Err(error) => panic!("not app scopes: {error}"),
    }
}

/// A second account of the same registry with its own owner, device and family; returns the ids.
pub fn second_account(
    fx: &mut Fixture,
) -> (azlin_regbase::AccountId, DeviceId, FamilyId, TestToken) {
    let account = azlin_regbase::AccountId::from_bytes(fx.rng.bytes::<16>());
    let owner = MemberId::from_bytes(fx.rng.bytes::<16>());
    let device = DeviceId::from_bytes(fx.rng.bytes::<16>());
    let family = FamilyId::from_bytes(fx.rng.bytes::<16>());
    let token = TestToken::new(&mut fx.rng);
    let account_row = fx.account_row(account, azlin_regbase::AccountKind::Personal);
    let owner_row = fx.member_row(account, owner, AccountRole::Owner, MemberState::Active);
    let device_row = fx.device_row(account, owner, device, DeviceState::Active);
    let family_row = family::first(account, owner, device, family, token.hash, fx.today);
    fx.reg.seed(&[
        Change::PutAccount(account_row),
        Change::PutMember(owner_row),
        Change::PutDevice(device_row),
        Change::PutFamily(family_row),
    ]);
    (account, device, family, token)
}

// ---- entropy doubles ---------------------------------------------------------------------------------

/// An entropy source over the kit's seeded generator: the same seed replays.
pub struct SeededEntropy(SeededRng);

impl SeededEntropy {
    /// The source of this seed.
    pub fn new(seed: u64) -> SeededEntropy {
        SeededEntropy(SeededRng::new(seed))
    }
}

impl Entropy for SeededEntropy {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out.iter_mut() {
            *byte = (self.0.next_u64() >> 24) as u8;
        }
        Ok(())
    }
}

/// An entropy source that serves `draws` draws and then fails for ever.
pub struct FailsAfter {
    left: usize,
    inner: SeededEntropy,
}

impl FailsAfter {
    /// A source that fails at its `draws + 1`-th draw.
    pub fn new(draws: usize) -> FailsAfter {
        FailsAfter {
            left: draws,
            inner: SeededEntropy::new(0xfa11),
        }
    }
}

impl Entropy for FailsAfter {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        if self.left == 0 {
            return Err(EntropyError::Exhausted);
        }
        self.left -= 1;
        self.inner.fill(out)
    }
}

// ---- the plan reader (COMMON-W1R R7) ---------------------------------------------------------------------

/// The text of `planning/tables.md`: every table of the plan. The clean edition of 2026-11-21 moved the
/// tables out of `architecture.md`, which keeps the text. The file `AZLIN_TABLES_MD` names, else the copy
/// beside this repository's `iso/`. When it is absent the check prints `SKIPPED: tables not present` and
/// passes, unless `AZLIN_TABLES_MD` is set: then an absent file is a failure.
pub fn tables() -> Option<String> {
    let (path, named) = match std::env::var("AZLIN_TABLES_MD") {
        Ok(path) => (PathBuf::from(path), true),
        Err(VarError::NotPresent) => (
            PathBuf::from(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../../planning/tables.md"
            )),
            false,
        ),
        Err(error) => panic!("AZLIN_TABLES_MD is not readable: {error}"),
    };
    match fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(error) => {
            assert!(!named, "AZLIN_TABLES_MD names {}: {error}", path.display());
            println!("SKIPPED: tables not present ({})", path.display());
            None
        }
    }
}

/// The lines of the table block of `tables.md` whose heading starts with `heading` (`### 2.5 table: the
/// status codes`), up to the next heading of any level (a line inside a code fence is no heading).
pub fn table_block(tables: &str, heading: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    let mut fence = false;
    for line in tables.lines() {
        if line.starts_with("```") {
            fence = !fence;
        }
        if !fence && line.starts_with('#') {
            if inside {
                break;
            }
            inside = line.starts_with(heading);
        }
        if inside {
            out.push(line.to_string());
        }
    }
    assert!(!out.is_empty(), "no table block {heading:?} in tables.md");
    out
}

// ---- the scenarios ----------------------------------------------------------------------------------------

/// One refresh in a prepared registry, for the checks that run over every path of the apply.
pub struct Scenario {
    /// What the scenario is.
    pub name: &'static str,
    /// The registry the refresh meets.
    pub fx: Fixture,
    /// The command.
    pub cmd: RefreshCmd,
    /// The leader's stamp, in seconds.
    pub unix: u64,
}

/// The refresh time of the scenarios: two days and an hour into the fixture's third day.
pub const SCENARIO_NOW: u64 = TODAY + 2 * DAY + 3_600;

/// A scenario over a fixture and a command.
fn scenario(name: &'static str, fx: Fixture, cmd: RefreshCmd) -> Scenario {
    Scenario {
        name,
        fx,
        cmd,
        unix: SCENARIO_NOW,
    }
}

/// Rotates the fixture's family once with a fresh token (committed) and returns the old and the new
/// token.
fn rotated_once(fx: &mut Fixture) -> (TokenHash, TestToken) {
    let first = fx.token.hash;
    let second = next_token(fx);
    let cmd = token_cmd(fx, fx.family, first, &second);
    let applied = run(&fx.reg, fx, SCENARIO_NOW - 60, &cmd);
    commit(fx, &applied);
    (first, second)
}

/// Every path of `apply_refresh` as a scenario: grants and refusals of each kind, a lost answer, a
/// reuse, the device key and the app principal.
pub fn scenarios() -> Vec<Scenario> {
    let mut out = Vec::new();

    // a refresh with the current token
    let mut fx = Fixture::personal();
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_current", fx, cmd));

    // a lost answer: the first refresh happened, its token never arrived
    let mut fx = Fixture::personal();
    let (first, _lost) = rotated_once(&mut fx);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, first, &new);
    out.push(scenario("token_lost_answer", fx, cmd));

    // a reuse: the token two rotations back
    let mut fx = Fixture::personal();
    let (first, second) = rotated_once(&mut fx);
    let third = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, second.hash, &third);
    let applied = run(&fx.reg, &fx, SCENARIO_NOW - 30, &cmd);
    commit(&mut fx, &applied);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, first, &new);
    out.push(scenario("token_reuse", fx, cmd));

    // a token the family does not know
    let mut fx = Fixture::personal();
    let stranger = next_token(&mut fx);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, stranger.hash, &new);
    out.push(scenario("token_unknown", fx, cmd));

    // a device still in its hold
    let mut fx = Fixture::personal();
    let device = fx.device;
    edit_device(&mut fx, device, |row| {
        row.state = DeviceState::Pending;
        row.hold_until = Some(stamp(SCENARIO_NOW + 3_600));
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_pending", fx, cmd));

    // a banned account within its grace
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.ban_until = Some(day(4)));
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_ban_grace", fx, cmd));

    // a banned account whose grace is over
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.ban_until = Some(day(2)));
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_ban_over", fx, cmd));

    // a locked account
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.state = AccountState::Locked);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_locked", fx, cmd));

    // a client below the account's minimum
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| {
        row.min_client = Some(ClientVersion::new(2, 0, 0))
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_client_old", fx, cmd));

    // an account that requires single sign-on, with a fresh attestation
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| {
        row.policy.core.sso_required = true;
        row.policy.core.sso_max_age = Some(Span::hours(8));
    });
    let new = next_token(&mut fx);
    let mut cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    cmd.sso = Some(crate::session::SsoFacts {
        provider: text("acme"),
        auth_time: stamp(SCENARIO_NOW - 3_600),
    });
    out.push(scenario("token_sso_ok", fx, cmd));

    // and without one
    let mut fx = Fixture::personal();
    edit_account(&mut fx, |row| row.policy.core.sso_required = true);
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_sso_missing", fx, cmd));

    // a revoked family
    let mut fx = Fixture::personal();
    let family_id = fx.family;
    edit_family(&mut fx, family_id, |row| {
        *row = family::revoke(row, day(1), RevokeReason::Lockdown);
    });
    let new = next_token(&mut fx);
    let cmd = token_cmd(&fx, fx.family, fx.token.hash, &new);
    out.push(scenario("token_family_revoked", fx, cmd));

    // the device key, the family goes on
    let mut fx = Fixture::personal();
    let key = key_of(0x31);
    let device = fx.device;
    give_device_key(&mut fx, device, &key);
    let proof = device_proof(&fx, device, &key, 0x51);
    let new = next_token(&mut fx);
    let drawn = next_family(&mut fx);
    let cmd = key_cmd(&fx, device, proof, &new, drawn);
    out.push(scenario("key_continue", fx, cmd));

    // the device key after a reuse: a new family
    let mut fx = Fixture::personal();
    let key = key_of(0x32);
    let device = fx.device;
    give_device_key(&mut fx, device, &key);
    let family_id = fx.family;
    edit_family(&mut fx, family_id, |row| {
        *row = family::revoke(row, day(1), RevokeReason::Reuse);
    });
    let proof = device_proof(&fx, device, &key, 0x52);
    let new = next_token(&mut fx);
    let drawn = next_family(&mut fx);
    let cmd = key_cmd(&fx, device, proof, &new, drawn);
    out.push(scenario("key_new_family", fx, cmd));

    // a key proof made with another key
    let mut fx = Fixture::personal();
    let key = key_of(0x33);
    let device = fx.device;
    give_device_key(&mut fx, device, &key);
    let proof = device_proof(&fx, device, &key_of(0x34), 0x53);
    let new = next_token(&mut fx);
    let drawn = next_family(&mut fx);
    let cmd = key_cmd(&fx, device, proof, &new, drawn);
    out.push(scenario("key_bad_signature", fx, cmd));

    // an app principal
    let mut fx = Fixture::personal();
    let key = key_of(0x35);
    let member = add_app(&mut fx, &key, day(30), MemberState::Active, None);
    let proof = app_proof(&fx, member, &key, 0x54);
    let cmd = app_cmd(&fx, member, proof);
    out.push(scenario("app_ok", fx, cmd));

    // an app principal past its expiry
    let mut fx = Fixture::personal();
    let key = key_of(0x36);
    let member = add_app(&mut fx, &key, day(1), MemberState::Active, None);
    let proof = app_proof(&fx, member, &key, 0x55);
    let cmd = app_cmd(&fx, member, proof);
    out.push(scenario("app_expired", fx, cmd));

    out
}
