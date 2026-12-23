use super::*;
use crate::{connect_fake::FakeConnect, dns::{Kind, StaticDns}};

const HOST: &str = "www.example.org";

fn addresses() -> Vec<IpAddr> {
    vec![IpAddr::from([198, 51, 100, 31]), IpAddr::from([198, 51, 100, 32])]
}

fn plan() -> Plan {
    Plan::new(HOST, &addresses()).expect("a plan")
}

fn network() -> Serve {
    Serve::Network("main".to_string())
}

#[test]
fn a_plan_is_checked_and_capped() {
    let plan = Plan::new(" WWW.Example.org. ", &[addresses()[0], addresses()[0], addresses()[1]]).expect("a plan");
    assert_eq!(plan.host, HOST);
    assert_eq!(plan.addresses, addresses());
    assert_eq!(Plan::new("localhost", &addresses()).unwrap_err().key, "azworkspace-connect-host-invalid");
    assert_eq!(Plan::new("bad_name.example.org", &addresses()).unwrap_err().key, "azworkspace-connect-host-invalid");
    assert_eq!(Plan::new(HOST, &[]).unwrap_err().key, "azworkspace-connect-addresses-count");
    let many: Vec<IpAddr> = (0..=MOST_ADDRESSES).map(|n| IpAddr::from([10, 0, 0, u8::try_from(n).unwrap_or(0)])).collect();
    assert_eq!(Plan::new(HOST, &many).unwrap_err().key, "azworkspace-connect-addresses-count");
}

#[test]
fn a_long_host_is_refused_and_shown_short() {
    let long = format!("{}.example.org", "a".repeat(5_000));
    let words = clean_host(&long).unwrap_err();
    assert_eq!(words.key, "azworkspace-connect-host-invalid");
    assert!(words.get("host").unwrap_or_default().len() <= 253);
}

#[test]
fn the_zone_token_has_an_entry_of_its_own() {
    assert_eq!(zone_token_entry("Example.org."), "azworkspace.cloudflare.zone-token.example.org");
}

#[test]
fn the_provider_is_found_from_the_name_servers() {
    let dns = StaticDns::new()
        .with("example.org", Kind::Ns, &["anna.ns.cloudflare.com", "bob.ns.cloudflare.com"])
        .with("shop.example", Kind::Ns, &["ns01.domaincontrol.com", "ns02.domaincontrol.com"])
        .with("plain.example", Kind::Ns, &["ns1.smalldns.example", "ns2.smalldns.example"]);
    let cloudflare = find_provider(&dns, HOST).expect("found");
    assert_eq!(cloudflare.zone, "example.org");
    assert_eq!(cloudflare.way, Way::Cloudflare);
    assert_eq!(cloudflare.provider.as_deref(), Some("Cloudflare"));
    let godaddy = find_provider(&dns, "www.shop.example").expect("found");
    assert_eq!(godaddy.way, Way::Provider(ProviderId::GoDaddy));
    let unknown = find_provider(&dns, "plain.example").expect("found");
    assert_eq!(unknown.way, Way::Manual);
    assert_eq!(unknown.provider, None);
    assert_eq!(find_provider(&dns, "www.nowhere.example").unwrap_err().key, "azworkspace-connect-no-name-servers");
    assert_eq!(find_provider(&dns, "no host").unwrap_err().key, "azworkspace-connect-host-invalid");
}

#[test]
fn a_refused_token_stops_on_the_token_row() {
    let denied = Stop::of_cloudflare(Step::Records, Words::new("azworkspace-cf-token-denied"));
    assert_eq!((denied.step, denied.fix), (Step::Token, ConnectFix::TokenPermission));
    let inactive = Stop::of_cloudflare(Step::Records, Words::new("azworkspace-cf-token-inactive"));
    assert_eq!((inactive.step, inactive.fix), (Step::Token, ConnectFix::NewToken));
    let other = Stop::of_cloudflare(Step::Records, Words::new("azworkspace-cf-unreachable"));
    assert_eq!((other.step, other.fix), (Step::Records, ConnectFix::TryAgain));
}

#[test]
fn dns_is_asked_again_until_it_answers() {
    let mut dns = StaticDns::new();
    let again = resolves(&dns, &plan(), 1_000, 1_000).expect("asked");
    assert_eq!(again, Resolved::Again { at: 1_000 + RESOLVE_EVERY_SECONDS, missing: vec!["A 198.51.100.31".to_string(), "A 198.51.100.32".to_string()] });
    let late = resolves(&dns, &plan(), 1_000, 1_000 + RESOLVE_WAIT_SECONDS).unwrap_err();
    assert_eq!((late.step, late.fix), (Step::Resolves, ConnectFix::WaitForDns));
    dns.set(HOST, Kind::A, &["198.51.100.31", "198.51.100.32"]);
    assert_eq!(resolves(&dns, &plan(), 1_000, 1_030), Ok(Resolved::Done));
}

#[test]
fn an_orange_cloud_stops_with_replace() {
    let dns = StaticDns::new().with(HOST, Kind::A, &["104.16.1.1"]);
    let stop = resolves(&dns, &plan(), 1_000, 1_000).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Resolves, ConnectFix::ReplaceRecords));
    assert_eq!(stop.words.key, "azworkspace-connect-orange-cloud");
}

#[test]
fn the_arguments_name_the_machines_and_never_the_token() {
    let folder = Points::of_text("  site  ").expect("a folder");
    assert_eq!(folder, Points::Folder("site".to_string()));
    assert_eq!(Points::of_text("https://drive.azlin.io/l/abc#pk=00"), Some(Points::Link("https://drive.azlin.io/l/abc#pk=00".to_string())));
    assert_eq!(Points::of_text("   "), None);
    assert_eq!(deploy_args(&folder, HOST, &network()), ["deploy", "site", "--site", HOST, "--network", "main"]);
    assert_eq!(deploy_args(&folder, HOST, &Serve::Proxy("vm-1".to_string())), ["deploy", "site", "--site", HOST, "--proxy", "vm-1"]);
    assert_eq!(cert_args(HOST, &network(), Proof::Http, false), ["cert", HOST, "--acme", "--network", "main", "--accept-terms"]);
    assert!(cert_args(HOST, &network(), Proof::Http, true).contains(&"--renew".to_string()), "without it a server that holds a file orders nothing");
    let dns = cert_args(HOST, &network(), Proof::Dns, false);
    assert_eq!(dns[dns.len() - 4..].to_vec(), vec!["--dns-01", "cloudflare", "--token", "-"]);
    assert_eq!(trial_args(HOST, &network(), Proof::Http, false), ["cert", HOST, "--acme", "--network", "main", "--accept-terms", "--staging"]);
}

/// The authority gives a host five certificates in a week and few tries in an hour: the way is tried at its test service first.
#[test]
fn every_order_is_tried_at_the_test_service_first() {
    let token = Secret::new("zone-token-0000");
    let yes = Yes { keep_token: true, ..Yes::default() };
    let fake = FakeConnect::new();
    certify(&fake, &network(), HOST, true, None, &Yes::default()).expect("a certificate");
    assert_eq!(fake.trials(), [format!("{HOST} http")]);
    // visitors see a good certificate now: the one of the test never takes its place
    certify(&fake, &network(), HOST, true, None, &Yes::default()).expect("once more");
    assert_eq!(fake.trials().len(), 1);
    // a way that fails in the trial costs no real try
    let fake = FakeConnect::new();
    fake.fail_http_proof();
    certify(&fake, &network(), HOST, true, Some(&token), &yes).expect("over DNS");
    assert_eq!(fake.trials(), [format!("{HOST} http"), format!("{HOST} dns token")]);
    assert_eq!(fake.calls(), [format!("certificate {HOST} dns token")]);
}

/// The app ended between the trial and the real order: the certificate of the test is nobody's file, and the next "Connect" asks nothing.
#[test]
fn what_a_trial_left_behind_is_replaced_without_a_question() {
    let shown = Shown { issuer: "(STAGING) Let's Encrypt".to_string(), own: false, trusted: false };
    assert_eq!(CertKind::of(Some(&shown), "serving", true), CertKind::StandIn);
    assert_eq!(CertKind::of(Some(&shown), "serving", false), CertKind::Untrusted { by: shown.issuer.clone() }, "a file that a person put there");
}

/// One machine that shows a certificate of Let's Encrypt and renews it.
fn kept() -> Vec<(String, CertKind)> {
    vec![("main".to_string(), CertKind::Kept { by: "Let's Encrypt".to_string() })]
}

#[test]
fn the_http_proof_comes_first() {
    let fake = FakeConnect::new();
    let token = Secret::new("zone-token-0000");
    assert_eq!(certify(&fake, &network(), HOST, true, Some(&token), &Yes::default()), Ok((Proof::Http, kept())));
    assert_eq!(fake.calls(), ["certificate www.example.org http"]);
}

#[test]
fn a_failed_http_proof_falls_back_to_the_dns_proof() {
    let fake = FakeConnect::new();
    fake.fail_http_proof();
    let token = Secret::new("zone-token-0000");
    let yes = Yes { keep_token: true, ..Yes::default() };
    assert_eq!(certify(&fake, &network(), HOST, true, Some(&token), &yes), Ok((Proof::Dns, kept())));
    assert_eq!(fake.calls(), ["certificate www.example.org dns token"], "the HTTP proof failed at the test service already");
    assert!(fake.calls().iter().all(|line| !line.contains("zone-token-0000")));
    assert_eq!(fake.certified(), [(HOST.to_string(), Proof::Dns)]);
}

#[test]
fn the_file_of_a_person_stops_the_step_until_the_person_says_replace() {
    let person = [
        (CertKind::SelfSigned, "azworkspace-connect-cert-self-signed"),
        (CertKind::Untrusted { by: "Test CA".to_string() }, "azworkspace-connect-cert-untrusted"),
        (CertKind::ByHand { by: "Test CA".to_string() }, "azworkspace-connect-cert-by-hand"),
    ];
    for (kind, key) in person {
        let fake = FakeConnect::new();
        fake.hold(kind.clone());
        let stop = certify(&fake, &network(), HOST, true, None, &Yes::default()).unwrap_err();
        assert_eq!((stop.step, stop.fix, stop.words.key.as_str()), (Step::Certificate, ConnectFix::ReplaceCertificate, key));
        assert_eq!(stop.words.get("server"), Some("main"));
        assert!(fake.calls().is_empty(), "nothing was ordered: {:?}", fake.calls());
        let shown = vec![("main".to_string(), kind)];
        assert_eq!(stop.goes, Goes::Certificates(shown.clone()));
        // the yes to another certificate is none to this one
        let other = Yes { replace: vec![("main".to_string(), CertKind::ByHand { by: "Another CA".to_string() })], ..Yes::default() };
        assert_eq!(certify(&fake, &network(), HOST, true, None, &other).unwrap_err(), stop);
        assert!(fake.calls().is_empty(), "nothing was ordered: {:?}", fake.calls());
        assert_eq!(certify(&fake, &network(), HOST, true, None, &Yes { replace: shown, ..Yes::default() }), Ok((Proof::Http, kept())));
        assert_eq!(fake.calls(), ["certificate www.example.org http replace"]);
    }
}

#[test]
fn a_server_that_only_says_it_has_a_certificate_is_not_done() {
    let fake = FakeConnect::new();
    fake.only_say();
    let stop = certify(&fake, &network(), HOST, true, None, &Yes::default()).unwrap_err();
    assert_eq!((stop.step, stop.fix, stop.words.key.as_str()), (Step::Certificate, ConnectFix::TryAgain, "azworkspace-connect-cert-stand-in"));
}

#[test]
fn what_a_visitor_is_shown_decides_and_not_what_the_server_says() {
    let shown = |own: bool, trusted: bool| Shown { issuer: "Some CA".to_string(), own, trusted };
    let by = || "Some CA".to_string();
    // a server that holds the self-signed file of a person says "serving" and that it renews it
    assert_eq!(CertKind::of(Some(&shown(true, false)), "serving", true), CertKind::SelfSigned);
    assert_eq!(CertKind::of(Some(&shown(false, false)), "serving", true), CertKind::Untrusted { by: by() });
    assert_eq!(CertKind::of(Some(&shown(true, false)), "self-signed", true), CertKind::StandIn);
    assert_eq!(CertKind::of(Some(&shown(false, true)), "serving", true), CertKind::Kept { by: by() });
    assert_eq!(CertKind::of(Some(&shown(false, true)), "serving", false), CertKind::ByHand { by: by() });
    assert_eq!(CertKind::of(None, "serving", true), CertKind::None);
    // nothing of a person is there
    assert_eq!([CertKind::of(None, "none", false), CertKind::of(None, OWN_PAIR, false)], [CertKind::None, CertKind::None]);
    for state in ["serving", "kept-old", ""] {
        assert_eq!(CertKind::of(None, state, false), CertKind::NotSeen, "{state:?}");
    }
}

/// The new certificate goes to every machine: one that holds a file that nobody can see here stops the step before anything is ordered.
#[test]
fn a_certificate_that_nobody_can_see_is_not_replaced() {
    let fake = FakeConnect::new();
    fake.hold(CertKind::NotSeen);
    let stop = certify(&fake, &network(), HOST, true, None, &Yes::default()).unwrap_err();
    assert_eq!((stop.step, stop.fix, stop.words.key.as_str()), (Step::Certificate, ConnectFix::TryAgain, "azworkspace-connect-cert-not-seen"));
    assert_eq!((stop.words.get("server"), stop.goes), (Some("main"), Goes::Nothing));
    assert!(fake.calls().is_empty() && fake.trials().is_empty(), "{:?}", fake.calls());
}

#[test]
fn a_server_before_the_dns_proof_is_too_old() {
    for old in ["0.2.0", "azproxy 0.2.0", "0.2.9", " 0.2.0\n", ""] {
        assert!(too_old(old), "{old:?}");
    }
    for new in ["0.3.0", "azproxy 0.3.0", "0.3.1", "1.0.0", "0.10.0"] {
        assert!(!too_old(new), "{new:?}");
    }
}

/// Finding S1 of master-84fe32d905-sec: the machines keep the token, so it goes nowhere before the person said yes.
#[test]
fn the_token_goes_to_no_machine_before_the_person_says_yes() {
    let token = Secret::new("zone-token-0000");
    for port_80 in [true, false] {
        let fake = FakeConnect::new();
        fake.fail_http_proof();
        let stop = certify(&fake, &network(), HOST, port_80, Some(&token), &Yes::default()).unwrap_err();
        assert_eq!((stop.step, stop.fix), (Step::Certificate, ConnectFix::SendToken));
        assert_eq!(stop.words.key, if port_80 { "azworkspace-connect-cert-failed" } else { "azworkspace-connect-port-80-closed" }, "the reason is said");
        assert!(!fake.calls().iter().any(|call| call.contains("dns")), "{:?}", fake.calls());
    }
}

/// The weekly limit of the authority is the same for every proof: no question about the token, no order over DNS, only "try again".
#[test]
fn a_certificate_that_has_to_wait_asks_for_no_token() {
    let token = Secret::new("zone-token-0000");
    for keep_token in [false, true] {
        let fake = FakeConnect::new();
        fake.at_the_limit();
        let stop = certify(&fake, &network(), HOST, true, Some(&token), &Yes { keep_token, ..Yes::default() }).unwrap_err();
        assert_eq!((stop.step, stop.fix, stop.words.key.as_str()), (Step::Certificate, ConnectFix::TryAgain, CERTIFICATE_LATER));
        assert_eq!(fake.calls(), [format!("certificate {HOST} http")], "nothing went over DNS");
    }
}

#[test]
fn the_renewal_stops_and_the_certificate_is_one_that_nobody_renews() {
    let fake = FakeConnect::new();
    certify(&fake, &network(), HOST, true, None, &Yes::default()).expect("a certificate");
    fake.stop_renewal(&network(), HOST).expect("stopped");
    assert_eq!(fake.certificates(&network(), HOST), Ok(vec![("main".to_string(), CertKind::ByHand { by: "Let's Encrypt".to_string() })]));
}

#[test]
fn the_dns_proof_needs_the_token() {
    let fake = FakeConnect::new();
    let closed = certify(&fake, &network(), HOST, false, None, &Yes::default()).unwrap_err();
    assert_eq!((closed.step, closed.fix), (Step::Certificate, ConnectFix::UseDnsProof));
    assert_eq!(closed.words.key, "azworkspace-connect-port-80-closed");
    fake.fail_http_proof();
    let failed = certify(&fake, &network(), HOST, true, None, &Yes::default()).unwrap_err();
    assert_eq!(failed.fix, ConnectFix::UseDnsProof);
    fake.fail_dns_proof();
    let both = certify(&fake, &network(), HOST, true, Some(&Secret::new("t")), &Yes { keep_token: true, ..Yes::default() }).unwrap_err();
    assert_eq!(both.fix, ConnectFix::TryAgain);
}

#[test]
fn a_registration_that_fails_once_works_the_second_time() {
    let fake = FakeConnect::new();
    fake.fail_register_once();
    let folder = Points::Folder("site".to_string());
    let stop = register(&fake, &network(), HOST, Some(&folder)).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Registered, ConnectFix::TryAgain));
    assert_eq!(register(&fake, &network(), HOST, Some(&folder)), Ok(Registration::New));
    assert_eq!(fake.registered(), [HOST]);
    assert_eq!(fake.calls(), ["register www.example.org --network main", "register www.example.org --network main"]);
}

#[test]
fn a_site_the_network_serves_is_not_registered_again() {
    let fake = FakeConnect::new();
    fake.serve_already(HOST);
    let folder = Points::Folder("site".to_string());
    assert_eq!(register(&fake, &network(), HOST, Some(&folder)), Ok(Registration::AlreadyServed));
    assert_eq!(register(&fake, &network(), HOST, None), Ok(Registration::AlreadyServed), "no source is needed");
    assert!(fake.calls().is_empty(), "nothing was sent");
}

#[test]
fn a_site_that_is_not_there_and_has_no_source_stops_and_asks_for_one() {
    let fake = FakeConnect::new();
    let stop = register(&fake, &network(), HOST, None).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Registered, ConnectFix::NameSource));
    assert_eq!((stop.words.get("host"), stop.words.get("servers")), (Some(HOST), Some("main")));
    assert!(fake.calls().is_empty(), "nothing was sent");
}

#[test]
fn the_manual_rows_are_the_address_records() {
    let (rows, text) = manual_rows(&plan(), "example.org");
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.kind == "A"));
    assert!(rows.iter().any(|row| row.value == "198.51.100.31"));
    assert!(text.contains("198.51.100.32"));
}

#[test]
fn no_owner_key_stops_with_the_import_and_never_falls_back() {
    let fake = FakeConnect::new();
    fake.lose_owner_key();
    let folder = Points::Folder("site".to_string());
    let stop = register(&fake, &network(), HOST, Some(&folder)).unwrap_err();
    assert_eq!((stop.step, stop.fix, stop.words.key.as_str()), (Step::Registered, ConnectFix::ImportKey, NO_OWNER_KEY));
    // the certificate stops too, and does not try the DNS proof instead
    let stop = certify(&fake, &network(), HOST, true, Some(&Secret::new("t")), &Yes::default()).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Certificate, ConnectFix::ImportKey));
    assert!(fake.calls().is_empty(), "nothing was sent");
    assert!(fake.import_owner_key(&Secret::new("not a key")).is_err());
    fake.import_owner_key(&Secret::new("azproxy-owner-key 1\nsuite 3\n")).expect("imported");
    assert_eq!(register(&fake, &network(), HOST, Some(&folder)), Ok(Registration::New));
}

struct StubSigner;

impl UrlSigner for StubSigner {
    fn sign(&self, _query: &str) -> Result<Vec<crate::domain_connect::Signed>, Words> {
        Ok(vec![crate::domain_connect::Signed {
            algorithm: "rsa-sha256".to_string(),
            signature: "c2ln".to_string(),
            key: "_dcpubkeyv1".to_string(),
        }])
    }
}

fn dc_discovery(zone: &str) -> Discovery {
    Discovery {
        input: zone.to_string(),
        zone: zone.to_string(),
        host: None,
        name_servers: vec!["ns1.domaincontrol.com".to_string()],
        endpoint: Some("domainconnect.api.godaddy.com".to_string()),
        found_by: Some(crate::domain_connect::FoundBy::Txt),
        settings: Some(crate::domain_connect::ProviderSettings {
            provider_id: "godaddy.com".to_string(),
            provider_name: "GoDaddy".to_string(),
            provider_display_name: None,
            url_api: "https://domainconnect.api.godaddy.com".to_string(),
            url_sync_ux: Some("https://dcc.godaddy.com/manage/dnstemplate".to_string()),
            url_async_ux: None,
        }),
        template: crate::domain_connect::TemplateState::Known,
        problems: Vec::new(),
    }
}

#[test]
fn dc_apply_link_builds_signed_links_for_apex_subdomain_and_one_or_two_ipv4() {
    let dc = dc_discovery("example.org");
    let one = [IpAddr::from([198, 51, 100, 31])];
    let two = [IpAddr::from([198, 51, 100, 31]), IpAddr::from([198, 51, 100, 32])];

    let apex_url = dc_apply_link(&dc, Service::PagesProxy, "example.org", &one, Some(&StubSigner)).unwrap();
    assert!(apex_url.contains("/services/pages-proxy/apply?"), "{apex_url}");
    assert!(apex_url.contains("domain=example.org&ip=198.51.100.31&"), "{apex_url}");
    assert!(!apex_url.contains("host="), "{apex_url}");
    assert!(apex_url.ends_with("&key=_dcpubkeyv1&sig=c2ln"), "{apex_url}");

    let sub_url = dc_apply_link(&dc, Service::PagesProxyTwo, "docs.example.org", &two, Some(&StubSigner)).unwrap();
    assert!(sub_url.contains("/services/pages-proxy-2/apply?"), "{sub_url}");
    assert!(sub_url.contains("domain=example.org&host=docs&ip=198.51.100.31&ip2=198.51.100.32&"), "{sub_url}");
    assert!(sub_url.ends_with("&key=_dcpubkeyv1&sig=c2ln"), "{sub_url}");
}

#[test]
fn dc_apply_link_refuses_invalid_addresses_service_mismatch_outside_zone_and_no_signer() {
    let dc = dc_discovery("example.org");
    let one = [IpAddr::from([198, 51, 100, 31])];
    let two = [IpAddr::from([198, 51, 100, 31]), IpAddr::from([198, 51, 100, 32])];
    let three = [IpAddr::from([198, 51, 100, 31]), IpAddr::from([198, 51, 100, 32]), IpAddr::from([198, 51, 100, 33])];
    let v6 = [IpAddr::from([0x2001, 0xdb8, 0, 0, 0, 0, 0, 1])];

    assert_eq!(dc_apply_link(&dc, Service::PagesProxy, "example.org", &v6, Some(&StubSigner)).unwrap_err().key, "azworkspace-dc-variables-missing");
    assert_eq!(dc_apply_link(&dc, Service::PagesProxyTwo, "example.org", &three, Some(&StubSigner)).unwrap_err().key, "azworkspace-dc-variables-missing");
    assert_eq!(dc_apply_link(&dc, Service::PagesProxy, "example.org", &two, Some(&StubSigner)).unwrap_err().key, "azworkspace-dc-variables-missing");
    assert_eq!(dc_apply_link(&dc, Service::PagesProxy, "www.other.net", &one, Some(&StubSigner)).unwrap_err().key, "azworkspace-connect-host-invalid");
    assert_eq!(dc_apply_link(&dc, Service::PagesProxy, "example.org", &one, None).unwrap_err().key, "azworkspace-dc-no-signer");
    let mut no_settings = dc.clone();
    no_settings.settings = None;
    assert_eq!(dc_apply_link(&no_settings, Service::PagesProxy, "example.org", &one, Some(&StubSigner)).unwrap_err().key, "azworkspace-dc-no-sync");
}
