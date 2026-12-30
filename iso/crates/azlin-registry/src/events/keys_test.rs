//! A sealed key that comes is told to whoever opens it, and one that does not open to whoever may bring another. The keys, the groups and the team are
//! real.

use azlin_contract::native::Right;
use azlin_keys::Epoch;
use azlin_seams::{ChainSeq, Hash48};
use azlin_teamlog::{Claim, NextGroupKey, Op};
use azlin_wire::values::List;
use azlin_wire::verbs::{NewWraps, WrappedKey};

use super::*;
use crate::check::tests::bed::{Bed as Rights, ANNA};
use crate::check::{About, Asker, Known, Places, Whether, Who, Yes};
use crate::damaged::{Room, Whose, Word};
use crate::dispatch::spaces::{adds::NewKeys, SpacesCmd};
use crate::dispatch::team_log::bed::*;
use crate::dispatch::team_log::AddsAs;
use crate::dispatch::tests::support::CHECKS;
use crate::dispatch::{apply_batch, By, Command, Entry};
use crate::entries::{EntryKey, EntryRow};
use crate::team_rows::TeamRowOf;
use crate::testkit::FaultyRead;

const AT: LogIndex = LogIndex::new(41);

const SALES_TEAM: UserGroupId = UserGroupId::from_bytes([1; 16]);
const EUROPE_TEAM: UserGroupId = UserGroupId::from_bytes([2; 16]);

/// Alice is the owner and has a laptop and a phone. Bob is a member. Both are in "Sales", which is a part of "Europe", and each of the two groups has
/// a key.
fn company() -> Bed {
    let mut bed = Bed::with_bob();
    let phone = bed.phone_comes(20);
    bed.must(AddsAs::Member, phone, 20);
    let below = Op::GroupCreate {
        group: SALES_TEAM,
        parent: Some(EUROPE_TEAM),
    };
    let key = |group, number| Op::GroupRekey {
        group,
        keys: NextGroupKey {
            epoch: Epoch::FIRST,
            public: bed.seal_public(number),
        },
    };
    let people = [
        new_group(2),
        below,
        into_group(1, ALICE),
        into_group(1, BOB),
    ];
    let keys = [key(SALES_TEAM, SALES), key(EUROPE_TEAM, EUROPE)];
    for (orders, now) in [(people.to_vec(), 30), (keys.to_vec(), 31)] {
        let orders = orders.into_iter().map(|op| says(ALICES_LAPTOP, op));
        let change = bed.change(orders.collect(), Vec::new(), now);
        bed.must(AddsAs::Member, change, now);
    }
    bed
}

fn row(bed: &Bed, wrap: &WrappedKey, called: Called) -> Change {
    let key = TeamKey {
        of: TeamKeyOf::try_from(wrap.of).expect("a key of the team"),
        place: wrap.place(),
        envelope: wrap.envelope.clone(),
        called,
    };
    Change::PutTeamRow(TeamRowOf {
        account: bed.account,
        fact: TeamFact::Key(key),
    })
}

/// What is told of the next order, which then counts.
fn next(bed: &mut Bed, changes: &[Change]) -> Vec<EventSubject> {
    let events = of_the_team(&bed.fx.reg, &Forgets, changes, at(100), AT);
    bed.fx.reg.seed(changes);
    let subjects = events.expect("the store answers").into_iter().map(|event| {
        assert_eq!((event.account, event.index), (bed.account, AT));
        let (kind, people) = match event.subject {
            EventSubject::KeyArrived { to, .. } => (EventKind::KeyArrived, to),
            EventSubject::KeyAwaited { from, .. } => (EventKind::KeyAwaited, from),
            ref other => panic!("another event: {other:?}"),
        };
        assert_eq!((event.kind, event.audience), (kind, people.audience()));
        event.subject
    });
    subjects.collect()
}

fn comes_for(bed: &Bed, to: KeyPeople) -> EventSubject {
    let account = bed.account;
    EventSubject::KeyArrived {
        at: KeysAt::Account { account },
        to,
    }
}

fn waited_for_by(bed: &Bed, from: KeyPeople) -> EventSubject {
    let account = bed.account;
    EventSubject::KeyAwaited {
        at: KeysAt::Account { account },
        from,
    }
}

/// What stands beside a wrap when a phone has called it damaged, and what stands there when a laptop has brought another one.
fn damaged_and_renewed() -> (Called, Called) {
    let word = Called::Never.damaged(device(ALICES_PHONE), at(50));
    let Word::Noted(damaged) = word else {
        panic!("{word:?}");
    };
    let room = damaged.room_for(device(ALICES_LAPTOP), Whose::OfAPerson);
    let Room::Open(renewed) = room else {
        panic!("{room:?}");
    };
    (damaged, renewed)
}

/// RED when an event names another reader or another bringer than the rules by which such a key is taken.
#[test]
fn a_key_is_told_to_its_reader_and_a_damaged_one_to_whoever_may_bring_another() {
    let mut bed = company();
    let (damaged, renewed) = damaged_and_renewed();
    let (alice, bob) = (
        KeyPeople::Person(member(ALICE)),
        KeyPeople::Person(member(BOB)),
    );
    let names = bed.names_key();
    let cases = [
        // the key of the person for her phone
        (
            bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::MemberKey, 1, ALICES_PHONE),
            alice,
            alice,
        ),
        (
            bed.wrap_of_names(ALICES_LAPTOP, &names, BOB),
            bob,
            KeyPeople::Circle(Circle::Staff),
        ),
        (
            bed.wrap_of_group(ALICES_LAPTOP, SALES_TEAM, SALES, BOB),
            bob,
            KeyPeople::Circle(Circle::Group(SALES_TEAM)),
        ),
        // everybody in "Sales" opens this one, so no member alone may replace it
        (
            bed.wrap_of_group(ALICES_LAPTOP, EUROPE_TEAM, EUROPE, SALES),
            KeyPeople::Circle(Circle::Group(SALES_TEAM)),
            KeyPeople::Circle(Circle::AdminsInGroup(EUROPE_TEAM)),
        ),
    ];
    for (wrap, reader, bringer) in cases {
        let of = wrap.of;
        let [never, damaged, renewed] =
            [Called::Never, damaged, renewed].map(|called| [row(&bed, &wrap, called)]);
        bed.fx.reg.seed(&never);
        assert_eq!(next(&mut bed, &never), [], "{of:?}");
        let waits = waited_for_by(&bed, bringer);
        assert_eq!(next(&mut bed, &damaged), [waits], "{of:?}");
        assert_eq!(next(&mut bed, &damaged), [], "{of:?}");
        let came = comes_for(&bed, reader);
        assert_eq!(next(&mut bed, &renewed), [came], "{of:?}");
        assert_eq!(next(&mut bed, &renewed), [], "{of:?}");
    }
}

/// Bob has joined, and nobody who has the keys was at a computer. RED when this is told to nobody: then he reads no name and no file of "Sales" until
/// his laptop asks again.
#[test]
fn several_keys_for_one_person_are_told_once_and_an_entry_tells_for_itself() {
    let wraps = |bed: &Bed| {
        let names = bed.names_key();
        [
            bed.wrap_of_names(ALICES_LAPTOP, &names, BOB),
            bed.wrap_of_group(ALICES_LAPTOP, SALES_TEAM, SALES, BOB),
        ]
        .map(|wrap| row(bed, &wrap, Called::Never))
    };
    let mut bed = company();
    let keys = wraps(&bed);
    let bob = comes_for(&bed, KeyPeople::Person(member(BOB)));
    assert_eq!(next(&mut bed, &keys), [bob]);

    let mut bed = company();
    let account = bed.account;
    let key = EntryKey {
        log: LogOf::Team,
        seq: ChainSeq::new(99),
    };
    let entry = Change::AddEntry(EntryRow {
        account,
        key,
        time: at(100),
        hash: Hash48::from_bytes([1; 48]),
        entry: vec![1],
    });
    let [names, sales] = wraps(&bed);
    // only what is told is looked at: the entry itself is no real one
    let events = of_the_team(&bed.fx.reg, &Forgets, &[entry, names, sales], at(100), AT);
    assert_eq!(events.expect("the store answers"), []);
}

/// The whole way of an order: Alice's laptop brings Bob the key of the names, and the server that applies the entry has the event for his devices. RED
/// when nobody looks at the keys of the team behind an order.
#[test]
fn whoever_brings_a_key_with_an_order_makes_the_event() {
    let mut bed = company();
    let account = bed.account;
    let who = Who {
        account,
        member: member(ALICE),
        device: Some(device(ALICES_LAPTOP)),
    };
    let names = bed.names_key();
    let wrap = bed.wrap_of_names(ALICES_LAPTOP, &names, BOB);
    let brings = SpacesCmd::KeysAdd(NewKeys {
        account,
        member: who.member,
        device: device(ALICES_LAPTOP),
        keys: NewWraps {
            keys: List::new(vec![wrap]).expect("one key"),
            damaged: List::new(Vec::new()).expect("no place"),
        },
    });
    let known = Known {
        who,
        ..Rights::new().known(ANNA)
    };
    let whether = Whether {
        asker: Asker::Known(Box::new(known)),
        right: Right::Own,
        about: About::Account,
    };
    let yes = Yes {
        owner: Some(account),
        space: None,
        places: Places::default(),
    };
    let by = By::Asked {
        whether: &whether,
        yes: &yes,
    };
    let entry = Entry {
        ctx: bed.fx.ctx(AT.get(), at(100).as_secs()),
        checks: &CHECKS,
    };
    let order = [Command::Spaces(brings)];
    let done = apply_batch(&mut bed.fx.reg, &entry, by, &order).expect("the store answers");
    let [one] = done.as_slice() else {
        panic!("one order, one answer: {done:?}");
    };
    let bob = KeyPeople::Person(member(BOB));
    let told = arrived(account, KeysAt::Account { account }, bob, AT);
    assert_eq!(one.events, [told], "{:?}", one.answer);
}

/// The key on Alice's paper is for the day on which she has lost everything. No device waits for it.
#[test]
fn a_key_for_the_paper_is_told_to_nobody() {
    let mut bed = company();
    let (damaged, _) = damaged_and_renewed();
    let wrap = bed.wrap(ALICES_LAPTOP, ALICE, WrapKind::Recovery, 1, ALICES_PAPER);
    for called in [Called::Never, damaged] {
        let change = [row(&bed, &wrap, called)];
        assert_eq!(next(&mut bed, &change), [], "{called:?}");
    }
}

#[test]
fn rows_that_cannot_be_read_are_no_reason_to_say_less() {
    let bed = company();
    let wrap = bed.wrap_of_group(ALICES_LAPTOP, SALES_TEAM, SALES, BOB);
    let change = [row(&bed, &wrap, Called::Never)];
    let mut reads = 0;
    loop {
        reads += 1;
        let rows = FaultyRead::new(bed.fx.reg.clone(), reads);
        let events = of_the_team(&rows, &Forgets, &change, at(100), AT);
        if rows.calls() < reads {
            assert_eq!(events.expect("no read has failed").len(), 1);
            break;
        }
        assert!(events.is_err(), "read {reads}");
    }
    assert!(reads > 2, "the row, and the log of the team");
}

fn is_in(bed: &Bed, circle: Circle, who: u8, now: u64) -> Belongs {
    let has = circle.has(&bed.fx.reg, &Forgets, &bed.account, &member(who), at(now));
    has.expect("the store answers")
}

/// RED when somebody hears that a key is awaited which he does not have, or whoever has it does not hear.
#[test]
fn a_circle_has_the_people_whose_key_would_be_taken() {
    let bed = company();
    let team = bed.team(100);
    let keys = team.keys_now(at(100)).expect("the whole log was read");
    for who in [ALICE, BOB, MALLORY] {
        let id = member(who);
        for (circle, claim) in [
            (
                Circle::Group(SALES_TEAM),
                keys.claim_to_group(&id, &SALES_TEAM),
            ),
            (
                Circle::Group(EUROPE_TEAM),
                keys.claim_to_group(&id, &EUROPE_TEAM),
            ),
            (Circle::Staff, keys.claim_to_names(&id)),
        ] {
            let belongs = Belongs::from(claim == Claim::Yes);
            assert_eq!(is_in(&bed, circle, who, 100), belongs, "{who} {circle:?}");
            assert_eq!(belongs, Belongs::from(who != MALLORY), "{who} {circle:?}");
        }
    }
    let admins = Circle::AdminsInGroup(EUROPE_TEAM);
    assert_eq!(is_in(&bed, admins, ALICE, 100), Belongs::Yes);
    assert_eq!(is_in(&bed, admins, BOB, 100), Belongs::No);
}

/// Bob is suspended. From then on he hears of no key, neither of one that has come nor of one that somebody waits for.
#[test]
fn somebody_who_is_out_belongs_to_no_circle() {
    let mut bed = company();
    let out = Op::MemberSuspend {
        member: member(BOB),
    };
    let change = bed.change(vec![says(ALICES_LAPTOP, out)], Vec::new(), 40);
    bed.must(AddsAs::Member, change, 40);
    for circle in [
        Circle::Group(SALES_TEAM),
        Circle::Group(EUROPE_TEAM),
        Circle::Staff,
    ] {
        assert_eq!(is_in(&bed, circle, BOB, 100), Belongs::No, "{circle:?}");
        assert_eq!(is_in(&bed, circle, ALICE, 100), Belongs::Yes, "{circle:?}");
    }
}
