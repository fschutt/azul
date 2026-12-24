use super::*;
use crate::networks_sample::sample_with_networks;

#[test]
fn what_is_on_a_server_is_what_is_lost_with_it() {
    let mut ws = sample_with_networks();
    let mail = ws.domains.iter().find_map(|d| d.mail_server.clone()).expect("the sample has a mail server");
    let on = ws.on_server(&mail);
    assert!(!on.mail.is_empty() && on.matters());
    assert_eq!(on.mailboxes, ws.people.iter().filter(|p| p.has_mailbox() && p.mail.as_ref().is_some_and(|own| on.mail.iter().any(|domain| own.is_at(domain)))).count());
    assert_eq!(on.lines()[0].key, "azworkspace-vm-on-mail");
    assert!(on.names().contains(&format!("mail.{}", on.mail[0])));

    let page = ws.pages.list.iter().position(|p| p.mode == PageMode::Proxy && !p.vms.is_empty()).expect("the sample has a page on a server");
    let (vm, address) = (ws.pages.list[page].vms[0].clone(), ws.pages.list[page].address.clone());
    ws.pages.list[page].vms = vec![vm.clone()];
    assert!(ws.on_server(&vm).pages_alone.contains(&address));
    ws.pages.list[page].vms.push("srv-other".to_string());
    let on = ws.on_server(&vm);
    assert!(on.pages_shared.contains(&address) && !on.pages_alone.contains(&address), "another server serves it too");
    assert!(on.names_words().is_some());

    assert_eq!(ws.on_server("nobody"), OnServer::default());
    assert!(OnServer::default().lines().is_empty() && OnServer::default().names_words().is_none() && !OnServer::default().matters());
}

#[test]
fn a_long_list_names_five_and_counts_the_rest() {
    let on = OnServer { pages_alone: (0..8).map(|n| format!("p{n}.example")).collect(), ..OnServer::default() };
    assert_eq!(on.lines()[0].get("pages"), Some("p0.example, p1.example, p2.example, p3.example, p4.example (+3)"));
}
