use super::*;
use crate::{connect_fake::FakeConnect, dns::{Kind, StaticDns}};

const HOST: &str = "www.example.org";

fn addresses() -> Vec<IpAddr> {
    vec![IpAddr::from([198, 51, 100, 31]), IpAddr::from([198, 51, 100, 32])]
}

fn plan() -> Plan {
    Plan::new(HOST, &addresses(), false).expect("a plan")
}

fn network() -> Serve {
    Serve::Network("main".to_string())
}

#[test]
fn a_plan_is_checked_and_capped() {
    let plan = Plan::new(" WWW.Example.org. ", &[addresses()[0], addresses()[0], addresses()[1]], false).expect("a plan");
    assert_eq!(plan.host, HOST);
    assert_eq!(plan.addresses, addresses());
    assert_eq!(Plan::new("localhost", &addresses(), false).unwrap_err().key, "azworkspace-connect-host-invalid");
    assert_eq!(Plan::new("bad_name.example.org", &addresses(), false).unwrap_err().key, "azworkspace-connect-host-invalid");
    assert_eq!(Plan::new(HOST, &[], false).unwrap_err().key, "azworkspace-connect-addresses-count");
    let many: Vec<IpAddr> = (0..=MOST_ADDRESSES).map(|n| IpAddr::from([10, 0, 0, u8::try_from(n).unwrap_or(0)])).collect();
    assert_eq!(Plan::new(HOST, &many, false).unwrap_err().key, "azworkspace-connect-addresses-count");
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
    assert_eq!(cert_args(HOST, &network(), Proof::Http), ["cert", HOST, "--acme", "--network", "main", "--accept-terms"]);
    let dns = cert_args(HOST, &network(), Proof::Dns);
    assert_eq!(dns[dns.len() - 4..].to_vec(), vec!["--dns-01", "cloudflare", "--token", "-"]);
}

#[test]
fn the_http_proof_comes_first() {
    let fake = FakeConnect::new();
    let token = Secret::new("zone-token-0000");
    assert_eq!(certify(&fake, &network(), HOST, true, Some(&token)), Ok(Proof::Http));
    assert_eq!(fake.calls(), ["certificate www.example.org http"]);
}

#[test]
fn a_failed_http_proof_falls_back_to_the_dns_proof() {
    let fake = FakeConnect::new();
    fake.fail_http_proof();
    let token = Secret::new("zone-token-0000");
    assert_eq!(certify(&fake, &network(), HOST, true, Some(&token)), Ok(Proof::Dns));
    assert_eq!(fake.calls(), ["certificate www.example.org http", "certificate www.example.org dns token"]);
    assert!(fake.calls().iter().all(|line| !line.contains("zone-token-0000")));
    assert_eq!(fake.certified(), [(HOST.to_string(), Proof::Dns)]);
}

#[test]
fn the_dns_proof_needs_the_token() {
    let fake = FakeConnect::new();
    let closed = certify(&fake, &network(), HOST, false, None).unwrap_err();
    assert_eq!((closed.step, closed.fix), (Step::Certificate, ConnectFix::UseDnsProof));
    assert_eq!(closed.words.key, "azworkspace-connect-port-80-closed");
    fake.fail_http_proof();
    let failed = certify(&fake, &network(), HOST, true, None).unwrap_err();
    assert_eq!(failed.fix, ConnectFix::UseDnsProof);
    fake.fail_dns_proof();
    let both = certify(&fake, &network(), HOST, true, Some(&Secret::new("t"))).unwrap_err();
    assert_eq!(both.fix, ConnectFix::TryAgain);
}

#[test]
fn a_registration_that_fails_once_works_the_second_time() {
    let fake = FakeConnect::new();
    fake.fail_register_once();
    let folder = Points::Folder("site".to_string());
    let stop = register(&fake, &network(), HOST, &folder).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Registered, ConnectFix::TryAgain));
    assert_eq!(register(&fake, &network(), HOST, &folder), Ok(Registration::New));
    assert_eq!(fake.registered(), [HOST]);
    assert_eq!(fake.calls(), ["register www.example.org --network main", "register www.example.org --network main"]);
}

#[test]
fn a_site_the_network_serves_is_not_registered_again() {
    let fake = FakeConnect::new();
    fake.serve_already(HOST);
    let folder = Points::Folder("site".to_string());
    assert_eq!(register(&fake, &network(), HOST, &folder), Ok(Registration::AlreadyServed));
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
fn a_dns_certificate_warns_before_it_ends() {
    assert_eq!(renew_warning(Proof::Http, HOST, 1), None);
    assert_eq!(renew_warning(Proof::Dns, HOST, RENEW_WARN_DAYS + 1), None);
    assert_eq!(renew_warning(Proof::Dns, HOST, 3).map(|words| words.key), Some("azworkspace-connect-renew-soon".to_string()));
}

#[test]
fn no_owner_key_stops_with_the_import_and_never_falls_back() {
    let fake = FakeConnect::new();
    fake.lose_owner_key();
    let folder = Points::Folder("site".to_string());
    let stop = register(&fake, &network(), HOST, &folder).unwrap_err();
    assert_eq!((stop.step, stop.fix, stop.words.key.as_str()), (Step::Registered, ConnectFix::ImportKey, NO_OWNER_KEY));
    // the certificate stops too, and does not try the DNS proof instead
    let stop = certify(&fake, &network(), HOST, true, Some(&Secret::new("t"))).unwrap_err();
    assert_eq!((stop.step, stop.fix), (Step::Certificate, ConnectFix::ImportKey));
    assert!(fake.calls().is_empty(), "nothing was sent");
    assert!(fake.import_owner_key(&Secret::new("not a key")).is_err());
    fake.import_owner_key(&Secret::new("azproxy-owner-key 1\nsuite 3\n")).expect("imported");
    assert_eq!(register(&fake, &network(), HOST, &folder), Ok(Registration::New));
}
