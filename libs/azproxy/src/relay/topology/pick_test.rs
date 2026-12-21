use super::*;
use crate::relay::topology::config::{even_map, Node};

fn at(number: u64) -> Option<Position> {
    let text = format!("0-1-{number}");
    Position::mariadb(&text, &text, "")
}

fn up(position: u64, lag_ms: u64) -> Seen {
    Seen { up: true, position: at(position), lag_ms: Some(lag_ms), ..Seen::default() }
}

fn head(position: u64) -> Seen {
    Seen { up: true, writable: true, position: at(position), ..Seen::default() }
}

fn node(name: &str, role: Role, shard: &str) -> Node {
    Node { role, shard: shard.to_string(), ..Node::new(name, "mock://local", name) }
}

fn replicas() -> Topology {
    Topology { kind: Kind::Replicas, nodes: vec![node("p", Role::Primary, ""), node("r1", Role::Replica, ""), node("r2", Role::Replica, "")], ..Topology::default() }
}

fn ask(write: bool, floor: Option<&Floor>, random: u64) -> Ask<'_> {
    Ask { write, shard: None, floor, now_ms: 1_000, random }
}

#[test]
fn a_write_goes_to_the_primary_or_nowhere() {
    let topology = replicas();
    for random in 0..50 {
        assert_eq!(pick(&topology, &[head(9), up(9, 0), up(9, 0)], &ask(true, None, random)), Ok(0));
    }
    // A replica that is open for writes by mistake gets none either.
    let open = Seen { writable: true, ..up(9, 0) };
    assert_eq!(pick(&topology, &[Seen::default(), open.clone(), open], &ask(true, None, 1)), Err(Nowhere::PrimaryDown));
    assert_eq!(pick(&topology, &[up(9, 0), up(9, 0), up(9, 0)], &ask(true, None, 1)), Err(Nowhere::PrimaryClosed));
}

#[test]
fn a_replica_that_is_behind_is_left_out_and_comes_back() {
    let topology = replicas();
    for random in 0..50 {
        assert_eq!(pick(&topology, &[head(9), up(9, 5_001), up(9, 5_000)], &ask(false, None, random)), Ok(2));
        assert_eq!(pick(&topology, &[head(9), up(9, 9_000), Seen { lag_ms: None, ..up(9, 0) }], &ask(false, None, random)), Ok(0), "one that does not tell is not read");
    }
    let mut hit = [0; 3];
    for random in 0..50 {
        hit[pick(&topology, &[head(9), up(9, 0), up(9, 0)], &ask(false, None, random)).unwrap()] += 1;
    }
    assert!(hit[0] == 0 && hit[1] > 0 && hit[2] > 0, "{hit:?}");
}

#[test]
fn a_visitor_reads_only_where_the_own_write_is() {
    let topology = replicas();
    let floor = Floor { position: at(7), until_ms: 5_000, node: 0 };
    for random in 0..50 {
        assert_eq!(pick(&topology, &[head(9), up(6, 0), up(7, 0)], &ask(false, Some(&floor), random)), Ok(2));
        assert_eq!(pick(&topology, &[head(9), up(6, 0), up(6, 0)], &ask(false, Some(&floor), random)), Ok(0));
        assert_eq!(pick(&topology, &[Seen::default(), up(6, 0), up(6, 0)], &ask(false, Some(&floor), random)), Err(Nowhere::Behind), "no old answer without a word");
    }
    let blind = Floor { position: None, until_ms: 5_000, node: 0 };
    assert_eq!(pick(&topology, &[head(9), up(9, 0), up(9, 0)], &ask(false, Some(&blind), 3)), Ok(0));
}

#[test]
fn a_server_outside_the_cluster_gets_nothing() {
    let topology = Topology { kind: Kind::MultiPrimary, nodes: vec![node("a", Role::Member, ""), node("b", Role::Member, ""), node("c", Role::Member, "")], ..Topology::default() };
    let member = Seen { member: true, ..head(1) };
    let alone = Seen { member: false, ..head(1) };
    for random in 0..50 {
        assert_ne!(pick(&topology, &[alone.clone(), member.clone(), member.clone()], &ask(true, None, random)), Ok(0));
    }
    assert_eq!(pick(&topology, &[alone.clone(), alone.clone(), alone], &ask(true, None, 1)), Err(Nowhere::NoMember));
    let floor = Floor { position: None, until_ms: 5_000, node: 1 };
    for random in 0..50 {
        assert_eq!(pick(&topology, &[member.clone(), member.clone(), member.clone()], &ask(false, Some(&floor), random)), Ok(1));
    }
}

#[test]
fn a_shard_answers_for_its_own_keys_only() {
    let mut topology = Topology { kind: Kind::Sharded, nodes: vec![node("a1", Role::Primary, "a"), node("b1", Role::Primary, "b"), node("b2", Role::Replica, "b")], shard_map: even_map(&["a".into(), "b".into()]), ..Topology::default() };
    let seen = [head(1), head(1), up(1, 0), head(1)];
    let on = |write, shard| Ask { write, shard, floor: None, now_ms: 0, random: 5 };
    assert_eq!(pick(&topology, &seen, &on(true, Some("b"))), Ok(1));
    assert_eq!(pick(&topology, &seen, &on(false, Some("b"))), Ok(2));
    assert_eq!(pick(&topology, &seen, &on(false, Some("a"))), Ok(0));
    assert_eq!(pick(&topology, &seen, &on(false, None)), Err(Nowhere::NoKey));
    topology.nodes.push(node("gate", Role::Router, ""));
    assert_eq!(pick(&topology, &seen, &on(true, None)), Ok(3));
}

#[test]
fn many_readers_do_not_all_run_to_the_quiet_server() {
    let nodes: Vec<Node> = std::iter::once(node("p", Role::Primary, "")).chain((1..9).map(|at| node(&format!("r{at}"), Role::Replica, ""))).collect();
    let topology = Topology { kind: Kind::Replicas, nodes, ..Topology::default() };
    let mut seen = vec![head(1)];
    seen.extend((1..9).map(|at| Seen { busy: if at == 1 { 0 } else { 5 }, ..up(1, 0) }));
    let quiet = (0..4_000u64).filter(|round| pick(&topology, &seen, &ask(false, None, round.wrapping_mul(0x9E37_79B9_7F4A_7C15))) == Ok(1)).count();
    // Two of eight are compared, so the quiet one gets a quarter and not everything.
    assert!((800..1_200).contains(&quiet), "{quiet}");
}
