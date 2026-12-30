//! The head of a space.

use azlin_proto::contract4::native::Status;
use azlin_regbase::SpaceId;
use azlin_seams::Epoch;
use azlin_wire::refuse::{BadRequest, Conflict, Lost, Refusal, WhyBad, WhyWait};

use super::super::session::Guest;
use super::super::test_bed::*;
use super::*;

fn cas(expected: Expected) -> HeadSet {
    HeadSet {
        space: HERS,
        expected,
        key_epoch: Epoch::new(1).unwrap(),
    }
}

async fn read(bed: &Bed, guest: &Guest) -> (HeadNow, Vec<u8>) {
    let ask = HeadGet {
        space: HERS,
        newest: Newest::Never,
    };
    let got = bed.ask(guest, ask, b"").await;
    let told = got.done::<HeadGetAnswer>();
    assert_eq!(told.seen, Seen::Leader);
    (told.head, got.body)
}

fn hash(value: &[u8]) -> HeadHash {
    HeadValue::new(value.to_vec()).hash()
}

const NEVER: HeadNow = HeadNow::Never { restores: RESTORES };

fn at(number: u64, value: &[u8]) -> HeadNow {
    HeadNow::At {
        number: HeadNumber::new(number).unwrap(),
        hash: hash(value),
        restores: RESTORES,
    }
}

fn on(number: u64, value: &[u8]) -> Expected {
    Expected::Head {
        number: HeadNumber::new(number).unwrap(),
        hash: hash(value),
    }
}

fn conflict(head: HeadNow) -> Refusal {
    let with = Lost::Head { head };
    Conflict { with }.into()
}

#[tokio::test]
async fn a_head_begins_at_one_and_rises_by_one() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    assert_eq!(read(&bed, &alice).await, (NEVER, vec![]));
    let values: [&[u8]; 3] = [b"the first", b"the second", b"the third"];
    let mut expected = Expected::Never;
    for (value, number) in values.into_iter().zip(1..) {
        let got = bed.ask(&alice, cas(expected), value).await;
        let told = got.done::<HeadSetAnswer>();
        assert_eq!((told.number.get(), told.hash), (number, hash(value)));
        assert_eq!(told.time.as_secs(), NOW);
        let now = read(&bed, &alice).await;
        assert_eq!(now, (at(number, value), value.to_vec()));
        expected = on(number, value);
    }
}

/// Two devices build on the same head at the same time. RED when the metadata group does not compare the mark: the
/// later one then takes the place of the other, whose files are gone.
#[tokio::test]
async fn of_two_new_heads_exactly_one_wins() {
    let bed = Bed::new();
    let (alice, phone) = (bed.alice().await, bed.alice().await);
    let mut expected = Expected::Never;
    for number in 1..=5 {
        let (one, two) = (format!("{number} of one"), format!("{number} of two"));
        let (first, second) = tokio::join!(
            bed.ask(&alice, cas(expected), one.as_bytes()),
            bed.ask(&phone, cas(expected), two.as_bytes()),
        );
        let (winner, loser) = match (first.status(), second.status()) {
            (Status::Ok, Status::Conflict) => (one, second),
            (Status::Conflict, Status::Ok) => (two, first),
            both => panic!("{both:?}"),
        };
        let winner = winner.as_bytes();
        // the other one hears which head is there, and needs no further question to build on it
        assert_eq!(loser.refused(), conflict(at(number, winner)));
        assert_eq!(loser.body, winner);
        let now = read(&bed, &alice).await;
        assert_eq!(now, (at(number, winner), winner.to_vec()));
        expected = on(number, winner);
    }
}

/// RED when only the number is compared: after a restore the same number can stand for another head.
#[tokio::test]
async fn the_number_and_the_hash_both_have_to_be_right() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let value = b"the head that is there";
    let got = bed.ask(&alice, cas(Expected::Never), value).await;
    got.done::<HeadSetAnswer>();
    let before = bed.desk.entries();
    for expected in [
        Expected::Never,
        on(1, b"another one"),
        on(2, value),
        on(2, b"another one"),
    ] {
        let got = bed.ask(&alice, cas(expected), b"mine").await;
        assert_eq!(got.refused(), conflict(at(1, value)), "{expected:?}");
        assert_eq!(got.body, value);
    }
    assert_eq!(bed.desk.entries(), before, "something was written");

    // a space without a head has none to build on
    let bed = Bed::new();
    let alice = bed.alice().await;
    let got = bed.ask(&alice, cas(on(1, value)), b"mine").await;
    assert_eq!(got.refused(), conflict(NEVER));
    assert!(got.body.is_empty());
}

/// The answer of the metadata group got lost. The node finds out what became of the head and does not leave that to
/// the client. RED when it says "not now" about a head that is there: the device builds the same change twice.
#[tokio::test]
async fn a_lost_answer_is_looked_up() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    bed.desk.around().fault = Some(Fault::LostAfter("Commit"));
    let got = bed.ask(&alice, cas(Expected::Never), b"one").await;
    assert_eq!(got.done::<HeadSetAnswer>().number, HeadNumber::FIRST);
    let now = (at(1, b"one"), b"one".to_vec());
    assert_eq!(read(&bed, &alice).await, now);

    bed.desk.around().fault = Some(Fault::LostBefore("Commit"));
    let got = bed.ask(&alice, cas(on(1, b"one")), b"two").await;
    // it was handed to the group, so nobody promises that nothing was done
    assert_eq!(got.waits(), WhyWait::Node);
    assert_eq!(bed.desk.entries().last(), Some(&"SessionAbort"));
    assert_eq!(read(&bed, &alice).await, now);
    let got = bed.ask(&alice, cas(on(1, b"one")), b"two").await;
    assert_eq!(got.done::<HeadSetAnswer>().number.get(), 2);
}

/// While the group has no leader, or too few pieces of the old head can be read, nothing of a question is done, and
/// the client hears that. RED when it hears "it may have been done": it then says so to its user, also of a read.
#[tokio::test]
async fn with_too_few_servers_nothing_is_done_and_the_answer_says_so() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let got = bed.ask(&alice, cas(Expected::Never), b"one").await;
    got.done::<HeadSetAnswer>();
    let get = HeadGet {
        space: HERS,
        newest: Newest::Never,
    };
    let set = || cas(on(1, b"one"));

    bed.desk.around().fault = Some(Fault::NoLeader);
    let got = bed.ask(&alice, get.clone(), b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    let got = bed.ask(&alice, set(), b"two").await;
    assert_eq!(got.waits(), WhyWait::TooFew);

    // the leader goes between the bytes and their commit
    bed.desk.around().fault = Some(Fault::NoLeaderFor("Commit"));
    let got = bed.ask(&alice, set(), b"two").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    let last = bed.desk.entries().pop();
    assert_eq!(last, Some("SessionAbort"), "the bytes keep their room");
    bed.desk.around().fault = None;
    assert_eq!(read(&bed, &alice).await, (at(1, b"one"), b"one".to_vec()));

    bed.desk.break_disks();
    let got = bed.ask(&alice, get, b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
    let got = bed.ask(&alice, set(), b"two").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
}

/// The new head counts, its answer gets lost, and then the group has no leader, so the node cannot look. RED when it
/// says "nothing was done": the client then sends the same change again without a look, on a head that is gone.
#[tokio::test]
async fn a_head_that_may_count_is_never_called_not_done() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    bed.desk.around().fault = Some(Fault::LostAfterThenNoLeader("Commit"));
    let got = bed.ask(&alice, cas(Expected::Never), b"one").await;
    assert_eq!(got.waits(), WhyWait::Node);
    bed.desk.around().fault = None;
    assert_eq!(read(&bed, &alice).await, (at(1, b"one"), b"one".to_vec()));
}

/// RED when a node that cannot read says "nobody has written one yet": the device then begins the space anew.
#[tokio::test]
async fn a_head_that_cannot_be_read_is_not_never() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let got = bed.ask(&alice, cas(Expected::Never), b"one").await;
    got.done::<HeadSetAnswer>();
    let ask = HeadGet {
        space: HERS,
        newest: Newest::Never,
    };
    bed.desk.around().fault = Some(Fault::NoRows);
    let got = bed.ask(&alice, ask.clone(), b"").await;
    assert_eq!(got.status(), Status::RetryAfter);
    let got = bed.ask(&alice, cas(on(1, b"one")), b"two").await;
    assert_eq!(got.status(), Status::RetryAfter);

    bed.desk.around().fault = None;
    bed.desk.break_disks();
    let got = bed.ask(&alice, ask, b"").await;
    assert_eq!(got.status(), Status::RetryAfter);
}

/// RED when the limit is judged after the bytes were kept, or when an empty head is taken: it looks like none.
#[tokio::test]
async fn a_head_has_a_length() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let long = vec![1; HEAD_MOST as usize + 1];
    for (value, why) in [(&long[..], WhyBad::TooLong), (&long[..0], WhyBad::Body)] {
        let got = bed.ask(&alice, cas(Expected::Never), value).await;
        assert_eq!(got.refused(), BadRequest { why }.into());
    }
    assert!(bed.desk.entries().is_empty());
    let got = bed.ask(&alice, cas(Expected::Never), &long[1..]).await;
    assert_eq!(got.status(), Status::Ok);
}

/// RED when the space is not in the place of the head.
#[tokio::test]
async fn each_space_has_a_head_of_its_own() {
    let bed = Bed::new();
    let all = azlin_creds::AppPerms::READ.union(azlin_creds::AppPerms::WRITE);
    let another = SpaceId::from_bytes([3; 16]);
    let alice = bed.authority.app(ALICE, &[(HERS, all), (another, all)]);
    let alice = bed.guest(&alice).await;
    let there = HeadSet {
        space: another,
        ..cas(Expected::Never)
    };
    let got = bed.ask(&alice, there, b"over there").await;
    got.done::<HeadSetAnswer>();
    assert_eq!(read(&bed, &alice).await, (NEVER, vec![]));
}
