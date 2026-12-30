use std::collections::BTreeMap;

use openraft::{CommittedLeaderId, LogId};

use super::*;

fn servers(ids: &[u64]) -> BTreeMap<u64, BasicNode> {
    ids.iter().map(|id| (*id, BasicNode::default())).collect()
}

#[test]
fn a_group_has_a_voter_and_every_voter_is_one_of_its_servers() {
    assert_eq!(Group::new([].into(), servers(&[1, 2])), None);
    assert_eq!(Group::new([1, 3].into(), servers(&[1, 2])), None);
    assert_eq!(Group::all_vote(servers(&[])), None);
    let four = Group::new([1, 2, 3].into(), servers(&[1, 2, 3, 4])).unwrap();
    assert_eq!(four.voting(), servers(&[1, 2, 3]));
    assert_eq!(four.to_string(), "[1, 2, 3, 4] with the voters [1, 2, 3]");
}

/// While a cluster gets a new release, one server after the other, a server of the old one can still come in. RED when
/// one comes in that cannot read what the log holds, or when a voter whose release is on trial lets an old one in.
#[test]
fn a_server_comes_in_when_it_reads_what_the_log_may_hold() {
    let old = PROTOCOL_BASE + 6;
    let new = old + 1;
    let trial = PROTOCOL_BASE;
    assert_eq!(needed(new, []), new, "the leader alone");
    assert_eq!(needed(new, [Some(old), Some(new)]), old, "halfway");
    assert_eq!(needed(new, [Some(new), Some(new)]), new);
    assert_eq!(needed(new, [Some(new), Some(trial)]), new);
    assert_eq!(needed(new, [None]), new, "never heard");

    assert_eq!(Follower::new(Some(new), new), Follower::In);
    assert_eq!(Follower::new(Some(old), new), Follower::TooOld);
    assert_eq!(Follower::new(None, PROTOCOL_BASE), Follower::Silent);
    // one that is in stays as long as somebody knows what it reads
    assert_eq!(Follower::stays(Some(trial)), Follower::In);
    assert_eq!(Follower::stays(None), Follower::Silent);
}

/// A leader's word is good for so long.
const LONG: Duration = Duration::from_secs(12);

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

fn at(term: u64, index: u64) -> Option<LogId<u64>> {
    Some(LogId::new(CommittedLeaderId::new(term, 1), index))
}

/// A server without a vote that has `applied` so much, and holds the log up to `end`.
fn follower(applied: u64, end: u64) -> Metrics {
    let mut m = Metrics::new_initial(4);
    m.state = ServerState::Learner;
    m.last_log_index = Some(end);
    m.last_applied = at(1, applied);
    m
}

/// RED when a server goes by its own log alone: one that was taken out of the group is at the end of that for ever.
/// iso/mutants/COPY-OWN-LOG.patch brings that back.
#[tokio::test]
async fn a_copy_is_up_to_date_only_as_long_as_a_leader_says_how_far_the_group_is() {
    let now = Instant::now();
    let m = follower(1_000, 1_000);
    let mut heard = Heard::default();
    assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::NotKnown);
    heard.word(1_000, now);
    assert_eq!(own_copy(&m, &heard, now + LONG, LONG), OwnCopy::UpToDate);
    let too_late = now + LONG + ms(1);
    assert_eq!(own_copy(&m, &heard, too_late, LONG), OwnCopy::NotKnown);

    // it holds the first piece of a long log, and has applied all of that
    let mut heard = Heard::default();
    heard.word(9_000, now);
    assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::Behind);
    // it holds everything and has not applied it yet
    let m = follower(1_000, 9_000);
    assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::Behind);
    // a new leader that does not know yet how far the group is takes nothing back
    heard.word(1_000, now + ms(500));
    assert_eq!(own_copy(&m, &heard, now + ms(500), LONG), OwnCopy::Behind);
}

/// People write a thousand times a second. RED when a server that has every entry a fifth of a second later says again and
/// again that it is behind, or when one that has stopped goes on saying that it is up to date.
#[tokio::test]
async fn a_server_that_keeps_up_is_up_to_date_and_one_that_has_stopped_is_not() {
    let start = Instant::now();
    let mut heard = Heard::default();
    // it takes some seconds until its steady pace shows
    for t in (0..20_000).step_by(20) {
        let now = start + ms(t);
        heard.word(t, now);
        let m = follower(t.saturating_sub(200), t);
        if t > 3_100 {
            assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::UpToDate, "{t}");
        }
        assert!(
            heard.earlier.len() < 40,
            "{} words are kept",
            heard.earlier.len()
        );
    }
    // now it applies nothing more
    let stopped = follower(19_800, 20_000);
    for t in (20_000..30_000).step_by(20) {
        let now = start + ms(t);
        heard.word(t, now);
        if t > 23_000 {
            assert_eq!(
                own_copy(&stopped, &heard, now, LONG),
                OwnCopy::Behind,
                "{t}"
            );
        }
    }
}

/// A server was cut off for an hour. RED when it is measured by what the leader said before that.
#[tokio::test]
async fn after_a_pause_the_earlier_words_say_nothing() {
    let start = Instant::now();
    let mut heard = Heard::default();
    for t in (0..10_000).step_by(500) {
        heard.word(1_000, start + ms(t));
    }
    let back = start + Duration::from_secs(3_600);
    for t in (0..5_000).step_by(500) {
        let now = back + ms(t);
        heard.word(9_000 + t, now);
        let away = follower(1_000, 1_000);
        assert_eq!(own_copy(&away, &heard, now, LONG), OwnCopy::Behind, "{t}");
    }
    let now = back + ms(5_000);
    let there = follower(13_950, 14_000);
    assert_eq!(own_copy(&there, &heard, now, LONG), OwnCopy::UpToDate);
}

/// RED when a leader that is cut off from the others still counts as up to date, when a new one does before it has applied
/// what the one before it saved, or when entries that wait for a majority make it look behind.
#[tokio::test]
async fn a_leader_is_up_to_date_as_long_as_a_majority_answers_it() {
    let (now, heard) = (Instant::now(), Heard::default());
    let mut m = Metrics::new_initial(1);
    m.state = ServerState::Leader;
    m.current_term = 4;
    m.last_log_index = Some(9_000);
    m.last_applied = at(4, 8_000);
    m.millis_since_quorum_ack = Some(12_000);
    assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::UpToDate);
    for ago in [Some(12_001), None] {
        m.millis_since_quorum_ack = ago;
        assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::NotKnown);
    }
    m.millis_since_quorum_ack = Some(0);
    m.last_applied = at(3, 8_999);
    assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::Behind);

    // a disk error stopped it, and its last words stand there for ever
    m.last_applied = at(4, 9_000);
    assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::UpToDate);
    m.running_state = Err(openraft::error::Fatal::Stopped);
    assert_eq!(own_copy(&m, &heard, now, LONG), OwnCopy::NotKnown);
}
