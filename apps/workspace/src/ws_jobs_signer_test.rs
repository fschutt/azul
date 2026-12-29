//! The link of the one-click way against the local stack of the testbeds (a provider simulator
//! written from the Domain Connect specification, the signing service with a throw-away key, a
//! test DNS server and a browser), and the calm answer where that way is not there. Nothing
//! leaves this computer. Where the simulator differs from the real providers is written at the
//! top of `azul-workspace-testbeds/src/dc_sim.rs`.

use azworkspace_core::{
    dns_records::{mail_records, verify, DkimAlgorithm, DkimKey, DmarcPolicy, State},
    domain_connect::{discover, Service},
};
use azworkspace_testbeds::{
    browser::Browser,
    dc_sim::{Config, Event},
    lab::{Lab, DOMAIN, SERVER_IP},
};

use super::*;
use crate::ws::{production_signer, Services};

fn spec() -> MailSpec {
    MailSpec {
        domain: DOMAIN.to_string(),
        server_ip: Some(SERVER_IP.to_string()),
        dkim: vec![
            DkimKey { selector: "azlin1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtV2Ghjm".to_string() },
            DkimKey { selector: "azlined1".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    }
}

fn found(lab: &Lab) -> Discovery {
    discover(&lab.dns, &lab.net, DOMAIN, Service::MailStalwart, &Limits::default()).expect("a discovery")
}

/// Services whose signer is the app's own client, reaching the signing service of the lab.
fn services_of(lab: &Lab) -> Services {
    Services { signer: Some(production_signer(std::sync::Arc::new(lab.net.clone()))), ..Services::sample() }
}

fn all_found(lab: &Lab) -> bool {
    let mut rows = mail_records(&spec());
    verify(&lab.dns, &mut rows);
    rows.iter().all(|row| row.state == State::Found)
}

#[test]
fn the_link_the_app_makes_is_opened_by_every_kind_of_provider_and_the_lines_arrive() {
    for config in [Config::cloudflare(), Config::godaddy(), Config::other()] {
        let lab = Lab::new(config.clone()).expect("a lab");
        let found = found(&lab);
        let url = apply_link(&found, &spec(), MailMove::NotYet, &services_of(&lab)).unwrap_or_else(|words| panic!("{:?}: {words:?}", config.flavour));
        let browser = Browser::new(&lab.net);
        let opened = browser.get(&url).expect("the page of the provider");
        assert_eq!(opened.status, 200, "{:?}: {}", config.flavour, opened.body);
        assert!(!all_found(&lab), "nothing is written before the user approves");
        let back = browser.post(&opened.form_ending("approve").expect("an approve button")).expect("approved");
        assert_eq!(back.status, 302);
        assert!(all_found(&lab), "{:?}: the app reads the DNS and finds every line", config.flavour);
        assert_eq!(lab.signer.counters().signed, 1, "{:?}", config.flavour);
    }
}

#[test]
fn without_a_signing_service_the_answer_is_the_calm_sentence_with_the_number_of_lines() {
    let lab = Lab::new(Config::godaddy()).expect("a lab");
    let found = found(&lab);
    let services = Services { signer: None, ..services_of(&lab) };
    let words = apply_link(&found, &spec(), MailMove::NotYet, &services).expect_err("rows");
    assert_eq!(words.key, "azworkspace-path-calm");
    assert_eq!(words.get("count"), Some(mail_records(&spec()).len().to_string().as_str()));
    assert!(words.get("provider").is_some_and(|name| !name.is_empty()));
    assert_eq!(lab.signer.counters().signed, 0);
}

#[test]
fn a_signing_service_that_does_not_answer_gives_the_same_calm_sentence_and_no_link() {
    let lab = Lab::new(Config::cloudflare()).expect("a lab");
    let found = found(&lab);
    let services = Services { signer: Some(std::sync::Arc::new(crate::ws_fakes::SampleSigner { works: false })), ..services_of(&lab) };
    let words = apply_link(&found, &spec(), MailMove::NotYet, &services).expect_err("rows");
    assert_eq!(words.key, "azworkspace-path-calm");
}

#[test]
fn a_signing_service_that_refuses_the_request_gives_the_calm_sentence_and_the_provider_sees_nothing() {
    let lab = Lab::new(Config::godaddy()).expect("a lab");
    let found = found(&lab);
    // an address the service does not sign for: it would point the mail at the user's own computer
    let mut loopback = spec();
    loopback.server_ip = Some("127.0.0.1".to_string());
    let words = apply_link(&found, &loopback, MailMove::NotYet, &services_of(&lab)).expect_err("rows");
    assert_eq!(words.key, "azworkspace-path-calm");
    assert_eq!(lab.signer.counters().signed, 0);
    assert!(lab.provider.events().iter().all(|event| !matches!(event, Event::Opened { .. })), "no link, no page");
}

#[test]
fn a_domain_with_name_servers_of_its_own_is_the_rows_whatever_the_signer_says() {
    let lab = Lab::new(Config::godaddy()).expect("a lab");
    let mut found = found(&lab);
    // the name servers are names inside the zone itself
    found.name_servers = vec![format!("ns1.{DOMAIN}"), format!("ns2.{DOMAIN}")];
    let words = apply_link(&found, &spec(), MailMove::NotYet, &services_of(&lab)).expect_err("rows");
    assert_eq!(words.key, "azworkspace-path-own");
    assert_eq!(lab.signer.counters().signed, 0);
}
