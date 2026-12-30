//! What a server of the simulated group does when it lost its place as the leader.

use super::super::site::runs;
use super::*;

/// Three servers without heartbeats, so a test decides who stands for election.
fn quiet(seed: u64) -> Arc<Group> {
    Group::new(3, seed, Counts::WithMostOfAll, Vec::new())
}

fn log_of(group: &Group, server: u64) -> Vec<u64> {
    let world = group.world();
    let log = &world.servers[at(server)].log;
    log.iter().map(|entry| entry.term).collect()
}

fn role_of(group: &Group, server: u64) -> (Role, u64) {
    let world = group.world();
    let server = &world.servers[at(server)];
    (server.role, server.term)
}

/// RED when a server that lost its place sends its log on with the number of the newer term: the others would follow two leaders
/// in one term.
#[test]
fn a_server_that_lost_its_place_sends_its_log_to_nobody() {
    runs(async {
        let group = quiet(1);
        group.stands(1);
        assert_eq!(role_of(&group, 1), (Role::Leads, 1));
        // server 1 has an entry that no other server has, so it gives server 2 no vote. The one of server 3 is enough
        group.stands(2);
        assert_eq!(role_of(&group, 1), (Role::Follows(None), 2));
        assert_eq!(role_of(&group, 2), (Role::Leads, 2));

        // it had begun to send when it led, or it begins with the term that it knows now
        for term in [1, 2] {
            group.spread(1, term).await;
            assert_eq!(role_of(&group, 2), (Role::Leads, 2));
            assert_eq!(role_of(&group, 3), (Role::Follows(None), 2));
            assert_eq!(log_of(&group, 3), Vec::<u64>::new());
        }

        assert_eq!(group.spread(2, 2).await, 3);
        for server in 1..=3 {
            assert_eq!(log_of(&group, server), [2]);
        }
        assert_eq!(group.taken_back(), 1);
        assert_eq!(group.problems(), Vec::<String>::new());
    });
}

/// RED when the check of an entry and the log are one step in the simulation, which they are not in the node. In some of the seeds
/// the server loses its place between the two, and then the entry does not come into its log.
#[test]
fn a_leader_can_lose_its_place_between_the_check_and_the_log() {
    let lost_before_the_log = |seed: &u64| {
        runs(async {
            let group = quiet(*seed);
            group.stands(1);
            // the others hear of the entry only when there is a newer leader
            group.cut(vec![1, 2, 2]);
            let seat = Seat {
                group: Arc::clone(&group),
                me: 1,
            };
            let (noop, id) = (RaftRequest::Noop, group.id());
            let entry = seat.log(&noop, 1, id);
            let other = async {
                tokio::time::sleep(Duration::from_millis(3)).await;
                group.whole();
                group.stands(2);
                log_of(&group, 1).len()
            };
            let (said, entries) = tokio::join!(entry, other);
            assert!(
                matches!(said, Err(ProposeError::NotLeader(_))),
                "seed {seed}: {said:?}"
            );
            entries == 1
        })
    };
    let lost = (1..=40).filter(lost_before_the_log).count();
    assert!((1..40).contains(&lost), "{lost} of 40 seeds");
}
