//! The rows about a team in the store: their bytes, the order of their keys, the leader's dry run, the digest, and a disk that fails.

use azlin_erasure::{KeyHalf, SetOfWays};
use azlin_keys::{ChainSeq, Epoch, KeyId, UnixTime};
use azlin_regbase::{AccountId, DayStart, DeviceId, MemberId, UserGroupId, Way};
use azlin_teamlog::WayKeys;
use azlin_wire::values::{Envelope, SealedNote};
use azlin_wire::verbs::{WrapKind, WrapPlace};

use crate::canon::{from_slice, to_vec};
use crate::damaged::{Called, Word};
use crate::digest::registry_digest;
use crate::entries::EntriesLimit;
use crate::space_rows::Further;
use crate::store::{Overlay, RegistryStore};
use crate::team_rows::{
    each_team_row, team_rows_digest, GoneBy, GoneKey, NewestWays, TeamFact, TeamKey, TeamKeyOf,
    TeamRowKey, TeamRowOf, WayRow, WaysStand,
};
use crate::testkit::{filler_seal_key, filler_signer, FaultyRead, Fixture};
use crate::{Change, MemRegistry, RegistryRead, StoreError};

const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const MALLORY: AccountId = AccountId::from_bytes([2; 16]);

fn member(n: u8) -> TeamKeyOf {
    TeamKeyOf::Member(MemberId::from_bytes([n; 16]))
}

fn place(epoch: u32, kind: WrapKind, recipient: u8) -> WrapPlace {
    WrapPlace {
        epoch: Epoch::new(epoch).unwrap(),
        kind,
        recipient: KeyId::from_bytes([recipient; 32]),
    }
}

fn row(fact: TeamFact) -> TeamRowOf {
    TeamRowOf {
        account: ANNA,
        fact,
    }
}

fn key_row(of: TeamKeyOf, place: WrapPlace) -> TeamRowOf {
    row(TeamFact::Key(TeamKey {
        of,
        place,
        envelope: Envelope::new(vec![0xe5; 200]).unwrap(),
        called: Called::Never,
    }))
}

fn note_row(device: u8) -> TeamRowOf {
    let note = SealedNote::new(vec![0x5a; 300]).unwrap();
    row(TeamFact::Note(DeviceId::from_bytes([device; 16]), note))
}

fn way_row(of: u8, way: Way) -> TeamRowOf {
    row(TeamFact::Way(WayRow {
        member: MemberId::from_bytes([of; 16]),
        way,
        number: Epoch::new(3).unwrap(),
        keys: WayKeys {
            sign: filler_signer(of),
            seal: filler_seal_key(of),
        },
        log_seq: ChainSeq::new(300),
    }))
}

fn newest_row(of: u8, stand: WaysStand) -> TeamRowOf {
    row(TeamFact::Newest(NewestWays {
        member: MemberId::from_bytes([of; 16]),
        set: SetOfWays::from_number(3).unwrap(),
        day: DayStart::of(UnixTime::from_secs(86_400)),
        stand,
    }))
}

fn gone_row(key: u8, entry: Option<u64>, by: GoneBy) -> TeamRowOf {
    row(TeamFact::Gone(GoneKey {
        key: KeyHalf::from_bytes([key; 16]),
        entry,
        day: DayStart::of(UnixTime::from_secs(86_400)),
        by,
    }))
}

/// Rows of each kind, and numbers on both sides of 256: written with the smallest byte first, they would sort in another order.
fn rows() -> Vec<TeamRowOf> {
    let group = TeamKeyOf::Group(UserGroupId::from_bytes([1; 16]));
    let names = TeamKeyOf::Names;
    vec![
        key_row(member(1), place(1, WrapKind::MemberKey, 9)),
        key_row(member(1), place(1, WrapKind::Recovery, 2)),
        key_row(member(1), place(1, WrapKind::Escrow, 2)),
        key_row(member(1), place(2, WrapKind::MemberKey, 1)),
        key_row(member(1), place(256, WrapKind::MemberKey, 1)),
        key_row(member(1), place(1, WrapKind::Older, 5)),
        key_row(member(2), place(1, WrapKind::MemberKey, 1)),
        key_row(group, place(1, WrapKind::GroupKey, 1)),
        key_row(names, place(1, WrapKind::Names, 1)),
        note_row(1),
        note_row(2),
        way_row(1, Way::Code),
        way_row(1, Way::Contacts),
        way_row(2, Way::Code),
        newest_row(1, WaysStand::Open),
        newest_row(2, WaysStand::Closed),
        gone_row(1, Some(7), GoneBy::TheLog),
        gone_row(2, None, GoneBy::TheList),
    ]
}

/// The first key of each member from `from` to before `to`, each for one device.
fn many_keys(from: u8, to: u8) -> Vec<TeamRowOf> {
    let place = |n| place(1, WrapKind::MemberKey, n);
    (from..to).map(|n| key_row(member(n), place(n))).collect()
}

fn changes(rows: &[TeamRowOf]) -> Vec<Change> {
    rows.iter().cloned().map(Change::PutTeamRow).collect()
}

fn read(r: &impl RegistryRead, account: AccountId) -> Vec<TeamRowOf> {
    let mut seen = Vec::new();
    each_team_row(r, &account, TeamRowKey::FIRST, |row| {
        seen.push(row);
        Ok::<Further, StoreError>(Further::Yes)
    })
    .unwrap();
    seen
}

/// The same wrap, and its receiver says that it does not open.
fn called_damaged(row: &TeamRowOf) -> TeamRowOf {
    let mut row = row.clone();
    let TeamFact::Key(key) = &mut row.fact else {
        panic!("only a wrap can be damaged");
    };
    let word = key
        .called
        .damaged(DeviceId::from_bytes([7; 16]), UnixTime::from_secs(86_400));
    let Word::Noted(called) = word else {
        panic!("the first time today: {word:?}");
    };
    key.called = called;
    row
}

#[test]
fn a_row_and_its_key_come_back_from_their_bytes() {
    let good = key_row(member(1), place(1, WrapKind::MemberKey, 9));
    let damaged = called_damaged(&good);
    assert_ne!(to_vec(&good), to_vec(&damaged));
    assert_eq!(good.key(), damaged.key(), "it stays in its place");
    for row in rows().into_iter().chain([damaged]) {
        assert_eq!(from_slice::<TeamRowOf>(&to_vec(&row)), Ok(row.clone()));
        let key = row.key();
        assert_eq!(from_slice::<TeamRowKey>(&to_vec(&key)), Ok(key));
    }
}

/// The store keeps the bytes of a key. "All wraps of this key of Anna" is a range there only when the bytes sort like the keys, and nothing may
/// stand in front of the place from which a whole team is read.
#[test]
fn the_bytes_of_the_keys_sort_like_the_keys() {
    let mut keys: Vec<TeamRowKey> = rows().iter().map(TeamRowOf::key).collect();
    for key in &keys {
        assert!(*key >= TeamRowKey::FIRST, "{key:?}");
    }
    keys.push(TeamRowKey::FIRST);
    for one in &keys {
        for other in &keys {
            assert_eq!(
                to_vec(one).cmp(&to_vec(other)),
                one.cmp(other),
                "{one:?} and {other:?}"
            );
        }
    }
}

/// Anna's new laptop asks for its keys and reads from the first wrap of her newest key on. The older ones stand in front of that place, and those
/// of the next person behind it.
#[test]
fn the_wraps_of_one_key_stand_beside_each_other() {
    let mut reg = MemRegistry::new();
    reg.commit(&changes(&rows())).unwrap();
    let mut seen = Vec::new();
    let from = TeamRowKey::first_wrap(member(1), Epoch::new(2).unwrap());
    each_team_row(&reg, &ANNA, from, |row| {
        let TeamRowKey::Key { of, place } = row.key() else {
            return Ok(Further::Enough);
        };
        if of != member(1) {
            return Ok(Further::Enough);
        }
        seen.push(place.epoch.get());
        Ok::<Further, StoreError>(Further::Yes)
    })
    .unwrap();
    assert_eq!(seen, [2, 256]);
}

/// The leader reads through an overlay before the commit. It has to see what the registry says afterwards, also over the end of a page.
#[test]
fn the_dry_run_reads_the_rows_of_after_the_commit() {
    let mut reg = MemRegistry::new();
    reg.commit(&changes(&many_keys(0, 200))).unwrap();
    let of_mallory = TeamRowOf {
        account: MALLORY,
        ..note_row(7)
    };
    reg.commit(&changes(&[of_mallory])).unwrap();

    // every third key goes, some stand anew, and a note comes
    let mut next: Vec<Change> = many_keys(0, 200)
        .iter()
        .step_by(3)
        .map(|row| Change::DropTeamRow {
            account: ANNA,
            key: row.key(),
        })
        .collect();
    next.extend(changes(&many_keys(190, 240)));
    next.extend(changes(&[note_row(1)]));

    let mut after = reg.clone();
    after.commit(&next).unwrap();
    let mut overlay = Overlay::new(&reg);
    overlay.push(&next);

    assert_eq!(read(&overlay, ANNA), read(&after, ANNA));
    assert_eq!(read(&overlay, MALLORY), read(&after, MALLORY));
    let gone = many_keys(3, 4)[0].key();
    assert_eq!(overlay.team_row(&ANNA, &gone), Ok(None));
    for length in [1, 2, 31] {
        let limit = EntriesLimit::new(length).unwrap();
        assert_eq!(
            overlay.team_rows_page(&ANNA, &gone, limit),
            after.team_rows_page(&ANNA, &gone, limit)
        );
    }
}

/// Two servers compare their digests. One that lost the wrap of a key has another one, and an account without such rows has the one it always had.
#[test]
fn a_lost_row_changes_the_digest_and_no_row_leaves_it_alone() {
    let mut fixture = Fixture::personal();
    let account = fixture.account;
    assert_eq!(team_rows_digest(&fixture.reg, &account), Ok(None));
    let mut seen = vec![registry_digest(&fixture.reg).unwrap()];
    for row in rows() {
        let row = TeamRowOf { account, ..row };
        fixture.reg.commit(&changes(&[row])).unwrap();
        let digest = registry_digest(&fixture.reg).unwrap();
        assert!(!seen.contains(&digest));
        seen.push(digest);
    }
    let whole = team_rows_digest(&fixture.reg, &account).unwrap();
    let key = rows()[0].key();
    let goes = Change::DropTeamRow { account, key };
    fixture.reg.commit(&[goes]).unwrap();
    let lost = team_rows_digest(&fixture.reg, &account).unwrap();
    assert_ne!(lost, whole);
}

/// "Who has this key" is never answered with a part of the rows: a device would wrap it a second time, or worse, believe that nobody is missing.
#[test]
fn a_disk_that_fails_is_no_smaller_team() {
    let mut reg = MemRegistry::new();
    reg.commit(&changes(&many_keys(0, 200))).unwrap();
    let whole = FaultyRead::new(&reg, 0);
    assert_eq!(read(&whole, ANNA).len(), 200);
    assert!(whole.calls() > 1);
    for nth in 1..=whole.calls() {
        let broken = FaultyRead::new(&reg, nth);
        let answer = each_team_row(&broken, &ANNA, TeamRowKey::FIRST, |_| {
            Ok::<Further, StoreError>(Further::Yes)
        });
        assert_eq!(answer, Err(StoreError::Unavailable), "read {nth}");
    }
}
