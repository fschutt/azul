//! What a server remembers of the times in its log.

use azlin_timeguard::Sure;
use openraft::{CommittedLeaderId, Entry, Vote};

use super::super::tests::put;
use super::*;

/// Entry `index` of the leader of `term`.
fn id(term: u64, index: u64) -> LogId<u64> {
    LogId::new(CommittedLeaderId::new(term, 2), index)
}

/// The leader of `term` sends one entry after another from `first` on. A time of 0: that entry has none.
fn sent(term: u64, after: Option<LogId<u64>>, first: u64, times: &[u64]) -> Sent {
    let entry = |(index, at): (u64, &u64)| Entry {
        log_id: id(term, index),
        payload: match i64::try_from(*at).unwrap() {
            0 => EntryPayload::Blank,
            at => {
                let mut request = put("k", 0);
                request.stamp(at, Sure::NotAgreed);
                EntryPayload::Normal(request)
            }
        },
    };
    Sent::of(&AppendEntriesRequest {
        vote: Vote::new_committed(term, 2),
        prev_log_id: after,
        entries: (first..).zip(times).map(entry).collect(),
        leader_commit: None,
    })
}

fn at(secs: u64) -> LeaderTime {
    LeaderTime::from_secs(secs)
}

/// RED when the server forgets the latest time because the last entry has none or an earlier one, or because a message brings no entry.
#[test]
fn the_latest_time_is_kept_from_message_to_message() {
    let first = sent(5, None, 0, &[40, 0, 30]);
    let taken = Taken::default().after(&first, &AppendEntriesResponse::Success);
    let entry = id(5, 2);
    assert_eq!(
        taken,
        Taken::UpTo {
            entry,
            time: at(40)
        }
    );
    let only_a_word = sent(5, Some(entry), 3, &[]);
    assert_eq!(
        taken.after(&only_a_word, &AppendEntriesResponse::Success),
        taken
    );
    let next = sent(5, Some(entry), 3, &[0]);
    assert_eq!(taken.before(&next), at(40));
    let taken = taken.after(&next, &AppendEntriesResponse::Success);
    // the leader heard no answer and sends the last two again, with a new one
    let again = sent(5, Some(id(5, 1)), 2, &[30, 0, 40]);
    assert_eq!(taken.before(&again), at(40));
}

/// Another leader writes over an entry of tomorrow that never counted. RED when that entry still lets others of tomorrow in.
#[test]
fn an_entry_that_was_replaced_says_nothing() {
    let taken = Taken::default().after(
        &sent(5, None, 0, &[10, 90_000]),
        &AppendEntriesResponse::Success,
    );
    let other = sent(6, Some(id(5, 0)), 1, &[80_000]);
    assert_eq!(taken.before(&other), at(0));
}

/// RED when entries that openraft did not write count as written.
#[test]
fn only_what_was_written_is_remembered() {
    let both = sent(5, None, 0, &[10, 90_000]);
    let none = Taken::default();
    let after = |answer| none.after(&both, &answer);
    let first = Taken::UpTo {
        entry: id(5, 0),
        time: at(10),
    };
    let up_to_the_first = AppendEntriesResponse::PartialSuccess(Some(id(5, 0)));
    assert_eq!(after(up_to_the_first), first);
    for refused in [
        AppendEntriesResponse::PartialSuccess(None),
        AppendEntriesResponse::Conflict,
        AppendEntriesResponse::HigherVote(Vote::new(6, 3)),
    ] {
        assert_eq!(after(refused), Taken::NoneYet);
    }
}
