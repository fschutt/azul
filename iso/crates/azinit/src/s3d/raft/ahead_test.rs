//! What a message of the leader says about the future, held against the log of this server.

use openraft::CommittedLeaderId;

use super::*;

/// Entry `index` of the leader of `term`.
fn id(term: u64, index: u64) -> LogId<u64> {
    LogId::new(CommittedLeaderId::new(term, 2), index)
}

fn timed(term: u64, index: u64, secs: u64) -> Timed {
    Timed {
        id: id(term, index),
        time: LeaderTime::from_secs(secs),
    }
}

/// What the leader sends after entry `after`.
fn sent(after: Option<LogId<u64>>, entries: &[Timed], counts: Option<LogId<u64>>) -> Sent {
    Sent {
        after,
        entries: entries.to_vec(),
        counts,
    }
}

/// By the clock of this server it is 100.
fn is_ahead(time: LeaderTime) -> Ahead {
    match time.as_secs().saturating_sub(100) {
        0 => Ahead::No,
        by => Ahead::By(Millis::new(by * 1000)),
    }
}

/// RED when an entry that counts is held against the clock, or when an earlier entry of the future hides a later one.
#[test]
fn the_new_entry_that_lies_furthest_in_the_future_is_found() {
    let entries = [
        timed(5, 7, 900),
        timed(5, 8, 150),
        timed(5, 9, 160),
        timed(5, 10, 0),
    ];
    let message = sent(Some(id(5, 6)), &entries, Some(id(5, 7)));
    let furthest = message.furthest(is_ahead);
    assert_eq!(furthest, Some((timed(5, 9, 160), Millis::new(60_000))));
    assert_eq!(message.counted(), LeaderTime::from_secs(900));
    let all_count = sent(Some(id(5, 6)), &entries, Some(id(5, 10)));
    assert_eq!(all_count.furthest(is_ahead), None);
    assert_eq!(sent(None, &[], None).furthest(is_ahead), None);
}

/// RED when an entry of the own log that the leader does not have says how far both are.
#[test]
fn both_logs_are_the_same_up_to_where_they_meet() {
    let own = [timed(5, 6, 140), timed(5, 7, 0), timed(5, 8, 170)];
    let up_to = |secs| Meets::UpTo(LeaderTime::from_secs(secs));
    // 7 has no time, so the one of 6 is the latest
    let next = [timed(6, 8, 170)];
    assert_eq!(
        sent(Some(id(5, 7)), &next, None).meets(None, &own),
        up_to(140)
    );
    // the leader sends 8 again
    let again = [timed(5, 8, 170), timed(6, 9, 170)];
    assert_eq!(
        sent(Some(id(5, 7)), &again, None).meets(None, &own),
        up_to(170)
    );
    // its 7 is another one
    let other = sent(Some(id(4, 7)), &next, None);
    assert_eq!(other.meets(None, &own), Meets::Nowhere);
    // the entry before the message counts, and is in no log any more
    let long_ago = sent(Some(id(5, 5)), &[timed(6, 6, 170)], None);
    assert_eq!(long_ago.meets(Some(id(5, 5)), &own), up_to(0));
}

/// RED when an entry of the message is not looked up in the own log, or the entry before it.
#[test]
fn the_own_entries_beside_the_message_are_read() {
    let numbers = |after: Option<u64>, first: u64, last: u64| {
        let entries: Vec<Timed> = (first..=last).map(|index| timed(5, index, 1)).collect();
        sent(after.map(|index| id(5, index)), &entries, None).numbers()
    };
    assert_eq!(numbers(None, 0, 3), 0..4);
    assert_eq!(numbers(Some(9), 10, 12), 0..13);
    assert_eq!(numbers(Some(999), 1000, 1063), 936..1064);
}
