//! Helpers of the checks of lane W1-S9b: a clock in days, command builders, entropy doubles, device
//! and app keys, the plan reader (COMMON-W1R R7) and the SCENARIOS every cross-cutting check runs
//! over (determinism, failed reads, day-start rows, events).

use std::env::VarError;
use std::fs;
use std::path::PathBuf;

use azlin_erasure::{Erased, Erasing, Kept, Stage};
use azlin_keys::{Entropy, EntropyError, Epoch, Span, UnixTime};
use azlin_regbase::{
    AccountId, AccountRole, AsksFrom, ClientVersion, CredentialNonce, DayStart, DeviceId,
    DocumentKey, LeaderTime, MemberId, MemberKind, SmallText, SpaceId, Way,
};
use azlin_seams::{ChainSeq, RestoreEpoch};
use azlin_teamlog::{EntitlementVersion, WayKeys};

use crate::apply::Applied;
use crate::dispatch::team_log::bed::Bed;
use crate::dispatch::team_log::RecentTeams;
use crate::erase_rows::EraseRow;
use crate::rows::{
    AccountRow, AccountState, AppFacts, AppScopes, DeviceRow, DeviceState, MemberRow, MemberState,
    ProofOnConnection,
};
use crate::session::{
    apply_refresh, Grant, RefreshCmd, RefreshOutcome, RefreshRefusal, RefreshSubject,
};
use crate::store::{Change, RegistryRead};
use crate::team_rows::{TeamFact, TeamRowOf, WayRow};
use crate::testkit::{filler_seal_key, first_entry, key_proof, keys_with, signing_key, Fixture};

pub use crate::testkit::SeededEntropy;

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

/// A refresh by this subject, as the leader logs it.
fn cmd_of(fx: &Fixture, subject: RefreshSubject, gives: u8) -> RefreshCmd {
    RefreshCmd {
        account: fx.account,
        subject,
        nonce: nonce(gives),
        client: client(),
        restores: RestoreEpoch::ZERO,
        sso: None,
        attestation: None,
    }
}

/// The first question of `device`, with this proof. It names no credential and gets `gives`.
pub fn proof_cmd(
    fx: &Fixture,
    device: DeviceId,
    proof: ProofOnConnection,
    gives: u8,
) -> RefreshCmd {
    let subject = RefreshSubject::Device {
        device,
        proof,
        last: None,
        attempt: 1,
    };
    cmd_of(fx, subject, gives)
}

/// Question number `attempt` of the fixture's device with the credential `last`, signed with `key` on the
/// connection of this byte. It gets `gives`.
pub fn question(
    fx: &Fixture,
    key: &DocumentKey,
    (last, attempt): (Option<u8>, u32),
    connection: u8,
    gives: u8,
) -> RefreshCmd {
    let last = last.map(nonce);
    let from = AsksFrom::Device {
        device: fx.device,
        last,
        attempt,
    };
    let subject = RefreshSubject::Device {
        device: fx.device,
        proof: key_proof(&from, &fx.account, connection, key),
        last,
        attempt,
    };
    cmd_of(fx, subject, gives)
}

/// A question of the fixture's device on a connection of its own. It has the next number, as a device counts
/// that has not lost its count.
pub fn device_cmd(fx: &Fixture, key: &DocumentKey, last: Option<u8>, gives: u8) -> RefreshCmd {
    let attempt = match device_row(fx, fx.device).last_given {
        Some(given) if given.named == last.map(nonce) => given.attempt + 1,
        Some(_) | None => 1,
    };
    question(fx, key, (last, attempt), gives, gives)
}

/// Asks like [`device_cmd`] at `unix`, commits the row, and returns what came of it.
pub fn ask(
    fx: &mut Fixture,
    key: &DocumentKey,
    last: Option<u8>,
    gives: u8,
    unix: u64,
) -> Applied<RefreshOutcome> {
    let cmd = device_cmd(fx, key, last, gives);
    let applied = run(&fx.reg, fx, unix, &cmd);
    commit(fx, &applied);
    applied
}

/// A question of somebody with the key of a way back into his account.
pub fn way_cmd(
    fx: &Fixture,
    member: MemberId,
    way: Way,
    key: &DocumentKey,
    gives: u8,
) -> RefreshCmd {
    let proof = key_proof(&AsksFrom::Recovery(member), &fx.account, gives, key);
    cmd_of(fx, RefreshSubject::Recovering { member, way, proof }, gives)
}

/// A refresh by an app principal's key.
pub fn app_cmd(fx: &Fixture, member: MemberId, proof: ProofOnConnection) -> RefreshCmd {
    cmd_of(fx, RefreshSubject::App { member, proof }, 3)
}

/// The memory of a server that has just started: it has no team in it yet.
pub fn memory() -> RecentTeams {
    RecentTeams::new(8)
}

/// The group does the work on the team log that is due: an order that has waited long enough counts.
pub fn settles(bed: &mut Bed, now: u64) {
    let applied = bed.due(now);
    bed.fx.commit(&applied).unwrap();
}

/// Applies a command at `unix` seconds (the entry's index is 7), failing the test on an `Err`.
pub fn run(
    reg: &impl RegistryRead,
    fx: &Fixture,
    unix: u64,
    cmd: &RefreshCmd,
) -> Applied<RefreshOutcome> {
    match apply_refresh(reg, &memory(), &fx.ctx(7, unix), cmd) {
        Ok(applied) => applied,
        Err(error) => panic!("the refresh failed: {error}"),
    }
}

/// The grant of an applied refresh; the test fails when it was refused.
pub fn grant_of(applied: &Applied<RefreshOutcome>) -> &Grant {
    match &applied.reply {
        RefreshOutcome::Granted(grant) => grant,
        RefreshOutcome::Refused(refusal) => panic!("refused: {refusal:?}"),
        RefreshOutcome::NotTheNewest { attempt } => panic!("the row is at question {attempt}"),
    }
}

/// The refusal of an applied refresh; the test fails when it was granted.
pub fn refusal_of(applied: &Applied<RefreshOutcome>) -> RefreshRefusal {
    match &applied.reply {
        RefreshOutcome::Refused(refusal) => *refusal,
        RefreshOutcome::Granted(grant) => panic!("granted: {grant:?}"),
        RefreshOutcome::NotTheNewest { attempt } => panic!("the row is at question {attempt}"),
    }
}

/// Whether an applied refresh changed nothing at all: no change, no event, no effect.
pub fn changes_nothing<R>(applied: &Applied<R>) -> bool {
    applied.changes.is_empty() && applied.events.is_empty() && applied.effects.is_empty()
}

/// The row of a device as the registry holds it.
pub fn device_row(fx: &Fixture, id: DeviceId) -> DeviceRow {
    match fx.reg.device(&id) {
        Ok(Some(row)) => row,
        other => panic!("no device {id:?}: {other:?}"),
    }
}

/// Rewrites the device's row with `edit`.
pub fn edit_device(fx: &mut Fixture, id: DeviceId, edit: impl FnOnce(&mut DeviceRow)) {
    let mut row = device_row(fx, id);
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

/// Puts these rows of the journal of deletions into the registry.
pub fn erase(fx: &mut Fixture, rows: &[EraseRow]) {
    let changes: Vec<Change> = rows.iter().cloned().map(Change::PutEraseRow).collect();
    fx.reg.seed(&changes);
}

/// The line that says since when an account is erased.
fn line_of(account: AccountId) -> EraseRow {
    EraseRow::Line(Erased {
        account,
        paper: EntitlementVersion(1),
        day: day(0),
    })
}

/// An account that is just being erased. One space of it has to stay for a while, because a court wants that.
pub fn being_erased(account: AccountId) -> [EraseRow; 3] {
    let stays = Kept::by_hold(SpaceId::from_bytes([0x77; 16]), stamp(TODAY));
    [
        line_of(account),
        EraseRow::Under(Erasing {
            account,
            stage: Stage::NextSpace { after: None },
        }),
        EraseRow::Kept(account, stays),
    ]
}

// ---- keys, proofs, apps ------------------------------------------------------------------------------

/// The signing key of a seed byte.
pub fn key_of(seed: u8) -> DocumentKey {
    signing_key(seed)
}

/// A personal account whose device signs with the key of this seed.
pub fn with_key(seed: u8) -> (Fixture, DocumentKey) {
    let mut fx = Fixture::personal();
    let key = key_of(seed);
    let device = fx.device;
    give_device_key(&mut fx, device, &key);
    (fx, key)
}

/// Writes the way `way` of the set `number` of a member, whose key is `key`. The row of an older set goes.
pub fn put_way(fx: &mut Fixture, member: MemberId, way: Way, number: Epoch, key: &DocumentKey) {
    let row = TeamRowOf {
        account: fx.account,
        fact: TeamFact::Way(WayRow {
            member,
            way,
            number,
            keys: WayKeys {
                sign: key.public().clone(),
                seal: filler_seal_key(0x5e),
            },
            log_seq: ChainSeq::MIN,
        }),
    };
    fx.reg.seed(&[Change::PutTeamRow(row)]);
}

/// Registers `key` as the device's `sig_pub`.
pub fn give_device_key(fx: &mut Fixture, device: DeviceId, key: &DocumentKey) {
    let keys = keys_with(key);
    edit_device(fx, device, |row| row.keys = keys);
}

/// The device's proof for its first question, on the connection of this byte.
pub fn device_proof(
    fx: &Fixture,
    device: DeviceId,
    key: &DocumentKey,
    connection: u8,
) -> ProofOnConnection {
    let from = AsksFrom::Device {
        device,
        last: None,
        attempt: 1,
    };
    key_proof(&from, &fx.account, connection, key)
}

/// The app principal's key proof on the connection of this byte.
pub fn app_proof(
    fx: &Fixture,
    member: MemberId,
    key: &DocumentKey,
    connection: u8,
) -> ProofOnConnection {
    key_proof(&AsksFrom::App(member), &fx.account, connection, key)
}

/// Adds an app principal of the primary account with `key`, expiring on `expires` (`None`: it has no end).
pub fn add_app(
    fx: &mut Fixture,
    key: &DocumentKey,
    expires: impl Into<Option<DayStart>>,
    state: MemberState,
    attestation: Option<&str>,
) -> MemberId {
    let account = fx.account;
    let member = fx.add_member(account, AccountRole::Member, state);
    let keys = keys_with(key);
    edit_member(fx, member, |row| {
        row.kind = MemberKind::App;
        row.keys = Some(keys);
        row.app = Some(AppFacts {
            apps: scopes(b"ci\n"),
            expires_at: expires.into(),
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

/// A second account of the same registry with its own owner and device, whose key is `key`.
pub fn second_account(fx: &mut Fixture, key: &DocumentKey) -> (AccountId, DeviceId) {
    let account = AccountId::from_bytes(fx.rng.bytes::<16>());
    let owner = MemberId::from_bytes(fx.rng.bytes::<16>());
    let device = DeviceId::from_bytes(fx.rng.bytes::<16>());
    let account_row = fx.account_row(account, azlin_regbase::AccountKind::Personal);
    let owner_row = fx.member_row(account, owner, AccountRole::Owner, MemberState::Active);
    let mut device_row = fx.device_row(account, owner, device, DeviceState::Active);
    device_row.keys = keys_with(key);
    fx.reg.seed(&[
        Change::PutAccount(account_row),
        Change::PutMember(owner_row),
        Change::PutDevice(device_row),
        Change::AddEntry(first_entry(account)),
    ]);
    (account, device)
}

// ---- entropy doubles ---------------------------------------------------------------------------------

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

/// Every path of `apply_refresh` as a scenario: grants and refusals of each kind, a lost answer, a copied
/// key, the ways back and the app principal.
pub fn scenarios() -> Vec<Scenario> {
    let mut out = Vec::new();
    // the question of the fixture's device, after `edit` has changed the rows
    let mut device = |name: &'static str, edit: fn(&mut Fixture)| {
        let (mut fx, key) = with_key(0x31);
        edit(&mut fx);
        let cmd = device_cmd(&fx, &key, None, 1);
        out.push(scenario(name, fx, cmd));
    };
    device("device_first", |_| {});
    device("device_pending", |fx| {
        let id = fx.device;
        edit_device(fx, id, |row| {
            row.state = DeviceState::Pending;
            row.hold_until = Some(stamp(SCENARIO_NOW + 3_600));
        });
    });
    device("device_revoked", |fx| {
        let id = fx.device;
        edit_device(fx, id, |row| row.state = DeviceState::Revoked);
    });
    device("member_removed", |fx| {
        let id = fx.owner;
        edit_member(fx, id, |row| row.state = MemberState::Removed);
    });
    device("ban_grace", |fx| {
        edit_account(fx, |row| row.ban_until = Some(day(4)))
    });
    device("ban_over", |fx| {
        let id = fx.owner;
        edit_member(fx, id, |row| row.role = AccountRole::Member);
        edit_account(fx, |row| row.ban_until = Some(day(2)))
    });
    device("locked", |fx| {
        let id = fx.owner;
        edit_member(fx, id, |row| row.role = AccountRole::Member);
        edit_account(fx, |row| row.state = AccountState::Locked)
    });
    // the owner may delete the account, or stop that
    device("locked_for_its_owner", |fx| {
        edit_account(fx, |row| row.state = AccountState::Locked)
    });
    device("erased", |fx| {
        let account = fx.account;
        erase(fx, &[line_of(account)]);
    });
    device("erased_with_a_space_that_stays", |fx| {
        let account = fx.account;
        erase(fx, &being_erased(account));
    });
    device("client_old", |fx| {
        let id = fx.owner;
        edit_member(fx, id, |row| row.role = AccountRole::Member);
        edit_account(fx, |row| row.min_client = Some(ClientVersion::new(2, 0, 0)))
    });
    device("sso_missing", |fx| {
        let id = fx.owner;
        edit_member(fx, id, |row| row.role = AccountRole::Member);
        edit_account(fx, |row| row.policy.core.sso_required = true);
    });

    // an account that requires single sign-on, with a fresh attestation
    let (mut fx, key) = with_key(0x31);
    edit_account(&mut fx, |row| {
        row.policy.core.sso_required = true;
        row.policy.core.sso_max_age = Some(Span::hours(8));
    });
    let mut cmd = device_cmd(&fx, &key, None, 1);
    cmd.sso = Some(crate::session::SsoFacts {
        provider: text("acme"),
        auth_time: stamp(SCENARIO_NOW - 3_600),
    });
    out.push(scenario("sso_ok", fx, cmd));

    // the answer to the question before came, was lost, and went to another computer
    for (name, last) in [
        ("device_current", Some(2)),
        ("device_lost_answer", Some(1)),
        ("device_twice", None),
    ] {
        let (mut fx, key) = with_key(0x31);
        ask(&mut fx, &key, None, 1, SCENARIO_NOW - 60);
        ask(&mut fx, &key, Some(1), 2, SCENARIO_NOW - 30);
        let cmd = device_cmd(&fx, &key, last, 3);
        out.push(scenario(name, fx, cmd));
    }

    // a slow server gets to the first question of the device after the second one was answered
    let (mut fx, key) = with_key(0x31);
    let late = device_cmd(&fx, &key, None, 1);
    ask(&mut fx, &key, None, 2, SCENARIO_NOW - 60);
    out.push(scenario("device_late", fx, late));

    // a signature with another key
    let (fx, _) = with_key(0x33);
    let cmd = device_cmd(&fx, &key_of(0x34), None, 1);
    out.push(scenario("device_bad_signature", fx, cmd));

    // somebody with the code from his paper, and with one that does not count
    for (name, shown) in [("way_ok", 0x37), ("way_bad_signature", 0x38)] {
        let mut fx = Fixture::personal();
        let owner = fx.owner;
        put_way(&mut fx, owner, Way::Code, Epoch::FIRST, &key_of(0x37));
        let cmd = way_cmd(&fx, owner, Way::Code, &key_of(shown), 4);
        out.push(scenario(name, fx, cmd));
    }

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
