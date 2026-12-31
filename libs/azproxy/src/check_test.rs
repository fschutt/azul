use super::*;
use crate::sitelist::{CertificateInfo, PreviewInfo, VersionRef};

const HOST: &str = "pages.example.org";

fn servers() -> Vec<Server> {
    vec![Server { name: "a".to_string(), addresses: vec!["203.0.113.1".parse().unwrap()] }, Server { name: "b".to_string(), addresses: vec!["203.0.113.2".parse().unwrap()] }]
}

fn root(byte: char) -> String {
    byte.to_string().repeat(64)
}

fn info(version: u64, byte: char) -> SiteInfo {
    SiteInfo {
        host: HOST.to_string(),
        mode: "auto".to_string(),
        live: Some(VersionRef { version, root: root(byte) }),
        staged: Vec::new(),
        older: Vec::new(), highest: 0, with_setup: Vec::new(),
        rollout: None,
        previews: PreviewInfo::default(),
        bytes: 0,
        changed: 0,
        follows: None,
        certificate: Some(CertificateInfo { state: "serving".to_string(), days_left: 60, ended: false, renewal: None, failing: false, shares: None }),
        problem: None,
        publisher: Some("7".repeat(64)),
        approval: None,
        pinned: false,
        paused: None,
        memory_index_bytes: 0,
        memory_body_bytes: 0,
        app_cache_bytes: 0, services: crate::service_state::Services::default(),
        monitor: Default::default(),
    }
}

fn check(dns: Result<Vec<IpAddr>, String>, rows: &[(String, Result<Option<SiteInfo>, String>)], built: Option<(u64, String)>) -> (String, bool) {
    let servers = servers();
    let facts = Facts { host: HOST, network: "main", servers: &servers, dns, rows, built, publisher: Some("7".repeat(64)), reachability: None };
    render(HOST, "main", &servers, &findings(&facts))
}

fn both() -> Result<Vec<IpAddr>, String> {
    Ok(vec!["203.0.113.1".parse().unwrap(), "203.0.113.2".parse().unwrap()])
}

#[test]
fn a_site_that_stands_everywhere_is_ok_line_by_line() {
    let rows = [("a".to_string(), Ok(Some(info(7, 'c')))), ("b".to_string(), Ok(Some(info(7, 'c'))))];
    let (text, fine) = check(both(), &rows, Some((7, root('c'))));
    assert!(fine, "{text}");
    assert!(text.starts_with("check pages.example.org (network main: a, b)\n"), "{text}");
    assert!(text.contains("ok      pages.example.org has 203.0.113.1, 203.0.113.2: a, b\n"), "{text}");
    assert!(text.contains("ok      a serves version 7 (root cccccccccccc)\n"), "{text}");
    assert!(text.contains("ok      2 servers serve the same version\n"), "{text}");
    assert!(text.contains("is serving, 60 days left"), "{text}");
    assert!(text.contains("ok      a pinned pages.example.org to the key of this computer\n"), "{text}");
    assert!(text.contains("ok      version 7, the last build of this computer, is live\n"), "{text}");
    assert!(text.ends_with("verdict: ok, pages.example.org stands on every server of main\n"), "{text}");
    assert!(!text.contains("blocked"), "{text}");
}

#[test]
fn every_blocked_line_names_what_to_type_and_the_verdict_names_the_blockers() {
    let mut ended = info(6, 'b');
    ended.certificate = Some(CertificateInfo { state: "serving".to_string(), days_left: 0, ended: true, renewal: None, failing: false, shares: None });
    ended.publisher = Some("9".repeat(64));
    let rows = [("a".to_string(), Ok(Some(info(7, 'c')))), ("b".to_string(), Ok(Some(ended)))];
    let (text, fine) = check(Ok(vec!["198.51.100.9".parse().unwrap()]), &rows, Some((8, root('d'))));
    assert!(!fine);
    let blocked: Vec<&str> = text.lines().filter(|line| line.starts_with("blocked")).collect();
    assert_eq!(blocked.len(), 5, "{text}");
    for line in &blocked {
        assert!(line.contains(": azproxy ") || line.contains(": set A "), "a blocked line names its fix: {line}");
    }
    assert!(text.contains("pages.example.org has 198.51.100.9, which is no server of main: set A pages.example.org 203.0.113.1 (the address of a)"), "{text}");
    assert!(text.contains("the servers serve different versions (a 7, b 6): azproxy deploy --site pages.example.org --network main"), "{text}");
    assert!(text.contains("the certificate of pages.example.org on b has ended: azproxy cert --site pages.example.org --network main --acme"), "{text}");
    assert!(text.contains("azproxy site remove pages.example.org --proxy b --yes"), "{text}");
    assert!(text.contains("version 8, the last build of this computer, is live on no server"), "{text}");
    assert!(text.ends_with("verdict: 5 blocked: dns, versions, certificate b, publisher b, last deploy\n"), "{text}");
}

#[test]
fn a_server_that_does_not_answer_or_does_not_hold_the_site_is_a_blocker_of_its_own() {
    let rows = [("a".to_string(), Err("ssh: connection refused".to_string())), ("b".to_string(), Ok(None))];
    let (text, fine) = check(Err("no such name".to_string()), &rows, None);
    assert!(!fine);
    assert!(text.contains("blocked pages.example.org has no address (no such name): set A pages.example.org 203.0.113.1 (the address of a)"), "{text}");
    assert!(text.contains("blocked a could not be asked (ssh: connection refused): start it, or see azproxy status --long a"), "{text}");
    assert!(text.contains("blocked b does not hold pages.example.org: azproxy deploy --site pages.example.org --network main"), "{text}");
    assert!(text.contains("ok      this computer has built no version of pages.example.org"), "{text}");
    assert!(text.ends_with("verdict: 3 blocked: dns, a, b\n"), "{text}");
}

#[test]
fn without_the_key_of_this_computer_the_key_most_servers_pinned_is_the_measure() {
    let servers = vec![servers()[0].clone(), servers()[1].clone(), Server { name: "c".to_string(), addresses: vec!["203.0.113.3".parse().unwrap()] }];
    let mut odd = info(7, 'c');
    odd.publisher = Some("9".repeat(64));
    let rows = [("a".to_string(), Ok(Some(info(7, 'c')))), ("b".to_string(), Ok(Some(odd))), ("c".to_string(), Ok(Some(info(7, 'c'))))];
    let facts = Facts { host: HOST, network: "main", servers: &servers, dns: both(), rows: &rows, built: None, publisher: None, reachability: None };
    let (text, fine) = render(HOST, "main", &servers, &findings(&facts));
    assert!(!fine);
    assert!(text.contains("blocked b pinned pages.example.org to another publisher (999999999999), not the key the other servers pinned (777777777777): azproxy site remove pages.example.org --proxy b --yes"), "{text}");
    assert!(text.ends_with("verdict: 1 blocked: publisher b\n"), "{text}");
}

#[test]
fn a_server_that_stands_in_with_its_own_pair_is_blocked_and_the_line_says_how_to_get_a_certificate() {
    let mut own = info(7, 'c');
    own.certificate = Some(CertificateInfo { state: "self-signed".to_string(), days_left: 390, ended: false, renewal: None, failing: false, shares: None });
    let rows = [("a".to_string(), Ok(Some(info(7, 'c')))), ("b".to_string(), Ok(Some(own)))];
    let (text, fine) = check(both(), &rows, Some((7, root('c'))));
    assert!(!fine && text.contains("the certificate of pages.example.org on b is self-signed, made by the server until there is one: azproxy cert "), "{text}");
}

#[test]
fn check_prints_url_https_reachability_and_rollout_vary_cookie() {
    let servers = servers();
    let mut staged = info(7, 'c');
    staged.rollout = Some(crate::sitelist::RolloutInfo {
        percent: 25,
        new_version: Some(8),
        new_root: root('d'),
        old_version: Some(7),
        old_root: Some(root('c')),
    });
    let rows = [("a".to_string(), Ok(Some(staged))), ("b".to_string(), Ok(Some(info(7, 'c'))))];
    let ok_reach = Reachability { status: Some(200), tls_ok: true, tls_note: "trusted".to_string(), vary_cookie: true, set_cookie: true };
    let facts = Facts { host: HOST, network: "main", servers: &servers, dns: both(), rows: &rows, built: Some((7, root('c'))), publisher: Some("7".repeat(64)), reachability: Some(Ok(ok_reach)) };
    let (text, fine) = render(HOST, "main", &servers, &findings(&facts));
    assert!(fine, "{text}");
    assert!(text.contains("url: https://pages.example.org\n"), "{text}");
    assert!(text.contains("ok      https://pages.example.org answered HTTP 200 (TLS trusted)"), "{text}");
    assert!(text.contains("A/B rollout (25%) active on pages.example.org: Vary: Cookie and Set-Cookie present"), "{text}");

    let missing_vary = Reachability { status: Some(200), tls_ok: true, tls_note: "trusted".to_string(), vary_cookie: false, set_cookie: false };
    let facts_bad = Facts { host: HOST, network: "main", servers: &servers, dns: both(), rows: &rows, built: Some((7, root('c'))), publisher: Some("7".repeat(64)), reachability: Some(Ok(missing_vary)) };
    let (text_bad, fine_bad) = render(HOST, "main", &servers, &findings(&facts_bad));
    assert!(!fine_bad, "{text_bad}");
    assert!(text_bad.contains("Vary: Cookie header missing"), "{text_bad}");
}
