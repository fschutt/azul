use std::cell::RefCell;

use azlin_cluster_map::names::RootId;

use super::*;

const KEY: LinkId = LinkId::from_bytes([0xa1; 48]);

fn record(port: u16) -> SeedRecord {
    SeedRecord::new(([203, 0, 113, 7], port).into(), KEY).expect("a server")
}

/// Whoever answers for the name chooses the servers that are asked. By what they are believed, he does not choose.
#[test]
fn the_dns_says_where_to_ask_and_never_whom_to_believe() {
    let anchors = Anchors {
        root: RootId::from_bytes([1; 48]),
        cluster: Some("eu1".to_string()),
    };
    let way = Way::by_records(anchors.clone(), &[record(1), record(2)]);
    assert_eq!(way.anchors, anchors);
    let ports: Vec<u16> = way.nodes.iter().map(|node| node.address.port()).collect();
    assert_eq!(ports, [1, 2]);
    assert!(way
        .nodes
        .iter()
        .all(|node| node.id.to_string() == KEY.to_string()));
}

/// The first name has gone with its registrar, and the second one is somewhere else.
#[test]
fn the_second_name_is_asked_when_the_first_one_brings_nothing() {
    let asked = RefCell::new(Vec::new());
    let look = |answer: fn(&str) -> Result<Vec<String>, ()>| {
        asked.borrow_mut().clear();
        look_up(&["storage.example.org", "storage.example.net"], |name| {
            asked.borrow_mut().push(name.to_string());
            answer(name)
        })
    };
    let there = |name: &str| match name {
        "storage.example.net" => Ok(vec!["v=spf1 -all".to_string(), record(7).to_string()]),
        _ => Err(()),
    };
    assert_eq!(look(there), Ok(vec![record(7)]));
    assert_eq!(asked.borrow().len(), 2);

    assert_eq!(
        look(|_| Ok(vec![record(7).to_string()])),
        Ok(vec![record(7)])
    );
    assert_eq!(asked.borrow().len(), 1, "the first one is enough");

    assert_eq!(look(|_| Err(())), Err(NoRecords::NoAnswer));
    let somebody_else = |name: &str| match name {
        "storage.example.org" => Ok(vec!["v=spf1 -all".to_string()]),
        _ => Err(()),
    };
    assert_eq!(look(somebody_else), Err(NoRecords::NoStorage));
}
