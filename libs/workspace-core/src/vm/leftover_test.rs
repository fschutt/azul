use super::*;
use crate::{admin_model::sample, dns::StaticDns};

/// The sample without its mail server, and the address it had.
fn without_the_mail_server() -> (Workspace, String) {
    let mut ws = sample();
    let id = ws.domains.iter().find_map(|domain| domain.mail_server.clone()).expect("the sample has a mail server");
    let address = "203.0.113.7".to_string();
    ws.server_mut(&id).expect("the server").ipv4 = Some(address.clone());
    assert!(ws.remove_server(&id));
    (ws, address)
}

fn look(ws: &mut Workspace, dns: &dyn DnsLookup) {
    let looked: Vec<_> = ws.leftovers.clone().into_iter().map(|left| { let points = left.look(dns); (left, points) }).collect();
    ws.note_leftovers(&looked);
}

#[test]
fn a_name_stays_in_the_list_until_it_points_somewhere_else() {
    let (mut ws, address) = without_the_mail_server();
    let left = ws.leftovers.first().expect("the name of the mail server").clone();
    assert!(left.name.starts_with("mail.") && left.zone.as_ref().is_some_and(|zone| left.name.ends_with(zone.as_str())));
    assert_eq!((left.address.to_string(), left.seen), (address.clone(), Seen::NotYet));

    let names: Vec<String> = ws.leftovers.iter().map(|left| left.name.clone()).collect();
    let mut dns = StaticDns::new();
    for name in &names {
        dns.set(name, Kind::A, &["198.51.100.1", &address]);
    }
    look(&mut ws, &dns);
    assert!(!ws.leftovers.is_empty() && ws.leftovers.iter().all(|left| left.seen == Seen::StillThere));

    // the name is still there after saving and loading the workspace
    let text = serde_json::to_string(&ws).expect("a file");
    assert_eq!(serde_json::from_str::<Workspace>(&text).expect("the same").leftovers, ws.leftovers);

    dns.set(&names[0], Kind::A, &["198.51.100.1"]);
    look(&mut ws, &dns);
    assert!(ws.leftovers.iter().all(|left| left.name != names[0]));
}

#[test]
fn no_answer_settles_nothing_and_an_address_that_is_ours_again_does() {
    let (mut ws, address) = without_the_mail_server();
    let mut again = sample().servers.remove(0);
    let looked: Vec<_> = ws.leftovers.iter().cloned().map(|left| (left, Points::NoAnswer)).collect();
    ws.note_leftovers(&looked);
    assert_eq!(ws.leftovers.len(), looked.len());
    again.ipv4 = Some(address);
    ws.servers.push(again);
    ws.note_leftovers(&[]);
    assert!(ws.leftovers.is_empty());
}
