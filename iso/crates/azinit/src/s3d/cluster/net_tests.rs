use super::*;

#[test]
fn a_node_s_id_comes_from_its_seed_and_is_the_one_it_proves() {
    let (one, two) = (Seed::generate(), Seed::generate());
    assert_eq!(id_of(&one), id_of(&one), "the same seed, the same id");
    assert_ne!(id_of(&one), id_of(&two));
    let net = Net::new(&one).unwrap();
    assert_eq!(*net.me().id(), id_of(&one));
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
    assert!(!nodes.has(&a), "nobody is in before the first list");
    nodes.set(vec![(1, a), (2, b), (3, b)]);
    assert_eq!((nodes.node_of(&a), nodes.id_of(1)), (Some(1), Some(a)));
    assert_eq!(nodes.node_of(&b), None, "which of the two is it?");
    assert_eq!(
        (nodes.id_of(2), nodes.id_of(3)),
        (None, None),
        "neither is called: the other one could answer"
    );
    assert_eq!((nodes.node_of(&stranger), nodes.id_of(9)), (None, None));
    nodes.set(vec![(4, stranger), (5, a), (5, b)]);
    assert!(nodes.has(&stranger));
    assert_eq!(nodes.id_of(5), None, "a node with two ids");
    assert_eq!(nodes.id_of(1), None, "only the newest list counts");
}

#[test]
fn a_server_of_the_list_is_in_and_this_one_is_no_other_server() {
    let (one, two) = (Seed::generate(), Seed::generate());
    let net = Net::new(&one).unwrap();
    assert!(!net.has(&id_of(&two)));
    net.nodes().set(vec![(1, id_of(&one)), (2, id_of(&two))]);
    assert!(net.has(&id_of(&two)));
    assert!(!net.has(&id_of(&one)), "nobody links to itself");
    assert!(
        !net.me().is_member("azlin-proxy", &id_of(&two)),
        "another network of the same owner"
    );
    net.nodes().set(vec![(1, id_of(&one))]);
    assert!(!net.has(&id_of(&two)), "taken out");
}
