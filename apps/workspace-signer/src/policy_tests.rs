//! What the signer signs and what it refuses. The links the app really builds (the core crate's
//! `apply_query`) must pass; a stranger's link must not, in each way a stranger would try.

use azworkspace_core::{
    domain_connect::{apply_query, mail_variables, page_variables, ApplyRequest, ProviderSettings, Service, SignatureOrder, REDIRECT_URI},
    dns_records::{DkimAlgorithm, DkimKey, DmarcPolicy, MailSpec},
};

use crate::{
    policy::{ruled_variables, Policy, MAX_QUERY_BYTES},
    rs256_tests::VECTOR_SIGNED,
};

fn mail_spec(policy: DmarcPolicy) -> MailSpec {
    MailSpec {
        domain: "example.org".to_string(),
        server_ip: Some("203.0.113.7".to_string()),
        dkim: vec![
            DkimKey { selector: "azlin1".to_string(), algorithm: DkimAlgorithm::Rsa, public_key: "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtV2Ghjm".to_string() },
            DkimKey { selector: "azlined1".to_string(), algorithm: DkimAlgorithm::Ed25519, public_key: "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA=".to_string() },
        ],
        dmarc: policy,
    }
}

fn the_apps_query(service: Service, host: Option<&str>, state: Option<&str>, groups: Option<&str>, variables: &[(String, String)]) -> String {
    let settings = ProviderSettings::default();
    apply_query(&ApplyRequest { settings: &settings, service, zone: "example.org", host, variables, groups, state, order: SignatureOrder::default() })
}

fn check(query: &str) -> Result<Service, (&'static str, Option<String>)> {
    Policy::new().check(query).map(|c| c.service).map_err(|r| (r.reason, r.parameter))
}

fn reason(query: &str) -> &'static str {
    check(query).unwrap_err().0
}

const REDIRECT: &str = "redirect_uri=https%3A%2F%2Fworkspace.azlin.io%2Fdomainconnect%2Fdone";

#[test]
fn the_variables_of_the_templates_are_the_ones_the_app_sends_and_each_has_a_rule() {
    let policy = Policy::new();
    assert_eq!(policy.variables_of(Service::MailStalwart), ["dkimedkey", "dkimedselector", "dkimrsakey", "dkimselector", "dmarcpolicy", "ip"]);
    assert_eq!(policy.variables_of(Service::PagesProxy), ["ip"]);
    assert_eq!(policy.variables_of(Service::PagesProxyTwo), ["ip", "ip2"]);
    let mut every: Vec<String> = [Service::MailStalwart, Service::PagesProxy, Service::PagesProxyTwo].iter().flat_map(|s| policy.variables_of(*s)).collect();
    every.sort();
    every.dedup();
    assert_eq!(every, ruled_variables(), "a variable of a template without a rule is refused for ever; a rule without a variable is dead code");
}

#[test]
fn every_link_the_app_builds_passes_for_its_template() {
    for dmarc in [DmarcPolicy::None, DmarcPolicy::Quarantine, DmarcPolicy::Reject] {
        let variables = mail_variables(&mail_spec(dmarc)).unwrap();
        for (host, state, groups) in [(None, None, None), (Some("mail"), Some("s-123"), None), (None, Some("a.b_c~d-e"), Some("server,mail")), (Some("a.b"), None, Some("dkim,dmarc,reports"))] {
            let query = the_apps_query(Service::MailStalwart, host, state, groups, &variables);
            assert_eq!(check(&query), Ok(Service::MailStalwart), "{query}");
        }
    }
    let (service, variables) = page_variables(&["203.0.113.7".to_string()]).unwrap();
    assert_eq!(check(&the_apps_query(service, Some("docs"), None, None, &variables)), Ok(Service::PagesProxy));
    let (service, variables) = page_variables(&["203.0.113.7".to_string(), "198.51.100.9".to_string()]).unwrap();
    assert_eq!(check(&the_apps_query(service, None, Some("x"), None, &variables)), Ok(Service::PagesProxyTwo));
}

#[test]
fn the_test_vector_query_passes() {
    assert_eq!(check(VECTOR_SIGNED), Ok(Service::MailStalwart));
}

#[test]
fn a_query_that_is_not_in_the_form_the_app_writes_is_refused() {
    let base = format!("domain=example.org&ip=203.0.113.7&{REDIRECT}");
    assert_eq!(check(&base), Ok(Service::PagesProxy));
    assert_eq!(reason(""), "query-empty");
    assert_eq!(reason(&format!("{base}&")), "query-form", "an empty pair");
    assert_eq!(reason(&format!("{base}&novalue")), "query-form");
    assert_eq!(reason(&format!("{base}&=x")), "query-form");
    assert_eq!(reason(&format!("{}=1&{base}", "n".repeat(33))), "query-form", "a name over 32 bytes");
    assert_eq!(reason(&format!("ip=203.0.113.7&domain=example.org&{REDIRECT}")), "query-not-canonical", "not sorted");
    assert_eq!(reason(&format!("domain=example.org&ip=203.0.113.7&{}", REDIRECT.replace("%3A", "%3a"))), "query-not-canonical", "lower-case hex");
    assert_eq!(reason(&format!("domain=example.org&ip=203.0.113.7&{}", REDIRECT.replace("%2F", "/"))), "query-not-canonical", "a slash that was not escaped");
    assert_eq!(reason(&format!("domain=example.org&ip=203.0.113.7&{REDIRECT}&state=a%20b")), "query-not-canonical", "%20 where urlencode writes +");
    assert_eq!(reason(&format!("domain=example.org&ip=203.0.113.7&ip=198.51.100.1&{REDIRECT}")), "parameter-twice");
    assert_eq!(reason(&format!("domain=example.org&ip=203.0.113.7&{REDIRECT}&state=%ZZ")), "query-encoding");
    assert_eq!(reason(&format!("domain=example.org&ip=203.0.113.7&{REDIRECT}&state=%2")), "query-encoding");
    assert_eq!(reason(&format!("domain=example.org&ip=203.0.113.7&{REDIRECT}&state=%FF")), "query-encoding", "bytes that are not UTF-8");
    assert_eq!(reason(&"a=1&".repeat(2000)), "query-too-long");
    assert_eq!(reason(&"a".repeat(MAX_QUERY_BYTES + 1)), "query-too-long");
    let many = (0..20).map(|n| format!("p{n:02}=1")).collect::<Vec<_>>().join("&");
    assert_eq!(reason(&many), "query-too-many");
}

#[test]
fn only_our_return_page_is_signed() {
    let with = |uri: &str| format!("domain=example.org&ip=203.0.113.7&redirect_uri={}", azworkspace_core::domain_connect::percent_encode(uri));
    assert_eq!(check(&with(REDIRECT_URI)), Ok(Service::PagesProxy));
    for bad in [
        "https://evil.example/domainconnect/done",
        "https://workspace.azlin.io/domainconnect/done/",
        "https://workspace.azlin.io/domainconnect/done?x=1",
        "http://workspace.azlin.io/domainconnect/done",
        "https://workspace.azlin.io.evil.example/domainconnect/done",
        "https://workspace.azlin.io@evil.example/domainconnect/done",
        "https://WORKSPACE.azlin.io/domainconnect/done",
        "",
    ] {
        assert_eq!(reason(&with(bad)), "redirect-uri", "{bad:?}");
    }
    assert_eq!(reason("domain=example.org&ip=203.0.113.7"), "redirect-uri", "none at all");
}

/// The query of these pairs the way the app writes it: sorted, encoded like `urlencode`.
fn canonical(pairs: &[(&str, &str)]) -> String {
    let mut sorted: Vec<(String, String)> = pairs.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect();
    sorted.sort();
    sorted
        .iter()
        .map(|(n, v)| format!("{}={}", azworkspace_core::domain_connect::percent_encode(n), azworkspace_core::domain_connect::percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// A good query of the mail template, as pairs, for the tests that change one value.
fn mail_pairs<'a>() -> Vec<(&'a str, &'a str)> {
    vec![
        ("domain", "example.org"),
        ("redirect_uri", REDIRECT_URI),
        ("ip", "203.0.113.7"),
        ("dkimselector", "azlin1"),
        ("dkimrsakey", "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtV2Ghjm"),
        ("dkimedselector", "azlined1"),
        ("dkimedkey", "e4EJRGw57q5WFRZ9L9ruOYs3qfbptpUx3HC8KIYjUxA="),
        ("dmarcpolicy", "none"),
    ]
}

fn mail_with(name: &str, value: &str) -> String {
    let mut pairs = mail_pairs();
    pairs.retain(|(n, _)| *n != name);
    pairs.push((name, value));
    canonical(&pairs)
}

#[test]
fn the_names_of_the_parameters_are_those_of_one_template_and_no_other() {
    assert_eq!(check(&canonical(&mail_pairs())), Ok(Service::MailStalwart));
    // no variables at all, or the variables of no template
    assert_eq!(reason(&canonical(&[("domain", "example.org"), ("redirect_uri", REDIRECT_URI)])), "no-template");
    assert_eq!(reason(&canonical(&[("domain", "example.org"), ("redirect_uri", REDIRECT_URI), ("ip2", "203.0.113.7")])), "no-template", "ip2 without ip");
    // one variable of the mail template missing
    for name in ["ip", "dkimselector", "dkimrsakey", "dkimedselector", "dkimedkey", "dmarcpolicy"] {
        let mut pairs = mail_pairs();
        pairs.retain(|(n, _)| *n != name);
        assert_eq!(reason(&canonical(&pairs)), "no-template", "without {name}");
    }
    // one variable too many: the second address of the pages template with the mail template
    let mut pairs = mail_pairs();
    pairs.push(("ip2", "198.51.100.9"));
    assert_eq!(reason(&canonical(&pairs)), "no-template");
    // a parameter nobody knows, with its name told (it is a plain name) and not its value
    let mut pairs = mail_pairs();
    pairs.push(("evil", "1"));
    assert_eq!(check(&canonical(&pairs)), Err(("parameter-unknown", Some("evil".to_string()))));
    let mut pairs = mail_pairs();
    pairs.push(("e v i l", "1"));
    assert_eq!(check(&canonical(&pairs)), Err(("parameter-unknown", None)), "a name with other characters is not echoed");
    // the variables of the mail template and the domain are not enough without the domain
    let mut pairs = mail_pairs();
    pairs.retain(|(n, _)| *n != "domain");
    assert_eq!(check(&canonical(&pairs)), Err(("parameter-missing", Some("domain".to_string()))));
}

#[test]
fn a_domain_and_a_host_must_be_plain_names() {
    for good in ["example.org", "a.b.example.co.uk", "xn--bcher-kva.example", "my-domain.io", "1.example.org"] {
        assert_eq!(check(&mail_with("domain", good)), Ok(Service::MailStalwart), "{good}");
    }
    for bad in ["", "example", "Example.org", "example.org.", ".example.org", "exa mple.org", "example..org", "-a.example.org", "a-.example.org", "exa_mple.org", "192.168.1.1", "exämple.org", "example.org/x", "example.org:80", "a@example.org", format!("{}.org", "a".repeat(64)).as_str(), format!("{}.org", ["abcdefgh"; 40].join(".")).as_str()] {
        assert_eq!(check(&mail_with("domain", bad)), Err(("value", Some("domain".to_string()))), "{bad:?}");
    }
    let with_host = |host: &str| {
        let mut pairs = mail_pairs();
        pairs.push(("host", host));
        canonical(&pairs)
    };
    for good in ["mail", "docs", "a.b", "_dmarc", "x-1"] {
        assert_eq!(check(&with_host(good)), Ok(Service::MailStalwart), "{good}");
    }
    for bad in ["", "@", "Mail", "-x", "a..b", "a b", "a/b", "a.", ".a", "ü"] {
        assert_eq!(check(&with_host(bad)), Err(("value", Some("host".to_string()))), "{bad:?}");
    }
}

#[test]
fn an_address_must_be_a_plain_ipv4_address_that_can_hold_a_server() {
    for good in ["203.0.113.7", "198.51.100.9", "10.0.0.2", "192.168.1.20", "8.8.8.8", "100.64.0.1"] {
        assert_eq!(check(&mail_with("ip", good)), Ok(Service::MailStalwart), "{good}");
    }
    for bad in ["", "0.0.0.0", "127.0.0.1", "224.0.0.1", "255.255.255.255", "169.254.1.1", "203.0.113.07", "203.0.113", "203.0.113.7.1", "256.1.1.1", "2001:db8::1", "::1", "203.0.113.7 ", " 203.0.113.7", "example.org", "203.0.113.7;", "1e2.0.0.1"] {
        assert_eq!(check(&mail_with("ip", bad)), Err(("value", Some("ip".to_string()))), "{bad:?}");
    }
    let pages_two = |first: &str, second: &str| canonical(&[("domain", "example.org"), ("redirect_uri", REDIRECT_URI), ("ip", first), ("ip2", second)]);
    assert_eq!(check(&pages_two("203.0.113.7", "198.51.100.9")), Ok(Service::PagesProxyTwo));
    assert_eq!(check(&pages_two("203.0.113.7", "127.0.0.1")), Err(("value", Some("ip2".to_string()))));
}

#[test]
fn the_dkim_and_dmarc_values_are_of_the_kind_a_record_holds() {
    assert_eq!(check(&mail_with("dmarcpolicy", "reject")), Ok(Service::MailStalwart));
    for bad in ["", "None", "none; rua=mailto:evil@example.org", "p=none", "monitor", "none ", "reject,quarantine"] {
        assert_eq!(check(&mail_with("dmarcpolicy", bad)), Err(("value", Some("dmarcpolicy".to_string()))), "{bad:?}");
    }
    for name in ["dkimselector", "dkimedselector"] {
        for good in ["a", "azlin1", "v1-rsa", "A1", "a".repeat(63).as_str()] {
            assert_eq!(check(&mail_with(name, good)), Ok(Service::MailStalwart), "{name} {good}");
        }
        for bad in ["", "a.b", "a_b", "a b", "a;b", "a\"b", "a".repeat(64).as_str(), "ü"] {
            assert_eq!(check(&mail_with(name, bad)), Err(("value", Some(name.to_string()))), "{name} {bad:?}");
        }
    }
    assert_eq!(check(&mail_with("dkimrsakey", "A".repeat(1024).as_str())), Ok(Service::MailStalwart), "a 4096-bit key is 736 characters; 1024 is the cap");
    assert_eq!(check(&mail_with("dkimrsakey", "A".repeat(1025).as_str())), Err(("value", Some("dkimrsakey".to_string()))));
    assert_eq!(check(&mail_with("dkimedkey", "A".repeat(128).as_str())), Ok(Service::MailStalwart));
    assert_eq!(check(&mail_with("dkimedkey", "A".repeat(129).as_str())), Err(("value", Some("dkimedkey".to_string()))));
    for name in ["dkimrsakey", "dkimedkey"] {
        for bad in ["", "AB CD", "AB;CD", "AB\"CD", "AB,CD", "AB-CD", "AB_CD"] {
            assert_eq!(check(&mail_with(name, bad)), Err(("value", Some(name.to_string()))), "{name} {bad:?}");
        }
    }
}

#[test]
fn the_group_and_the_state_are_short_and_plain() {
    for good in ["server", "server,mail", "mail,dkim,dmarc,reports"] {
        assert_eq!(check(&mail_with("groupId", good)), Ok(Service::MailStalwart), "{good}");
    }
    for bad in ["", "evil", "server,evil", "server,", ",server", "Server", "server mail"] {
        assert_eq!(check(&mail_with("groupId", bad)), Err(("value", Some("groupId".to_string()))), "{bad:?}");
    }
    // the pages templates have no group at all
    let pages = canonical(&[("domain", "example.org"), ("redirect_uri", REDIRECT_URI), ("ip", "203.0.113.7"), ("groupId", "server")]);
    assert_eq!(check(&pages), Err(("value", Some("groupId".to_string()))));
    for good in ["s-123", "a.b_c~d-e", "x".repeat(128).as_str()] {
        assert_eq!(check(&mail_with("state", good)), Ok(Service::MailStalwart), "{good}");
    }
    for bad in ["", "a b", "a/b", "a&b", "a=b", "<script>", "x".repeat(129).as_str(), "ü"] {
        assert_eq!(check(&mail_with("state", bad)), Err(("value", Some("state".to_string()))), "{bad:?}");
    }
}

#[test]
fn a_refusal_never_holds_a_value_of_the_query() {
    let query = mail_with("domain", "secret-customer.example.org").replace("ip=203.0.113.7", "ip=127.0.0.1");
    let refusal = Policy::new().check(&query).unwrap_err();
    let shown = format!("{refusal:?}");
    assert!(!shown.contains("secret-customer"), "{shown}");
    assert!(!shown.contains("127.0.0.1"), "{shown}");
}
