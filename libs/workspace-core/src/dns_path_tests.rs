//! The way the lines are written, and the calm sentence for the rows: each case that takes the
//! rows has its own test, and none of them is an error.

use crate::{
    dns::{Kind, StaticDns},
    dns_path::{choose, own_servers, Path, PathInput},
    domain_connect::{Discovery, FoundBy, ProviderSettings, TemplateState},
};

fn settings(sync: Option<&str>) -> ProviderSettings {
    ProviderSettings {
        provider_id: "godaddy.com".to_string(),
        provider_name: "GoDaddy".to_string(),
        provider_display_name: None,
        url_api: "https://domainconnect.api.godaddy.com".to_string(),
        url_sync_ux: sync.map(str::to_string),
        url_async_ux: None,
    }
}

fn godaddy(template: TemplateState, sync: Option<&str>) -> Discovery {
    Discovery {
        input: "example.org".to_string(),
        zone: "example.org".to_string(),
        host: None,
        name_servers: vec!["ns1.domaincontrol.com".to_string(), "ns2.domaincontrol.com".to_string()],
        endpoint: Some("domainconnect.api.godaddy.com".to_string()),
        found_by: Some(FoundBy::Txt),
        settings: Some(settings(sync)),
        template,
        problems: Vec::new(),
    }
}

fn cloudflare(template: TemplateState) -> Discovery {
    Discovery {
        name_servers: vec!["ada.ns.cloudflare.com".to_string(), "matteo.ns.cloudflare.com".to_string()],
        endpoint: Some("api.cloudflare.com/client/v4/dns/domainconnect".to_string()),
        settings: Some(ProviderSettings {
            provider_id: "cloudflare.com".to_string(),
            provider_name: "Cloudflare".to_string(),
            ..settings(Some("https://dash.cloudflare.com/domain-connect"))
        }),
        ..godaddy(template, None)
    }
}

fn unknown() -> Discovery {
    Discovery {
        name_servers: vec!["ns1.example.net".to_string()],
        endpoint: None,
        found_by: None,
        settings: None,
        template: TemplateState::NotChecked,
        ..godaddy(TemplateState::NotChecked, None)
    }
}

fn input(discovery: &Discovery) -> PathInput<'_> {
    PathInput { discovery, can_sign: true, cloudflare_token: false, own_servers: false, lines: 6 }
}

const SYNC: Option<&str> = Some("https://dcc.godaddy.com/manage/dnstemplate");

#[test]
fn a_provider_that_takes_our_template_and_a_signer_that_answers_give_the_one_click() {
    let d = godaddy(TemplateState::Known, SYNC);
    let got = choose(&input(&d));
    assert_eq!(got.path, Path::OneClick);
    assert_eq!(got.provider.as_deref(), Some("GoDaddy"));
    assert_eq!(got.sentence.key, "azworkspace-path-one-click");
}

#[test]
fn the_signer_does_not_answer_and_the_rows_come_with_a_calm_sentence() {
    let d = godaddy(TemplateState::Known, SYNC);
    let got = choose(&PathInput { can_sign: false, ..input(&d) });
    assert_eq!(got.path, Path::Rows { why: crate::words::Words::new("azworkspace-dc-why-no-signer") });
    assert_eq!(got.sentence.key, "azworkspace-path-calm");
    assert_eq!(got.sentence.get("provider"), Some("GoDaddy"));
    assert_eq!(got.sentence.get("count"), Some("6"));
}

#[test]
fn the_provider_answers_404_for_our_template_and_the_rows_come_with_a_calm_sentence() {
    let d = godaddy(TemplateState::NotOnboarded, SYNC);
    let got = choose(&input(&d));
    assert!(matches!(&got.path, Path::Rows { why } if why.key == "azworkspace-dc-why-no-template"), "{:?}", got.path);
    assert_eq!(got.sentence.key, "azworkspace-path-calm");
    assert_eq!(got.sentence.get("provider"), Some("GoDaddy"));
}

#[test]
fn the_provider_cannot_be_asked_about_our_template_and_the_rows_come_with_a_calm_sentence() {
    let d = godaddy(TemplateState::NotChecked, SYNC);
    let got = choose(&input(&d));
    assert!(matches!(&got.path, Path::Rows { why } if why.key == "azworkspace-dc-why-unchecked"));
    assert_eq!(got.sentence.key, "azworkspace-path-calm");
}

#[test]
fn the_provider_has_no_click_page_and_the_rows_come_with_a_calm_sentence() {
    let d = godaddy(TemplateState::Known, None);
    let got = choose(&input(&d));
    assert!(matches!(&got.path, Path::Rows { why } if why.key == "azworkspace-dc-why-no-sync"));
    assert_eq!(got.sentence.key, "azworkspace-path-calm");
}

#[test]
fn a_provider_nobody_knows_gets_the_rows_and_a_sentence_without_a_name() {
    let d = unknown();
    let got = choose(&input(&d));
    assert!(matches!(&got.path, Path::Rows { why } if why.key == "azworkspace-dc-why-no-provider"));
    assert_eq!(got.provider, None);
    assert_eq!(got.sentence.key, "azworkspace-path-calm-unknown");
    assert_eq!(got.sentence.get("count"), Some("6"));
}

#[test]
fn name_servers_of_the_user_get_the_rows_whatever_else_is_true() {
    let d = godaddy(TemplateState::Known, SYNC);
    let got = choose(&PathInput { own_servers: true, ..input(&d) });
    assert!(matches!(&got.path, Path::Rows { why } if why.key == "azworkspace-path-why-own-servers"));
    assert_eq!(got.sentence.key, "azworkspace-path-own");
    assert_eq!(got.sentence.get("count"), Some("6"));
    // a Cloudflare token does not override the user's own servers
    let c = cloudflare(TemplateState::NotOnboarded);
    let got = choose(&PathInput { own_servers: true, cloudflare_token: true, ..input(&c) });
    assert!(matches!(got.path, Path::Rows { .. }));
}

#[test]
fn a_cloudflare_token_gives_the_native_path_even_when_domain_connect_is_not_onboarded() {
    let c = cloudflare(TemplateState::NotOnboarded);
    let got = choose(&PathInput { cloudflare_token: true, ..input(&c) });
    assert!(matches!(&got.path, Path::Native(p) if p.id == "cloudflare"), "{:?}", got.path);
    assert_eq!(got.sentence.key, "azworkspace-path-native");
    assert_eq!(got.sentence.get("provider"), Some("Cloudflare"));
    // a token for another provider's name servers does nothing
    let g = godaddy(TemplateState::NotOnboarded, SYNC);
    assert!(matches!(choose(&PathInput { cloudflare_token: true, ..input(&g) }).path, Path::Rows { .. }));
}

#[test]
fn cloudflare_without_a_token_takes_the_rows_in_the_first_release() {
    let c = cloudflare(TemplateState::NotOnboarded);
    let got = choose(&input(&c));
    assert!(matches!(got.path, Path::Rows { .. }));
    assert_eq!(got.sentence.key, "azworkspace-path-calm");
    assert_eq!(got.sentence.get("provider"), Some("Cloudflare"));
}

#[test]
fn the_name_servers_are_the_users_own_when_they_lie_in_the_zone_or_point_to_the_server() {
    let dns = StaticDns::new().with("dns.provider.example", Kind::A, &["203.0.113.7"]).with("ns.elsewhere.example", Kind::A, &["198.51.100.1"]);
    let ips = vec!["203.0.113.7".to_string()];
    let own = |servers: &[&str]| own_servers(&dns, "example.org", &servers.iter().map(|s| (*s).to_string()).collect::<Vec<_>>(), &ips);
    assert!(own(&["ns1.example.org", "ns2.example.org"]), "names inside the zone");
    assert!(own(&["dns.provider.example"]), "a name that points at the server being installed");
    assert!(!own(&["ns.elsewhere.example"]));
    assert!(!own(&["ns1.example.org", "ns.elsewhere.example"]), "one that is not the user's is enough");
    assert!(!own(&[]), "no name servers is not 'own servers'");
    assert!(!own(&["ns1.domaincontrol.com"]));
    assert!(!own(&["evilexample.org"]), "a name that only ends the same is no name in the zone");
    let mut down = StaticDns::new();
    down.down = true;
    assert!(!own_servers(&down, "example.org", &["dns.provider.example".to_string()], &ips), "no answer is no proof");
}
