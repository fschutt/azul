//! Domain Connect: discovery against stand-in DNS and a stand-in provider, the apply link, the
//! variables, and that the template files match what the code sends. No network.

use std::{collections::BTreeSet, sync::Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Transport};

use crate::{
    dns::{Kind, StaticDns},
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec},
    domain_connect::{
        apply_url, discover, mail_variables, page_variables, percent_encode, ApplyRequest, Discovery, FoundBy, ProviderSettings,
        Route, Service, Signed, TemplateState, UrlSigner, KNOWN_PROVIDERS, PROVIDER_ID, REDIRECT_URI,
    },
    limits::Limits,
};

/// A provider's web service: the answers to the addresses it knows, an error for any other.
struct FakeProvider {
    routes: Vec<(String, u16, String)>,
    asked: Mutex<Vec<String>>,
}

impl FakeProvider {
    fn new(routes: &[(&str, u16, &str)]) -> FakeProvider {
        FakeProvider {
            routes: routes.iter().map(|(u, s, b)| ((*u).to_string(), *s, (*b).to_string())).collect(),
            asked: Mutex::new(Vec::new()),
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Transport for FakeProvider {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.asked.lock().unwrap().push(call.url.clone());
        match self.routes.iter().find(|(url, _, _)| *url == call.url) {
            Some((_, status, body)) => Ok(HttpReply { status: *status, headers: Vec::new(), body: body.clone().into_bytes() }),
            None => Err(format!("no route to {}", call.url)),
        }
    }
}

const GODADDY_SETTINGS: &str = r#"{"providerId":"godaddy.com","providerName":"GoDaddy","providerDisplayName":"GoDaddy","urlSyncUX":"https://dcc.godaddy.com/manage","urlAsyncUX":"https://dcc.godaddy.com/manage","urlAPI":"https://domainconnect.api.godaddy.com","urlControlPanel":"https://dcc.godaddy.com/manage/dns","nameServers":["ns1.domaincontrol.com"]}"#;

const CLOUDFLARE_SETTINGS: &str = r#"{"providerId":"cloudflare.com","providerName":"Cloudflare","urlSyncUX":"https://dash.cloudflare.com/domainconnect","urlAPI":"https://api.cloudflare.com/client/v4/dns/domainconnect"}"#;

fn limits() -> Limits {
    Limits::default()
}

fn godaddy_dns() -> StaticDns {
    StaticDns::new()
        .with("example.org", Kind::Ns, &["ns55.domaincontrol.com", "ns56.domaincontrol.com"])
        .with("_domainconnect.example.org", Kind::Txt, &["domainconnect.api.godaddy.com"])
}

fn godaddy() -> FakeProvider {
    FakeProvider::new(&[
        ("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, GODADDY_SETTINGS),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/mail-stalwart", 200, "{}"),
    ])
}

fn settings() -> ProviderSettings {
    serde_json::from_str(GODADDY_SETTINGS).unwrap()
}

#[test]
fn a_domain_at_godaddy_is_found_by_its_txt_record_and_takes_the_template() {
    let http = godaddy();
    let found = discover(&godaddy_dns(), &http, "Example.ORG", Service::MailStalwart, &limits()).unwrap();
    assert_eq!(found.zone, "example.org");
    assert_eq!(found.host, None);
    assert_eq!(found.found_by, Some(FoundBy::Txt));
    assert_eq!(found.endpoint.as_deref(), Some("domainconnect.api.godaddy.com"));
    assert_eq!(found.provider_name().as_deref(), Some("GoDaddy"));
    assert_eq!(found.template, TemplateState::Known);
    assert!(found.problems.is_empty(), "{:?}", found.problems);
    assert_eq!(found.route(true), Route::Automatic);
    match found.route(false) {
        Route::Checklist { why } => assert_eq!(why.key, "azworkspace-dc-why-no-signer"),
        Route::Automatic => panic!("no signature, no automatic route"),
    }
    assert_eq!(http.asked().len(), 2);
}

#[test]
fn a_domain_at_cloudflare_keeps_the_path_of_its_endpoint_and_falls_to_the_checklist_while_the_template_is_not_onboarded() {
    let dns = StaticDns::new()
        .with("example.org", Kind::Ns, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"])
        .with("_domainconnect.example.org", Kind::Txt, &["api.cloudflare.com/client/v4/dns/domainconnect"]);
    let http = FakeProvider::new(&[
        ("https://api.cloudflare.com/client/v4/dns/domainconnect/v2/example.org/settings", 200, CLOUDFLARE_SETTINGS),
        (
            "https://api.cloudflare.com/client/v4/dns/domainconnect/v2/domainTemplates/providers/azlin.io/services/mail-stalwart",
            404,
            "{}",
        ),
    ]);
    let found = discover(&dns, &http, "example.org", Service::MailStalwart, &limits()).unwrap();
    assert_eq!(found.provider_name().as_deref(), Some("Cloudflare"));
    assert_eq!(found.template, TemplateState::NotOnboarded);
    assert_eq!(found.settings.as_ref().unwrap().url_async_ux, None);
    match found.route(true) {
        Route::Checklist { why } => assert_eq!(why.key, "azworkspace-dc-why-no-template"),
        Route::Automatic => panic!("a 404 for the template is the checklist"),
    }
}

#[test]
fn without_a_txt_record_the_name_servers_name_the_provider() {
    let dns = StaticDns::new().with("example.org", Kind::Ns, &["anna.ns.cloudflare.com"]);
    let http = FakeProvider::new(&[
        ("https://api.cloudflare.com/client/v4/dns/domainconnect/v2/example.org/settings", 200, CLOUDFLARE_SETTINGS),
        (
            "https://api.cloudflare.com/client/v4/dns/domainconnect/v2/domainTemplates/providers/azlin.io/services/mail-stalwart",
            200,
            "{}",
        ),
    ]);
    let found = discover(&dns, &http, "example.org", Service::MailStalwart, &limits()).unwrap();
    assert_eq!(found.found_by, Some(FoundBy::NameServer));
    assert_eq!(found.route(true), Route::Automatic);
}

#[test]
fn a_name_server_that_only_ends_in_the_same_letters_is_not_the_provider() {
    let dns = StaticDns::new().with("example.org", Kind::Ns, &["ns1.notdomaincontrol.com"]);
    let found = discover(&dns, &FakeProvider::new(&[]), "example.org", Service::MailStalwart, &limits()).unwrap();
    assert_eq!(found.endpoint, None);
    assert_eq!(found.found_by, None);
}

#[test]
fn a_domain_at_an_unknown_provider_has_no_endpoint_and_gets_the_checklist() {
    let dns = StaticDns::new().with("example.org", Kind::Ns, &["ns1.exampledns.net"]);
    let http = FakeProvider::new(&[]);
    let found = discover(&dns, &http, "example.org", Service::MailStalwart, &limits()).unwrap();
    assert_eq!(found.endpoint, None);
    assert_eq!(found.name_servers, vec!["ns1.exampledns.net"]);
    assert!(http.asked().is_empty(), "nothing to ask");
    match found.route(true) {
        Route::Checklist { why } => assert_eq!(why.key, "azworkspace-dc-why-no-provider"),
        Route::Automatic => panic!(),
    }
}

#[test]
fn a_name_below_the_zone_gives_the_zone_and_the_part_left_of_it() {
    let dns = godaddy_dns();
    let found = discover(&dns, &godaddy(), "mail.example.org", Service::MailStalwart, &limits()).unwrap();
    assert_eq!((found.zone.as_str(), found.host.as_deref()), ("example.org", Some("mail")));

    let dns = StaticDns::new().with("example.co.uk", Kind::Ns, &["ns1.exampledns.net"]);
    let found = discover(&dns, &FakeProvider::new(&[]), "www.example.co.uk", Service::MailStalwart, &limits()).unwrap();
    assert_eq!((found.zone.as_str(), found.host.as_deref()), ("example.co.uk", Some("www")));
}

#[test]
fn a_name_without_a_zone_a_single_label_and_a_dns_that_is_down_are_errors() {
    let nothing = StaticDns::new();
    let none = discover(&nothing, &FakeProvider::new(&[]), "nowhere.example", Service::MailStalwart, &limits()).unwrap_err();
    assert_eq!(none.key, "azworkspace-dc-no-zone");
    let single = discover(&nothing, &FakeProvider::new(&[]), "localhost", Service::MailStalwart, &limits()).unwrap_err();
    assert_eq!(single.key, "azworkspace-dns-name-invalid");
    let bad = discover(&nothing, &FakeProvider::new(&[]), "not a domain", Service::MailStalwart, &limits()).unwrap_err();
    assert_eq!(bad.key, "azworkspace-dns-name-invalid");
    let mut down = StaticDns::new();
    down.down = true;
    let offline = discover(&down, &FakeProvider::new(&[]), "example.org", Service::MailStalwart, &limits()).unwrap_err();
    assert_eq!(offline.key, "azworkspace-dns-unreachable");
}

#[test]
fn a_provider_that_does_not_host_the_zone_or_answers_nonsense_leaves_the_settings_empty() {
    let missing = FakeProvider::new(&[("https://domainconnect.api.godaddy.com/v2/example.org/settings", 404, "")]);
    let found = discover(&godaddy_dns(), &missing, "example.org", Service::MailStalwart, &limits()).unwrap();
    assert!(found.settings.is_none());
    assert_eq!(found.problems[0].key, "azworkspace-dc-settings-status");
    assert_eq!(found.problems[0].get("status"), Some("404"));
    match found.route(true) {
        Route::Checklist { why } => assert_eq!(why.key, "azworkspace-dc-why-unreadable"),
        Route::Automatic => panic!(),
    }

    let nonsense = FakeProvider::new(&[("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, "<html>")]);
    let found = discover(&godaddy_dns(), &nonsense, "example.org", Service::MailStalwart, &limits()).unwrap();
    assert!(found.settings.is_none());
    assert_eq!(found.problems[0].key, "azworkspace-dc-settings-unreadable");

    let unreachable = FakeProvider::new(&[]);
    let found = discover(&godaddy_dns(), &unreachable, "example.org", Service::MailStalwart, &limits()).unwrap();
    assert_eq!(found.problems[0].key, "azworkspace-dc-settings-unreachable");
}

#[test]
fn a_page_address_that_is_not_https_is_never_kept() {
    let body = r#"{"providerId":"x","providerName":"X","urlSyncUX":"http://plain.example.net/manage","urlAsyncUX":"javascript:alert(1)","urlAPI":"ftp://api.example.net"}"#;
    let http = FakeProvider::new(&[("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, body)]);
    let found = discover(&godaddy_dns(), &http, "example.org", Service::MailStalwart, &limits()).unwrap();
    let kept = found.settings.unwrap();
    assert_eq!((kept.url_sync_ux, kept.url_async_ux, kept.url_api.as_str()), (None, None, ""));
    assert!(found.problems.iter().any(|p| p.key == "azworkspace-dc-url-not-https"));
    assert_eq!(found.template, TemplateState::NotChecked);
}

#[test]
fn a_txt_record_that_is_no_endpoint_is_not_followed() {
    for value in ["http://evil.example.net", "two words", "user@evil.example.net", "evil.example.net?x=1", "..", "/evil", ""] {
        let dns = StaticDns::new()
            .with("example.org", Kind::Ns, &["ns1.exampledns.net"])
            .with("_domainconnect.example.org", Kind::Txt, &[value]);
        let http = FakeProvider::new(&[]);
        let found = discover(&dns, &http, "example.org", Service::MailStalwart, &limits()).unwrap();
        assert_eq!(found.endpoint, None, "{value:?}");
        assert!(http.asked().is_empty(), "{value:?}");
    }
}

#[test]
fn a_provider_that_fails_the_template_probe_is_not_checked_and_says_so() {
    let http = FakeProvider::new(&[
        ("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, GODADDY_SETTINGS),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/mail-stalwart", 503, ""),
    ]);
    let found: Discovery = discover(&godaddy_dns(), &http, "example.org", Service::MailStalwart, &limits()).unwrap();
    assert_eq!(found.template, TemplateState::NotChecked);
    assert!(found.problems.iter().any(|p| p.key == "azworkspace-dc-probe-status"));
}

/// Signs by writing down what it was asked and answering with a signature that needs encoding.
struct FakeSigner {
    queries: Mutex<Vec<String>>,
    fails: bool,
}

impl UrlSigner for FakeSigner {
    fn sign(&self, query: &str) -> Result<Signed, crate::words::Words> {
        self.queries.lock().unwrap().push(query.to_string());
        if self.fails {
            return Err(crate::words::Words::new("azworkspace-dc-sign-failed"));
        }
        Ok(Signed { signature: "c2ln+/=".to_string(), key: "_dcpubkeyv1".to_string() })
    }
}

fn signer() -> FakeSigner {
    FakeSigner { queries: Mutex::new(Vec::new()), fails: false }
}

#[test]
fn the_apply_link_carries_the_signed_query_in_the_order_the_provider_checks_it() {
    let settings = settings();
    let variables = vec![("ip".to_string(), "203.0.113.7".to_string()), ("dkimselector".to_string(), "a b".to_string())];
    let signer = signer();
    let request = ApplyRequest {
        settings: &settings,
        service: Service::MailStalwart,
        zone: "example.org",
        host: None,
        variables: &variables,
        state: Some("abc123"),
    };
    let url = apply_url(&request, Some(&signer)).unwrap();
    let query = "domain=example.org&ip=203.0.113.7&dkimselector=a%20b&redirect_uri=https%3A%2F%2Fworkspace.azlin.io%2Fdomainconnect%2Fdone&state=abc123";
    assert_eq!(
        url,
        format!("https://dcc.godaddy.com/manage/v2/domainTemplates/providers/azlin.io/services/mail-stalwart/apply?{query}&sig=c2ln%2B%2F%3D&key=_dcpubkeyv1")
    );
    // what is signed is exactly the query that is sent, without sig and key
    assert_eq!(signer.queries.lock().unwrap().as_slice(), [query.to_string()]);
}

#[test]
fn a_host_is_sent_as_its_own_parameter_and_the_apex_is_not() {
    let settings = settings();
    for (host, expected) in [(Some("docs"), true), (Some("@"), false), (Some(""), false), (None, false)] {
        let request = ApplyRequest { settings: &settings, service: Service::PagesProxy, zone: "example.org", host, variables: &[], state: None };
        let url = apply_url(&request, Some(&signer())).unwrap();
        assert_eq!(url.contains("&host=docs&"), expected, "{host:?}");
    }
}

#[test]
fn an_apply_link_needs_a_page_of_the_provider_and_a_signature() {
    let mut no_page = settings();
    no_page.url_sync_ux = None;
    let request = ApplyRequest { settings: &no_page, service: Service::MailStalwart, zone: "example.org", host: None, variables: &[], state: None };
    assert_eq!(apply_url(&request, Some(&signer())).unwrap_err().key, "azworkspace-dc-no-sync");

    let with_page = settings();
    let request = ApplyRequest { settings: &with_page, ..request };
    assert_eq!(apply_url(&request, None).unwrap_err().key, "azworkspace-dc-no-signer");

    let failing = FakeSigner { queries: Mutex::new(Vec::new()), fails: true };
    assert_eq!(apply_url(&request, Some(&failing)).unwrap_err().key, "azworkspace-dc-sign-failed");
}

#[test]
fn only_letters_digits_and_four_marks_stay_as_they_are_in_a_link() {
    assert_eq!(percent_encode("aZ09-._~"), "aZ09-._~");
    assert_eq!(percent_encode("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
    assert_eq!(percent_encode(""), "");
}

fn full_spec() -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "rsa1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "RSAKEY".to_string() },
            DkimKey { selector: "ed1".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "EDKEY".to_string() },
        ],
        dmarc: DmarcPolicy::Reject,
    }
}

#[test]
fn the_mail_template_gets_its_six_variables_in_its_order() {
    let vars = mail_variables(&full_spec()).unwrap();
    let shown: Vec<(&str, &str)> = vars.iter().map(|(n, v)| (n.as_str(), v.as_str())).collect();
    assert_eq!(
        shown,
        vec![
            ("ip", "203.0.113.7"),
            ("dkimselector", "rsa1"),
            ("dkimrsakey", "RSAKEY"),
            ("dkimedselector", "ed1"),
            ("dkimedkey", "EDKEY"),
            ("dmarcpolicy", "reject"),
        ]
    );
}

#[test]
fn the_mail_variables_wait_for_the_server_and_for_both_keys() {
    let mut no_ip = full_spec();
    no_ip.server_ip = None;
    let error = mail_variables(&no_ip).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("what")), ("azworkspace-dc-variables-missing", Some("ip")));
    let mut one_key = full_spec();
    one_key.dkim.truncate(1);
    assert_eq!(mail_variables(&one_key).unwrap_err().get("what"), Some("dkimedkey"));
    let mut no_keys = full_spec();
    no_keys.dkim.clear();
    assert_eq!(mail_variables(&no_keys).unwrap_err().get("what"), Some("dkimrsakey"));
}

#[test]
fn a_page_on_one_or_two_servers_has_a_template_and_any_other_page_is_a_checklist() {
    let one = page_variables(&["198.51.100.1".to_string()]).unwrap();
    assert_eq!((one.0, one.1), (Service::PagesProxy, vec![("ip".to_string(), "198.51.100.1".to_string())]));
    let two = page_variables(&["198.51.100.1".to_string(), " 198.51.100.2 ".to_string()]).unwrap();
    assert_eq!(two.0, Service::PagesProxyTwo);
    assert_eq!(two.1[1], ("ip2".to_string(), "198.51.100.2".to_string()));
    for bad in [vec![], vec!["2001:db8::1".to_string()], vec!["a".to_string(); 3], vec!["198.51.100.1".to_string(), "nope".to_string()]] {
        assert!(page_variables(&bad).is_err(), "{bad:?}");
    }
}

/// The `%name%` tokens of every string of a template.
fn variables_of(value: &serde_json::Value, out: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            let mut rest = text.as_str();
            while let Some(start) = rest.find('%') {
                let after = &rest[start + 1..];
                let Some(end) = after.find('%') else { break };
                out.insert(after[..end].to_string());
                rest = &after[end + 1..];
            }
        }
        serde_json::Value::Array(items) => items.iter().for_each(|v| variables_of(v, out)),
        serde_json::Value::Object(map) => map.values().for_each(|v| variables_of(v, out)),
        _ => {}
    }
}

#[test]
fn the_template_files_match_the_variables_the_code_sends() {
    let built_in: BTreeSet<String> = ["fqdn", "domain", "host"].iter().map(|s| (*s).to_string()).collect();
    let supplied = |service: Service| -> BTreeSet<String> {
        match service {
            Service::MailStalwart => mail_variables(&full_spec()).unwrap().into_iter().map(|(n, _)| n).collect(),
            Service::PagesProxy => page_variables(&["198.51.100.1".to_string()]).unwrap().1.into_iter().map(|(n, _)| n).collect(),
            Service::PagesProxyTwo => {
                page_variables(&["198.51.100.1".to_string(), "198.51.100.2".to_string()]).unwrap().1.into_iter().map(|(n, _)| n).collect()
            }
        }
    };
    for service in [Service::MailStalwart, Service::PagesProxy, Service::PagesProxyTwo] {
        let template: serde_json::Value = serde_json::from_str(service.template()).unwrap();
        assert_eq!(template["providerId"], PROVIDER_ID);
        assert_eq!(template["serviceId"], service.id());
        assert_eq!(template["syncPubKeyDomain"], "azlin.io", "signed requests: the provider needs the key's domain");
        let redirect_host = REDIRECT_URI.trim_start_matches("https://").split('/').next().unwrap();
        assert_eq!(template["syncRedirectDomain"], redirect_host);
        assert!(template.get("warnPhishing").is_none(), "Cloudflare rejects warnPhishing next to a signature");
        let mut used = BTreeSet::new();
        variables_of(&template["records"], &mut used);
        let used: BTreeSet<String> = used.difference(&built_in).cloned().collect();
        assert_eq!(used, supplied(service), "{}", service.id());
    }
}

#[test]
fn the_mail_template_has_the_records_the_checks_expect() {
    let template: serde_json::Value = serde_json::from_str(Service::MailStalwart.template()).unwrap();
    let types: Vec<&str> = template["records"].as_array().unwrap().iter().map(|r| r["type"].as_str().unwrap()).collect();
    assert_eq!(types, vec!["A", "MX", "SPFM", "TXT", "TXT", "TXT", "TXT"]);
    assert_eq!(types.len(), mail_records(&full_spec()).len());
    for record in template["records"].as_array().unwrap() {
        assert_ne!(record["type"], "APEXCNAME", "Cloudflare fails the onboarding on it");
    }
}

#[test]
fn the_known_providers_have_a_name_server_suffix_and_an_endpoint_without_a_scheme() {
    for provider in &KNOWN_PROVIDERS {
        assert!(!provider.name_server_suffixes.is_empty());
        assert!(!provider.endpoint.contains("://"));
        assert!(!provider.name.is_empty());
    }
}
