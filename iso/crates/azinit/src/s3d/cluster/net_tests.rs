use super::*;

#[test]
fn a_node_s_id_comes_from_its_seed_and_is_the_one_it_proves() {
    let (one, two) = (Seed::generate(), Seed::generate());
    assert_eq!(id_of(&one), id_of(&one), "the same seed, the same id");
    assert_ne!(id_of(&one), id_of(&two));
    let net = Net::new(&one).unwrap();
    assert_eq!(*net.me().id(), id_of(&one));
    assert_eq!(
        net.members.kind(),
        NetworkKind::Storage,
        "no proxy and no machine of a CI network gets a link"
    );
    assert_eq!(
        Id::parse(&id_of(&one).to_string()),
        Some(id_of(&one)),
        "as its row has it"
    );
}

#[test]
fn an_id_names_its_node_and_none_when_two_rows_have_it() {
    let id = || id_of(&Seed::generate());
    let (a, b, stranger) = (id(), id(), id());
    let nodes = Nodes::default();
    assert_eq!(
        (nodes.member(&a), nodes.id_of(1), nodes.node_of(&a)),
        (Member::NotKnown, Named::NotRead, None),
        "before the first list nobody is in, and nobody is said to be out"
    );
    nodes.set(vec![(1, a), (2, b), (3, b)], Default::default());
    assert_eq!((nodes.node_of(&a), nodes.id_of(1)), (Some(1), Named::Is(a)));
    assert_eq!(
        (nodes.member(&a), nodes.member(&b)),
        (Member::Yes, Member::No)
    );
    assert_eq!(nodes.node_of(&b), None, "which of the two is it?");
    assert_eq!(
        (nodes.id_of(2), nodes.id_of(3)),
        (Named::Unclear, Named::Unclear),
        "neither is called: the other one could answer"
    );
    assert_eq!(
        (
            nodes.member(&stranger),
            nodes.node_of(&stranger),
            nodes.id_of(9)
        ),
        (Member::No, None, Named::NotListed)
    );
    nodes.set(vec![(4, stranger), (5, a), (5, b)], Default::default());
    assert_eq!(nodes.member(&stranger), Member::Yes);
    assert_eq!(nodes.id_of(5), Named::Unclear, "a node with two ids");
    assert_eq!(
        nodes.id_of(1),
        Named::NotListed,
        "only the newest list counts"
    );
    nodes.set(Vec::new(), Default::default());
    assert_eq!(
        nodes.member(&a),
        Member::No,
        "an empty list is a list that was read"
    );
}

#[test]
fn a_server_of_the_list_is_in_and_this_one_is_no_other_server() {
    let (one, two) = (Seed::generate(), Seed::generate());
    let net = Net::new(&one).unwrap();
    assert_eq!(net.member(&id_of(&two)), Member::NotKnown);
    net.nodes()
        .set(vec![(1, id_of(&one)), (2, id_of(&two))], Default::default());
    assert_eq!(net.member(&id_of(&two)), Member::Yes);
    assert_eq!(
        net.member(&id_of(&one)),
        Member::No,
        "nobody links to itself"
    );
    assert_eq!(
        net.me().member("azlin-proxy", &id_of(&two)),
        Member::No,
        "another network of the same owner"
    );
    net.nodes().set(vec![(1, id_of(&one))], Default::default());
    assert_eq!(net.member(&id_of(&two)), Member::No, "taken out");
}

/// Who has not proved yet which server it is has a place at the door, and somebody from an address that no row names has fewer of them.
#[test]
fn the_door_knows_the_addresses_of_the_servers() {
    use azlin_mesh::door::{Caller, MOST_FROM_SERVER, MOST_FROM_STRANGER};
    let (one, two) = (Seed::generate(), Seed::generate());
    let net = Net::new(&one).unwrap();
    let (server, stranger) = (IpAddr::from([10, 0, 0, 2]), IpAddr::from([10, 0, 0, 3]));
    let places = |of: IpAddr| {
        let door = net.door().unwrap();
        let enter = |_| door.enter(Caller::At(of)).ok();
        (0..=MOST_FROM_SERVER)
            .map_while(enter)
            .collect::<Vec<_>>()
            .len()
    };
    assert!(net.door().is_none(), "nobody is answered before the start");
    net.begin(ControlPlane::NotReached);
    assert_eq!(places(server), MOST_FROM_STRANGER, "there is no list yet");
    net.nodes().set(
        vec![(2, id_of(&two))],
        BTreeMap::from([(server, id_of(&two))]),
    );
    assert_eq!(places(server), MOST_FROM_SERVER);
    assert_eq!(places(stranger), MOST_FROM_STRANGER);
    // an address whose server is not in the list any more is one of a stranger
    net.nodes()
        .set(Vec::new(), BTreeMap::from([(server, id_of(&two))]));
    assert_eq!(places(server), MOST_FROM_STRANGER);
}
