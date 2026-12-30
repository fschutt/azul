use std::sync::Arc;
use std::time::Duration;

use azlin_mesh::Member;
use azlin_proto::control::Block;
use azlin_proto::keys::Seed;
use azlin_proto::placement::fixture::{self, map_key, root, vouched};
use azlin_proto::placement::map::{Dc, Rule, Server, ServerState};
use azlin_proto::raft::Locator;

use super::super::links_tests::{stored, three, Does};
use super::super::net::id_of;
use super::super::Wrote;
use super::*;
use crate::s3d::map::MapState;
use crate::s3d::BuildKind;

const T: i64 = 1_760_000_000;

fn row(id: i64, mesh_id: String) -> Node {
    Node {
        id,
        block_id: 1,
        slot: 0,
        name: format!("n{id}"),
        sign_pubkey: String::new(),
        mesh_id,
        box_pubkey: String::new(),
        cluster_addr: format!("10.0.0.{id}:7000"),
        public_url: String::new(),
        desired_release: None,
        created_at: 0,
        ipv4: None,
        ipv6: None,
        site: None,
        profile: None,
        datacenter: None,
    }
}

/// A map of the servers with these ids and states. None of them has a disk.
fn map(servers: &[(u32, ServerState)]) -> ClusterMap {
    let mut map = fixture::first(fixture::CLUSTER, Rule::ONE_SERVER, T);
    map.dcs.push(Dc {
        id: 1,
        name: "d1".into(),
        metro: "d".into(),
    });
    map.servers = servers
        .iter()
        .map(|(id, state)| Server {
            id: *id,
            dc: 1,
            name: format!("s{id}"),
            state: *state,
            cluster_addr: format!("10.0.0.{id}:7000"),
            ..fixture::server(*id, 1)
        })
        .collect();
    map
}

fn rows(own: &[Node], others: &[Node]) -> ControlSnapshot {
    ControlSnapshot {
        nodes: own.to_vec(),
        cluster_nodes: others.to_vec(),
        ..Default::default()
    }
}

fn control(node: i64, seed: &Seed) -> Control {
    let poll = Duration::from_secs(10);
    Control::new(node, None, None, seed.box_key(), poll, 86_400)
}

fn new_id() -> Id {
    id_of(&Seed::generate())
}

/// The rows of this block and of the cluster's others say who is in. The map puts nobody in: a server whose row is gone is out although the
/// map still lists it.
#[test]
fn the_list_is_the_signed_rows_and_the_map_puts_nobody_in() {
    let (one, two, three) = (new_id(), new_id(), new_id());
    let own = [
        row(1, one.to_string()),
        row(2, two.to_string()),
        row(4, String::new()),
    ];
    let others = [row(3, three.to_string())];
    let all = map(&[1, 2, 3, 4, 5].map(|id| (id, ServerState::Member)));
    let got = listed(&rows(&own, &others), Some(&all), &Voters::NoCore, 1, &one);
    assert_eq!(got.servers, vec![(1, one), (2, two), (3, three)]);
    assert_eq!(got.without, vec![4]);
    let at = |last: u8| std::net::IpAddr::from([10, 0, 0, last]);
    assert_eq!(got.at, [(at(1), one), (at(2), two), (at(3), three)].into());
    assert_eq!(got.own, OwnRow::Right);
    let without_map = listed(&rows(&own, &others), None, &Voters::NoCore, 1, &one);
    assert_eq!(without_map, got, "a block store has no map");
    let gone = listed(&rows(&own[..1], &[]), Some(&all), &Voters::NoCore, 1, &one);
    assert_eq!(
        gone.servers,
        vec![(1, one)],
        "a row that goes takes its server out, whatever the map still says"
    );
}

/// `server remove` leaves the row: the map alone says that the server is out. One that the map does not list is in by its row.
#[test]
fn a_server_that_the_map_says_was_removed_is_out_with_or_without_its_row() {
    let ids = [new_id(), new_id(), new_id(), new_id()];
    let named = |n: usize| row(i64::try_from(n + 1).unwrap(), ids[n].to_string());
    let rows = rows(&[named(0), named(1), named(3)], &[named(2)]);
    let map = map(&[
        (1, ServerState::Member),
        (2, ServerState::Removed),
        (3, ServerState::Removed),
    ]);
    let got = listed(&rows, Some(&map), &Voters::NoCore, 1, &ids[0]);
    assert_eq!(
        got.servers,
        vec![(1, ids[0]), (4, ids[3])],
        "the map took two out"
    );
    let at: Vec<Id> = got.at.into_values().collect();
    assert_eq!(at, vec![ids[0], ids[3]], "at the door as well");
}

#[test]
fn a_node_whose_own_row_is_not_right_is_told_apart() {
    let (one, other) = (new_id(), new_id());
    let own = |of: &[Node]| listed(&rows(of, &[]), None, &Voters::NoCore, 1, &one).own;
    assert_eq!(own(&[row(1, one.to_string())]), OwnRow::Right);
    assert_eq!(own(&[row(1, other.to_string())]), OwnRow::Another);
    assert_eq!(own(&[row(1, String::new())]), OwnRow::NoId);
    assert_eq!(own(&[row(1, "no id".into())]), OwnRow::NoId);
    assert_eq!(own(&[row(2, other.to_string())]), OwnRow::NoRow);
}

/// A node that has read nothing of the control plane has no list: the others are "not known", which is no word on who is out.
#[test]
fn a_node_that_has_read_nothing_gives_the_links_no_list() {
    let seed = Seed::generate();
    let control = control(1, &seed);
    let net = Net::new(&seed).unwrap();
    let mut roster = Roster::default();
    roster.refresh(&control, &Voters::NoCore, &net);
    assert_eq!(roster.list, Given::Missing);
    assert_eq!(net.member(&new_id()), Member::NotKnown);
    // once there was a list, a reading that names nobody counts too
    roster.list = Given::Yes;
    roster.refresh(&control, &Voters::NoCore, &net);
    assert_eq!(net.member(&new_id()), Member::No);
}

fn voters(sets: &[&[u64]]) -> Voters {
    Voters::Are(
        sets.iter()
            .map(|set| set.iter().copied().collect())
            .collect(),
    )
}

/// Raft changes its voters with a majority of the old ones: as long as the ones that stay are none, the removed ones are heard.
#[test]
fn a_removed_server_goes_when_the_ones_that_stay_can_change_the_voters() {
    let asked = |removed: &[u64], now: &Voters, stay: &[u64]| -> Vec<u64> {
        let stay = stay.iter().copied().collect();
        let needed = |node: &&u64| has_to_agree(**node, now, &stay);
        removed.iter().filter(needed).copied().collect()
    };
    let nobody: Vec<u64> = Vec::new();
    // to another machine, and half of four at once
    assert_eq!(asked(&[1], &voters(&[&[1, 2]]), &[2]), vec![1]);
    assert_eq!(asked(&[1], &voters(&[&[1, 2]]), &[2, 3]), vec![1]);
    let four = voters(&[&[1, 2, 3, 4]]);
    assert_eq!(asked(&[1, 2], &four, &[3, 4]), vec![1, 2]);
    // the change is under way, and through
    assert_eq!(asked(&[1], &voters(&[&[1, 2], &[2]]), &[2]), vec![1]);
    assert_eq!(asked(&[1], &voters(&[&[2]]), &[2]), nobody);
    // the ones that stay decide alone: it is cut off at once
    assert_eq!(asked(&[1], &voters(&[&[1, 2, 3]]), &[2, 3]), nobody);
    assert_eq!(asked(&[1], &four, &[2, 3, 4]), nobody);
    // one that never voted
    assert_eq!(asked(&[9], &voters(&[&[1, 2]]), &[1, 2]), nobody);
    // the one that takes the place has no log yet: the removed server may be the leader that has to send it
    assert_eq!(asked(&[1], &Voters::Newcomer, &[2, 3]), vec![1]);
    // one that lost its log would vote for it and take over its old history
    let lost = asked(&[1], &Voters::NotSaid, &[2, 3]);
    assert_eq!(lost, nobody, "a lost log lets nobody in");
    assert_eq!(asked(&[1], &Voters::NoCore, &[2, 3]), nobody);
}

/// From what the rows and the map say to the request on a link that is open: when the row of server 1 goes, or the map says that it was
/// removed, server 2 refuses what comes next on it. Before, both left it in.
#[tokio::test]
async fn a_removal_in_the_rows_or_in_the_map_stops_the_next_request_on_an_open_link() {
    let [one, two, _three] = three(Does::Stores).await;
    let key = map_key(0);
    let state = MapState::load(
        fixture::CLUSTER,
        Some(root().id()),
        BuildKind::Release,
        None,
    );
    let state = Arc::new(state);
    let control = control(2, &Seed::generate()).with_map(Arc::clone(&state));
    let publish = |map: &ClusterMap| {
        let row = key.sign(map).unwrap();
        let took = state.judge(&[vouched(&key, T)], &[row], T).took;
        assert_eq!(took, Some(map.epoch));
    };
    let block = Block {
        id: 1,
        name: "b1".into(),
        endpoint: "http://b1.test".into(),
        box_pubkey: String::new(),
        k: 2,
        m: 1,
        created_at: 0,
        backend: "local".into(),
    };
    let poll = |nodes: &[Node]| {
        control.install_snapshot(ControlSnapshot {
            block: Some(block.clone()),
            ..rows(nodes, &[])
        });
    };
    let both = [row(1, one.id.to_string()), row(2, two.id.to_string())];
    let members = map(&[(1, ServerState::Member), (2, ServerState::Member)]);
    let mut roster = Roster::default();
    publish(&members);
    poll(&both);
    roster.refresh(&control, &Voters::NoCore, &two.net);
    assert!(stored(&one.write(2, b"a member").await));
    let refused = |wrote: Wrote<Locator>| assert!(!stored(&wrote), "{wrote:?}");
    // its row went, and the map still lists it
    poll(&both[1..]);
    roster.refresh(&control, &Voters::NoCore, &two.net);
    refused(one.write(2, b"no row").await);
    poll(&both);
    roster.refresh(&control, &Voters::NoCore, &two.net);
    assert!(stored(&one.write(2, b"a member again").await));
    // the map says it was removed, and its row is still there
    let mut without = members.successor(T);
    without.servers[0].state = ServerState::Removed;
    publish(&without);
    // a server that lost its log refuses it; a new one may need it as its leader
    roster.refresh(&control, &Voters::NotSaid, &two.net);
    refused(one.write(2, b"lost its log").await);
    roster.refresh(&control, &Voters::Newcomer, &two.net);
    assert!(stored(&one.write(2, b"no log yet").await));
    // server 2 alone is no majority of the two that vote: the change of the voters needs server 1 once more
    roster.refresh(&control, &voters(&[&[1, 2]]), &two.net);
    assert!(stored(&one.write(2, b"it still votes").await));
    roster.refresh(&control, &voters(&[&[2]]), &two.net);
    refused(one.write(2, b"removed").await);
    assert_eq!(
        two.got().len(),
        4,
        "server 2 took what it sent while it was in"
    );
}
