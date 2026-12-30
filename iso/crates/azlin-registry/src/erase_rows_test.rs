//! The rows of the journal and of the deletions that are under way, in the store.

use azlin_regbase::AccountRole;

use super::*;
use crate::canon::{from_slice, to_vec};
use crate::rows::MemberState;
use crate::store::{MemRegistry, Overlay, RegistryStore};
use crate::testkit::{FaultyRead, Fixture, SeededRng};

const fn account(number: u8) -> AccountId {
    AccountId::from_bytes([number; 16])
}

const fn space(number: u8) -> SpaceId {
    SpaceId::from_bytes([number; 16])
}

fn at(day: u64) -> LeaderTime {
    LeaderTime::from_secs(1_800_057_600 + day * 86_400)
}

fn line(number: u8, paper: u64, day: u64) -> Erased {
    Erased {
        account: account(number),
        paper: EntitlementVersion(paper),
        day: DayStart::of(at(day)),
    }
}

fn under(number: u8, stage: Stage) -> EraseRow {
    EraseRow::Under(Erasing {
        account: account(number),
        stage,
    })
}

fn stages() -> Vec<Stage> {
    let mark = Mark::new(vec![7; MARK_MOST]).unwrap();
    vec![
        Stage::Once(OncePart::NamesKeys),
        Stage::Once(OncePart::Links),
        Stage::NextSpace { after: None },
        Stage::NextSpace {
            after: Some(space(2)),
        },
        Stage::Looks {
            space: space(2),
            from: None,
            locked: None,
        },
        Stage::Looks {
            space: space(2),
            from: Some(mark),
            locked: Some(at(9)),
        },
        Stage::Goes {
            space: space(2),
            part: SpacePart::Keys,
        },
        Stage::Goes {
            space: space(2),
            part: SpacePart::Files,
        },
        Stage::Goes {
            space: space(2),
            part: SpacePart::Log,
        },
        Stage::Goes {
            space: space(2),
            part: SpacePart::Rows,
        },
        Stage::Waits { until: at(3) },
        Stage::Last(LastPart::TeamKeys),
        Stage::Last(LastPart::Groups),
        Stage::Last(LastPart::Devices),
        Stage::Last(LastPart::Members),
        Stage::Last(LastPart::AccountLog),
        Stage::Last(LastPart::Account),
    ]
}

/// One row for each case.
fn rows() -> Vec<EraseRow> {
    let mut rows = vec![
        EraseRow::Line(line(1, 0, 0)),
        EraseRow::Line(line(2, u64::MAX, 20)),
        EraseRow::Kept(account(1), Kept::by_hold(space(4), at(1))),
        EraseRow::Kept(account(1), Kept::by_lock(space(5), at(90))),
    ];
    rows.extend(
        (1..)
            .zip(stages())
            .map(|(number, stage)| under(number, stage)),
    );
    rows
}

fn puts(rows: &[EraseRow]) -> Vec<Change> {
    rows.iter().cloned().map(Change::PutEraseRow).collect()
}

fn registry(rows: &[EraseRow]) -> MemRegistry {
    let mut registry = MemRegistry::new();
    registry.commit(&puts(rows)).unwrap();
    registry
}

fn all(read: &impl RegistryRead, page: usize) -> Vec<EraseRow> {
    let limit = PageLimit::new(page).unwrap();
    let mut rows: Vec<EraseRow> = Vec::new();
    loop {
        let last = rows.last().map(EraseRow::key);
        let from = last.as_ref().map_or(Bound::Unbounded, Bound::Excluded);
        let page = read.erase_rows_page(from, limit).unwrap();
        if page.is_empty() {
            return rows;
        }
        rows.extend(page);
    }
}

#[test]
fn every_row_comes_back_from_its_bytes() {
    for row in rows() {
        let bytes = to_vec(&row);
        assert_eq!(from_slice::<EraseRow>(&bytes).as_ref(), Ok(&row));
        assert!(bytes.starts_with(&to_vec(&row.key())), "{row:?}");
        for end in 0..bytes.len() {
            assert!(from_slice::<EraseRow>(&bytes[..end]).is_err(), "{row:?}");
        }
        let longer = [bytes.as_slice(), &[0]].concat();
        assert!(from_slice::<EraseRow>(&longer).is_err(), "{row:?}");
    }
}

/// SQLite sorts the bytes, and the registry in memory sorts the values.
#[test]
fn the_bytes_of_a_key_sort_like_the_key() {
    let mut keys: Vec<EraseRowKey> = rows().iter().map(EraseRow::key).collect();
    keys.extend([
        EraseRowKey::FIRST,
        EraseRowKey::FIRST_UNDER,
        EraseRowKey::first_kept(account(1)),
        EraseRowKey::first_kept(account(2)),
    ]);
    for one in &keys {
        assert_eq!(from_slice::<EraseRowKey>(&to_vec(one)).as_ref(), Ok(one));
        for other in &keys {
            let by_bytes = to_vec(one).cmp(&to_vec(other));
            assert_eq!(by_bytes, one.cmp(other), "{one:?} and {other:?}");
        }
    }
}

#[test]
fn a_store_gives_back_what_it_got() {
    let mut sorted = rows();
    sorted.sort_by_key(EraseRow::key);
    let mut registry = registry(&rows());
    for page in [1, 3, 1_000] {
        assert_eq!(all(&registry, page), sorted);
    }
    for row in &sorted {
        assert_eq!(registry.erase_row(&row.key()), Ok(Some(row.clone())));
    }
    let drops = [
        Change::DropEraseRow {
            account: account(3),
            which: EraseDrop::Under,
        },
        Change::DropEraseRow {
            account: account(1),
            which: EraseDrop::Kept(space(4)),
        },
    ];
    registry.commit(&drops).unwrap();
    assert_eq!(all(&registry, 7).len(), sorted.len() - 2);
    assert_eq!(erasing(&registry, account(3)), Ok(None));
    assert_eq!(kept(&registry, account(1), space(4)), Ok(None));
    assert!(kept(&registry, account(1), space(5)).unwrap().is_some());
}

/// What an account may do hangs on these answers, so a store that is silent is no "never erased".
#[test]
fn a_failed_read_is_no_answer() {
    let registry = registry(&rows());
    for fail_at in 1..=3 {
        let broken = FaultyRead::new(&registry, fail_at);
        assert_eq!(
            standing_of(&broken, account(1)),
            Err(StoreError::Unavailable)
        );
        assert_eq!(
            open_to(&FaultyRead::new(&registry, fail_at), account(1)),
            Err(StoreError::Unavailable)
        );
    }
    let broken = FaultyRead::new(&registry, 1);
    assert_eq!(journal(&broken), Err(StoreError::Unavailable));
}

#[test]
fn what_an_account_is_says_the_journal_first() {
    let mut fixture = Fixture::personal();
    let anna = fixture.account;
    let line = Erased {
        account: anna,
        ..line(1, 3, 0)
    };
    let erasing = Erasing {
        account: anna,
        stage: Stage::NextSpace { after: None },
    };
    let is = |reg: &MemRegistry| (standing_of(reg, anna), open_to(reg, anna));
    let both = |standing, open| (Ok(standing), Ok(open));
    assert_eq!(is(&fixture.reg), both(Standing::NotErased, OpenTo::All));
    let mut commit = |change| fixture.reg.commit(&[change]).map(|()| is(&fixture.reg));

    let set_back = commit(Change::PutEraseRow(EraseRow::Line(line)));
    assert_eq!(set_back, Ok(both(Standing::SetAside, OpenTo::Nobody)));
    let under_way = commit(Change::PutEraseRow(EraseRow::Under(erasing)));
    assert_eq!(under_way, Ok(both(Standing::Erasing, OpenTo::Nobody)));
    let stays = commit(Change::PutEraseRow(EraseRow::Kept(
        anna,
        Kept::by_hold(space(7), at(1)),
    )));
    assert_eq!(stays, Ok(both(Standing::Erasing, OpenTo::KeptSpaces)));
    let gone = commit(Change::TakeOut(TakeOut::new(anna, Taken::Account)));
    assert_eq!(gone, Ok(both(Standing::Erasing, OpenTo::KeptSpaces)));

    // Of another account, whose number comes behind this one, a space stays.
    let other = AccountId::from_bytes([0xff; 16]);
    fixture
        .reg
        .commit(&[
            Change::DropEraseRow {
                account: anna,
                which: EraseDrop::Kept(space(7)),
            },
            Change::DropEraseRow {
                account: anna,
                which: EraseDrop::Under,
            },
            Change::PutEraseRow(EraseRow::Kept(other, Kept::by_hold(space(7), at(1)))),
        ])
        .unwrap();
    assert_eq!(is(&fixture.reg), both(Standing::Gone, OpenTo::Nobody));
}

/// The operator closes an account, and opens it again. RED when a deletion that is under way becomes a way back in, or when the account of
/// somebody else closes with it.
#[test]
fn a_closed_account_is_open_to_a_way_back_only() {
    let mut fixture = Fixture::personal();
    let anna = fixture.account;
    let mut row = fixture.reg.account(&anna).unwrap().unwrap();
    let mut turn = |reg: &mut MemRegistry, door| {
        row.door = door;
        reg.commit(&[Change::PutAccount(row.clone())]).unwrap();
        open_to(reg, anna)
    };
    let reg = &mut fixture.reg;
    assert_eq!(turn(reg, AccountDoor::Closed), Ok(OpenTo::WaysBack));
    let bob = AccountId::from_bytes([0xff; 16]);
    assert_eq!(open_to(reg, bob), Ok(OpenTo::All));
    assert_eq!(turn(reg, AccountDoor::Open), Ok(OpenTo::All));

    let line = Erased {
        account: anna,
        ..line(1, 3, 0)
    };
    let erasing = Erasing {
        account: anna,
        stage: Stage::NextSpace { after: None },
    };
    for row in [
        EraseRow::Line(line),
        EraseRow::Under(erasing),
        EraseRow::Kept(anna, Kept::by_hold(space(7), at(1))),
    ] {
        reg.commit(&[Change::PutEraseRow(row)]).unwrap();
    }
    assert_eq!(turn(reg, AccountDoor::Open), Ok(OpenTo::KeptSpaces));
    assert_eq!(turn(reg, AccountDoor::Closed), Ok(OpenTo::Nobody));
}

#[test]
fn a_deletion_without_its_line_is_damage() {
    let registry = registry(&[under(1, Stage::NextSpace { after: None })]);
    assert!(matches!(
        standing_of(&registry, account(1)),
        Err(StoreError::Corrupt(_))
    ));
}

/// The servers are set back to a copy from Monday, and the file beside the database is from Tuesday.
#[test]
fn the_lines_of_a_file_come_into_an_older_copy() {
    let mut copy = registry(&[EraseRow::Line(line(2, 5, 3)), EraseRow::Line(line(3, 1, 1))]);
    let mut file = Journal::default();
    for line in [line(1, 9, 8), line(2, 4, 2), line(3, 1, 1)] {
        file.add_line(line);
    }
    let changes = carry_lines(&copy, &file).unwrap();
    // The third one is there already.
    assert_eq!(changes.len(), 2);
    copy.commit(&changes).unwrap();
    let after = journal(&copy).unwrap();
    let lines: Vec<Erased> = after.lines().copied().collect();
    assert_eq!(lines, [line(1, 9, 8), line(2, 5, 2), line(3, 1, 1)]);
    assert_eq!(carry_lines(&copy, &file), Ok(Vec::new()));
    assert_eq!(carry_lines(&copy, &after), Ok(Vec::new()));
}

/// Rows of an account go only while its deletion is under way. Otherwise a fault in another order of the registry could take somebody's
/// devices away.
#[test]
fn rows_go_only_during_a_deletion() {
    let mut fixture = Fixture::personal();
    let (anna, device) = (fixture.account, fixture.device);
    let begins = Change::PutEraseRow(EraseRow::Under(Erasing {
        account: anna,
        stage: Stage::Last(LastPart::FIRST),
    }));
    let ends = Change::DropEraseRow {
        account: anna,
        which: EraseDrop::Under,
    };
    let goes = Change::TakeOut(TakeOut::new(anna, Taken::Device(device)));
    let of_another = Change::TakeOut(TakeOut::new(account(9), Taken::Account));
    for refused in [
        vec![goes.clone()],
        vec![goes.clone(), begins.clone()],
        vec![begins.clone(), ends.clone(), goes.clone()],
        vec![begins.clone(), goes.clone(), of_another],
    ] {
        assert_eq!(fixture.reg.commit(&refused), Err(NOT_BEING_ERASED));
        assert!(fixture.reg.device(&device).unwrap().is_some());
        assert_eq!(erasing(&fixture.reg, anna), Ok(None));
    }
    fixture.reg.commit(&[begins]).unwrap();
    fixture.reg.commit(&[goes, ends]).unwrap();
    assert_eq!(fixture.reg.device(&device), Ok(None));
}

/// The leader reads through an overlay before the commit. It has to see what the registry says afterwards.
#[test]
fn the_dry_run_reads_the_rows_of_after_the_commit() {
    let mut rng = SeededRng::new(41);
    for round in 0..60 {
        let mut some = |count: u64| -> Vec<Change> {
            let one = |rng: &mut SeededRng| {
                let of = account(1 + u8::try_from(rng.below(5)).unwrap());
                let on = space(1 + u8::try_from(rng.below(3)).unwrap());
                match rng.below(5) {
                    0 => Change::PutEraseRow(EraseRow::Line(Erased {
                        account: of,
                        ..line(1, rng.below(9), rng.below(9))
                    })),
                    1 => Change::PutEraseRow(EraseRow::Under(Erasing {
                        account: of,
                        stage: Stage::NextSpace { after: Some(on) },
                    })),
                    2 => Change::PutEraseRow(EraseRow::Kept(of, Kept::by_hold(on, at(1)))),
                    3 => Change::DropEraseRow {
                        account: of,
                        which: EraseDrop::Under,
                    },
                    _ => Change::DropEraseRow {
                        account: of,
                        which: EraseDrop::Kept(on),
                    },
                }
            };
            (0..count).map(|_| one(&mut rng)).collect()
        };
        let mut base = MemRegistry::new();
        base.commit(&some(12)).unwrap();
        let changes = some(12);
        let mut after = base.clone();
        after.commit(&changes).unwrap();
        let mut dry = Overlay::new(&base);
        dry.push(&changes);
        for page in [1, 2, 5, 1_000] {
            assert_eq!(all(&dry, page), all(&after, page), "round {round}");
        }
        assert_eq!(erase_rows_digest(&dry), erase_rows_digest(&after));
    }
}

/// Without such a row a registry keeps the digest that it had before there was this table.
#[test]
fn the_digest_has_these_rows_only_when_there_is_one() {
    let mut fixture = Fixture::personal();
    let digest = |reg: &MemRegistry| crate::digest::registry_digest(reg).unwrap();
    let before = digest(&fixture.reg);
    assert_eq!(erase_rows_digest(&fixture.reg), Ok(None));
    let mut seen = vec![before];
    for row in rows() {
        fixture.reg.commit(&puts(&[row])).unwrap();
        let now = digest(&fixture.reg);
        assert!(!seen.contains(&now));
        seen.push(now);
    }
}

/// Anna's account is erased. On one server a person of it stayed in the table: its registry must not look like that of the others.
#[test]
fn a_person_who_stayed_behind_an_erased_account_changes_the_digest() {
    let anna = account(1);
    let erased = EraseRow::Line(line(1, 3, 1));
    let mut registry = registry(&[erased]);
    let clean = crate::digest::registry_digest(&registry).unwrap();
    let person = Fixture::new().member_row(
        anna,
        MemberId::from_bytes([9; 16]),
        AccountRole::Member,
        MemberState::Active,
    );
    registry.commit(&[Change::PutMember(person)]).unwrap();
    assert_eq!(registry.account(&anna), Ok(None));
    assert_ne!(crate::digest::registry_digest(&registry), Ok(clean));
}

#[test]
fn the_columns_are_those_of_one_table() {
    for column in ERASE_ROW_COLUMNS {
        assert_eq!(column.table, "reg_erase_row");
    }
    let names: Vec<&str> = ERASE_ROW_COLUMNS.iter().map(|column| column.name).collect();
    assert_eq!(names, ["key", "row"]);
}

#[test]
fn an_owner_comes_back_from_its_bytes() {
    let anna = AccountId::from_bytes([1; 16]);
    for owner in [Owner::Account(anna), Owner::Nobody] {
        assert_eq!(from_slice::<Owner>(&to_vec(&owner)), Ok(owner));
    }
    assert!(Owner::Account(anna).is(&anna));
    assert!(!Owner::Nobody.is(&anna));
}
