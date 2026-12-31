//! What is kept of an event, and what is read of it later.

use azlin_keys::{ChainSeq, Epoch};
use azlin_links::PublicLinkId;
use azlin_regbase::{
    AccountId, DeviceId, LogIndex, MemberId, PolicyEpoch, SmallText, SpaceId, UserGroupId,
};
use azlin_registry::events::keys::{Circle, KeyPeople};
use azlin_registry::events::{Audience, EventKind, EventSubject, LogSubject};
use azlin_wire::ids::{DropId, HeadNumber, ObjectName, RequestId};
use azlin_wire::values::Amount;
use azlin_wire::verbs::{Ended, KeyOwner, KeysAt, News};

use super::super::test_source::{heads_in, Memory};
use super::super::{Part, Parts, Scope};
use super::{
    forget, page, round, Item, More, Page, Reached, Sees, Since, Wanted, Whom, ENDED_MOST,
    ROWS_MOST, VERSIONS_MOST,
};

const ANNA: AccountId = AccountId::from_bytes([0xa1; 16]);
const BERT: AccountId = AccountId::from_bytes([0xb0; 16]);
const S1: SpaceId = SpaceId::from_bytes([1; 16]);
const S2: SpaceId = SpaceId::from_bytes([2; 16]);
const ALL: Audience = Audience::AllDevicesOfAccount;
const REQUEST: RequestId = RequestId::from_bytes([5; 16]);

fn read(group: &Memory, scope: Scope, from: u64) -> Page {
    let wanted = Wanted {
        scope,
        owner: ANNA,
        from: LogIndex::new(from),
        parts: Parts::ALL,
    };
    group.0.with_db(|db| page(db, &wanted)).unwrap()
}

fn news(page: &Page) -> Vec<News> {
    page.items.iter().map(|item| item.news.clone()).collect()
}

fn device_is_out(group: &Memory, device: u32) -> LogIndex {
    let mut id = [0; 16];
    id[..4].copy_from_slice(&device.to_be_bytes());
    let device = EventSubject::Device(DeviceId::from_bytes(id));
    group.says(ANNA, EventKind::Revoked, device, ALL)
}

fn key_is_new(group: &Memory, space: SpaceId, epoch: u32) -> LogIndex {
    let epoch = Epoch::new(epoch).unwrap();
    let subject = EventSubject::SpaceKey { space, epoch };
    group.says(ANNA, EventKind::KeyEpoch, subject, ALL)
}

/// One round after another, until there is no more. Each one begins where the last one ended.
fn rounds(group: &Memory, mut since: Since) -> (Vec<(Scope, Part, u64)>, usize, Since) {
    let (mut marks, mut count) = (Vec::new(), 0);
    loop {
        let applied = group.applied();
        let one = group.0.with_db(|db| round(db, applied, &since)).unwrap();
        count += 1;
        let these = one.marks.iter();
        marks.extend(these.map(|(scope, part, at)| (*scope, *part, at.get())));
        since = Since::Round {
            up_to: one.up_to,
            reached: one.reached,
        };
        if one.more == More::No {
            assert_eq!(one.up_to, applied);
            return (marks, count, since);
        }
    }
}

#[test]
fn a_new_head_and_a_file_that_came_in_are_told_once() {
    let group = Memory::new();
    let (marks, _, start) = rounds(&group, Since::Start);
    assert_eq!(marks, []);
    let head = group.head(ANNA, S1, 1).get();
    let first = group.drops(ANNA, S1, REQUEST, 1).get();
    let (marks, _, since) = rounds(&group, start);
    let space = Scope::Space(S1);
    assert_eq!(
        marks,
        [(space, Part::Drops, first), (space, Part::Head, head)]
    );

    let second = group.drops(ANNA, S1, REQUEST, 2).get();
    let (marks, _, _) = rounds(&group, since);
    assert_eq!(marks, [(space, Part::Drops, second)]);
    let two_wait = News::InboxItem {
        request: REQUEST,
        waiting: Amount::of(2),
    };
    let number = HeadNumber::new(1).unwrap();
    let is_new = News::HeadChanged { space: S1, number };
    let whole = read(&group, space, head);
    assert_eq!(news(&whole), [is_new, two_wait.clone()]);
    // who has heard of the head does not hear of it again
    let rest = read(&group, space, head + 1);
    assert_eq!(news(&rest), [two_wait]);
    assert_eq!(news(&read(&group, space, second + 1)), []);
}

/// Three devices have saved something. One row says where the space stands now, and a device that has the space off the
/// screen reads the other rows without it.
#[test]
fn a_space_has_one_row_for_its_newest_head() {
    let group = Memory::new();
    for number in 1..=3 {
        group.head(ANNA, S1, number);
    }
    group.says(ANNA, EventKind::LogAppended, EventSubject::Space(S1), ALL);
    let number = HeadNumber::new(3).unwrap();
    let is_new = News::HeadChanged { space: S1, number };
    let entry = News::SpaceLog { space: S1 };
    let whole = read(&group, Scope::Space(S1), 0);
    assert_eq!(news(&whole), [entry.clone(), is_new]);
    let wanted = Wanted {
        scope: Scope::Space(S1),
        owner: ANNA,
        from: LogIndex::ZERO,
        parts: Parts::of(Part::Rows),
    };
    let without = group.0.with_db(|db| page(db, &wanted)).unwrap();
    assert_eq!(news(&without), [entry]);
}

/// The address of a file request is all that one needs to send files there.
#[test]
fn only_whoever_may_write_hears_of_a_file_request() {
    let group = Memory::new();
    group.head(ANNA, S1, 1);
    group.drops(ANNA, S1, REQUEST, 1);
    let whole = read(&group, Scope::Space(S1), 0);
    let sees: Vec<Sees> = whole.items.iter().map(|item| item.sees).collect();
    assert_eq!(sees, [Sees::Readers(S1), Sees::Writers(S1)]);
}

/// What lies with another account under the number of this space is none of its files and none of its heads.
#[test]
fn a_space_is_read_where_its_owner_has_it() {
    let group = Memory::new();
    group.drops(BERT, S1, REQUEST, 1);
    assert_eq!(news(&read(&group, Scope::Space(S1), 0)), []);
    group.head(BERT, S1, 9);
    let both = [(ANNA, S1), (BERT, S1)];
    let numbers = group.0.with_db(|db| heads_in(db, &both)).unwrap();
    assert_eq!(numbers, [(S1, None), (S1, HeadNumber::new(9))]);
}

#[test]
fn many_versions_are_read_in_several_rounds_and_none_is_left_out() {
    let group = Memory::new();
    let (_, _, start) = rounds(&group, Since::Start);
    let many = u64::from(VERSIONS_MOST) + 10;
    let mut expected = Vec::new();
    for number in 1..=many {
        let drop = DropId::from_bytes(u128::from(number).to_be_bytes());
        let request = REQUEST;
        let at = group.object(ANNA, S1, &ObjectName::Drop { request, drop });
        expected.push((Scope::Space(S1), Part::Drops, at.get()));
    }
    let (marks, count, _) = rounds(&group, start);
    assert_eq!(count, 2);
    assert_eq!(marks, expected);
}

/// The first round reads a page and stops in the middle of an entry. It must not say that this entry was read.
#[test]
fn a_page_that_ends_in_the_middle_of_an_entry_does_not_say_that_it_is_whole() {
    let group = Memory::new();
    let start = Since::Round {
        up_to: group.applied(),
        reached: Reached::Whole(group.applied()),
    };
    let at = group.drops(ANNA, S1, REQUEST, 1);
    // one restore brings back more objects than a page has, all with the number of its entry
    group.0.with_db(|db| {
        let copy = "with recursive n(i) as (select 1 union all select i + 1 from n where i < 5000)
            insert into objects(bucket, key, version, size, etag, created_at, chunks)
            select bucket, 's/' || printf('%032x', i + 100) || substr(key, 35), version, size, etag, 0, x''
            from objects, n";
        db.conn.execute(copy, []).unwrap();
    });
    let first = group.0.with_db(|db| round(db, at, &start)).unwrap();
    assert_eq!(first.more, More::Yes);
    assert!(first.up_to < at, "{:?}", first.up_to);
    let (marks, count, _) = rounds(&group, start);
    assert_eq!((marks.len(), count), (5_001, 2));
}

#[test]
fn the_newest_row_says_all_that_the_older_ones_said() {
    let group = Memory::new();
    let account = Scope::Account(ANNA);
    let entry = |seq| EventSubject::TeamLog {
        seq: ChainSeq::new(seq),
        op: SmallText::new("device_add").unwrap(),
        subject: LogSubject::Account,
    };
    let bob = Audience::MemberDevices(MemberId::from_bytes([1; 16]));
    let carol = Audience::MemberDevices(MemberId::from_bytes([2; 16]));
    group.says(ANNA, EventKind::LogAppended, entry(7), bob);
    group.says(ANNA, EventKind::LogAppended, entry(8), carol);
    let last = group.says(ANNA, EventKind::LogAppended, entry(9), carol);
    key_is_new(&group, S1, 2);
    key_is_new(&group, S2, 5);
    key_is_new(&group, S1, 3);
    let whole = read(&group, account, 0);
    let seen: Vec<(Whom, u64)> = whole
        .items
        .iter()
        .filter_map(|item| match &item.news {
            News::TeamLog { seq, .. } => Some((item.whom, seq.get())),
            _ => None,
        })
        .collect();
    // what Bob was told is not forgotten because Carol was told something later
    assert_eq!(seen, [(Whom::Devices(bob), 7), (Whom::Devices(carol), 9)]);
    let of = |space, epoch| News::KeyEpoch {
        of: KeyOwner::Space { space },
        epoch: Epoch::new(epoch).unwrap(),
    };
    let after = read(&group, account, last.get() + 1);
    assert_eq!(news(&after), [of(S2, 5), of(S1, 3)]);
    let sees: Vec<Sees> = after.items.iter().map(|item| item.sees).collect();
    assert_eq!(sees, [Sees::Readers(S2), Sees::Readers(S1)]);
}

#[test]
fn whoever_was_let_in_or_taken_out_hears_it_without_listening_to_the_space() {
    let group = Memory::new();
    let bob = Audience::MemberDevices(MemberId::from_bytes([1; 16]));
    let at = group.says(ANNA, EventKind::LogAppended, EventSubject::LetIn(S1), bob);
    let let_in = Item {
        index: at,
        whom: Whom::Devices(bob),
        // he may be out again when it is told
        sees: Sees::Readers(S1),
        news: News::SpaceLog { space: S1 },
    };
    assert_eq!(
        read(&group, Scope::Account(ANNA), 0).items,
        [let_in.clone()]
    );
    assert_eq!(news(&read(&group, Scope::Space(S1), 0)), []);
    // he is out again. That stands in the place of the first one, and he hears it although he may not read there
    let at = group.says(ANNA, EventKind::Revoked, EventSubject::Space(S1), bob);
    let is_out = Item {
        index: at,
        sees: Sees::Watchers,
        ..let_in
    };
    assert_eq!(read(&group, Scope::Account(ANNA), 0).items, [is_out]);
    assert_eq!(news(&read(&group, Scope::Space(S1), 0)), []);
    // an entry of the list goes to whoever listens to the space, and one time only
    group.says(ANNA, EventKind::LogAppended, EventSubject::Space(S2), ALL);
    assert_eq!(news(&read(&group, Scope::Space(S2), 0)).len(), 1);
    assert_eq!(news(&read(&group, Scope::Account(ANNA), 0)).len(), 1);
}

#[test]
fn what_no_device_has_to_hear_is_not_kept() {
    let group = Memory::new();
    let device = DeviceId::from_bytes([1; 16]);
    let wipe = EventSubject::Device(device);
    let only = Audience::Device(device);
    group.says(ANNA, EventKind::WipeRequested, wipe, only);
    // the head says it better, with its number
    group.says(ANNA, EventKind::HeadChanged, EventSubject::Space(S1), ALL);
    let count = "select count(*) from feed";
    let rows = |db: &crate::s3d::meta::db::MetaDb| {
        db.conn
            .query_row(count, [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(group.0.with_db(rows), 0);
}

#[test]
fn a_row_goes_out_as_it_was_written() {
    let group = Memory::new();
    let member = MemberId::from_bytes([4; 16]);
    let link = PublicLinkId::from_bytes([0, 1, 2, 3, 4, 5, 6, 7]).unwrap();
    let used = EventSubject::Link {
        space: S1,
        link,
        downloads: 12,
    };
    group.says(ANNA, EventKind::LinkUsed, used, ALL);
    let downloads = Amount::of(12);
    let told = [News::LinkUsed { link, downloads }];
    assert_eq!(news(&read(&group, Scope::Space(S1), 0)), told);

    let policy = EventSubject::Policy(PolicyEpoch::new(8));
    group.says(ANNA, EventKind::PolicyChanged, policy, ALL);
    let subject = EventSubject::Member(member);
    let admins = Audience::AccountAdmins;
    let last = group.says(ANNA, EventKind::Revoked, subject, admins);
    let epoch = PolicyEpoch::new(8);
    let what = Ended::Member { member };
    let whole = read(&group, Scope::Account(ANNA), 0);
    let told = [News::PolicyChanged { epoch }, News::Revoked { what }];
    assert_eq!(news(&whole), told);
    let is_out = Item {
        index: last,
        whom: Whom::Devices(admins),
        sees: Sees::Watchers,
        news: News::Revoked { what },
    };
    assert_eq!(whole.items[1], is_out);
    // of another account nobody hears anything
    assert_eq!(news(&read(&group, Scope::Account(BERT), 0)), []);
}

/// The account keeps the last thousand. A device that was told less than that must not take the rest for everything.
#[test]
fn who_comes_too_late_for_a_revocation_reads_everything_again() {
    let group = Memory::new();
    let first = device_is_out(&group, 0).get();
    for device in 1..=ENDED_MOST {
        device_is_out(&group, device);
    }
    let account = Scope::Account(ANNA);
    // the first one is gone, so whoever was told up to the entry before it cannot be told what he missed
    let late = read(&group, account, first);
    assert_eq!(late.items[0].news, News::Resync);
    let early = read(&group, account, first + 1);
    assert!(!news(&early).contains(&News::Resync));
    // rows of the other kinds are no reason for one to go
    key_is_new(&group, S1, 2);
    let early = read(&group, account, first + 1);
    assert!(!news(&early).contains(&News::Resync));
}

#[test]
fn a_long_list_is_read_in_pages_and_none_is_left_out() {
    let group = Memory::new();
    let many = ROWS_MOST * 2 + 5;
    for device in 0..many {
        device_is_out(&group, device);
    }
    let (mut from, mut seen, mut pages) = (LogIndex::ZERO, 0, 0);
    loop {
        let one = read(&group, Scope::Account(ANNA), from.get());
        assert!(one.items.len() <= ROWS_MOST as usize);
        seen += one.items.len();
        pages += 1;
        match one.rest.as_slice() {
            [(Part::Rows, next)] => from = *next,
            [] => break,
            other => panic!("only these rows are many: {other:?}"),
        }
    }
    assert_eq!((seen, pages), (many as usize, 3));
}

/// Bob's phone says that a key of S1 does not open, and somebody of "Sales" says the same of the key of the group. RED when the word lies among the
/// other rows, which are told at once, or when a second one makes a second row.
#[test]
fn that_somebody_waits_for_a_key_lies_apart_and_once() {
    let group = Memory::new();
    let (_, _, start) = rounds(&group, Since::Start);
    let (in_space, in_account) = (
        KeysAt::Space { space: S1 },
        KeysAt::Account { account: ANNA },
    );
    let waits = |at, from| {
        let subject = EventSubject::KeyAwaited { at, from };
        let audience = from.audience();
        group.says(ANNA, EventKind::KeyAwaited, subject, audience)
    };
    let sales = Circle::Group(UserGroupId::from_bytes([4; 16]));
    waits(in_space, KeyPeople::Readers(S1));
    let second = waits(in_space, KeyPeople::Readers(S1));
    let by_managers = waits(in_space, KeyPeople::Managers(S1));
    let of_sales = waits(in_account, KeyPeople::Circle(sales));
    let (marks, _, _) = rounds(&group, start);
    let (account, space) = (Scope::Account(ANNA), Scope::Space(S1));
    assert_eq!(
        marks,
        [
            (account, Part::Awaited, of_sales.get()),
            (space, Part::Awaited, second.get()),
        ]
    );
    let one = |index, whom, sees, at| Item {
        index,
        whom,
        sees,
        news: News::KeyAwaited { at },
    };
    assert_eq!(
        read(&group, space, 0).items,
        [
            one(second, Whom::Listeners, Sees::Givers(S1), in_space),
            one(by_managers, Whom::Listeners, Sees::Managers(S1), in_space),
        ]
    );
    let of_sales = one(of_sales, Whom::Circle(sales), Sees::Watchers, in_account);
    assert_eq!(read(&group, account, 0).items, [of_sales]);
}

/// "Sales" has a new key. RED when the row is for every device of the account: then a guest hears of a group in which he is not, and the number of its
/// keys.
#[test]
fn another_key_of_a_group_is_for_the_people_of_the_group() {
    let group = Memory::new();
    let sales = UserGroupId::from_bytes([4; 16]);
    let epoch = Epoch::new(2).unwrap();
    let subject = EventSubject::GroupKey {
        group: sales,
        epoch,
    };
    let index = group.says(ANNA, EventKind::KeyEpoch, subject, ALL);
    let is_new = Item {
        index,
        whom: Whom::Circle(Circle::Group(sales)),
        sees: Sees::Watchers,
        news: News::KeyEpoch {
            of: KeyOwner::Group { group: sales },
            epoch,
        },
    };
    assert_eq!(read(&group, Scope::Account(ANNA), 0).items, [is_new]);
}

/// A key has come for Bob, for "Sales" and for whoever reads in S1. He is a guest there perhaps, so his word lies in his own account.
#[test]
fn a_key_that_has_come_is_told_to_whoever_opens_it() {
    let group = Memory::new();
    let bob = MemberId::from_bytes([1; 16]);
    let sales = Circle::Group(UserGroupId::from_bytes([4; 16]));
    let at = KeysAt::Space { space: S1 };
    let comes = |account, to: KeyPeople| {
        let subject = EventSubject::KeyArrived { at, to };
        group.says(account, EventKind::KeyArrived, subject, to.audience())
    };
    comes(BERT, KeyPeople::Person(bob));
    comes(ANNA, KeyPeople::Circle(sales));
    comes(ANNA, KeyPeople::Readers(S1));
    let seen = |scope| {
        let page = read(&group, scope, 0);
        assert_eq!(news(&page), [News::KeyArrived { at }]);
        (page.items[0].whom, page.items[0].sees)
    };
    let sees = Sees::Readers(S1);
    let bobs = Whom::Devices(Audience::MemberDevices(bob));
    assert_eq!(seen(Scope::Account(BERT)), (bobs, sees));
    assert_eq!(seen(Scope::Account(ANNA)), (Whom::Circle(sales), sees));
    assert_eq!(seen(Scope::Space(S1)), (Whom::Listeners, sees));
}

#[test]
fn an_account_that_is_gone_leaves_no_row() {
    let group = Memory::new();
    for device in 0..=ENDED_MOST {
        device_is_out(&group, device);
    }
    group.says(ANNA, EventKind::LogAppended, EventSubject::Space(S1), ALL);
    group.head(ANNA, S1, 1);
    let policy = EventSubject::Policy(PolicyEpoch::new(1));
    group.says(BERT, EventKind::PolicyChanged, policy, ALL);
    group.0.with_db(|db| forget(&db.conn, &ANNA)).unwrap();
    for scope in [Scope::Account(ANNA), Scope::Space(S1)] {
        assert_eq!(news(&read(&group, scope, 0)), []);
    }
    assert_eq!(news(&read(&group, Scope::Account(BERT), 0)).len(), 1);
}

/// It is written in the transaction of the entry. When that is given up, the row was never there.
#[test]
fn a_row_is_there_together_with_its_entry_or_not_at_all() {
    let group = Memory::new();
    group.0.with_db(|db| {
        let tx = db.conn.unchecked_transaction().unwrap();
        let event = azlin_registry::events::DerivedEvent {
            kind: EventKind::PolicyChanged,
            account: ANNA,
            subject: EventSubject::Policy(PolicyEpoch::new(1)),
            audience: ALL,
            index: LogIndex::new(1),
        };
        super::write(&tx, &[event]).unwrap();
        tx.rollback().unwrap();
    });
    assert_eq!(news(&read(&group, Scope::Account(ANNA), 0)), []);
}

/// A damaged row is an error, and never "no changes".
#[test]
fn a_row_that_cannot_be_read_is_not_silence() {
    let group = Memory::new();
    key_is_new(&group, S1, 2);
    group.head(ANNA, S1, 1);
    let wanted = |scope| Wanted {
        scope,
        owner: ANNA,
        from: LogIndex::ZERO,
        parts: Parts::ALL,
    };
    group.0.with_db(|db| {
        db.conn.execute("update feed set news = x'00'", []).unwrap();
        assert!(page(db, &wanted(Scope::Account(ANNA))).is_err());
        assert!(page(db, &wanted(Scope::Space(S1))).is_err());
        // the numbers of the heads come from the registry
        assert!(heads_in(db, &[(ANNA, S1)]).is_ok());
        db.conn
            .execute("update reg_sync_row set row = x'00'", [])
            .unwrap();
        assert!(heads_in(db, &[(ANNA, S1)]).is_err());
    });
}
