//! The head of a space. When a new one counts is decided by the registry, in the step in which it writes it, and has its
//! tests there (`azlin_registry::dispatch::sync`). Here is which order the node makes of a message, and what a device hears.

use std::ops::RangeInclusive;

use azlin_proto::contract4::native::Status;
use azlin_regbase::LeaderTime;
use azlin_registry::dispatch::sync::refused::HeadIs;
use azlin_registry::dispatch::sync::NoSync;
use azlin_registry::sync_rows::{
    HeadPlace, HeadRow, HeadStays, HeadWriter, KeptHeads as Kept, SpaceSync, SyncFact, SyncRow,
};
use azlin_registry::Change;
use azlin_seams::{ByteCount, Epoch, RestoreEpoch};
use azlin_wire::head::Header as _;
use azlin_wire::ids::{Again, HeadHash, HeadNumber};
use azlin_wire::refuse::{Conflict, Forbidden, Lost, Refusal, WhyForbidden, WhyWait};
use azlin_wire::values::{HeadCount, List};
use azlin_wire::verbs::{Expected, Heads, Rest, Writer};

use super::super::session::Guest;
use super::super::test_bed::*;
use super::*;
use crate::util::logging::{tap, tapped};

/// The kind of the entry that brings an order to the registry.
const ORDER: &str = "Registry";

fn number(number: u64) -> HeadNumber {
    HeadNumber::new(number).unwrap()
}

fn hash(number: u64) -> HeadHash {
    HeadHash::from_bytes([u8::try_from(number).unwrap(); 48])
}

/// The bytes of a head. The node cannot read them.
fn value(number: u64) -> Vec<u8> {
    format!("the head {number}").into_bytes()
}

fn place(at: u64) -> HeadPlace {
    HeadPlace {
        number: number(at),
        hash: hash(at),
        time: LeaderTime::from_secs(NOW),
    }
}

fn at(at: u64) -> HeadNow {
    HeadNow::At {
        number: number(at),
        hash: hash(at),
        restores: RestoreEpoch::ZERO,
    }
}

const NEVER: HeadNow = HeadNow::Never {
    restores: RestoreEpoch::ZERO,
};

/// This server has read these heads of the space of Alice, and the last one is the newest.
fn has_read(bed: &Bed, heads: RangeInclusive<u64>) {
    let (oldest, newest) = (*heads.start(), *heads.end());
    let row = |fact| {
        Change::PutSyncRow(SyncRow {
            account: ALICE,
            fact,
        })
    };
    let kept = Kept {
        oldest: number(oldest),
        newest: place(newest),
    };
    let now = SpaceSync {
        heads: Some(kept),
        ..SpaceSync::EMPTY
    };
    let heads = heads.map(|head| HeadRow {
        at: place(head),
        writer: HeadWriter::Device(LAPTOP),
        key_epoch: Epoch::new(1).unwrap(),
        restores: RestoreEpoch::ZERO,
        restored: None,
        locked: None,
        stays: if head == newest {
            HeadStays::Newest
        } else {
            HeadStays::Until(LeaderTime::from_secs(NOW + HOUR))
        },
        value: value(head),
    });
    let heads = heads.map(|head| row(SyncFact::Head(HERS, head)));
    let rows: Vec<Change> = heads.chain([row(SyncFact::Now(HERS, now))]).collect();
    bed.desk.around().registry.seed(&rows);
}

fn get(newest: Newest) -> HeadGet {
    HeadGet {
        space: HERS,
        newest,
    }
}

fn set(expected: Expected) -> HeadSet {
    HeadSet {
        space: HERS,
        expected,
        key_epoch: Epoch::new(1).unwrap(),
    }
}

/// The body of `head_set`: the head with this number, whose entry has the hash of `entry`.
fn body(number: u64, entry: &[u8]) -> NewHead {
    new_head(&value(number), &part(&format!("log/{number}")), entry)
}

async fn sends(bed: &Bed, guest: &Guest, new: &NewHead) -> Got {
    let body = new.encode().unwrap();
    bed.ask(guest, set(Expected::Never), &body).await
}

/// The registry took it.
fn taken(at: u64) -> SyncReply {
    SyncReply::Head(HeadDone {
        again: Again::Now,
        at: place(at),
    })
}

/// RED when the order says another account, space or device than those of the credential: the history of a folder then
/// names somebody who did not write there.
#[tokio::test]
async fn a_new_head_becomes_an_order_of_the_one_who_sent_it() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let new = body(1, b"an entry");
    bed.desk.will_say(taken(1));
    let got = sends(&bed, &laptop, &new).await.done::<HeadSetAnswer>();
    assert_eq!((got.number, got.hash), (number(1), hash(1)));
    assert_eq!((got.again, got.time.as_secs()), (Again::Now, NOW));
    let may_lose = MayLose::OneServer;
    assert_eq!(got.pieces, Pieces::Home { may_lose });

    let who = laptop.session().unwrap().known.who;
    let order = SyncCmd::HeadSet(Set {
        account: ALICE,
        by: HeadBy {
            account: ALICE,
            member: who.member,
            device: LAPTOP,
        },
        ask: set(Expected::Never),
        new,
    });
    assert_eq!(bed.desk.sync_orders(), [order]);
}

/// Another device was faster. RED when the refusal comes without the head that is there: the device then needs one more
/// question before it can put its change on top.
#[tokio::test]
async fn whoever_was_too_late_gets_the_head_that_is_there() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let new = body(5, b"an entry");
    for (there, now, hears) in [
        (Some((number(4), hash(4))), at(4), value(4)),
        (None, NEVER, vec![]),
    ] {
        bed.desk.will_say(SyncReply::No(NoSync::OtherHead(HeadIs {
            restores: RestoreEpoch::ZERO,
            at: there,
            value: hears.clone(),
        })));
        let got = sends(&bed, &laptop, &new).await;
        let with = Lost::Head { head: now };
        assert_eq!(got.refused(), Conflict { with }.into());
        assert_eq!(got.body, hears);
    }
}

/// The history says for each head which device wrote it, and an app has none. RED when an app gets one in with the right to
/// write alone.
#[tokio::test]
async fn an_app_puts_no_head() {
    let bed = Bed::new();
    let app = bed.alice().await;
    let got = sends(&bed, &app, &body(1, b"an entry")).await;
    let why = WhyForbidden::Role;
    assert_eq!(got.refused(), Forbidden { why }.into());
    assert!(bed.desk.sync_orders().is_empty());
}

/// RED when "nothing was done" is said of a head that may count: the device then builds the same change a second time.
#[tokio::test]
async fn a_head_that_may_count_is_never_called_not_done() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let new = body(1, b"an entry");
    for lost in [Fault::LostAfter(ORDER), Fault::LostBefore(ORDER)] {
        bed.desk.around().fault = Some(lost);
        bed.desk.will_say(taken(1));
        let got = sends(&bed, &laptop, &new).await;
        assert_eq!(got.waits(), WhyWait::Node, "{lost:?}");
        bed.desk.around().replies.clear();
    }
    // nobody leads the group, so nothing was logged, and nothing will be
    bed.desk.around().fault = Some(Fault::NoLeader);
    let got = sends(&bed, &laptop, &new).await;
    assert_eq!(got.waits(), WhyWait::TooFew);
}

/// The group takes the order and says nothing. RED when the device waits longer than it is told to, or hears that nothing
/// was done.
#[tokio::test]
async fn a_group_that_says_nothing_keeps_nobody_waiting() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let new = body(1, b"an entry").encode().unwrap();
    bed.desk.around().fault = Some(Fault::Silent(ORDER));
    let got = bed.ask_late(&laptop, set(Expected::Never), &new).await;
    assert_eq!(got.waits(), WhyWait::Node);
    bed.desk.speak();
}

/// The head stands, and nobody knows how safe its entry is. RED when that is an error, because the device then sends the
/// head again, or when it is "at home", because it then frees its own copy.
#[tokio::test]
async fn a_head_whose_pieces_nobody_knows_is_done_and_not_at_home() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    bed.desk.around().fault = Some(Fault::NoRows);
    bed.desk.will_say(taken(1));
    let got = sends(&bed, &laptop, &body(1, b"an entry")).await;
    assert_eq!(got.done::<HeadSetAnswer>().pieces, UNKNOWN);

    bed.desk.around().fault = None;
    let may_lose = MayLose::TwoServers;
    bed.desk.around().pieces = Pieces::NotHome { may_lose };
    bed.desk.will_say(taken(2));
    let got = sends(&bed, &laptop, &body(2, b"another one")).await;
    let pieces = got.done::<HeadSetAnswer>().pieces;
    assert_eq!(pieces, Pieces::NotHome { may_lose });
}

/// RED when the better of two answers counts.
#[test]
fn the_entry_that_is_the_least_safe_counts() {
    let home = |may_lose| Pieces::Home { may_lose };
    let away = |may_lose| Pieces::NotHome { may_lose };
    let (one, two) = (MayLose::OneServer, MayLose::TwoServers);
    assert_eq!(worse(home(two), home(one)), home(one));
    assert_eq!(worse(home(one), away(two)), away(one));
    assert_eq!(worse(away(two), home(two)), away(two));
}

/// Somebody deletes in a full account and makes room with it, and that is a new head. RED when it is counted as a file.
#[tokio::test]
async fn a_full_account_takes_a_head_and_no_file() {
    let bed = Bed::new();
    let (laptop, bytes) = (bed.laptop().await, pack(1_000));
    bed.desk.change(&ALICE, |row| row.quota = ByteCount::new(1));
    let got = bed.ask(&laptop, bed.put(HERS, &bytes), &bytes).await;
    assert_eq!(got.status(), Status::QuotaExceeded);
    bed.desk.will_say(taken(1));
    let got = sends(&bed, &laptop, &body(1, b"an entry")).await;
    assert_eq!(got.status(), Status::Ok);
}

/// RED when a body that nobody can read, or whose list of files contradicts itself, gets to the registry.
#[tokio::test]
async fn a_body_that_is_no_head_orders_nothing() {
    let bed = Bed::new();
    let laptop = bed.laptop().await;
    let new = body(1, b"an entry");
    let twice = [new.needs.as_slice(), new.needs.as_slice()].concat();
    let twice = NewHead {
        needs: List::new(twice).unwrap(),
        ..new.clone()
    };
    let free_and_needed = NewHead {
        freed: new.needs.clone(),
        ..new.clone()
    };
    let long = vec![0; usize::try_from(NewHead::MOST).unwrap() + 1];
    let good = new.encode().unwrap();
    for wrong in [
        long,
        good[..good.len() - 1].to_vec(),
        twice.encode().unwrap(),
        free_and_needed.encode().unwrap(),
    ] {
        let got = bed.ask(&laptop, set(Expected::Never), &wrong).await;
        assert_eq!(got.status(), Status::BadRequest);
    }
    assert!(bed.desk.sync_orders().is_empty());
}

#[tokio::test]
async fn the_newest_head_is_the_one_that_is_shown() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let got = bed.ask(&alice, get(Newest::Never), b"").await;
    let told = got.done::<HeadGetAnswer>();
    assert_eq!((told.head, told.seen), (NEVER, Seen::Leader));
    assert!(got.body.is_empty());

    has_read(&bed, 1..=3);
    let got = bed.ask(&alice, get(Newest::Never), b"").await;
    let told = got.done::<HeadGetAnswer>();
    assert_eq!((told.head, told.seen), (at(3), Seen::Leader));
    assert_eq!(got.body, value(3));
}

/// Without a leader this server shows what it has and says so. RED when it says "that is the newest one", or when it shows
/// an older head than the device has seen: a slow server then looks like one whose files went back.
#[tokio::test]
async fn a_server_that_cannot_ask_the_leader_says_that_there_may_be_a_newer_one() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    has_read(&bed, 1..=3);
    bed.desk.around().fault = Some(Fault::NoLeader);
    let seen = |seen| Newest::Head {
        number: number(seen),
    };
    for newest in [Newest::Never, seen(2), seen(3)] {
        let got = bed.ask(&alice, get(newest), b"").await;
        let told = got.done::<HeadGetAnswer>();
        assert_eq!((told.head, told.seen), (at(3), Seen::MaybeOld));
    }
    let got = bed.ask(&alice, get(seen(4)), b"").await;
    assert_eq!(got.status(), Status::Lagging);
}

/// The leader has head 3, and a program says again and again that it has seen head 900. RED when each question brings a line into the log.
#[tokio::test]
async fn a_client_that_has_seen_a_newer_head_is_told_of_once_a_minute() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    has_read(&bed, 1..=3);
    tap();
    for _ in 0..3 {
        let newest = Newest::Head {
            number: number(900),
        };
        let got = bed.ask(&alice, get(newest), b"").await;
        assert_eq!(got.done::<HeadGetAnswer>().head, at(3));
    }
    let told = tapped().into_iter();
    let told = told.filter(|event| event.message.contains("a newer head"));
    assert_eq!(told.count(), 1);
}

/// RED when a server that may not have read everything signs that a space has no files: a new laptop then begins with an empty
/// folder where 300 files are.
#[test]
fn only_the_newest_state_is_signed_as_never() {
    assert!(signs_never(NEVER, Seen::Leader));
    assert!(!signs_never(NEVER, Seen::MaybeOld));
    for seen in [Seen::Leader, Seen::MaybeOld] {
        assert!(!signs_never(at(3), seen));
    }
}

/// RED when a node that cannot read says "nobody has written one yet": the device then begins the space anew.
#[tokio::test]
async fn a_head_that_cannot_be_read_is_not_never() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    has_read(&bed, 1..=1);
    bed.desk.around().fault = Some(Fault::NoRows);
    let got = bed.ask(&alice, get(Newest::Never), b"").await;
    assert_eq!(got.status(), Status::RetryAfter);
}

fn list(from: u64, most: u64) -> HeadList {
    HeadList {
        space: HERS,
        from: number(from),
        most: HeadCount::new(most).unwrap(),
    }
}

/// RED when a head is missing where one part ends and the next one begins, or when the ones that are gone look as if they
/// never were.
#[tokio::test]
async fn the_old_heads_come_in_parts() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    let got = bed.ask(&alice, list(1, 5), b"").await;
    let told = got.done::<HeadListAnswer>();
    assert_eq!((told.kept, told.rest), (KeptHeads::Never, Rest::End));

    // the first one was too old and is gone
    has_read(&bed, 2..=5);
    let kept = KeptHeads::From {
        oldest: number(2),
        newest: number(5),
    };
    for (from, most, heads, rest) in [
        (1, 2, 2..=3, Rest::More),
        (4, 1, 4..=4, Rest::More),
        (4, 2, 4..=5, Rest::End),
        (5, 9, 5..=5, Rest::End),
    ] {
        let got = bed.ask(&alice, list(from, most), b"").await;
        let told = got.done::<HeadListAnswer>();
        assert_eq!((told.kept, told.rest), (kept, rest), "from {from}");
        let read = Heads::decode(&got.body).unwrap().heads.into_vec();
        let read: Vec<_> = read
            .into_iter()
            .map(|head| (head.number, head.writer, head.value.as_bytes().to_vec()))
            .collect();
        let writer = Writer::Device { device: LAPTOP };
        let wanted = heads.map(|head| (number(head), writer, value(head)));
        assert_eq!(read, wanted.collect::<Vec<_>>(), "from {from}");
    }
}

/// Whoever lost the answer to his `head_set` looks here whether it happened. RED when a server that may be behind answers
/// "it is not there".
#[tokio::test]
async fn an_old_list_of_heads_is_no_answer() {
    let bed = Bed::new();
    let alice = bed.alice().await;
    has_read(&bed, 1..=1);
    bed.desk.around().fault = Some(Fault::NoLeader);
    let got = bed.ask(&alice, list(1, 5), b"").await;
    assert_eq!(got.waits(), WhyWait::TooFew);
}
