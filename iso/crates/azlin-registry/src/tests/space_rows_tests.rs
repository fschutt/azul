//! The rows about the spaces in the store: a space belongs to one account for good, the bytes of the keys sort like the keys, the leader's
//! dry run reads the same rows as the registry afterwards, and an account without spaces keeps its digest.

use azlin_chain::{ChainId, Head};
use azlin_keys::{ChainSeq, Epoch, KeyId, UnixTime};
use azlin_regbase::{AccountId, DeviceId, MemberId, Place, SignerId, SpaceId};
use azlin_seams::{ByteCount, GroupId, Hash32, Hash48, RestoreEpoch};
use azlin_space_log::{Author, EntryNumber, Home, LogPoint};
use azlin_spaces::{
    Actor, Authority, Deletes, Grant, GrantRole, GrantState, Grantee, HistoryDays, HistoryMode,
    Judged, LockDays, LockRule, Payer, Source, SpaceKind, SpaceRow, WaitEnd,
};
use azlin_wire::values::Envelope;
use azlin_wire::verbs::{KeyOf, WrapKind, WrapPlace, WrappedKey};

use crate::canon::{from_slice, to_vec};
use crate::damaged::{Called, Word};
use crate::digest::registry_digest;
use crate::entries::EntriesLimit;
use crate::space_rows::{
    each_space_row, space_rows_digest, Droppable, Further, KeyFor, KeyRow, Moved, SpaceFact,
    SpacePart, SpaceRowKey, SpaceRowOf, Took,
};
use crate::store::{Overlay, RegistryStore};
use crate::testkit::{FaultyRead, Fixture};
use crate::{Change, MemRegistry, Owner, RegistryRead, StoreError};

const ANNA: AccountId = AccountId::from_bytes([1; 16]);
const MALLORY: AccountId = AccountId::from_bytes([2; 16]);
const PHOTOS: SpaceId = SpaceId::from_bytes([5; 16]);
const TAXES: SpaceId = SpaceId::from_bytes([6; 16]);

fn member(n: u8) -> Grantee {
    Grantee::Member(MemberId::from_bytes([n; 16]))
}

fn at(day: u64) -> UnixTime {
    UnixTime::from_secs(1_800_000_000 + day * 86_400)
}

fn now_row(account: AccountId, space: SpaceId) -> SpaceRowOf {
    SpaceRowOf {
        account,
        fact: SpaceFact::Now(SpaceRow {
            space,
            account,
            kind: SpaceKind::Shared,
            key_epoch: Epoch::FIRST,
            history: HistoryMode::Full,
            chain_head: Head {
                chain: ChainId::space(space),
                seq: ChainSeq::new(3),
                hash: Hash48::from_bytes([7; 48]),
            },
            created_by: MemberId::from_bytes([1; 16]),
            archived_at: None,
            history_days: HistoryDays::new(90),
            new_objects: LockRule::Governance {
                days: LockDays::new(30).unwrap(),
            },
        }),
    }
}

fn grant_row(account: AccountId, space: SpaceId, to: Grantee) -> SpaceRowOf {
    let grant = Grant {
        grantee: to,
        role: GrantRole::Editor,
        cap_bytes: Some(ByteCount::new(5_000_000)),
        payer: Payer::Owner,
        deletes: Deletes::WithinTheLimits,
        source: Source::Chain(ChainSeq::new(2)),
        state: GrantState::Revoked,
        added_at: at(0),
        removed_at: Some(at(9)),
    };
    SpaceRowOf {
        account,
        fact: SpaceFact::Grant(space, grant),
    }
}

fn place(epoch: u32, kind: WrapKind, recipient: u8) -> WrapPlace {
    WrapPlace {
        epoch: Epoch::new(epoch).unwrap(),
        kind,
        recipient: KeyId::from_bytes([recipient; 32]),
    }
}

fn key_row(account: AccountId, space: SpaceId, to: KeyFor, place: WrapPlace) -> SpaceRowOf {
    let key = WrappedKey {
        kind: place.kind,
        epoch: place.epoch,
        recipient: place.recipient,
        of: KeyOf::Space { space },
        envelope: Envelope::new(vec![0xe5; 200]).unwrap(),
    };
    SpaceRowOf {
        account,
        fact: SpaceFact::Key(
            space,
            KeyRow {
                to,
                newest: Epoch::new(7).unwrap(),
                called: Called::Never,
                key,
            },
        ),
    }
}

/// The same key after a device has said that it does not open.
fn called_damaged(row: SpaceRowOf) -> SpaceRowOf {
    let by = DeviceId::from_bytes([2; 16]);
    let now = UnixTime::from_secs(1_800_000_000);
    let Word::Noted(called) = Called::Never.damaged(by, now) else {
        panic!("nobody has said it before");
    };
    let SpaceFact::Key(space, key) = row.fact else {
        panic!("not the row of a key");
    };
    SpaceRowOf {
        fact: SpaceFact::Key(space, KeyRow { called, ..key }),
        ..row
    }
}

fn moved_row(account: AccountId, space: SpaceId, number: u64, home: Home) -> SpaceRowOf {
    let moved = Moved {
        entry: LogPoint {
            number: EntryNumber::new(number).unwrap(),
            hash: Hash48::from_bytes([9; 48]),
        },
        author: Author {
            home,
            member: MemberId::from_bytes([1; 16]),
            device: DeviceId::from_bytes([2; 16]),
            signer: SignerId::from_bytes([3; SignerId::LEN]),
        },
    };
    SpaceRowOf {
        account,
        fact: SpaceFact::Moved(space, moved),
    }
}

/// One row of each kind for Anna's photos, and more than one for the parts of which a space has many.
fn rows() -> Vec<SpaceRowOf> {
    let group = Grantee::Group(GroupId::from_bytes([4; 16]));
    let guest = Grantee::External {
        account: MALLORY,
        member: MemberId::from_bytes([8; 16]),
    };
    let link = Grantee::Capability(Hash32::from_bytes([6; 32]));
    let elsewhere = Home::Elsewhere {
        account: MALLORY,
        log: Place {
            seq: ChainSeq::new(12),
            hash: Hash48::from_bytes([12; 48]),
            restores: RestoreEpoch::new(1),
        },
    };
    let judged = Judged {
        by: Actor {
            account: ANNA,
            member: MemberId::from_bytes([1; 16]),
        },
        authority: Authority::Manager,
        counts_from: UnixTime::from_secs(1_800_000_000),
        wait: Some(WaitEnd::Counts),
    };
    let took = Took {
        entry: ChainSeq::new(3),
        judged,
    };
    let still_waits = Took {
        entry: ChainSeq::new(4),
        judged: Judged {
            wait: None,
            ..judged
        },
    };
    let root = SpaceRowOf {
        account: ANNA,
        fact: SpaceFact::Root(PHOTOS),
    };
    let took = SpaceRowOf {
        account: ANNA,
        fact: SpaceFact::Took(PHOTOS, took),
    };
    let still_waits = SpaceRowOf {
        account: ANNA,
        fact: SpaceFact::Took(PHOTOS, still_waits),
    };
    let to_member = place(300, WrapKind::SpaceKey, 1);
    vec![
        now_row(ANNA, PHOTOS),
        root,
        grant_row(ANNA, PHOTOS, member(1)),
        grant_row(ANNA, PHOTOS, member(3)),
        grant_row(ANNA, PHOTOS, group),
        grant_row(ANNA, PHOTOS, guest),
        grant_row(ANNA, PHOTOS, link),
        key_row(ANNA, PHOTOS, KeyFor::Somebody(member(1)), to_member),
        key_row(
            ANNA,
            PHOTOS,
            KeyFor::Somebody(member(1)),
            place(2, WrapKind::SpaceKey, 9),
        ),
        called_damaged(key_row(ANNA, PHOTOS, KeyFor::Somebody(group), to_member)),
        key_row(ANNA, PHOTOS, KeyFor::LaterKey, place(1, WrapKind::Older, 2)),
        took,
        still_waits,
        moved_row(ANNA, PHOTOS, 256, Home::Here),
        moved_row(ANNA, PHOTOS, 1, elsewhere),
    ]
}

/// A key of Anna's photos for each member from `from` to before `to`.
fn many_keys(from: u8, to: u8) -> Vec<SpaceRowOf> {
    (from..to)
        .map(|n| {
            let place = place(1, WrapKind::SpaceKey, n);
            key_row(ANNA, PHOTOS, KeyFor::Somebody(member(n)), place)
        })
        .collect()
}

fn changes(rows: &[SpaceRowOf]) -> Vec<Change> {
    rows.iter().cloned().map(Change::PutSpaceRow).collect()
}

fn read(r: &impl RegistryRead, account: AccountId) -> Vec<SpaceRowOf> {
    let mut seen = Vec::new();
    each_space_row(r, &account, SpaceRowKey::Root, |row| {
        seen.push(row);
        Ok::<Further, StoreError>(Further::Yes)
    })
    .unwrap();
    seen
}

#[test]
fn a_row_and_its_key_come_back_from_their_bytes() {
    for row in rows() {
        assert_eq!(from_slice::<SpaceRowOf>(&to_vec(&row)), Ok(row.clone()));
        let key = row.key();
        assert_eq!(from_slice::<SpaceRowKey>(&to_vec(&key)), Ok(key));
    }
}

/// The store keeps the bytes of a key. "All grants of this space" is a range there only when the bytes sort like the keys.
#[test]
fn the_bytes_of_the_keys_sort_like_the_keys() {
    let mut keys: Vec<SpaceRowKey> = rows().iter().map(SpaceRowOf::key).collect();
    keys.push(now_row(ANNA, TAXES).key());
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

/// Mallory knows the number of Anna's space. He writes a space with this number, a right for himself in it, and both in one order.
#[test]
fn a_space_of_another_account_cannot_be_taken_over() {
    let mut reg = MemRegistry::new();
    reg.commit(&changes(&rows())).unwrap();
    let before = read(&reg, ANNA);
    let own = now_row(MALLORY, PHOTOS);
    let right = grant_row(MALLORY, PHOTOS, member(8));
    for attempt in [
        vec![own.clone()],
        vec![right.clone()],
        vec![own.clone(), right.clone()],
        // a space that is his comes with it, and does not carry the other one in
        vec![now_row(MALLORY, TAXES), own, right],
    ] {
        assert_eq!(
            reg.commit(&changes(&attempt)),
            Err(StoreError::NotItsSpace),
            "{attempt:?}"
        );
        assert_eq!(read(&reg, MALLORY), Vec::new());
        assert_eq!(reg.space_owner(&TAXES), Ok(None));
    }
    assert_eq!(read(&reg, ANNA), before);
    assert_eq!(reg.space_owner(&PHOTOS), Ok(Some(Owner::Account(ANNA))));
}

/// Two accounts begin a space with one number in the same commit.
#[test]
fn two_accounts_cannot_begin_the_same_space() {
    let mut reg = MemRegistry::new();
    let both = [now_row(ANNA, PHOTOS), now_row(MALLORY, PHOTOS)];
    assert_eq!(reg.commit(&changes(&both)), Err(StoreError::NotItsSpace));
    assert_eq!(reg.space_owner(&PHOTOS), Ok(None));
}

#[test]
fn a_space_begins_with_the_row_that_says_what_it_is() {
    let mut reg = MemRegistry::new();
    let (now, grant) = (now_row(ANNA, PHOTOS), grant_row(ANNA, PHOTOS, member(1)));
    let grant_first = [grant.clone(), now.clone()];
    assert_eq!(
        reg.commit(&changes(&grant_first)),
        Err(StoreError::NotItsSpace)
    );
    assert_eq!(read(&reg, ANNA), Vec::new());
    reg.commit(&changes(&[now, grant])).unwrap();
}

/// A row says whose space it is, and the table says it too. When the two differ, the row is not read.
#[test]
fn a_row_that_names_another_account_is_not_read() {
    let mut row = now_row(ANNA, PHOTOS);
    row.account = MALLORY;
    from_slice::<SpaceRowOf>(&to_vec(&row)).unwrap_err();
}

/// The leader reads through an overlay before the commit. It has to see what the registry says afterwards, also over the end of a page.
#[test]
fn the_dry_run_reads_the_rows_of_after_the_commit() {
    let mut reg = MemRegistry::new();
    reg.commit(&changes(&[now_row(ANNA, PHOTOS)])).unwrap();
    reg.commit(&changes(&many_keys(0, 100))).unwrap();
    reg.commit(&changes(&[now_row(MALLORY, TAXES)])).unwrap();

    // every third key goes, some stand anew, and a second space of Anna comes
    let mut next: Vec<Change> = (0..100)
        .step_by(3)
        .map(|n| Change::DropSpaceRow {
            account: ANNA,
            space: PHOTOS,
            which: Droppable::Key {
                to: member(n),
                place: place(1, WrapKind::SpaceKey, n),
            },
        })
        .collect();
    next.extend(changes(&many_keys(90, 140)));
    next.extend(changes(&[now_row(ANNA, TAXES_TWO)]));

    let mut after = reg.clone();
    after.commit(&next).unwrap();
    let mut overlay = Overlay::new(&reg);
    overlay.push(&next);

    assert_eq!(read(&overlay, ANNA), read(&after, ANNA));
    assert_eq!(read(&overlay, MALLORY), read(&after, MALLORY));
    assert_eq!(
        overlay.space_owner(&TAXES_TWO),
        Ok(Some(Owner::Account(ANNA)))
    );
    let gone = SpacePart::Key {
        to: KeyFor::Somebody(member(3)),
        place: place(1, WrapKind::SpaceKey, 3),
    };
    let gone = SpaceRowKey::Of(PHOTOS, gone);
    assert_eq!(overlay.space_row(&ANNA, &gone), Ok(None));
    // a page begins with the row that was asked for, or with the one behind it, and is as long as asked
    for length in [1, 2, 31] {
        let limit = EntriesLimit::new(length).unwrap();
        assert_eq!(
            overlay.space_rows_page(&ANNA, &gone, limit),
            after.space_rows_page(&ANNA, &gone, limit)
        );
    }
}

/// A second space of Anna.
const TAXES_TWO: SpaceId = SpaceId::from_bytes([7; 16]);

/// Two servers compare their digests. One that lost a right has another one, and an account that has no space has the one it always had.
#[test]
fn a_lost_row_changes_the_digest_and_no_row_leaves_it_alone() {
    let mut fixture = Fixture::personal();
    let account = fixture.account;
    let without = registry_digest(&fixture.reg).unwrap();
    assert_eq!(space_rows_digest(&fixture.reg, &account), Ok(None));

    let now = now_row(account, PHOTOS);
    fixture
        .reg
        .commit(&changes(std::slice::from_ref(&now)))
        .unwrap();
    let lost = registry_digest(&fixture.reg).unwrap();
    assert_ne!(lost, without);
    fixture
        .reg
        .commit(&changes(&[grant_row(account, PHOTOS, member(1))]))
        .unwrap();
    assert_ne!(registry_digest(&fixture.reg).unwrap(), lost);
}

/// "Who may read here" is never answered with a part of the rows.
#[test]
fn a_disk_that_fails_is_no_smaller_space() {
    let mut reg = MemRegistry::new();
    reg.commit(&changes(&[now_row(ANNA, PHOTOS)])).unwrap();
    reg.commit(&changes(&many_keys(0, 100))).unwrap();
    let whole = FaultyRead::new(&reg, 0);
    assert_eq!(read(&whole, ANNA).len(), 101);
    assert!(whole.calls() > 1);
    for nth in 1..=whole.calls() {
        let broken = FaultyRead::new(&reg, nth);
        let answer = each_space_row(&broken, &ANNA, SpaceRowKey::Root, |_| {
            Ok::<Further, StoreError>(Further::Yes)
        });
        assert_eq!(answer, Err(StoreError::Unavailable), "read {nth}");
    }
}
