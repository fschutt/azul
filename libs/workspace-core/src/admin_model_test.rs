use super::*;

/// Finding 20 of the usability review: a typing error in a server or a domain can be corrected.
#[test]
fn a_server_is_changed_and_another_address_needs_its_key_confirmed_again() {
    let limits = Limits::default();
    let mut ws = sample();
    let id = ws.servers[0].id.clone();
    ws.servers[0].programs.clear();
    ws.servers[0].host_key = Some("SHA256:known".to_string());
    let (host, port, user) = (ws.servers[0].host.clone(), ws.servers[0].port, ws.servers[0].user.clone());
    assert_eq!(ws.change_server(&id, " Mail ", &host, port, &user, &limits), Ok(false));
    assert_eq!((ws.servers[0].name.as_str(), ws.servers[0].host_key.is_some()), ("Mail", true), "only the name changed");
    assert_eq!(ws.change_server(&id, "", "Mail2.Example.net", 2222, &user, &limits), Ok(true));
    let server = &ws.servers[0];
    assert_eq!((server.name.as_str(), server.host.as_str(), server.port, server.host_key.is_none(), server.checks.len()), ("mail2.example.net", "mail2.example.net", 2222, true, 0));
    assert!(ws.change_server(&id, "", "not a host", 22, &user, &limits).is_err());
    assert_eq!(ws.change_server("srv-none", "", "a.example.net", 22, &user, &limits).map_err(|w| w.key), Err("azworkspace-model-unknown".to_string()));
}

#[test]
fn a_server_with_azproxy_keeps_its_address() {
    let limits = Limits::default();
    let mut ws = crate::networks_sample::sample_with_networks();
    let server = ws.servers.iter().find(|s| !s.programs.is_empty()).cloned().expect("a server with a program");
    assert_eq!(ws.change_server(&server.id, "Edge", &server.host, server.port, &server.user, &limits), Ok(false));
    assert_eq!(ws.change_server(&server.id, "Edge", "203.0.113.99", server.port, &server.user, &limits).map_err(|w| w.key), Err("azworkspace-model-server-programs".to_string()));
}

#[test]
fn a_domain_leaves_the_list_when_nobody_has_an_address_there() {
    let mut ws = sample();
    let name = ws.domains[0].name.clone();
    let refused = ws.remove_domain(&name).expect_err("people have addresses there");
    assert_eq!(refused.key, "azworkspace-model-domain-people");
    ws.people.clear();
    assert_eq!(ws.remove_domain(&name.to_uppercase()), Ok(()));
    assert!(ws.domain(&name).is_none());
    assert_eq!(ws.remove_domain(&name).map_err(|w| w.key), Err("azworkspace-model-unknown".to_string()));
}
