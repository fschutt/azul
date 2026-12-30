use std::collections::VecDeque;
use std::sync::Mutex;

use super::*;

/// What a server does with the entry that it gets.
#[derive(Debug)]
enum Does {
    /// There is no leader at this try.
    NoLeader,
    /// This server leads by its own word, and then does not: the entry may have been in its log for a moment.
    LostTheLeadHere,
    /// Another server gets the entry and answers so.
    Says(Result<ProposeReply, ClusterError>),
    /// This server leads, and refuses the entry before the log.
    RefusesHere,
}

/// Server 1 of a group. What happens at each try is written down before.
struct Script(Mutex<VecDeque<Does>>);

impl Script {
    async fn ends(tries: impl IntoIterator<Item = Does>) -> Result<RaftResponse, NodeError> {
        let group = Script(Mutex::new(tries.into_iter().collect()));
        let entry = RaftRequest::SessionAbort {
            session: [1; 16],
            at: 0,
        };
        let said = propose(&group, &entry, [7; 16]).await;
        let left = group.0.into_inner().unwrap();
        assert!(left.is_empty(), "not all tries were made: {left:?}");
        said
    }

    fn next(&self) -> Option<Does> {
        self.0.lock().unwrap().pop_front()
    }
}

impl Group for Script {
    fn me(&self) -> u64 {
        1
    }

    async fn leader(&self, _wait: &mut Duration) -> Option<u64> {
        let mut tries = self.0.lock().unwrap();
        match tries.front()? {
            Does::NoLeader => {
                tries.pop_front();
                None
            }
            Does::LostTheLeadHere | Does::RefusesHere => Some(1),
            Does::Says(_) => Some(2),
        }
    }

    async fn here(
        &self,
        _entry: &RaftRequest,
        _id: [u8; 16],
    ) -> Result<RaftResponse, ProposeError> {
        match self.next() {
            Some(Does::LostTheLeadHere) => Err(ProposeError::NotLeader(None)),
            Some(Does::RefusesHere) => Err(ProposeError::NotProposed("too fast".into())),
            other => panic!("this server was asked, and the script says {other:?}"),
        }
    }

    async fn there(
        &self,
        _leader: u64,
        _entry: &RaftRequest,
        _id: [u8; 16],
    ) -> Result<ProposeReply, ClusterError> {
        match self.next() {
            Some(Does::Says(said)) => said,
            other => panic!("another server was asked, and the script says {other:?}"),
        }
    }
}

fn not_leading() -> Does {
    Does::Says(Ok(ProposeReply::NotLeader { leader: None }))
}

/// Nobody took the entry: whoever hears that may send the same once more and loses nothing.
#[tokio::test(start_paused = true)]
async fn while_nobody_leads_nothing_was_logged() {
    let said = Script::ends([
        Does::NoLeader,
        Does::NoLeader,
        Does::NoLeader,
        Does::NoLeader,
    ]);
    assert!(matches!(said.await, Err(NodeError::Unavailable(_))));
    let unsent = || Does::Says(Err(ClusterError::Unsent("refused".into())));
    let said = Script::ends([unsent(), unsent(), Does::NoLeader, unsent()]);
    assert!(matches!(said.await, Err(NodeError::Unavailable(_))));
    let said = Script::ends([Does::RefusesHere]);
    assert!(matches!(said.await, Err(NodeError::Unavailable(_))));
}

/// A server took the entry, or not, and says that it does not lead. A third server may have the entry in its log. RED
/// when the loop forgets this at one of its two places: a device is told that its change was not made, and later the
/// change is there.
#[tokio::test(start_paused = true)]
async fn after_a_change_of_the_leader_nobody_says_that_nothing_was_logged() {
    let answers: [fn() -> Does; 2] = [not_leading, || Does::LostTheLeadHere];
    for first in answers {
        let nobody = [first(), Does::NoLeader, Does::NoLeader, Does::NoLeader];
        let said = Script::ends(nobody).await;
        assert!(matches!(said, Err(NodeError::MaybeApplied(_))), "{said:?}");

        // the next leader refuses the second try; that says nothing about the first
        let said = Script::ends([first(), Does::RefusesHere]).await;
        assert!(matches!(said, Err(NodeError::MaybeApplied(_))), "{said:?}");
        let throttled = Does::Says(Ok(ProposeReply::Unavailable("too fast".into())));
        let said = Script::ends([first(), throttled]).await;
        assert!(matches!(said, Err(NodeError::MaybeApplied(_))), "{said:?}");
    }
}

/// An election in the middle of a proposal ends well when the next leader takes the entry.
#[tokio::test(start_paused = true)]
async fn the_next_leader_takes_the_entry() {
    let taken = Does::Says(Ok(ProposeReply::Applied(RaftResponse::Ok)));
    let said = Script::ends([not_leading(), Does::NoLeader, taken]).await;
    assert!(matches!(said, Ok(RaftResponse::Ok)), "{said:?}");
}

/// What is judged for good stays as it is, also after a change of the leader.
#[test]
fn a_judgement_stays_a_judgement() {
    for offered in [Offered::ToNobody, Offered::ToOneThatDoesNotLead] {
        let why = offered.ends(NodeError::QuotaExceeded);
        assert!(matches!(why, NodeError::QuotaExceeded), "{why:?}");
    }
}
