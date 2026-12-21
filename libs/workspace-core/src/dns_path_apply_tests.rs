//! The one-click way with the real signer client behind it: the link when everything answers, and
//! the calm rows when the probe or the signer does not. No case is an error. The signer is the
//! client of [`crate::signer_client`] on a stand-in transport, so what it sends is seen as well.

use std::sync::{Arc, Mutex};

use azul_storage::transport::{HttpCall, HttpReply, Transport};
use serde_json::{json, Value};

use crate::{
    dns_path::{apply_or_rows, Applied, Path, PathInput},
    domain_connect::{ApplyRequest, Discovery, FoundBy, ProviderSettings, Service, SignatureOrder, TemplateState},
    signer_client::{HttpSigner, SIGNER_URL},
};

type Answer = Box<dyn Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync>;

struct Stub {
    calls: Mutex<Vec<HttpCall>>,
    answer: Answer,
}

impl Stub {
    fn new(answer: impl Fn(&HttpCall) -> Result<HttpReply, String> + Send + Sync + 'static) -> Arc<Stub> {
        Arc::new(Stub { calls: Mutex::new(Vec::new()), answer: Box::new(answer) })
    }

    fn asked(&self) -> usize {
        self.calls.lock().unwrap().len()
    }
}

impl Transport for Stub {
    fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
        self.calls.lock().unwrap().push(call.clone());
        (self.answer)(call)
    }
}

fn reply(status: u16, body: &Value) -> Result<HttpReply, String> {
    Ok(HttpReply { status, headers: Vec::new(), body: body.to_string().into_bytes() })
}

fn signed(algorithm: &str) -> Value {
    json!({ "format": 1, "signatures": [{ "algorithm": algorithm, "key": "_dcpubkeyv1", "sig": "c2ln+/=" }] })
}

fn godaddy(template: TemplateState) -> Discovery {
    Discovery {
        input: "example.org".to_string(),
        zone: "example.org".to_string(),
        host: None,
        name_servers: vec!["ns1.domaincontrol.com".to_string(), "ns2.domaincontrol.com".to_string()],
        endpoint: Some("domainconnect.api.godaddy.com".to_string()),
        found_by: Some(FoundBy::Txt),
        settings: Some(ProviderSettings {
            provider_id: "godaddy.com".to_string(),
            provider_name: "GoDaddy".to_string(),
            provider_display_name: None,
            url_api: "https://domainconnect.api.godaddy.com".to_string(),
            url_sync_ux: Some("https://dcc.godaddy.com/manage/dnstemplate".to_string()),
            url_async_ux: None,
        }),
        template,
        problems: Vec::new(),
    }
}

fn run(discovery: &Discovery, signer: Option<&HttpSigner>) -> Applied {
    let input = PathInput { discovery, can_sign: false, cloudflare_token: false, own_servers: false, lines: 6 };
    let variables = vec![("ip".to_string(), "203.0.113.7".to_string())];
    let request = ApplyRequest {
        settings: discovery.settings.as_ref().unwrap(),
        service: Service::MailStalwart,
        zone: "example.org",
        host: None,
        variables: &variables,
        groups: None,
        state: None,
        order: SignatureOrder::default(),
    };
    apply_or_rows(&input, &request, signer.map(|s| s as &dyn crate::domain_connect::UrlSigner))
}

fn rows_why(applied: &Applied) -> &str {
    match applied {
        Applied::Rows(choice) => match &choice.path {
            Path::Rows { why } => why.key.as_str(),
            other => panic!("not the rows: {other:?}"),
        },
        Applied::Link { url, .. } => panic!("a link where the rows were expected: {url}"),
    }
}

fn calm(applied: &Applied) {
    let Applied::Rows(choice) = applied else { panic!("not the rows") };
    assert_eq!(choice.sentence.key, "azworkspace-path-calm");
    assert_eq!(choice.sentence.get("provider"), Some("GoDaddy"));
    assert_eq!(choice.sentence.get("count"), Some("6"));
}

#[test]
fn the_signer_signs_and_the_page_gets_the_link_with_the_signature() {
    let stub = Stub::new(|_| reply(200, &signed("rsa-sha256")));
    let signer = HttpSigner::configured(stub.clone(), "").unwrap();
    let Applied::Link { url, choice } = run(&godaddy(TemplateState::Known), Some(&signer)) else { panic!("no link") };
    assert!(url.starts_with("https://dcc.godaddy.com/manage/dnstemplate/v2/domainTemplates/providers/azlin.io/services/mail-stalwart/apply?"), "{url}");
    assert!(url.ends_with("&key=_dcpubkeyv1&sig=c2ln%2B%2F%3D"), "{url}");
    assert_eq!(choice.path, Path::OneClick);
    assert_eq!(choice.sentence.key, "azworkspace-path-one-click");
    assert_eq!(stub.asked(), 1);
    assert_eq!(stub.calls.lock().unwrap()[0].url, SIGNER_URL);
}

#[test]
fn the_signer_does_not_answer_and_the_page_gets_the_rows_with_the_calm_sentence() {
    let stub = Stub::new(|_| Err("connection refused".to_string()));
    let signer = HttpSigner::configured(stub.clone(), "").unwrap();
    let got = run(&godaddy(TemplateState::Known), Some(&signer));
    assert_eq!(rows_why(&got), "azworkspace-dc-signer-unreachable");
    calm(&got);
    assert_eq!(stub.asked(), 1);
}

#[test]
fn the_signer_refuses_the_request_and_the_page_gets_the_rows_with_the_reason() {
    let stub = Stub::new(|_| reply(400, &json!({ "error": "refused", "reason": "domain-not-allowed" })));
    let signer = HttpSigner::configured(stub, "").unwrap();
    let got = run(&godaddy(TemplateState::Known), Some(&signer));
    assert_eq!(rows_why(&got), "azworkspace-dc-signer-refused");
    let Applied::Rows(choice) = &got else { unreachable!() };
    let Path::Rows { why } = &choice.path else { unreachable!() };
    assert_eq!(why.get("reason"), Some("domain-not-allowed"));
    calm(&got);
}

#[test]
fn the_signer_is_busy_or_broken_and_the_page_gets_the_rows() {
    let busy = Stub::new(|_| reply(429, &json!({ "error": "rate-limited", "retry_after": 30 })));
    let got = run(&godaddy(TemplateState::Known), Some(&HttpSigner::configured(busy, "").unwrap()));
    assert_eq!(rows_why(&got), "azworkspace-dc-signer-busy");
    calm(&got);

    let broken = Stub::new(|_| reply(500, &json!({})));
    let got = run(&godaddy(TemplateState::Known), Some(&HttpSigner::configured(broken, "").unwrap()));
    assert_eq!(rows_why(&got), "azworkspace-dc-signer-status");
    calm(&got);

    let rubbish = Stub::new(|_| Ok(HttpReply { status: 200, headers: Vec::new(), body: b"<html>".to_vec() }));
    let got = run(&godaddy(TemplateState::Known), Some(&HttpSigner::configured(rubbish, "").unwrap()));
    assert_eq!(rows_why(&got), "azworkspace-dc-signer-unreadable");
    calm(&got);
}

#[test]
fn the_signer_signs_with_a_method_no_provider_checks_and_the_page_gets_the_rows() {
    let stub = Stub::new(|_| reply(200, &signed("ed25519")));
    let signer = HttpSigner::configured(stub, "").unwrap();
    let got = run(&godaddy(TemplateState::Known), Some(&signer));
    assert_eq!(rows_why(&got), "azworkspace-dc-signature-algorithm");
    calm(&got);
}

#[test]
fn there_is_no_signer_and_the_page_gets_the_rows_without_asking_anyone() {
    let got = run(&godaddy(TemplateState::Known), None);
    assert_eq!(rows_why(&got), "azworkspace-dc-why-no-signer");
    calm(&got);
}

#[test]
fn the_provider_does_not_know_our_template_and_the_signer_is_never_asked() {
    for template in [TemplateState::NotOnboarded, TemplateState::NotChecked] {
        let stub = Stub::new(|_| reply(200, &signed("rsa-sha256")));
        let signer = HttpSigner::configured(stub.clone(), "").unwrap();
        let got = run(&godaddy(template), Some(&signer));
        let why = rows_why(&got);
        assert!(why == "azworkspace-dc-why-no-template" || why == "azworkspace-dc-why-unchecked", "{why}");
        calm(&got);
        assert_eq!(stub.asked(), 0, "a signature for a link nobody will open");
    }
}

#[test]
fn the_address_of_the_settings_is_the_address_that_is_asked() {
    let stub = Stub::new(|_| reply(200, &signed("rsa-sha256")));
    let signer = HttpSigner::configured(stub.clone(), "  https://sign.example.net/domainconnect/sign \n").unwrap();
    assert!(matches!(run(&godaddy(TemplateState::Known), Some(&signer)), Applied::Link { .. }));
    assert_eq!(stub.calls.lock().unwrap()[0].url, "https://sign.example.net/domainconnect/sign");
}

#[test]
fn an_empty_setting_is_the_real_service() {
    for setting in ["", "   ", "\n"] {
        let stub = Stub::new(|_| reply(200, &signed("rsa-sha256")));
        let signer = HttpSigner::configured(stub.clone(), setting).unwrap();
        assert!(matches!(run(&godaddy(TemplateState::Known), Some(&signer)), Applied::Link { .. }));
        assert_eq!(stub.calls.lock().unwrap()[0].url, SIGNER_URL);
    }
}

#[test]
fn an_address_that_is_not_https_or_not_plain_is_refused_and_no_call_is_made() {
    let long = format!("https://sign.example.net/{}", "a".repeat(300));
    let refused = [
        "http://sign.example.net/sign",
        "http://127.0.0.1:8080/sign",
        "ftp://sign.example.net/sign",
        "sign.example.net/sign",
        "https://",
        "https:///sign",
        "https://user:pass@sign.example.net/sign",
        "https://sign.example.net/a b",
        "https://sign.example.net/\u{e4}",
        long.as_str(),
    ];
    for setting in refused {
        let stub = Stub::new(|_| reply(200, &signed("rsa-sha256")));
        let err = HttpSigner::configured(stub.clone(), setting).err().unwrap_or_else(|| panic!("taken: {setting}"));
        assert_eq!(err.key, "azworkspace-dc-signer-url-refused", "{setting}");
        assert_eq!(stub.asked(), 0);
    }
}

#[test]
fn domain_connect_writer_preserves_subdomain_host_and_omits_apex_and_mail() {
    use crate::{
        dns_records::{DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec},
        dns_writer::{DnsWriter, DomainConnectWriter, Handoff, Wanted},
    };
    let stub = Stub::new(|_| reply(200, &signed("rsa-sha256")));
    let signer = HttpSigner::configured(stub.clone(), "").unwrap();
    let settings = godaddy(TemplateState::Known).settings.unwrap();
    let writer = DomainConnectWriter { settings: &settings, signer: Some(&signer), state: None, order: SignatureOrder::default() };

    let sub = Wanted::page("example.org", "docs.example.org", &["198.51.100.31".to_string()]);
    let report = writer.write(&sub).unwrap();
    let Handoff::OpenLink(sub_url) = report.handoff else { panic!("expected OpenLink") };
    assert!(sub_url.contains("host=docs&"), "{sub_url}");
    assert!(sub_url.contains("/services/pages-proxy/apply?"), "{sub_url}");

    let apex = Wanted::page("example.org", "example.org", &["198.51.100.31".to_string(), "198.51.100.32".to_string()]);
    let report = writer.write(&apex).unwrap();
    let Handoff::OpenLink(apex_url) = report.handoff else { panic!("expected OpenLink") };
    assert!(!apex_url.contains("host="), "{apex_url}");
    assert!(apex_url.contains("/services/pages-proxy-2/apply?"), "{apex_url}");

    let mail = Wanted::mail(&MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "rsa1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "RSAKEY".to_string() },
            DkimKey { selector: "ed1".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "EDKEY".to_string() },
        ],
        dmarc: DmarcPolicy::None,
    });
    let report = writer.write(&mail).unwrap();
    let Handoff::OpenLink(mail_url) = report.handoff else { panic!("expected OpenLink") };
    assert!(!mail_url.contains("host="), "{mail_url}");
    assert!(mail_url.contains("/services/mail-stalwart/apply?"), "{mail_url}");
}
