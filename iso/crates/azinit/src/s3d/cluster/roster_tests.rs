use azlin_proto::keys::Seed;
use azlin_proto::placement::map::{Rule, Server};

use super::super::net::id_of;
use super::*;
use azlin_mesh::Member;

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

fn server(id: u32, mesh_id: String) -> Server {
    Server {
        id,
        dc: 1,
        name: format!("s{id}"),
        sign_pubkey: String::new(),
        mesh_id,
        cluster_addr: format!("10.0.0.{id}:7000"),
        public_url: String::new(),
    }
}

fn new_id() -> Id {
    id_of(&Seed::generate())
}

/// The rows say who is in, the map adds the servers that no row names, and a row that names no id is not filled in from the map.
#[test]
fn the_list_is_the_rows_and_the_servers_that_only_the_map_names() {
    let (one, two, three, old) = (new_id(), new_id(), new_id(), new_id());
    let rows = [
        row(1, one.to_string()),
        row(2, two.to_string()),
        row(4, String::new()),
    ];
    let mut map = ClusterMap::first("test", Rule::ONE_SERVER, 0);
    map.servers = vec![
        server(2, old.to_string()),
        server(3, three.to_string()),
        server(4, old.to_string()),
        server(5, "no id".into()),
    ];
    let got = listed(&rows, Some(&map), 1, &one);
    assert_eq!(got.servers, vec![(1, one), (2, two), (3, three)]);
    assert_eq!(got.without, vec![4]);
    assert_eq!(got.own, OwnRow::Right);
    let gone = listed(&rows[..1], None, 1, &one);
    assert_eq!(
        gone.servers,
        vec![(1, one)],
        "a row that goes takes its server out"
    );
}

#[test]
fn a_node_whose_own_row_is_not_right_is_told_apart() {
    let (one, other) = (new_id(), new_id());
    let own = |rows: &[Node]| listed(rows, None, 1, &one).own;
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
    let control = Control::new(
        1,
        None,
        None,
        seed.box_key(),
        std::time::Duration::from_secs(10),
        86_400,
    );
    let net = Net::new(&seed).unwrap();
    let mut roster = Roster::default();
    roster.refresh(&control, &net);
    assert_eq!(roster.list, Given::Missing);
    assert_eq!(net.member(&new_id()), Member::NotKnown);
    // once there was a list, a reading that names nobody counts too
    roster.list = Given::Yes;
    roster.refresh(&control, &net);
    assert_eq!(net.member(&new_id()), Member::No);
}
