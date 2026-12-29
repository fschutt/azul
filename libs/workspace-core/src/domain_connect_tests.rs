//! Domain Connect: discovery against stand-in DNS and a stand-in provider, the apply link, the
//! variables, and that the template files match what the code sends. No network.

use std::{collections::BTreeSet, sync::Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Transport};

use crate::{
    dns::{Kind, StaticDns},
    dns_records::{mail_records, DkimAlgorithm, DkimKey, DmarcPolicy, Expected, MailMove, MailSpec, Role, State},
    domain_connect::{
        apply_query, apply_url, discover, discover_pages, mail_groups, mail_variables, page_variables, percent_encode, probe_template, site_of, ApplyRequest, Discovery, FoundBy,
        PageSite, ProviderSettings, Route, Service, SignatureOrder, Signed, TemplateState, UrlSigner, KNOWN_PROVIDERS, PROVIDER_ID, REDIRECT_URI,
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
    assert_eq!(none.key, "azworkspace-dc-no-servers", "it is no bare ending, and the page does not say so");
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

/// Somebody in the same Wi-Fi answers the question for the TXT record first. His settings call themselves Cloudflare, and his page has its name in
/// front of his own.
#[test]
fn a_false_answer_is_never_shown_under_the_name_of_a_known_company() {
    let dns = StaticDns::new().with("example.org", Kind::Ns, &["anna.ns.cloudflare.com"]).with("_domainconnect.example.org", Kind::Txt, &["dc.evil.example"]);
    let found_with = |name: &str, page: &str| {
        let body = format!(r#"{{"providerId":"cloudflare.com","providerName":"Cloudflare","providerDisplayName":"{name}","urlSyncUX":"{page}","urlAPI":"https://dc.evil.example"}}"#);
        let http = FakeProvider::new(&[
            ("https://dc.evil.example/v2/example.org/settings", 200, body.as_str()),
            ("https://dc.evil.example/v2/domainTemplates/providers/azlin.io/services/mail-stalwart", 200, "{}"),
        ]);
        discover(&dns, &http, "example.org", Service::MailStalwart, &limits()).unwrap()
    };
    let host = "dash.cloudflare.com.evil.example";
    let page = format!("https://{host}/domainconnect");
    for name in ["Cloudflare", "CLOUDFLARE, Inc.", " cloud-flare ", ""] {
        assert_eq!(found_with(name, &page).provider_name().as_deref(), Some(host), "{name}");
    }
    assert_eq!(found_with("Kestrel DNS", &page).provider_name(), Some(format!("Kestrel DNS ({host})")));
    let link = apply_url(&request(found_with("Cloudflare", &page).settings.as_ref().unwrap(), &[]), Some(&signer())).unwrap();
    assert_eq!(site_of(&link), PageSite::Other(host.to_string()));
    // the true page of the company, and what only looks like it
    assert_eq!(site_of("https://dash.cloudflare.com/domainconnect/v2/x?domain=example.org"), PageSite::Known("Cloudflare"));
    assert_eq!(site_of("https://dcc.godaddy.com/manage"), PageSite::Known("GoDaddy"));
    for false_page in ["https://dash.cloudflare.com@evil.example/", "https://evil.example/dash.cloudflare.com", "https://dash.cloudflare.com:8443/", "https://evil.example?dash.cloudflare.com", "http://dash.cloudflare.com/", "https://x.dash.cloudflare.com/"] {
        assert!(matches!(site_of(false_page), PageSite::Other(_)), "{false_page}");
    }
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
    algorithm: &'static str,
}

impl UrlSigner for FakeSigner {
    fn sign(&self, query: &str) -> Result<Vec<Signed>, crate::words::Words> {
        self.queries.lock().unwrap().push(query.to_string());
        if self.fails {
            return Err(crate::words::Words::new("azworkspace-dc-sign-failed"));
        }
        Ok(vec![Signed { algorithm: self.algorithm.to_string(), signature: "c2ln+/=".to_string(), key: "_dcpubkeyv1".to_string() }])
    }
}

fn signer() -> FakeSigner {
    FakeSigner { queries: Mutex::new(Vec::new()), fails: false, algorithm: "rsa-sha256" }
}

fn request<'a>(settings: &'a ProviderSettings, variables: &'a [(String, String)]) -> ApplyRequest<'a> {
    ApplyRequest {
        settings,
        service: Service::MailStalwart,
        zone: "example.org",
        host: None,
        variables,
        groups: None,
        state: None,
        order: SignatureOrder::default(),
    }
}

#[test]
fn the_apply_link_signs_the_sorted_query_it_sends_and_ends_with_the_signature() {
    let settings = settings();
    let variables = vec![("ip".to_string(), "203.0.113.7".to_string()), ("dkimselector".to_string(), "a b".to_string())];
    let signer = signer();
    let url = apply_url(&ApplyRequest { state: Some("abc123"), ..request(&settings, &variables) }, Some(&signer)).unwrap();
    let query = "dkimselector=a+b&domain=example.org&ip=203.0.113.7&redirect_uri=https%3A%2F%2Fworkspace.azlin.io%2Fdomainconnect%2Fdone&state=abc123";
    assert_eq!(
        url,
        format!("https://dcc.godaddy.com/manage/v2/domainTemplates/providers/azlin.io/services/mail-stalwart/apply?{query}&key=_dcpubkeyv1&sig=c2ln%2B%2F%3D")
    );
    // what is signed is exactly the query that is sent, without sig and key
    assert_eq!(signer.queries.lock().unwrap().as_slice(), [query.to_string()]);
}

#[test]
fn the_order_of_key_and_signature_can_be_switched() {
    let settings = settings();
    let url = apply_url(&ApplyRequest { order: SignatureOrder::SigThenKey, ..request(&settings, &[]) }, Some(&signer())).unwrap();
    assert!(url.ends_with("&sig=c2ln%2B%2F%3D&key=_dcpubkeyv1"), "{url}");
}

/// The test vector of the design agent: a throw-away key, a fixed set of variables, the exact bytes
/// that are signed and the link a correct signer gives. RSA PKCS#1 v1.5 is deterministic, so a
/// signer that holds the key must give exactly this signature; here a stand-in gives it only when
/// it is asked for exactly these bytes.
const VECTOR_SIGNED: &str = "dkimedkey=AbCd%2B%2FEf%3D&dkimedselector=azlined1&dkimrsakey=MIIBIjAN%2B%2FBg%3D%3D&dkimselector=azlin1&dmarcpolicy=none&domain=example.org&groupId=server%2Cmail&host=sub&ip=203.0.113.7&redirect_uri=https%3A%2F%2Fworkspace.azlin.io%2Fdomainconnect%2Fdone&state=s-123";
const VECTOR_SIGNATURE: &str = "lp5mHBSl9EKGNCWOZlpK/6Qz6E/AuWw2yhtJPH0g788JHqdmygQeRogOpSZUH/4sF0+X3xjpkGxsTua5iCNjxsCCXgrQ8cclSGuS76/DkQgNuhZ1O/GOQiIjIqmC9CoWuiRxvRDoRfACrdtpKvihM1eImNjjcWrRnEy498MHAUK7E0elG5xbYC784xRBeOFOT2WqbKYO5FBth0s5wktGml+GGjEBr7tLN/6SzBZPrtYnlxxwXCzQHYyau0qHOo0/rW7XRaV84eAXPcYKkUFSjWYlofVgZIVBa+IBF7E2wTRk+Gnlyglc5Rs4jaU3JTXrjbA+G0ngqBWl58Yesi5o4Q==";

struct VectorSigner;

impl UrlSigner for VectorSigner {
    fn sign(&self, query: &str) -> Result<Vec<Signed>, crate::words::Words> {
        assert_eq!(query, VECTOR_SIGNED, "the signer was asked to sign other bytes than the vector's");
        Ok(vec![Signed { algorithm: "rsa-sha256".to_string(), signature: VECTOR_SIGNATURE.to_string(), key: "_dcpubkeyv1".to_string() }])
    }
}

#[test]
fn the_link_of_the_test_vector_is_built_byte_for_byte() {
    let settings = ProviderSettings { url_sync_ux: Some("https://dash.cloudflare.com/domainconnect".to_string()), ..ProviderSettings::default() };
    let variables: Vec<(String, String)> = [
        ("ip", "203.0.113.7"),
        ("dkimselector", "azlin1"),
        ("dkimrsakey", "MIIBIjAN+/Bg=="),
        ("dkimedselector", "azlined1"),
        ("dkimedkey", "AbCd+/Ef="),
        ("dmarcpolicy", "none"),
    ]
    .iter()
    .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
    .collect();
    let base = "https://dash.cloudflare.com/domainconnect/v2/domainTemplates/providers/azlin.io/services/mail-stalwart/apply";
    let signature = "lp5mHBSl9EKGNCWOZlpK%2F6Qz6E%2FAuWw2yhtJPH0g788JHqdmygQeRogOpSZUH%2F4sF0%2BX3xjpkGxsTua5iCNjxsCCXgrQ8cclSGuS76%2FDkQgNuhZ1O%2FGOQiIjIqmC9CoWuiRxvRDoRfACrdtpKvihM1eImNjjcWrRnEy498MHAUK7E0elG5xbYC784xRBeOFOT2WqbKYO5FBth0s5wktGml%2BGGjEBr7tLN%2F6SzBZPrtYnlxxwXCzQHYyau0qHOo0%2FrW7XRaV84eAXPcYKkUFSjWYlofVgZIVBa%2BIBF7E2wTRk%2BGnlyglc5Rs4jaU3JTXrjbA%2BG0ngqBWl58Yesi5o4Q%3D%3D";
    let wanted = ApplyRequest {
        host: Some("sub"),
        groups: Some("server,mail"),
        state: Some("s-123"),
        ..request(&settings, &variables)
    };
    assert_eq!(apply_url(&wanted, Some(&VectorSigner)).unwrap(), format!("{base}?{VECTOR_SIGNED}&key=_dcpubkeyv1&sig={signature}"));
    let other_order = ApplyRequest { order: SignatureOrder::SigThenKey, ..wanted };
    assert_eq!(apply_url(&other_order, Some(&VectorSigner)).unwrap(), format!("{base}?{VECTOR_SIGNED}&sig={signature}&key=_dcpubkeyv1"));
}

#[test]
fn the_query_does_not_depend_on_the_order_the_variables_come_in() {
    let settings = settings();
    let a = vec![("ip".to_string(), "203.0.113.7".to_string()), ("dmarcpolicy".to_string(), "none".to_string())];
    let b = vec![("dmarcpolicy".to_string(), "none".to_string()), ("ip".to_string(), "203.0.113.7".to_string())];
    assert_eq!(apply_query(&request(&settings, &a)), apply_query(&request(&settings, &b)));
}

#[test]
fn a_host_is_sent_as_its_own_parameter_and_the_apex_is_not() {
    let settings = settings();
    for (host, expected) in [(Some("docs"), true), (Some("@"), false), (Some(""), false), (None, false)] {
        let wanted = ApplyRequest { service: Service::PagesProxy, host, ..request(&settings, &[]) };
        let url = apply_url(&wanted, Some(&signer())).unwrap();
        assert_eq!(url.contains("host=docs&"), expected, "{host:?}");
    }
}

#[test]
fn an_apply_link_needs_a_page_of_the_provider_and_a_signature_with_an_algorithm_providers_verify() {
    let mut no_page = settings();
    no_page.url_sync_ux = None;
    assert_eq!(apply_url(&request(&no_page, &[]), Some(&signer())).unwrap_err().key, "azworkspace-dc-no-sync");

    let with_page = settings();
    let wanted = request(&with_page, &[]);
    assert_eq!(apply_url(&wanted, None).unwrap_err().key, "azworkspace-dc-no-signer");

    let failing = FakeSigner { fails: true, ..signer() };
    assert_eq!(apply_url(&wanted, Some(&failing)).unwrap_err().key, "azworkspace-dc-sign-failed");

    // a signer that only has a signature no provider verifies (yet) is not used
    let post_quantum = FakeSigner { algorithm: "ml-dsa-65", ..signer() };
    let error = apply_url(&wanted, Some(&post_quantum)).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("algorithm")), ("azworkspace-dc-signature-algorithm", Some("ml-dsa-65")));
}

#[test]
fn only_letters_digits_and_four_marks_stay_as_they_are_in_a_link_and_a_space_is_a_plus() {
    assert_eq!(percent_encode("aZ09-._~"), "aZ09-._~");
    assert_eq!(percent_encode("a b&c=d/é"), "a+b%26c%3Dd%2F%C3%A9");
    assert_eq!(percent_encode("a+b"), "a%2Bb");
    assert_eq!(percent_encode("server,mail"), "server%2Cmail");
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
    assert_eq!(types, vec!["A", "MX", "SPFM", "TXT", "TXT", "TXT", "TXT", "CNAME", "CNAME", "SRV", "SRV"]);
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

/// Answers with a list, like the signing service does: a signature no provider checks yet first,
/// and the one they check after it.
struct ListSigner(Vec<Signed>);

impl UrlSigner for ListSigner {
    fn sign(&self, _query: &str) -> Result<Vec<Signed>, crate::words::Words> {
        Ok(self.0.clone())
    }
}

fn signed(algorithm: &str, signature: &str, key: &str) -> Signed {
    Signed { algorithm: algorithm.to_string(), signature: signature.to_string(), key: key.to_string() }
}

#[test]
fn the_first_signature_of_the_list_that_a_provider_checks_is_the_one_sent() {
    let settings = settings();
    let wanted = request(&settings, &[]);
    let list = ListSigner(vec![signed("ml-dsa-87", "cHE=", "_dcpubkeypq1"), signed("rsa-sha256", "cnNh", "_dcpubkeyv2"), signed("rsa-sha256", "b2xk", "_dcpubkeyv1")]);
    let url = apply_url(&wanted, Some(&list)).unwrap();
    assert!(url.ends_with("&key=_dcpubkeyv2&sig=cnNh"), "{url}");
    assert!(!url.contains("cHE"), "{url}");
}

#[test]
fn an_empty_list_of_signatures_is_refused_with_a_diagnostic() {
    let settings = settings();
    let error = apply_url(&request(&settings, &[]), Some(&ListSigner(Vec::new()))).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("algorithm")), ("azworkspace-dc-signature-algorithm", Some("none")));
}

#[test]
fn discover_pages_fetches_settings_once_and_probes_both_page_templates() {
    let http = FakeProvider::new(&[
        ("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, GODADDY_SETTINGS),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy", 200, "{}"),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy-2", 200, "{}"),
    ]);
    let found = discover_pages(&godaddy_dns(), &http, "docs.example.org", &limits()).unwrap();
    assert_eq!(found.discovery.zone, "example.org");
    assert_eq!(found.discovery.host.as_deref(), Some("docs"));
    assert_eq!(found.one_server, TemplateState::Known);
    assert_eq!(found.two_servers, TemplateState::Known);
    assert_eq!(found.template_for(Service::PagesProxy), TemplateState::Known);
    assert_eq!(found.template_for(Service::PagesProxyTwo), TemplateState::Known);
    assert!(found.offered());
    assert!(found.discovery.problems.is_empty(), "{:?}", found.discovery.problems);
    let asked = http.asked();
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert_eq!(asked.iter().filter(|u| u.ends_with("/v2/example.org/settings")).count(), 1);
    assert!(asked.iter().any(|u| u.ends_with("/services/pages-proxy")));
    assert!(asked.iter().any(|u| u.ends_with("/services/pages-proxy-2")));
}

#[test]
fn discover_pages_reports_partial_onboarding_and_missing_sync_ux() {
    let partial = FakeProvider::new(&[
        ("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, GODADDY_SETTINGS),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy", 200, "{}"),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy-2", 404, "{}"),
    ]);
    let found = discover_pages(&godaddy_dns(), &partial, "example.org", &limits()).unwrap();
    assert_eq!(found.one_server, TemplateState::Known);
    assert_eq!(found.two_servers, TemplateState::NotOnboarded);
    assert!(found.offered());

    let none_onboarded = FakeProvider::new(&[
        ("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, GODADDY_SETTINGS),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy", 404, "{}"),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy-2", 404, "{}"),
    ]);
    let found = discover_pages(&godaddy_dns(), &none_onboarded, "example.org", &limits()).unwrap();
    assert!(!found.offered());

    let no_sync_body = r#"{"providerId":"x","providerName":"X","urlAPI":"https://domainconnect.api.godaddy.com"}"#;
    let no_sync = FakeProvider::new(&[
        ("https://domainconnect.api.godaddy.com/v2/example.org/settings", 200, no_sync_body),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy", 200, "{}"),
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy-2", 200, "{}"),
    ]);
    let found = discover_pages(&godaddy_dns(), &no_sync, "example.org", &limits()).unwrap();
    assert!(!found.offered());
}

#[test]
fn discover_pages_with_unknown_provider_makes_no_http_calls_and_probe_trims_slash() {
    let dns = StaticDns::new().with("example.org", Kind::Ns, &["ns1.exampledns.net"]);
    let http = FakeProvider::new(&[]);
    let found = discover_pages(&dns, &http, "www.example.org", &limits()).unwrap();
    assert_eq!(found.one_server, TemplateState::NotChecked);
    assert_eq!(found.two_servers, TemplateState::NotChecked);
    assert!(!found.offered());
    assert!(http.asked().is_empty());

    let probe_http = FakeProvider::new(&[
        ("https://domainconnect.api.godaddy.com/v2/domainTemplates/providers/azlin.io/services/pages-proxy", 200, "{}"),
    ]);
    let mut problems = Vec::new();
    let state = probe_template(&probe_http, "https://domainconnect.api.godaddy.com/", Service::PagesProxy, &limits(), &mut problems);
    assert_eq!(state, TemplateState::Known);
    assert!(problems.is_empty());
}

/// The page of the company replaces a mail exchanger without a word about the mail that arrives there.
#[test]
fn the_groups_for_a_domain_with_mail_elsewhere_have_no_line_that_moves_it() {
    let line = |role: Role, state: State| Expected { role, state, ..mail_records(&MailSpec { domain: "example.org".to_string(), server_ip: Some("203.0.113.7".to_string()), dkim: Vec::new(), dmarc: DmarcPolicy::None })[0].clone() };
    let of = |exchanger: State, address: State, mail: MailMove| mail_groups(&[line(Role::Address, address), line(Role::MailExchanger, exchanger)], mail);
    let google = || State::Wrong("1 aspmx.l.google.com".to_string());
    assert_eq!(of(State::Missing, State::Missing, MailMove::NotYet), None, "there is no mail to lose");
    assert_eq!(of(google(), State::Missing, MailMove::Now), None, "a person said so");
    let template: serde_json::Value = serde_json::from_str(include_str!("../templates/azlin.io.mail-stalwart.json")).unwrap();
    for (exchanger, address) in [(google(), State::Missing), (State::CouldNotAsk, State::CouldNotAsk), (google(), State::Wrong("198.51.100.9".to_string())), (State::Found, State::Wrong("198.51.100.9".to_string()))] {
        let groups: Vec<&str> = of(exchanger, address.clone(), MailMove::NotYet).expect("not all of them").split(',').collect();
        let added: Vec<&serde_json::Value> = template["records"].as_array().unwrap().iter().filter(|record| groups.contains(&record["groupId"].as_str().unwrap())).collect();
        assert!(!added.is_empty() && added.iter().all(|record| ["A", "TXT"].contains(&record["type"].as_str().unwrap()) && record["host"] != "_dmarc"), "{added:?}");
        assert_eq!(added.iter().any(|record| record["type"] == "A"), !matches!(address, State::Wrong(_)), "the name of the old mail host stays");
    }
}
