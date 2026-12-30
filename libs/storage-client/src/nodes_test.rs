use std::net::{Ipv4Addr, SocketAddr};

use azul_crypto::rng::OsRng;

use super::*;

fn node(number: u8) -> NodeAt {
    NodeAt {
        id: NodeId::parse(&format!("{number:02x}").repeat(48)).unwrap(),
        address: SocketAddr::from((Ipv4Addr::LOCALHOST, 7000 + u16::from(number))),
    }
}

fn first(nodes: &Nodes, whom: Whom) -> NodeAt {
    nodes.tour(whom, &mut OsRng).unwrap().node().unwrap()
}

/// The leader is off, and another node still names it as the leader. The next question begins with a node
/// that is there. When the leader answers again, it is the first again.
#[test]
fn a_node_that_did_not_answer_is_not_the_first_one_asked() {
    let nodes = Nodes::new(vec![node(1), node(2), node(3)]);
    nodes.leads(Some(node(2).id));
    assert_eq!(first(&nodes, Whom::Leader), node(2));

    nodes.did_not_answer(node(2));
    nodes.leads(Some(node(2).id));
    // Where a tour begins is chance, so once would prove little.
    for _ in 0..50 {
        assert_ne!(first(&nodes, Whom::Leader), node(2));
        assert_ne!(first(&nodes, Whom::Anybody), node(2));
    }
    // The bytes of an upload lie there and nowhere else.
    assert_eq!(first(&nodes, Whom::Only(node(2).id)), node(2));

    nodes.has_answered(node(2));
    assert_eq!(first(&nodes, Whom::Leader), node(2));
}

/// Node 2 leads, and its answer to the first question did not count. The second question goes to node 1, also when node 2 is still named as
/// the leader. When node 1 is off, node 2 is asked once more.
#[test]
fn who_gave_an_answer_that_does_not_count_comes_last() {
    let nodes = Nodes::new(vec![node(1), node(2)]);
    nodes.leads(Some(node(2).id));
    let last = Whom::LastThese(vec![node(2).id]);
    for _ in 0..50 {
        assert_eq!(first(&nodes, last.clone()), node(1));
    }
    nodes.did_not_answer(node(1));
    assert_eq!(first(&nodes, last), node(2));
}

/// Node 1 had the question and named node 2 as the leader. When node 2 takes long, only node 3 stands in
/// for it: node 1 would name node 2 again.
#[test]
fn who_had_the_question_does_not_stand_in() {
    let nodes = Nodes::new(vec![node(1), node(2), node(3)]);
    let mut tour = nodes.tour(Whom::Leader, &mut OsRng).unwrap();
    let mut all = tour.from_here(&Limits::STANDARD).unwrap();
    all.sort_by_key(|node| node.address);
    assert_eq!(all, [node(1), node(2), node(3)]);

    tour.goes_to(&node(1));
    nodes.leads(Some(node(2).id));
    nodes.go_on(&mut tour, At::Leader, &mut OsRng).unwrap();
    assert_eq!(
        tour.from_here(&Limits::STANDARD).unwrap(),
        [node(2), node(3)]
    );
}
