use super::*;

const NOW: u64 = 1_800_000_000_000;

fn verified(node: &str, device: &str) -> Verified {
    Verified { node_id: node.to_string(), ticket: format!("ticket-{node}"), device: device.to_string() }
}

#[test]
fn a_place_is_an_id_and_a_relay_and_nothing_else() {
    let id = "0123456789abcdef".repeat(4);
    let with = Place { node: id.clone(), relay: Some("https://relay.example/".into()) };
    assert_eq!(Place::read(&with.word()), Some(with));
    assert_eq!(Place::read(&id), Some(Place { node: id.clone(), relay: None }));
    let upper = id.to_uppercase();
    let long = format!("{id}@https://{}", "a".repeat(600));
    for bad in ["", "abc", &upper, &format!("{id}@http://relay.example"), &format!("{id}@192.0.2.1:4433"), &format!("{id}@https://a b"), &long] {
        assert_eq!(Place::read(bad), None, "{bad}");
    }
}

#[test]
fn the_lower_node_id_dials_and_a_device_without_an_id_dials_nobody() {
    assert!(dials("aaa", "bbb"));
    assert!(!dials("bbb", "aaa"));
    assert!(!dials("aaa", "aaa"));
    assert!(!dials("", "aaa"));
}

#[test]
fn a_device_is_dialed_when_new_moved_or_silent_and_not_while_connected() {
    let peers = [verified("n2", "d2"), verified("n2", "d2"), verified("n3", "d3"), verified("n0", "d0")];
    let nobody = BTreeMap::new();
    let mut dialed = BTreeMap::new();
    let names = |plan: Vec<Verified>| plan.into_iter().map(|p| p.node_id).collect::<Vec<_>>();
    let plan = plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW);
    assert_eq!(names(plan), vec!["n2", "n3"], "once each, and not the lower one");
    let tried = |ticket: &str, tries| Dialed { ticket: ticket.to_string(), at: NOW, tries };
    dialed.insert(String::from("n2"), tried("ticket-n2", 0));
    dialed.insert(String::from("n3"), tried("old-ticket", 5));
    assert_eq!(names(plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW + 1)), vec!["n3"], "a new ticket is dialed at once");
    dialed.insert(String::from("n3"), tried("ticket-n3", 2));
    assert_eq!(names(plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW + REDIAL_MS)), vec!["n2"], "one that did not answer is dialed again");
    assert_eq!(names(plan_dials("n1", &peers, &BTreeSet::new(), &dialed, &nobody, NOW + 4 * REDIAL_MS)), vec!["n2", "n3"], "after a longer wait each time");
    let connected: BTreeSet<String> = ["n2", "n3"].iter().map(|s| s.to_string()).collect();
    assert!(plan_dials("n1", &peers, &connected, &dialed, &nobody, NOW + 4 * REDIAL_MS).is_empty());
}
