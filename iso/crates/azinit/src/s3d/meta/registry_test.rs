//! The registry in SQLite answers like the registry in memory that all rules are tested with. If the two differ in one
//! question, a rule that is right in its tests is wrong on a server.

use azlin_regbase::{CredentialNonce, KeyEpoch, SignedBytes, SmallText, TokenHash, VoterId};
use azlin_registry::rows::{KeyKind, KeyState, LogAction, LogActor};
use azlin_registry::testkit::{golden_changes, Fixture, SeededRng};
use azlin_registry::{
    registry_digest, AccountState, GroupKind, GroupRole, GroupState, MemRegistry, MemberState,
    PolicyRest, RevokeReason,
};

use super::*;

fn database() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn
}

/// The days that the rows of these tests carry.
fn day(n: u64) -> DayStart {
    DayStart::of(at(n * 86_400))
}

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(1_800_000_000 + seconds)
}

/// The ids that the rows are made of. There are few of each, so the same row is written many times and the rows of
/// one account lie between the rows of another.
struct Ids {
    accounts: Vec<AccountId>,
    members: Vec<MemberId>,
    devices: Vec<DeviceId>,
    families: Vec<FamilyId>,
    groups: Vec<UserGroupId>,
}

/// Ids that sort badly: the lowest and the highest that exist are among them.
fn raw(n: u8) -> Vec<[u8; 16]> {
    let mut ids = vec![[0; 16], [0xff; 16]];
    for byte in 0..n {
        let mut id = [byte; 16];
        id[15] = byte.wrapping_mul(91);
        ids.push(id);
    }
    ids
}

impl Ids {
    fn new() -> Ids {
        Ids {
            accounts: raw(1).into_iter().map(AccountId::from_bytes).collect(),
            members: raw(3).into_iter().map(MemberId::from_bytes).collect(),
            devices: raw(6).into_iter().map(DeviceId::from_bytes).collect(),
            families: raw(6).into_iter().map(FamilyId::from_bytes).collect(),
            groups: raw(3).into_iter().map(UserGroupId::from_bytes).collect(),
        }
    }

    /// The hashes of the secrets of the invitations.
    fn secret_hashes(&self) -> Vec<Hash48> {
        [[0; 48], [7; 48], [0xff; 48]]
            .map(Hash48::from_bytes)
            .into()
    }

    /// The subjects of the revocations: one of each kind for some of the ids.
    fn subjects(&self) -> Vec<RevocationSubject> {
        let mut subjects = Vec::new();
        for (family, device) in self.families.iter().zip(&self.devices) {
            subjects.push(RevocationSubject::Family(*family));
            subjects.push(RevocationSubject::Device(*device));
        }
        for account in &self.accounts {
            for member in &self.members {
                subjects.push(RevocationSubject::Member(*account, *member));
            }
        }
        for id in raw(2) {
            let nonce = CredentialNonce::from_bytes(id);
            subjects.push(RevocationSubject::CredentialNonce(nonce));
        }
        for (group, epoch) in [(0, 1), (0, 256), (1, 0), (256, 7), (u16::MAX, u32::MAX)] {
            let (group, epoch) = (MetaGroupId::new(group), KeyEpoch::new(epoch));
            subjects.push(RevocationSubject::KeyEpoch(group, epoch));
        }
        subjects
    }
}

fn pick<T: Copy>(rng: &mut SeededRng, from: &[T]) -> T {
    from[rng.below(from.len() as u64) as usize]
}

/// One change out of the rows that the ids allow, by the dice.
fn some_change(rng: &mut SeededRng, ids: &Ids, base: &Fixture, key: &KeyEpochRow) -> Change {
    let account = pick(rng, &ids.accounts);
    let member = pick(rng, &ids.members);
    let device = pick(rng, &ids.devices);
    let family = pick(rng, &ids.families);
    let group = pick(rng, &ids.groups);
    let someday = day(rng.below(4));
    let maybe = |yes: u64, day: DayStart| (yes == 0).then_some(day);
    match rng.below(19) {
        0 => {
            let mut row = base.account_row(account, azlin_regbase::AccountKind::Business);
            row.step_due = maybe(rng.below(2), someday);
            Change::PutAccount(row)
        }
        1 => Change::PutMember(base.member_row(
            account,
            member,
            azlin_regbase::AccountRole::Member,
            pick(rng, MemberState::VARIANTS),
        )),
        2..=4 => {
            let state = pick(rng, DeviceState::VARIANTS);
            let mut row = base.device_row(account, member, device, state);
            row.last_seen = someday;
            row.hold_until = (rng.below(2) == 0).then(|| at(rng.below(4)));
            Change::PutDevice(row)
        }
        5 | 6 => Change::PutFamily(FamilyRow {
            last_used: someday,
            revoked_at: maybe(rng.below(3), someday),
            ..azlin_registry::family::first(
                account,
                member,
                device,
                family,
                TokenHash::from_bytes(rng.bytes()),
                day(0),
            )
        }),
        7 => Change::DeleteFamily(family),
        8 | 9 => Change::PutRevocation(RevocationRow {
            subject: pick(rng, &ids.subjects()),
            at: someday,
            reason: pick(rng, RevokeReason::VARIANTS),
            prune_after: maybe(rng.below(2), someday),
        }),
        10 => Change::DeleteRevocation(pick(rng, &ids.subjects())),
        11 => Change::AppendLog(LogLine {
            account,
            at: someday,
            action: pick(rng, LogAction::VARIANTS),
            by: Some(LogActor::Member(member)),
            detail: SmallText::empty(),
        }),
        12 => {
            let mut row = key.clone();
            row.group = MetaGroupId::new(pick(rng, &[0, 1, 256]));
            row.kind = pick(rng, KeyKind::VARIANTS);
            row.epoch = KeyEpoch::new(pick(rng, &[0, 1, 255, 256]));
            row.state = pick(rng, KeyState::VARIANTS);
            match rng.below(3) {
                0 => Change::DeleteKeyEpoch(KeyEpochKey::of(&row)),
                _ => Change::PutKeyEpoch(row),
            }
        }
        13 => Change::PutGroup(GroupRow {
            account,
            group,
            parent: None,
            kind: pick(rng, GroupKind::VARIANTS),
            state: pick(rng, GroupState::VARIANTS),
            ends_at: maybe(rng.below(2), someday),
            name_sealed: None,
            key_epoch: azlin_keys::Epoch::new(1).unwrap(),
            log_seq: rng.next_u64(),
        }),
        16 => Change::PutInvitation(InvitationRow {
            secret_hash: pick(rng, &ids.secret_hashes()),
            signed: SignedBytes::new(rng.bytes::<9>().to_vec()).unwrap(),
            used_by: (rng.below(2) == 0).then_some(account),
            over_from: someday,
        }),
        17 => Change::DeleteInvitation(pick(rng, &ids.secret_hashes())),
        14 | 15 => match rng.below(3) {
            0 => Change::DeleteGroupMember {
                account,
                group,
                member,
            },
            _ => Change::PutGroupMember(GroupMemberRow {
                account,
                group,
                member,
                role: pick(rng, GroupRole::VARIANTS),
                added_by: member,
                added_at: someday,
                expires_at: None,
                log_seq: rng.next_u64(),
            }),
        },
        _ => match rng.below(3) {
            0 => Change::DeleteGroupPolicy { account, group },
            _ => Change::PutGroupPolicy(GroupPolicyRow {
                account,
                group,
                patch: PolicyRest::new(rng.bytes::<9>().to_vec()).unwrap(),
                log_seq: rng.next_u64(),
            }),
        },
    }
}

/// All pages of a list, one after the other. `next` is where a page goes on.
fn paged<T, K>(
    limit: PageLimit,
    mut page: impl FnMut(Option<&K>, PageLimit) -> Result<Vec<T>, StoreError>,
    key: impl Fn(&T) -> K,
) -> Vec<T> {
    let mut all: Vec<T> = Vec::new();
    loop {
        let after = all.last().map(&key);
        let rows = page(after.as_ref(), limit).unwrap();
        assert!(rows.len() <= limit.get(), "a page has at most its limit");
        let full = rows.len() == limit.get();
        all.extend(rows);
        if !full {
            return all;
        }
    }
}

/// Asks both the same question, for every question of the trait and every id.
fn answers_are_the_same(sql: &SqlRegistry<'_>, mem: &MemRegistry, ids: &Ids) {
    macro_rules! same {
        ($ask:ident($($arg:expr),*)) => {
            assert_eq!(sql.$ask($($arg),*), mem.$ask($($arg),*), stringify!($ask))
        };
    }
    macro_rules! same_pages {
        ($ask:ident($($arg:expr),*), $key:expr) => {
            for limit in [1, 2, 3, 1_000] {
                let limit = PageLimit::new(limit).unwrap();
                let of_sql = paged(limit, |after, limit| sql.$ask($($arg,)* after, limit), $key);
                let of_mem = paged(limit, |after, limit| mem.$ask($($arg,)* after, limit), $key);
                assert_eq!(of_sql, of_mem, stringify!($ask));
            }
        };
    }
    for account in &ids.accounts {
        same!(account(account));
        same_pages!(members_page(account), |row| row.member);
        same_pages!(devices_page(account), |row| row.device);
        same_pages!(families_page(account), |row| row.family);
        same_pages!(groups_page(account), |row| row.group);
        same_pages!(group_policies_page(account), |row| row.group);
        same_pages!(group_members_page(account), GroupMemberKey::of);
        for limit in [1, 2, 1_000] {
            let limit = PageLimit::new(limit).unwrap();
            for after in [None, Some(0), Some(1), Some(u64::MAX)] {
                same!(log_page(account, after.map(LogSeq::new), limit));
            }
        }
        for member in &ids.members {
            same!(member(account, member));
            same!(devices_of_member(account, member));
            same!(groups_of_member(account, member));
            for group in &ids.groups {
                same!(group_member(account, group, member));
            }
        }
        for group in &ids.groups {
            same!(group(account, group));
            same!(group_policy(account, group));
        }
    }
    for device in &ids.devices {
        same!(device(device));
        same!(families_of_device(device));
    }
    for family in &ids.families {
        same!(family(family));
    }
    for subject in &ids.subjects() {
        same!(revocation(subject));
    }
    for secret_hash in &ids.secret_hashes() {
        same!(invitation(secret_hash));
    }
    for group in [0, 1, 2, 256] {
        same!(key_epochs(MetaGroupId::new(group)));
    }
    same!(anchors());
    same!(voters());
    same_pages!(accounts_page(), |row| row.account);
    same_pages!(revocations_page(), |row| row.subject);
    same_pages!(invitations_page(), |row| row.secret_hash);
    same_pages!(key_epochs_page(), KeyEpochKey::of);
    for limit in [1, 3, 1_000] {
        let limit = PageLimit::new(limit).unwrap();
        for n in 0..5 {
            same!(devices_hold_due(at(n), limit));
            same!(devices_unapproved_before(day(n), limit));
            same!(accounts_step_due(at(n * 86_400), limit));
            same!(families_idle_before(day(n), limit));
            same!(revocations_prunable(day(n), limit));
            same!(invitations_over(day(n), limit));
        }
    }
}

fn a_key_row() -> KeyEpochRow {
    let found = golden_changes()
        .into_iter()
        .find_map(|change| match change {
            Change::PutKeyEpoch(row) => Some(row),
            _ => None,
        });
    found.expect("the example registry has a key")
}

#[test]
fn every_question_gets_the_answer_of_the_registry_in_memory() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    let mut mem = MemRegistry::new();
    let ids = Ids::new();
    answers_are_the_same(&sql, &mem, &ids);

    let (base, key) = (Fixture::new(), a_key_row());
    let mut rng = SeededRng::new(0x7265_6769);
    for round in 0..60 {
        let many = 1 + rng.below(12) as usize;
        let changes: Vec<Change> = (0..many)
            .map(|_| some_change(&mut rng, &ids, &base, &key))
            .collect();
        sql.commit(&changes).unwrap();
        mem.commit(&changes).unwrap();
        assert_eq!(
            registry_digest(&sql),
            registry_digest(&mem),
            "round {round}"
        );
        if round % 6 == 5 {
            answers_are_the_same(&sql, &mem, &ids);
        }
    }
}

/// Every field of every table, with a value that is not the empty one.
#[test]
fn a_registry_with_every_kind_of_row_is_the_same_after_the_file_was_closed() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("meta.db");
    let changes = golden_changes();
    let mut mem = MemRegistry::new();
    mem.commit(&changes).unwrap();
    {
        let conn = Connection::open(&file).unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        SqlRegistry::new(&conn).commit(&changes).unwrap();
    }
    let conn = Connection::open(&file).unwrap();
    // meta.db runs it at every start
    conn.execute_batch(SCHEMA).unwrap();
    let sql = SqlRegistry::new(&conn);
    assert_eq!(registry_digest(&sql), registry_digest(&mem));
    assert!(!sql.anchors().unwrap().is_empty());
    assert_eq!(sql.voters().unwrap().len(), 3);
}

#[test]
fn an_account_keeps_its_newest_lines_and_no_number_comes_twice() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    let mut mem = MemRegistry::new();
    let account = AccountId::from_bytes([7; 16]);
    let line = |n: usize| {
        Change::AppendLog(LogLine {
            account,
            at: day(n as u64),
            action: LogAction::DeviceAdd,
            by: None,
            detail: SmallText::empty(),
        })
    };
    let lines: Vec<Change> = (0..LOG_LINES_KEPT + 5).map(line).collect();
    sql.commit(&lines).unwrap();
    mem.commit(&lines).unwrap();
    let kept = sql.log_page(&account, None, PageLimit::MAX).unwrap();
    assert_eq!(kept, mem.log_page(&account, None, PageLimit::MAX).unwrap());
    assert_eq!(kept.len(), LOG_LINES_KEPT);
    assert_eq!(kept.first().map(|line| line.seq), Some(LogSeq::new(5)));
    sql.commit(&[line(9)]).unwrap();
    let newest = sql.log_page(&account, None, PageLimit::MAX).unwrap();
    let last = LogSeq::new(LOG_LINES_KEPT as u64 + 5);
    assert_eq!(newest.last().map(|line| line.seq), Some(last));
}

/// Nobody gets half of a list and takes it for the whole one: a device that is missing in it would keep its access.
#[test]
fn a_member_with_too_many_devices_is_an_error_and_not_a_shorter_list() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    let base = Fixture::new();
    let (account, member) = (base.account, base.owner);
    let device = |n: usize| {
        let mut id = [0; 16];
        id[..8].copy_from_slice(&(n as u64).to_be_bytes());
        let id = DeviceId::from_bytes(id);
        Change::PutDevice(base.device_row(account, member, id, DeviceState::Revoked))
    };
    let devices: Vec<Change> = (0..MEMBER_DEVICES_MAX).map(device).collect();
    sql.commit(&devices).unwrap();
    let all = sql.devices_of_member(&account, &member).unwrap();
    assert_eq!(all.len(), MEMBER_DEVICES_MAX);
    sql.commit(&[device(MEMBER_DEVICES_MAX)]).unwrap();
    assert_eq!(
        sql.devices_of_member(&account, &member),
        Err(StoreError::TooLarge("devices of a member"))
    );
}

#[test]
fn a_commit_writes_all_changes_or_none() {
    let conn = database();
    let base = Fixture::new();
    let account = base.account_row(base.account, azlin_regbase::AccountKind::Personal);
    let mut sql = SqlRegistry::new(&conn);

    // refused before the first one is written
    let mut key = a_key_row();
    let sealed = key.sealed.first().cloned().expect("a sealed key");
    key.sealed = (0..=KEY_SEALED_MAX).map(|_| sealed.clone()).collect();
    let too_large = [
        Change::PutAccount(account.clone()),
        Change::PutKeyEpoch(key),
    ];
    let refused = sql.commit(&too_large);
    assert_eq!(refused, Err(StoreError::TooLarge("key epoch sealed blobs")));
    assert_eq!(MemRegistry::new().commit(&too_large), refused);
    assert_eq!(sql.account(&base.account), Ok(None));

    // and stopped by the database in the middle
    conn.execute_batch("drop table reg_member").unwrap();
    let member = base.member_row(
        base.account,
        base.owner,
        azlin_regbase::AccountRole::Owner,
        MemberState::Active,
    );
    let both = [
        Change::PutAccount(account.clone()),
        Change::PutMember(member),
    ];
    let error = sql.commit(&both).unwrap_err();
    assert_eq!(error, StoreError::Unavailable);
    // the node learns what it was: a full disk is another alarm than a missing table
    let why = sql.why(error);
    assert!(
        matches!(&why, MetaError::Sql(e) if e.to_string().contains("reg_member")),
        "{why}"
    );
    assert_eq!(sql.account(&base.account), Ok(None));

    // the connection is not left in the middle of something
    assert!(conn.is_autocommit());
    sql.commit(&both[..1]).unwrap();
    assert_eq!(sql.account(&base.account), Ok(Some(account)));
}

/// "I could not read it" is never "there is none": a device whose row does not read would else count as a new one.
#[test]
fn a_question_that_fails_is_an_error_and_not_an_empty_answer() {
    let conn = database();
    let limit = PageLimit::MAX;
    let base = Fixture::new();
    let sql = SqlRegistry::new(&conn);
    conn.execute_batch(
        "drop table reg_device; drop table reg_family; drop table reg_revocation; drop table reg_account;
         drop table reg_account_log; drop table reg_state",
    )
    .unwrap();
    let gone = StoreError::Unavailable;
    assert_eq!(sql.device(&base.device), Err(gone));
    assert_eq!(sql.devices_of_member(&base.account, &base.owner), Err(gone));
    assert_eq!(sql.devices_page(&base.account, None, limit), Err(gone));
    assert_eq!(sql.family(&base.family), Err(gone));
    assert_eq!(sql.families_of_device(&base.device), Err(gone));
    let subject = RevocationSubject::Device(base.device);
    assert_eq!(sql.revocation(&subject), Err(gone));
    assert_eq!(sql.revocations_prunable(day(1), limit), Err(gone));
    assert_eq!(sql.accounts_page(None, limit), Err(gone));
    assert_eq!(sql.log_page(&base.account, None, limit), Err(gone));
    assert_eq!(sql.anchors(), Err(gone));
    assert_eq!(sql.voters(), Err(gone));
}

/// The rows of a damaged database: bytes that are no row, the row of somebody else, and a row that lies in the list
/// of somebody else. Each of them would give one person the rights of another.
#[test]
fn a_damaged_row_is_an_error_and_never_the_row_of_somebody_else() {
    let base = Fixture::personal();
    let (account, member) = (base.account, base.owner);
    let mine = base.device_row(account, member, base.device, DeviceState::Active);
    let other_id = DeviceId::from_bytes([9; 16]);
    let other = base.device_row(account, member, other_id, DeviceState::Active);
    let damaged = Err(StoreError::Corrupt("reg_device"));
    let start = || {
        let conn = database();
        let rows = [
            Change::PutDevice(mine.clone()),
            Change::PutDevice(other.clone()),
        ];
        SqlRegistry::new(&conn).commit(&rows).unwrap();
        conn
    };

    let conn = start();
    conn.execute("update reg_device set row = substr(row, 2)", [])
        .unwrap();
    assert_eq!(SqlRegistry::new(&conn).device(&base.device), damaged);

    let conn = start();
    conn.execute(
        "update reg_device set row = ?1 where id = ?2",
        params![to_vec(&other), to_vec(&base.device)],
    )
    .unwrap();
    assert_eq!(SqlRegistry::new(&conn).device(&base.device), damaged);
    let list = SqlRegistry::new(&conn).devices_of_member(&account, &member);
    assert_eq!(list, Err(StoreError::Corrupt("reg_device")));

    let conn = start();
    let stranger = MemberId::from_bytes([3; 16]);
    conn.execute(
        "update reg_device set member = ?1",
        params![to_vec(&stranger)],
    )
    .unwrap();
    let list = SqlRegistry::new(&conn).devices_of_member(&account, &stranger);
    assert_eq!(list, Err(StoreError::Corrupt("reg_device")));
}

/// The leader asks the work lists every minute. With a million devices that has to stay a look into an index.
#[test]
fn the_work_lists_read_an_index_and_not_the_table() {
    let conn = database();
    for (sql, index) in [
        (
            "select id from reg_device where hold_due <= ?1 order by hold_due, id limit ?2",
            "reg_device_hold",
        ),
        (
            "select id from reg_device where unapproved < ?1 order by unapproved, id limit ?2",
            "reg_device_unapproved",
        ),
        (
            "select id from reg_account where step_due <= ?1 order by step_due, id limit ?2",
            "reg_account_due",
        ),
        (
            "select id from reg_family where idle_since < ?1 order by idle_since, id limit ?2",
            "reg_family_idle",
        ),
        (
            "select id from reg_revocation where prune_after <= ?1 order by prune_after, id limit ?2",
            "reg_revocation_prune",
        ),
        (
            "select id from reg_invitation where over_from <= ?1 order by over_from, id limit ?2",
            "reg_invitation_over",
        ),
    ] {
        let mut ask = conn.prepare(&format!("explain query plan {sql}")).unwrap();
        let steps: Vec<String> = ask
            .query_map(params![to_vec(&day(1)), 10], |r| r.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        let [step] = steps.as_slice() else {
            panic!("{sql} takes more than one step: {steps:?}");
        };
        assert!(
            step.starts_with("SEARCH") && step.contains(index),
            "{sql}: {step}"
        );
    }
}

/// The states of an account that the rules know: one that is written is read back as the same one.
#[test]
fn every_state_of_an_account_comes_back() {
    let conn = database();
    let mut sql = SqlRegistry::new(&conn);
    let base = Fixture::new();
    for state in AccountState::VARIANTS {
        let mut row = base.account_row(base.account, azlin_regbase::AccountKind::Team);
        row.state = *state;
        sql.commit(&[Change::PutAccount(row.clone())]).unwrap();
        assert_eq!(sql.account(&base.account), Ok(Some(row)));
    }
    let voters = VoterSet::new(vec![VoterId::new(3), VoterId::new(1)]).unwrap();
    sql.commit(&[Change::PutVoters(voters.clone())]).unwrap();
    assert_eq!(sql.voters(), Ok(voters));
}
