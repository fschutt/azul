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

/// RED when a server goes by its own log alone: one that was taken out of the group is at the end of that for ever.
/// iso/mutants/COPY-OWN-LOG.patch brings that back.
#[tokio::test]
async fn a_copy_is_up_to_date_only_as_long_as_a_leader_says_how_far_the_group_is() {
    let now = Instant::now();
    let long = Duration::from_secs(12);
    let at = |index| Some(LogId::new(CommittedLeaderId::new(1, 1), index));
    let heard = |committed, at| Some(Heard { committed, at });
    let mut m = Metrics::new_initial(4);
    m.state = ServerState::Learner;
    assert_eq!(own_copy(&m, None, now, long), OwnCopy::NotKnown);

    m.last_log_index = Some(1_000);
    m.last_applied = at(1_000);
    let later = now + long;
    assert_eq!(own_copy(&m, None, now, long), OwnCopy::NotKnown);
    assert_eq!(
        own_copy(&m, heard(1_000, now), later, long),
        OwnCopy::UpToDate
    );
    let too_late = later + Duration::from_millis(1);
    assert_eq!(
        own_copy(&m, heard(1_000, now), too_late, long),
        OwnCopy::NotKnown
    );
    // it holds the first piece of a long log, and has applied all of that
    assert_eq!(own_copy(&m, heard(9_000, now), now, long), OwnCopy::Behind);
    // it holds everything and has not applied it yet
    m.last_log_index = Some(9_000);
    assert_eq!(own_copy(&m, heard(1_000, now), now, long), OwnCopy::Behind);
    // a leader has nobody to hear it from
    m.state = ServerState::Leader;
    assert_eq!(own_copy(&m, None, now, long), OwnCopy::Behind);
    m.last_applied = at(9_000);
    assert_eq!(own_copy(&m, None, now, long), OwnCopy::UpToDate);
}
