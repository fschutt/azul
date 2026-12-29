//! The whole one-click journey, with the app's own code on every step and a simulator on the other
//! side of each: discover the provider (the app's DNS client against the test DNS server, the
//! app's HTTP calls against the provider simulator), choose the way, ask the signing service
//! through the app's real client, open the link in the simulated browser, approve, and read the
//! DNS to see that the records are there. Then each way it can go wrong, and what the app says.

use azworkspace_core::{
    dns_path::{choose, Path, PathInput},
    dns_records::{conflicts, mail_records, verify, DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec, Role, State},
    domain_connect::{apply_url, discover, mail_variables, ApplyRequest, Discovery, Route, Service, SignatureOrder},
    limits::Limits,
    words::Words,
};

use crate::{
    browser::Browser,
    dc_sim::{Behaviour, Config, Event},
    lab::{Lab, DOMAIN, SERVER_IP},
};

pub(crate) fn spec() -> MailSpec {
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

pub(crate) fn discovery(lab: &Lab) -> Discovery {
    discover(&lab.dns, &lab.net, DOMAIN, Service::MailStalwart, &Limits::default()).unwrap()
}

/// The link, through the app's real client of the signing service.
pub(crate) fn link(lab: &Lab, discovery: &Discovery) -> Result<String, Words> {
    let variables = mail_variables(&spec())?;
    let signer = lab.http_signer();
    apply_url(
        &ApplyRequest {
            settings: discovery.settings.as_ref().ok_or_else(|| Words::new("test-no-settings"))?,
            service: Service::MailStalwart,
            zone: &discovery.zone,
            host: None,
            variables: &variables,
            groups: None,
            state: Some("e2e-1"),
            order: SignatureOrder::default(),
        },
        Some(&signer),
    )
}

fn states(lab: &Lab) -> Vec<(Role, State)> {
    let mut rows = mail_records(&spec());
    verify(&lab.dns, &mut rows);
    rows.into_iter().map(|r| (r.role, r.state)).collect()
}

fn all_found(lab: &Lab) -> bool {
    states(lab).iter().all(|(_, s)| *s == State::Found)
}

fn input(discovery: &Discovery, can_sign: bool) -> PathInput<'_> {
    PathInput { discovery, can_sign, cloudflare_token: false, own_servers: false, lines: mail_records(&spec()).len() }
}

#[test]
fn every_provider_flow_ends_with_the_records_in_dns_and_every_row_green() {
    for config in [Config::cloudflare(), Config::godaddy(), Config::other()] {
        let lab = Lab::new(config.clone()).unwrap();
        let found = discovery(&lab);
        assert_eq!(choose(&input(&found, true)).path, Path::OneClick, "{:?}", config.flavour);
        assert!(states(&lab).iter().all(|(_, s)| *s == State::Missing), "nothing is there yet");

        let url = link(&lab, &found).unwrap();
        let browser = Browser::new(&lab.net);
        let opened = browser.get(&url).unwrap();
        assert_eq!(opened.status, 200, "{:?}: {}", config.flavour, opened.body);
        // the provider has written nothing before the user approves
        assert!(states(&lab).iter().all(|(_, s)| *s == State::Missing));
        let back = browser.post(&opened.form_ending("approve").unwrap()).unwrap();
        assert_eq!(back.status, 302);
        assert!(back.location.as_deref().unwrap().starts_with("https://workspace.azlin.io/domainconnect/done"));
        // the redirect proves nothing: the app reads the DNS
        assert!(all_found(&lab), "{:?}: {:?}", config.flavour, states(&lab));
    }
}

#[test]
fn the_link_the_app_sends_to_the_signing_service_is_the_link_the_provider_checks() {
    let lab = Lab::new(Config::cloudflare()).unwrap();
    let found = discovery(&lab);
    let url = link(&lab, &found).unwrap();
    // the service answered through the app's client, and counted it
    assert_eq!(lab.signer.counters().signed, 1);
    assert!(url.contains("&key=_dcpubkeyv1&sig="), "Cloudflare wants the signature last: {url}");
    assert_eq!(Browser::new(&lab.net).get(&url).unwrap().status, 200);
    assert!(lab.provider.events().iter().any(|e| matches!(e, Event::Opened { .. })));
}

#[test]
fn the_signing_service_refuses_what_is_not_ours_and_the_app_says_why_in_its_own_words() {
    let lab = Lab::new(Config::godaddy()).unwrap();
    let found = discovery(&lab);
    let mut variables = mail_variables(&spec()).unwrap();
    for (name, value) in &mut variables {
        if name == "ip" {
            *value = "127.0.0.1".to_string();
        }
    }
    let request = ApplyRequest { settings: found.settings.as_ref().unwrap(), service: Service::MailStalwart, zone: DOMAIN, host: None, variables: &variables, groups: None, state: None, order: SignatureOrder::default() };
    let words = apply_url(&request, Some(&lab.http_signer())).unwrap_err();
    assert_eq!(words.key, "azworkspace-dc-signer-refused");
    assert_eq!(words.get("reason"), Some("value"));
    assert!(lab.provider.events().iter().all(|e| !matches!(e, Event::Opened { .. })), "no link, no page");
    assert_eq!(lab.signer.counters().signed, 0);
}

#[test]
fn a_signing_service_that_does_not_answer_gives_the_rows_with_a_calm_sentence() {
    let lab = Lab::new(Config::godaddy()).unwrap();
    lab.net.break_host("workspace.azlin.io", "timed out");
    let found = discovery(&lab);
    assert_eq!(link(&lab, &found).unwrap_err().key, "azworkspace-dc-signer-unreachable");
    // the app knows no signer answers: it takes the rows
    let chosen = choose(&input(&found, false));
    assert!(matches!(&chosen.path, Path::Rows { why } if why.key == "azworkspace-dc-why-no-signer"));
    assert_eq!(chosen.sentence.key, "azworkspace-path-calm");
    assert_eq!(chosen.sentence.get("provider"), Some("GoDaddy"));
    assert_eq!(chosen.sentence.get("count"), Some("11"));
}

#[test]
fn a_provider_that_has_not_turned_the_template_on_gives_the_rows_with_a_calm_sentence() {
    let lab = Lab::new(Config::other()).unwrap();
    lab.provider.set_onboarded("mail-stalwart", false);
    let found = discovery(&lab);
    assert!(matches!(found.route(true), Route::Checklist { .. }));
    let chosen = choose(&input(&found, true));
    assert!(matches!(&chosen.path, Path::Rows { why } if why.key == "azworkspace-dc-why-no-template"));
    assert_eq!(chosen.sentence.get("provider"), Some("ExampleDNS (dc.dns-example.net)"));
}

#[test]
fn a_provider_that_cannot_be_asked_gives_the_rows_and_the_user_can_still_finish_by_hand() {
    let lab = Lab::new(Config::godaddy()).unwrap();
    lab.net.break_host("domainconnect.api.godaddy.com", "timed out");
    let found = discovery(&lab);
    let chosen = choose(&input(&found, true));
    assert!(matches!(chosen.path, Path::Rows { .. }));
    assert_eq!(chosen.sentence.key, "azworkspace-path-calm");
    // the user copies the rows into the provider's own page: here, into the zone
    for row in mail_records(&spec()) {
        match row.role {
            Role::Address => lab.zone.add(&row.fqdn, crate::dns_server::Rdata::A(SERVER_IP.parse().unwrap())),
            Role::MailExchanger => lab.zone.add(&row.fqdn, crate::dns_server::Rdata::Mx(10, "mail.example.org".to_string())),
            Role::Alias => lab.zone.add(&row.fqdn, crate::dns_server::Rdata::Cname(row.value.clone())),
            Role::Service => {
                // `priority weight port target`, as the row shows it
                let parts: Vec<&str> = row.value.split_whitespace().collect();
                let [priority, weight, port, target] = parts.as_slice() else { panic!("a service row is four words: {}", row.value) };
                lab.zone.add(&row.fqdn, crate::dns_server::Rdata::Srv(priority.parse().unwrap(), weight.parse().unwrap(), port.parse().unwrap(), (*target).to_string()));
            }
            _ => lab.zone.add_txt(&row.fqdn, &row.value),
        }
    }
    assert!(all_found(&lab), "{:?}", states(&lab));
}

#[test]
fn a_user_who_cancels_leaves_dns_as_it_was_and_the_app_sees_nothing_there() {
    let lab = Lab::new(Config::godaddy()).unwrap();
    let found = discovery(&lab);
    let browser = Browser::new(&lab.net);
    let opened = browser.get(&link(&lab, &found).unwrap()).unwrap();
    let back = browser.post(&opened.form_ending("cancel").unwrap()).unwrap();
    assert!(back.location.as_deref().unwrap().contains("error=access_denied"));
    assert!(states(&lab).iter().all(|(_, s)| *s == State::Missing), "{:?}", states(&lab));
}

#[test]
fn a_provider_page_that_breaks_or_hangs_leaves_dns_as_it_was() {
    let lab = Lab::new(Config::cloudflare()).unwrap();
    let found = discovery(&lab);
    let url = link(&lab, &found).unwrap();
    lab.provider.set_behaviour(Behaviour::ApplyErrorPage);
    assert_eq!(Browser::new(&lab.net).get(&url).unwrap().status, 500);
    lab.provider.set_behaviour(Behaviour::Normal);
    lab.net.break_host("dash.cloudflare.com", "timed out");
    assert!(Browser::new(&lab.net).get(&url).is_err());
    assert!(states(&lab).iter().all(|(_, s)| *s == State::Missing));
}

#[test]
fn an_old_dmarc_record_is_found_before_the_link_and_cloudflare_leaves_two_standing() {
    let lab = Lab::new(Config::cloudflare()).unwrap();
    lab.zone.add_txt("_dmarc.example.org", "v=DMARC1; p=reject; rua=mailto:old@example.org");
    // the app looks first and can tell the user what is in the way
    let rows = mail_records(&spec());
    let scan = conflicts(&lab.dns, &rows);
    assert_eq!(scan.found.len(), 1);
    assert_eq!((scan.found[0].role, scan.found[0].fqdn.as_str()), (Role::Dmarc, "_dmarc.example.org"));
    assert_eq!(scan.found[0].words().key, "azworkspace-conflict-dmarc");

    let found = discovery(&lab);
    let browser = Browser::new(&lab.net);
    let opened = browser.get(&link(&lab, &found).unwrap()).unwrap();
    browser.post(&opened.form_ending("approve").unwrap()).unwrap();

    // Cloudflare ignores the template's conflict rule: two DMARC records stand, and no receiver
    // finds a policy. The app's check says so, and every other row is green.
    assert_eq!(lab.zone.texts("_dmarc.example.org", 16).len(), 2);
    let dmarc = states(&lab).into_iter().find(|(role, _)| *role == Role::Dmarc).unwrap().1;
    assert!(matches!(dmarc, State::Wrong(ref why) if why.contains("more than one DMARC")), "{dmarc:?}");
    assert!(states(&lab).iter().filter(|(role, _)| *role != Role::Dmarc).all(|(_, s)| *s == State::Found));
}

#[test]
fn a_provider_that_follows_the_template_replaces_the_old_dmarc_record() {
    for config in [Config::godaddy(), Config::other()] {
        let lab = Lab::new(config).unwrap();
        lab.zone.add_txt("_dmarc.example.org", "v=DMARC1; p=reject; rua=mailto:old@example.org");
        let found = discovery(&lab);
        let browser = Browser::new(&lab.net);
        let opened = browser.get(&link(&lab, &found).unwrap()).unwrap();
        browser.post(&opened.form_ending("approve").unwrap()).unwrap();
        assert_eq!(lab.zone.texts("_dmarc.example.org", 16), ["v=DMARC1; p=none; rua=mailto:postmaster@example.org"]);
        assert!(all_found(&lab), "{:?}", states(&lab));
    }
}

#[test]
fn the_app_that_asks_a_second_time_after_a_success_changes_nothing() {
    let lab = Lab::new(Config::godaddy()).unwrap();
    let found = discovery(&lab);
    let browser = Browser::new(&lab.net);
    for _ in 0..2 {
        let opened = browser.get(&link(&lab, &found).unwrap()).unwrap();
        browser.post(&opened.form_ending("approve").unwrap()).unwrap();
    }
    assert!(all_found(&lab));
    assert_eq!(lab.zone.texts("mail.example.org", 1), ["203.0.113.7"], "one address, not two");
    assert_eq!(lab.zone.texts("_dmarc.example.org", 16).len(), 1);
    assert_eq!(lab.zone.texts("example.org", 15).len(), 1);
}
