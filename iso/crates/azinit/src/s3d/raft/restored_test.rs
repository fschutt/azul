//! A storage comes back from its copy, on three servers that speak over real links. The question is always who leads afterwards: the server with the
//! accounts of the copy, or one that knows only the empty group.

use azlin_registry::rows::DeviceState;
use azlin_registry::RegistryRead as _;

use super::*;
use crate::s3d::meta::registry::SqlRegistry;
use crate::s3d::restore::alone::{leads_alone, NotAlone};
use crate::s3d::restore::begin::{begin, Began};
use crate::s3d::restore::start::tests::{Lost, NOW};
use crate::s3d::restore::{last_look, Refused, FOLDER};

/// All `servers` in one group, and `voters` vote.
fn voting(servers: &[Server], voters: &[u64]) -> Group {
    let all = servers.iter().map(|s| (s.id, BasicNode::new(&s.addr)));
    Group::new(voters.iter().copied().collect(), all.collect()).unwrap()
}

/// Three new servers with an empty group.
async fn three(voters: &[u64]) -> Vec<Server> {
    let mut servers = Vec::new();
    for id in 1..=3 {
        servers.push(Server::start(id).await);
    }
    introduce(&servers);
    let group = voting(&servers, voters);
    let first = servers[0].raft.initialize(group.voting());
    first.await.unwrap();
    becomes(&servers, &group).await;
    servers
}

/// Whether `server` has the accounts of the copy, and the phone that was thrown out is out.
fn is_back(server: &Server, lost: &Lost) -> bool {
    let db = server.sm.lock();
    let rows = SqlRegistry::new(&db.conn);
    let state = |device| rows.device(device).unwrap().map(|row| row.state);
    state(&lost.laptop) == Some(DeviceState::Active)
        && state(&lost.phone) == Some(DeviceState::Revoked)
}

/// Two of three servers can choose a leader without the third. RED when a server begins with a copy while somebody else votes, by the group as it runs
/// or by the map: the two others would choose one of themselves, and the storage would be empty again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_server_begins_with_a_copy_only_when_nobody_else_votes() {
    let new = Server::start(9).await;
    let answer = leads_alone(9, &new.raft, None).await;
    assert_eq!(answer, Err(NotAlone::NoGroup));

    let servers = three(&[1, 2, 3]).await;
    let all = voting(&servers, &[1, 2, 3]);
    let first = leader(&servers).await;
    for named in [&all, &voting(&servers, &[first.id])] {
        let answer = leads_alone(first.id, &first.raft, Some(named)).await;
        assert!(
            matches!(answer, Err(NotAlone::OthersVote { .. })),
            "{answer:?}"
        );
    }

    // the operator leaves the vote to server 1, whoever led until now
    let one = voting(&servers, &[1]);
    becomes(&servers, &one).await;
    let first = &servers[0];
    until("server 1 leads", || first.raft.is_leader()).await;
    let answer = leads_alone(1, &first.raft, Some(&all)).await;
    assert!(
        matches!(answer, Err(NotAlone::MapNamesOthers { .. })),
        "{answer:?}"
    );
    let answer = leads_alone(1, &first.raft, None).await;
    assert_eq!(answer, Err(NotAlone::NobodyNamed));
    let place = leads_alone(1, &first.raft, Some(&one)).await.unwrap();
    assert!(place.term > 0 && place.index > 0, "{place:?}");

    // one that follows is refused as well, and hears who votes
    let follower = &servers[1];
    until("server 2 knows that it does not vote", || async {
        votes(follower) == Voters::Are(vec![one.voters().clone()])
    })
    .await;
    let answer = leads_alone(2, &follower.raft, Some(&one)).await;
    assert!(
        matches!(answer, Err(NotAlone::OthersVote { .. })),
        "{answer:?}"
    );
    for server in &servers {
        server.raft.shutdown().await;
    }
}

/// The whole way with three servers: one votes, begins with the copy and starts again, the others follow it, and in the end all three vote. RED when one
/// of them does not have the accounts, or when the empty group wins.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_three_servers_have_the_accounts_of_the_copy() {
    let mut servers = three(&[1]).await;
    let one = voting(&servers, &[1]);
    let lost = Lost::new();
    let first = servers.remove(0);
    let place = leads_alone(1, &first.raft, Some(&one)).await.unwrap();
    let folder = first.dir.path().join(FOLDER);
    let (_, ready) = lost.is_prepared(&folder, place);
    first.raft.shutdown().await;
    let looked = last_look(1, &first.raft, Some(&one), &first.sm, &ready, &folder);
    looked.await.unwrap();
    first.goes_away(true);
    // it is away for longer than the others wait for a leader
    tokio::time::sleep(Duration::from_secs(5)).await;
    for server in &servers {
        assert!(!server.raft.is_leader().await, "{}", server.id);
    }

    let Server { dir, .. } = first;
    let log = LogStore::open(&dir.path().join("raft.db")).unwrap();
    let began = begin(dir.path(), None, 1, &log).await.unwrap();
    assert_eq!(began, Began::With { number: NOW });
    drop(log);
    let again = Server::in_folder(1, TimeKeeper::of_this_server(1), dir).await;
    servers.insert(0, again);
    introduce(&servers);

    // the map as it was, and later the one that gives the votes back
    for voters in [&[1u64][..], &[1, 2, 3][..]] {
        becomes(&servers, &voting(&servers, voters)).await;
        until("everybody has the accounts", || async {
            servers.iter().all(|server| is_back(server, &lost))
        })
        .await;
    }
    save(&servers, 1).await;
    let has = |server: &Server| server.sm.lock().object("b", "file 1", true).unwrap();
    until("everybody has a new file", || async {
        servers.iter().all(|server| has(server).is_some())
    })
    .await;
    for server in &servers {
        assert!(server.raft.metrics().current_term > NOW, "{}", server.id);
        server.raft.shutdown().await;
    }
}

/// Fetching a copy takes minutes, and the store takes entries all the time. RED when a file that was saved in these minutes is gone, although whoever saved
/// it has the word that it is there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_was_saved_while_the_copy_came_stays() {
    let servers = first().await;
    let one = group(&servers);
    let server = &servers[0];
    let place = leads_alone(1, &server.raft, Some(&one)).await.unwrap();
    let folder = server.dir.path().join(FOLDER);
    let (_, ready) = Lost::new().is_prepared(&folder, place);
    save(&servers, 1).await;

    server.raft.shutdown().await;
    let late = server.raft.propose_to_log(put("late", 0)).await;
    assert!(late.is_err(), "{late:?}");
    let looked = last_look(1, &server.raft, Some(&one), &server.sm, &ready, &folder).await;
    assert!(
        matches!(looked, Err(Refused::WrittenSince("files"))),
        "{looked:?}"
    );
    let log = LogStore::open(&server.dir.path().join("raft.db")).unwrap();
    let began = begin(server.dir.path(), None, 1, &log).await.unwrap();
    assert_eq!(began, Began::AsBefore);
    let kept = server.sm.lock().object("b", "file 1", true).unwrap();
    assert!(kept.is_some());
}
