use azlin_regbase::{DropId, RequestId};

use super::*;
use crate::canon::{from_slice, to_vec};
use crate::store::{Change, MemRegistry, Overlay, RegistryStore};

const NOW: LeaderTime = LeaderTime::from_secs(1_800_000_000);

fn at(seconds: u64) -> LeaderTime {
    LeaderTime::from_secs(NOW.as_secs() + seconds)
}

fn account(id: u8) -> AccountId {
    AccountId::from_bytes([id; 16])
}

fn space(id: u8) -> SpaceId {
    SpaceId::from_bytes([id; 16])
}

fn number(number: u64) -> RecordNumber {
    RecordNumber::new(number).unwrap()
}

fn head(number: u64) -> HeadNumber {
    HeadNumber::new(number).unwrap()
}

fn log(id: u8) -> WhichLog {
    WhichLog::Named {
        log: LogName::from_bytes([id; 16]),
    }
}

fn place(at: u64) -> RecordPlace {
    RecordPlace {
        number: number(at),
        running: Hash48::from_bytes([at as u8; 48]),
    }
}

fn pack(id: u8) -> ObjectName {
    ObjectName::Pack {
        id: PackId::from_bytes([id; 16]),
    }
}

fn part(name: &str) -> ObjectName {
    ObjectName::Repository {
        name: RepositoryName::parse(name).unwrap(),
    }
}

fn dropped(request: u8, drop: u8) -> ObjectName {
    ObjectName::Drop {
        request: RequestId::from_bytes([request; 16]),
        drop: DropId::from_bytes([drop; 16]),
    }
}

fn named(name: ObjectName) -> Named {
    Named {
        name,
        hash: PackName::from_bytes([7; 32]),
    }
}

fn somebody(of: u8, id: u8) -> Person {
    Person::Member {
        account: account(of),
        member: MemberId::from_bytes([id; 16]),
    }
}

fn visitors(link: u8) -> Person {
    Person::Visitors {
        link: PublicLinkId::from_bytes([link; 8]).expect("the first four bits are zero"),
    }
}

/// One key of each kind, and pairs that a careless order of bytes would swap.
fn keys() -> Vec<SyncRowKey> {
    let parts = vec![
        SyncPart::Now,
        SyncPart::Head(head(1)),
        SyncPart::Head(head(255)),
        SyncPart::Head(head(256)),
        SyncPart::Object(pack(1)),
        SyncPart::Object(pack(2)),
        SyncPart::Object(part("log/9")),
        SyncPart::Object(part("log/90")),
        SyncPart::Object(part("log/9a")),
        SyncPart::Object(part("z")),
        SyncPart::Object(dropped(1, 9)),
        SyncPart::Object(dropped(2, 1)),
        SyncPart::LogEnd(log(1)),
        SyncPart::LogEnd(WhichLog::Orders),
        SyncPart::Record(log(1), number(300)),
        SyncPart::Record(log(2), number(1)),
        SyncPart::Record(WhichLog::Orders, number(1)),
        SyncPart::Same(log(1), SameHash::of(b"one")),
        SyncPart::Same(WhichLog::Orders, SameHash::of(b"one")),
        SyncPart::Packed(log(1), number(1)),
        SyncPart::Hold(number(4)),
        SyncPart::Waits(number(4)),
        SyncPart::Restore(RestoreEpoch::new(1)),
        SyncPart::Ends(Epoch::new(2).unwrap()),
        SyncPart::SetsBack,
    ];
    let of = |space: SpaceId| parts.clone().into_iter().map(move |part| (space, part));
    let mut keys = vec![SyncRowKey::Account];
    let people = [
        somebody(1, 1),
        somebody(1, 2),
        somebody(2, 1),
        visitors(1),
        visitors(2),
    ];
    keys.extend(people.map(SyncRowKey::Person));
    keys.extend(
        of(space(1))
            .chain(of(space(2)))
            .map(|(space, part)| SyncRowKey::Of(space, part)),
    );
    keys.push(SyncRowKey::Restores);
    keys.push(SyncRowKey::Signed(RestoreEpoch::new(1)));
    keys.push(SyncRowKey::OfTeam(RestoreEpoch::new(1)));
    keys
}

/// SQLite sorts the bytes, and the registry in memory sorts the values. When the two differ, two servers read other pages.
#[test]
fn the_bytes_of_a_key_sort_like_the_key() {
    let keys = keys();
    for one in &keys {
        assert_eq!(from_slice::<SyncRowKey>(&to_vec(one)).as_ref(), Ok(one));
        for other in &keys {
            let by_bytes = to_vec(one).cmp(&to_vec(other));
            assert_eq!(by_bytes, one.cmp(other), "{one:?} and {other:?}");
        }
    }
}

fn head_row(at_number: u64, stays: HeadStays) -> HeadRow {
    HeadRow {
        at: HeadPlace {
            number: head(at_number),
            hash: HeadHash::from_bytes([at_number as u8; 48]),
            time: NOW,
        },
        writer: HeadWriter::Device(DeviceId::from_bytes([3; 16])),
        key_epoch: Epoch::new(4).unwrap(),
        restores: RestoreEpoch::new(2),
        restored: Some(head(9)),
        locked: Some(Lock {
            kind: LockKind::Governance,
            until: at(5),
        }),
        stays,
        value: b"sealed".to_vec(),
    }
}

/// One row of each kind, with every case of the enums in them.
fn facts() -> Vec<SyncFact> {
    let s = space(1);
    let object = |name, by_head, gone| {
        let row = ObjectRow {
            by_head,
            gone,
            links: 1,
            log: Some(LogName::from_bytes([2; 16])),
            holds: 3,
            locks: Locks {
                governance: None,
                compliance: Some(at(9)),
                shorter: Some(number(8)),
            },
            ..ObjectRow::new(named(name))
        };
        SyncFact::Object(s, row)
    };
    let prepared = |name, then, hidden| {
        let row = ObjectRow {
            prepared: Some(Prepared {
                restore: RestoreEpoch::new(5),
                then,
                hidden,
                look: at(1),
            }),
            ..ObjectRow::new(named(name))
        };
        SyncFact::Object(s, row)
    };
    let sets_back = |of, part, after| {
        let row = SetsBackRow {
            number: RestoreEpoch::new(5),
            now: head(9),
            from: head(7),
            part,
            after,
            gone: 3,
            time: NOW,
        };
        SyncFact::SetsBack(space(of), row)
    };
    let person = |person| {
        SyncFact::Person(PersonRow {
            person,
            logs: ByteCount::new(76),
            heads: at(1),
            spaces: 2,
        })
    };
    let packed = |first, from, rows| {
        SyncFact::Packed(
            s,
            PackedRow {
                log: log(1),
                first: number(first),
                from,
                through: place(20),
                pack: PackName::from_bytes([5; 32]),
                sum: Sum::START.and(number(1), NOW, b"one"),
                rows,
            },
        )
    };
    let hold = |at_number, on, ends| {
        SyncFact::Hold(
            s,
            HoldRow {
                place: place(at_number),
                since: NOW,
                on,
                ends,
            },
        )
    };
    let waits = |at_number, what| {
        SyncFact::Waits(
            s,
            WaitRow {
                place: place(at_number),
                until: at(48),
                what,
            },
        )
    };
    let names = vec![named(pack(1)), named(part("log/1"))];
    let lock = Lock {
        kind: LockKind::Governance,
        until: at(3),
    };
    vec![
        SyncFact::Account(AccountUses {
            bytes: ByteCount::new(77),
            spaces: 3,
        }),
        person(somebody(1, 1)),
        person(visitors(1)),
        SyncFact::Now(s, SpaceSync::EMPTY),
        SyncFact::Now(
            space(2),
            SpaceSync {
                heads: Some(KeptHeads {
                    oldest: head(3),
                    newest: head_row(8, HeadStays::Newest).at,
                }),
                restores: RestoreEpoch::new(1),
                holds: 2,
                logs: 3,
            },
        ),
        SyncFact::Head(s, head_row(7, HeadStays::Until(at(1)))),
        SyncFact::Head(
            s,
            HeadRow {
                writer: HeadWriter::Operator,
                restored: None,
                locked: None,
                ..head_row(8, HeadStays::Newest)
            },
        ),
        object(pack(1), ByHead::Never, Gone::No),
        object(
            pack(2),
            ByHead::Needs { since: head(1) },
            Gone::Hidden {
                since: NOW,
                until: at(14),
            },
        ),
        object(
            part("log/3"),
            ByHead::Freed {
                since: head(1),
                by: head(4),
                time: NOW,
            },
            Gone::Erasing {
                by: number(2),
                hidden: Some((NOW, at(14))),
            },
        ),
        object(dropped(1, 1), ByHead::Never, Gone::Purged { at: NOW }),
        object(dropped(1, 2), ByHead::Never, Gone::Erased { at: NOW }),
        prepared(pack(3), Then::Needed, Some((NOW, at(14)))),
        prepared(pack(4), Then::Free, None),
        sets_back(1, SettingBack::Counts, None),
        sets_back(2, SettingBack::Prepares, Some(pack(3))),
        SyncFact::LogEnd(
            s,
            LogEndRow {
                log: log(1),
                end: place(30),
                time: NOW,
                packed: Some(PackedEnd {
                    first: number(1),
                    through: place(20),
                }),
                gone: Some(number(7)),
            },
        ),
        SyncFact::LogEnd(
            s,
            LogEndRow {
                log: WhichLog::Orders,
                end: place(1),
                time: NOW,
                packed: None,
                gone: None,
            },
        ),
        SyncFact::Record(
            s,
            RecordRow {
                log: log(1),
                place: place(30),
                time: NOW,
                record: b"a record".to_vec(),
            },
        ),
        SyncFact::Same(
            s,
            SameRow {
                log: log(1),
                text: SameHash::of(b"a record"),
                number: number(30),
            },
        ),
        packed(1, BeforeRecord::First, PackedRows::Until(at(14))),
        packed(11, BeforeRecord::At { place: place(10) }, PackedRows::Gone),
        hold(1, HoldOn::Space, HoldEnds::Open),
        hold(
            2,
            HoldOn::Objects {
                names: names.clone(),
            },
            HoldEnds::Ordered { by: number(3) },
        ),
        waits(
            3,
            Waiting::Lock {
                names: names.clone(),
                lock,
            },
        ),
        waits(4, Waiting::Erase { names }),
        waits(5, Waiting::HoldEnd { hold: number(1) }),
        waits(6, Waiting::WithoutEffect),
        SyncFact::Restore(
            s,
            RestoreRow {
                number: RestoreEpoch::new(3),
                document: b"signed".to_vec(),
                head: None,
                files: FilesBack::OnTheWay,
            },
        ),
        SyncFact::Restore(
            space(2),
            RestoreRow {
                number: RestoreEpoch::new(4),
                document: b"signed".to_vec(),
                head: Some(HeadPlace {
                    number: head(8),
                    hash: HeadHash::from_bytes([8; 48]),
                    time: NOW,
                }),
                files: FilesBack::All,
            },
        ),
        SyncFact::Restores(NewestRestores {
            any: RestoreEpoch::new(4),
            of_storage: RestoreEpoch::new(3),
        }),
        SyncFact::Signed(SignedRow {
            number: RestoreEpoch::new(4),
            document: b"signed".to_vec(),
        }),
        SyncFact::OfTeam(SignedRow {
            number: RestoreEpoch::new(4),
            document: b"signed".to_vec(),
        }),
        SyncFact::Ends(
            s,
            EndsRow {
                key_epoch: Epoch::new(2).unwrap(),
                table: b"a table".to_vec(),
            },
        ),
    ]
}

fn row(of: u8, fact: SyncFact) -> SyncRow {
    SyncRow {
        account: account(of),
        fact,
    }
}

#[test]
fn a_row_is_read_back_as_it_was_written() {
    for fact in facts() {
        let row = row(1, fact);
        let bytes = to_vec(&row);
        assert_eq!(from_slice::<SyncRow>(&bytes).as_ref(), Ok(&row));
        let short = bytes.get(..bytes.len() - 1).unwrap();
        assert!(from_slice::<SyncRow>(short).is_err(), "{row:?} cut short");
    }
}

fn limit(rows: usize) -> PageLimit {
    PageLimit::new(rows).unwrap()
}

/// All rows of an account, read in pages of this size.
fn all(r: &impl RegistryRead, of: u8, page: usize) -> Vec<SyncRow> {
    let mut rows: Vec<SyncRow> = Vec::new();
    let mut from = SyncRowKey::Account;
    loop {
        let read = r
            .sync_rows_page(&account(of), &from, limit(page + 1))
            .unwrap();
        let full = read.len() == page + 1;
        let last = read.last().map(SyncRow::key);
        for row in read {
            if rows.last().map(SyncRow::key) != Some(row.key()) {
                rows.push(row);
            }
        }
        match last {
            Some(last) if full => from = last,
            Some(_) | None => return rows,
        }
    }
}

/// The dry run of the leader reads through an overlay, and every server applies to its own store. Both have to see the same rows.
#[test]
fn a_store_and_its_overlay_answer_the_same() {
    let facts = facts();
    let half = facts.len() / 2;
    let first: Vec<Change> = facts
        .iter()
        .map(|fact| Change::PutSyncRow(row(1, fact.clone())))
        .collect();
    let mut store = MemRegistry::new();
    store.commit(&first).unwrap();
    store
        .commit(&[Change::PutSyncRow(row(2, facts[0].clone()))])
        .unwrap();

    let mut later: Vec<Change> = facts
        .iter()
        .take(half)
        .map(|fact| Change::DropSyncRow {
            account: account(1),
            key: fact.key(),
        })
        .collect();
    later.push(Change::PutSyncRow(row(
        1,
        SyncFact::Head(space(1), head_row(7, HeadStays::Until(at(100)))),
    )));

    let mut overlay = Overlay::new(&store);
    overlay.push(&later);
    let mut after = store.clone();
    after.commit(&later).unwrap();

    let expected = all(&after, 1, 100);
    assert_eq!(expected.len(), facts.len() - half + 1);
    for page in [1, 2, 3, 100] {
        assert_eq!(all(&after, 1, page), expected);
        assert_eq!(all(&overlay, 1, page), expected);
    }
    assert_eq!(all(&overlay, 2, 1).len(), 1);
    for time in [NOW, at(3), at(48), at(100)] {
        for most in [1, 2, 1_000] {
            assert_eq!(
                overlay.sync_due(time, limit(most)),
                after.sync_due(time, limit(most)),
                "what is due at {time:?}"
            );
        }
    }
    assert_eq!(
        sync_rows_digest(&overlay, &account(1)),
        sync_rows_digest(&after, &account(1))
    );
    assert_ne!(
        sync_rows_digest(&after, &account(1)),
        sync_rows_digest(&store, &account(1))
    );
    assert_eq!(sync_rows_digest(&after, &account(9)), Ok(None));
}

fn an_object() -> (ObjectAt, ObjectFact) {
    let at = ObjectAt {
        account: account(1),
        space: space(1),
        name: pack(1),
    };
    let fact = ObjectFact {
        hash: PackName::from_bytes([7; 32]),
        length: ByteCount::new(100),
        created: NOW,
        seen: ObjectSeen::There,
    };
    (at, fact)
}

/// Somebody deletes a pack while another order has changed it already. The second order was made for something else, so it does nothing.
#[test]
fn a_change_of_an_object_that_is_something_else_by_now_is_refused() {
    let (place, there) = an_object();
    let mut store = MemRegistry::new();
    store.put_object(place.clone(), there);
    let hide = ObjectChange {
        at: place.clone(),
        was: there,
        to: ObjectMove::Hide { since: at(1) },
    };
    let hidden = hide.after().unwrap();
    let twice = [
        Change::ChangeObject(hide.clone()),
        Change::ChangeObject(hide.clone()),
    ];
    assert_eq!(store.commit(&twice), Err(OTHER_OBJECT));
    assert_eq!(store.object(&place), Ok(Some(there)), "nothing was written");

    store.commit(&[Change::ChangeObject(hide)]).unwrap();
    assert_eq!(store.object(&place), Ok(Some(hidden)));

    let purge = ObjectChange {
        at: place.clone(),
        was: hidden,
        to: ObjectMove::Purge,
    };
    let mut overlay = Overlay::new(&store);
    overlay.push(&[Change::ChangeObject(purge)]);
    assert_eq!(overlay.object(&place), Ok(None));
    assert_eq!(store.object(&place), Ok(Some(hidden)));
}

/// An account has 400 bytes, and a pack of 100 is among them. RED when an order still sees 400 after the one before it in the same batch has hidden the
/// pack: a server that applies the two one by one sees 300, and the two would write different rows.
#[test]
fn a_later_order_of_a_batch_sees_what_the_earlier_ones_have_deleted() {
    let (place, there) = an_object();
    let mut store = MemRegistry::new();
    store.put_object(place.clone(), there);
    store.store_bytes(account(1), ByteCount::new(400));
    let moves = |was: ObjectFact, to| ObjectChange {
        at: place.clone(),
        was,
        to,
    };
    let hide = moves(there, ObjectMove::Hide { since: at(1) });
    let hidden = hide.after().unwrap();

    let mut overlay = Overlay::new(&store);
    overlay.push(&[Change::ChangeObject(hide)]);
    let left = Ok(ByteCount::new(300));
    assert_eq!(overlay.stored(&account(1)), left);
    assert_eq!(overlay.stored(&account(2)), Ok(ByteCount::ZERO));

    let mut goes = Overlay::new(&overlay);
    goes.push(&[Change::ChangeObject(moves(hidden, ObjectMove::Purge))]);
    assert_eq!(goes.stored(&account(1)), left, "it counted for nobody");

    let show = ObjectMove::Show {
        entry: LogIndex::new(9),
        time: at(2),
    };
    let mut comes = Overlay::new(&overlay);
    comes.push(&[Change::ChangeObject(moves(hidden, show))]);
    assert_eq!(comes.stored(&account(1)), Ok(ByteCount::new(400)));
}

/// The running hash of a log leaves the signatures out. The sum does not, so a pack with one changed signature has another one.
#[test]
fn the_sum_changes_with_every_byte_and_with_the_order() {
    let one = Sum::START.and(number(1), NOW, b"one");
    let two = one.and(number(2), at(1), b"two");
    assert_ne!(one, Sum::START.and(number(1), NOW, b"onf"));
    assert_ne!(one, Sum::START.and(number(2), NOW, b"one"));
    assert_ne!(one, Sum::START.and(number(1), at(1), b"one"));
    let swapped = Sum::START.and(number(2), at(1), b"two");
    assert_ne!(two, swapped.and(number(1), NOW, b"one"));
}

#[test]
fn a_strict_lock_for_a_year_leaves_the_softer_one_for_ten_years_soft() {
    let lock = |kind, until| Lock {
        kind,
        until: at(until),
    };
    let locks = Locks::NONE
        .and(lock(LockKind::Governance, 10))
        .and(lock(LockKind::Compliance, 1));
    assert_eq!(locks.until(at(0)), Some(at(10)));
    assert_eq!(locks.strict_until(at(0)), Some(at(1)));
    assert_eq!(locks.strict_until(at(1)), None, "its last moment is over");
    let shorter = locks.and(lock(LockKind::Governance, 5));
    assert_eq!(
        shorter, locks,
        "a second lock makes the first one no shorter"
    );
}
