use super::*;

fn name(text: &str) -> DnsName {
    DnsName::try_from(text.to_string()).unwrap()
}

fn settings(domains: &[(&str, &str)], keys: Value, certificates: Value) -> Settings {
    Settings {
        domains: domains.iter().map(|(id, name)| Named { id: (*id).to_string(), name: (*name).to_string() }).collect(),
        names: Some(Names { host: Some("mail.example.org".to_string()) }),
        listeners: LISTENERS.iter().map(|door| Named { id: door.name.to_string(), name: door.name.to_string() }).collect(),
        postmasters: vec![Holder { domain: "d1".to_string(), name: "postmaster".to_string() }],
        doors: doors(),
        pages: vec![Pages { id: "w".to_string(), enable: false }],
        keys: serde_json::from_value(keys).unwrap(),
        certificates: serde_json::from_value(certificates).unwrap(),
    }
}

fn key(kind: &str, domain: &str, stage: &str, key: &str) -> Value {
    json!({ "@type": kind, "selector": stage, "publicKey": key, "stage": stage, "domainId": domain })
}

#[test]
fn the_keys_of_a_domain_are_the_ones_in_use() {
    let keys = json!([
        key("Dkim1RsaSha256", "d1", "active", "QUJD"),
        key("Dkim1Ed25519Sha256", "d1", "pending", "REVG"),
        key("Dkim1RsaSha256", "d1", "retired", "R0hJ"),
        key("Dkim2MlDsa44", "d1", "active", "SktM"),
        key("Dkim1RsaSha256", "d2", "active", "TU5P"),
        // a server that others got into could answer anything. This would be another record in the DNS
        key("Dkim1RsaSha256", "d2", "active", "TU5P\"; v=spf1 +all"),
    ]);
    let found = settings(&[("d1", "example.org"), ("d2", "two.example")], keys, json!([])).domains();
    let keys: Vec<Vec<(KeyKind, &str)>> = found.iter().map(|domain| domain.keys.iter().map(|key| (key.kind, key.key.as_str())).collect()).collect();
    assert_eq!(keys, [vec![(KeyKind::Rsa, "QUJD"), (KeyKind::Ed25519, "REVG")], vec![(KeyKind::Rsa, "TU5P")]]);
}

#[test]
fn a_certificate_counts_for_its_own_names() {
    let one = |name: &str, ends: &str| json!({ "subjectAlternativeNames": { name: true }, "notValidAfter": ends });
    let shows = |certificates| settings(&[], json!([]), certificates).certificate(&name("mail.example.org"));
    assert_eq!(shows(json!([])), Certificate::Own);
    assert_eq!(shows(json!([one("mail.two.example", "2027-03-01T00:00:00Z"), one("*.mail.example.org", "2027-03-01T00:00:00Z")])), Certificate::Own);
    let certificates = json!([one("mail.example.org", "2027-01-01T00:00:00Z"), one("*.example.org", "2027-03-01T00:00:00Z")]);
    assert_eq!(shows(certificates), Certificate::Authority { ends: "2027-03-01T00:00:00Z".into() });
}

#[test]
fn a_whole_mail_server_differs_in_nothing() {
    let keys = json!([key("Dkim1RsaSha256", "d1", "active", "QUJD")]);
    let mut settings = settings(&[("d1", "Example.org")], keys, json!([]));
    let (domain, host) = (name("example.org"), name("mail.example.org"));
    assert_eq!(settings.differs(&domain, &host), vec![]);
    settings.listeners.retain(|listener| listener.name != "imaps");
    settings.doors = json!({ "match": {}, "else": "200" });
    settings.names = None;
    let missing = [Part::Names, Part::Listener(Listener::Imaps), Part::Doors].map(|part| Difference { part, is: Is::Missing });
    assert_eq!(settings.differs(&domain, &host), missing);
    // a rule that the owner made is no difference
    settings.doors = json!({ "match": { "0": { "if": "remote_ip == '192.0.2.1'", "then": "200" } }, "else": "404" });
    assert_eq!(settings.differs(&domain, &host).len(), 2);
    settings.pages.push(Pages { id: "v".to_string(), enable: true });
    assert_eq!(settings.differs(&domain, &host)[0], Difference { part: Part::Pages, is: Is::Different });
}

/// Reports about the domain go to its postmaster. The one of another domain does not get them.
#[test]
fn a_domain_without_a_postmaster_is_not_whole() {
    let keys = json!([key("Dkim1RsaSha256", "d1", "active", "QUJD")]);
    let mut settings = settings(&[("d1", "example.org"), ("d2", "example.net")], keys, json!([]));
    let (domain, host) = (name("example.org"), name("mail.example.org"));
    let missing = [Difference { part: Part::Postmaster, is: Is::Missing }];
    settings.postmasters = vec![Holder { domain: "d2".to_string(), name: "postmaster".to_string() }];
    assert_eq!(settings.differs(&domain, &host), missing);
    settings.postmasters.push(Holder { domain: "d1".to_string(), name: "Postmaster".to_string() });
    assert_eq!(settings.differs(&domain, &host), vec![]);
}

/// The objects of `kind` in a file that the mail server's own tool applies, one change in a line.
fn objects(file: &str, kind: &str) -> Vec<Value> {
    let lines = file.lines().map(|line| serde_json::from_str::<Value>(line).unwrap());
    let values = lines.filter(|line| line["object"] == kind).map(|mut line| line["value"].take());
    match kind {
        // there is one of each, and it has no name
        "Http" | "SystemSettings" => values.collect(),
        _ => values.flat_map(|named| named.as_object().unwrap().values().cloned().collect::<Vec<_>>()).collect(),
    }
}

#[test]
fn the_server_that_is_asked_as_a_stranger_has_the_settings_of_ours() {
    let plan = include_str!("../../../../testdata/mail-server-plan.ndjson");
    assert_eq!(objects(plan, "NetworkListener"), LISTENERS.iter().map(Door::as_json).collect::<Vec<_>>());
    assert_eq!(objects(plan, "Domain"), [new_domain("example.org")]);
    assert_eq!(objects(plan, "Account"), [json!({ "@type": "Group", "name": POSTMASTER, "domainId": "#dom" })]);
    assert_eq!(objects(include_str!("../../../../testdata/mail-server-doors.ndjson"), "Http"), [json!({ "allowedEndpoints": doors() })]);
}
