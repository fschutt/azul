use azworkspace_core::{
    admin_model::sample,
    dns_records::{verify, State},
    domain_connect::{apply_url, discover, ApplyRequest, Route, Service, SignatureOrder, TemplateState},
    limits::Limits,
};

use super::*;
use crate::ws::Services;

fn found(domain: &str) -> azworkspace_core::domain_connect::Discovery {
    discover(&discovery_dns(), &SampleHttp::default(), domain, Service::MailStalwart, &Limits::default()).expect("the sample DNS answers")
}

#[test]
fn the_first_case_is_cloudflare_with_our_template_and_the_route_is_automatic_with_a_signer() {
    let found = found(CASE_CONNECT);
    assert_eq!(found.provider_name().as_deref(), Some("Cloudflare"));
    assert_eq!(found.template, TemplateState::Known);
    assert_eq!(found.route(true), Route::Automatic);
    assert!(matches!(found.route(false), Route::Checklist { .. }));
}

#[test]
fn the_second_case_is_godaddy_without_our_template_and_the_route_is_the_checklist() {
    let found = found(CASE_NO_TEMPLATE);
    assert_eq!(found.provider_name().as_deref(), Some("GoDaddy"));
    assert_eq!(found.template, TemplateState::NotOnboarded);
    match found.route(true) {
        Route::Checklist { why } => assert_eq!(why.key, "azworkspace-dc-why-no-template"),
        Route::Automatic => panic!("a provider without our template cannot be automatic"),
    }
}

#[test]
fn an_unknown_provider_and_the_companys_own_name_servers_have_no_provider_name() {
    for domain in [CASE_UNKNOWN, CASE_OWN_NS] {
        let found = found(domain);
        assert_eq!(found.provider_name(), None, "{domain}");
        match found.route(true) {
            Route::Checklist { why } => assert_eq!(why.key, "azworkspace-dc-why-no-provider"),
            Route::Automatic => panic!("no provider, no automatic route"),
        }
    }
    assert_eq!(found(CASE_OWN_NS).name_servers, vec!["ns1.ownns.example".to_string(), "ns2.ownns.example".to_string()]);
}

#[test]
fn a_signer_that_cannot_be_reached_gives_no_link() {
    let found = found(CASE_CONNECT);
    let settings = found.settings.as_ref().expect("the settings of the provider");
    let request = ApplyRequest {
        settings,
        service: Service::MailStalwart,
        zone: &found.zone,
        host: None,
        variables: &[],
        groups: None,
        state: None,
        order: SignatureOrder::default(),
    };
    assert!(apply_url(&request, Some(&SampleSigner { works: true })).is_ok());
    let failed = apply_url(&request, Some(&SampleSigner { works: false })).expect_err("the signer is down");
    assert_eq!(failed.key, "azworkspace-dc-signer-unreachable");
    let none = apply_url(&request, None).expect_err("no signer at all");
    assert_eq!(none.key, "azworkspace-dc-no-signer");
}

#[test]
fn the_check_reads_back_as_many_records_as_the_sample_dns_holds() {
    let mut ws = sample();
    let records = &mut ws.domains[0].records;
    let total = records.len();
    verify(&dns_answering(records, 3), records);
    let found_count = records.iter().filter(|r| r.state == State::Found).count();
    assert_eq!(found_count, 3);
    verify(&dns_answering(records, 99), records);
    assert_eq!(records.iter().filter(|r| r.state == State::Found).count(), total);
    verify(&dns_answering(records, 0), records);
    assert_eq!(records.iter().filter(|r| r.state == State::Found).count(), 0);
}

#[test]
fn the_sample_server_shows_one_host_key_and_answers_only_the_few_scripts_of_a_sample_run() {
    let ssh = SampleSsh::default();
    let key = ssh.scan_host_key("203.0.113.10", 22).expect("a host key");
    assert_eq!(key.fingerprint, SAMPLE_FINGERPRINT);
    assert!(SampleReach(true).can_connect("203.0.113.10", 25));
    assert!(!SampleReach(false).can_connect("203.0.113.10", 25));
}

#[test]
fn the_sample_keyring_keeps_a_secret_in_memory_and_shows_only_names() {
    let keyring = SampleKeyring::default();
    assert_eq!(keyring.get("a").expect("reads"), None);
    keyring.set("a", "top-secret-text").expect("takes it");
    assert_eq!(keyring.get("a").expect("reads").as_deref(), Some("top-secret-text"));
    assert_eq!(keyring.names(), vec!["a".to_string()]);
    let shown = format!("{keyring:?}");
    assert!(shown.contains('a') && !shown.contains("top-secret-text"), "{shown}");
    keyring.delete("a").expect("removes it");
    keyring.delete("a").expect("a missing entry is no error");
    assert_eq!(keyring.get("a").expect("reads"), None);
    assert_eq!(keyring.protection(), Protection::Memory);
}

#[test]
fn the_sample_services_have_a_keyring_that_starts_empty() {
    let services = Services::sample();
    assert_eq!(services.keyring.get("azworkspace.relay.example.org").expect("reads"), None);
}
