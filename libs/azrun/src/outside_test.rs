use super::*;

fn ways() -> Outside {
    Outside { mail: DoorLink { socket: PathBuf::from("/var/lib/azproxy/relay/00.sock"), user: "v3".to_string(), password: "pw3".to_string(), port: None }, hosts: None }
}

fn ways_with_hosts() -> Outside {
    let door = DoorLink { socket: PathBuf::from("/var/lib/azproxy/relay/01.sock"), user: "v3".to_string(), password: "pw4".to_string(), port: None };
    Outside { hosts: Some(Hosts { door, names: vec!["api.stripe.com".to_string(), "api.example.net".to_string()] }), ..ways() }
}

fn open() -> Outside {
    opened(ways())
}

fn opened(mut open: Outside) -> Outside {
    for (at, door) in open.doors().into_iter().enumerate() {
        door.port = Some(20_000 + u16::try_from(at).unwrap());
    }
    open
}

#[test]
fn the_ways_come_back_from_the_announcement() {
    let back = Outside::from_json(&ways().to_json()).unwrap();
    assert_eq!(back, ways());
    assert_eq!(open().id(), ways().id(), "the port is the runner's own");
    let mut other = ways();
    other.mail.password.push('x');
    assert_ne!(other.id(), ways().id());
    assert_eq!(Outside::from_json(&ways_with_hosts().to_json()).unwrap(), ways_with_hosts());
    assert_ne!(ways_with_hosts().id(), ways().id());
    assert!(!format!("{:?}", ways_with_hosts()).contains("pw"));
    for names in [json!([]), json!(["*"]), json!(["api.example.net/x"]), json!([1]), json!("api.example.net"), Value::Null] {
        let mut wrong = ways_with_hosts().to_json();
        wrong["hosts"]["names"] = names;
        assert!(Outside::from_json(&wrong).is_err(), "{wrong}");
    }
    for wrong in [json!({}), json!({ "mail": {} }), json!({ "mail": { "socket": "a.sock", "user": "v3", "password": "p" } }), json!({ "mail": { "socket": "/a/../b", "user": "v3", "password": "p" } }), json!({ "mail": { "socket": "/a", "user": "v 3", "password": "p" } }), json!({ "mail": { "socket": "/a", "user": "v3", "password": "p\"\n" } })] {
        assert!(Outside::from_json(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn an_app_finds_its_mail_under_the_names_that_software_knows() {
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    let mut plain = vec![pair("MAIL_MAILER", "log"), pair("MAIL_HOST", "smtp.mailgun.org"), pair("MAIL_ENCRYPTION", "tls"), pair("SMTP_HOST", "smtp.example.org"), pair("TZ", "UTC")];
    let mut hidden = vec![pair("MAIL_PASSWORD", "of the owner"), pair("MAILER_DSN", "smtp://a:b@smtp.example.org"), pair("MAILER_URL", "smtp://smtp.example.org"), pair("SMTP_PASSWORD", "x"), pair("APP_SECRET", "y")];
    assert!(names(&mut plain.clone(), &mut hidden.clone(), &ways()).is_err(), "no port is open");
    names(&mut plain, &mut hidden, &open()).unwrap();
    plain.sort();
    hidden.sort();
    assert_eq!(plain, [pair("MAIL_ENCRYPTION", ""), pair("MAIL_HOST", "127.0.0.1"), pair("MAIL_MAILER", "log"), pair("SMTP_HOST", "127.0.0.1"), pair("SMTP_PORT", "20000"), pair("SMTP_USER", "v3"), pair("TZ", "UTC")]);
    assert_eq!(hidden, [pair("APP_SECRET", "y"), pair("MAILER_DSN", "smtp://v3:pw3@127.0.0.1:20000"), pair("MAILER_URL", "smtp://v3:pw3@127.0.0.1:20000"), pair("MAIL_PASSWORD", "pw3"), pair("SMTP_PASSWORD", "pw3")]);
    let (mut plain, mut hidden) = (vec![pair("MAIL_USERNAME", ""), pair("MAILER_DSN", "null://null")], Vec::new());
    names(&mut plain, &mut hidden, &open()).unwrap();
    assert!(plain.contains(&pair("MAILER_DSN", "null://null")), "it sends no mails: {plain:?}");
    assert!(plain.contains(&pair("MAIL_USERNAME", "v3")) && hidden.contains(&pair("MAIL_PASSWORD", "pw3")), "a version cannot name the password, so the user asks for it: {plain:?}");
    let (mut plain, mut hidden) = (Vec::new(), Vec::new());
    names(&mut plain, &mut hidden, &open()).unwrap();
    assert_eq!((plain.len(), hidden.len()), (3, 1), "a name that the version does not have is not added: {plain:?}");
}

#[test]
fn an_app_finds_the_way_to_its_hosts_in_the_names_that_software_knows() {
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    let (mut plain, mut hidden) = (vec![pair("NO_PROXY", "*"), pair("HTTPS_PROXY", "http://elsewhere:3128")], Vec::new());
    assert!(names(&mut plain.clone(), &mut hidden.clone(), &ways_with_hosts()).is_err(), "no port is open");
    let open = opened(ways_with_hosts());
    names(&mut plain, &mut hidden, &open).unwrap();
    plain.retain(|(name, _)| !name.starts_with("SMTP_"));
    hidden.retain(|(name, _)| !name.starts_with("SMTP_"));
    assert_eq!(plain, [pair("NO_PROXY", "127.0.0.1,localhost"), pair("no_proxy", "127.0.0.1,localhost"), pair("AZL_HOSTS", "api.stripe.com,api.example.net")]);
    assert_eq!(hidden, ["HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"].map(|name| pair(name, "http://v3:pw4@127.0.0.1:20001")));
    assert_eq!((open.mail.port, open.hosts.as_ref().and_then(|hosts| hosts.door.port)), (Some(20_000), Some(20_001)));
    // A program that prints what it sends prints them in base64: `pw3`, `\0v3\0pw3`, `v3:pw4`.
    assert_eq!(open.passwords(), ["pw3", "cHcz", "AHYzAHB3Mw==", "pw4", "djM6cHc0"]);
    assert_eq!(open.files().iter().map(|(name, _)| *name).collect::<Vec<_>>(), [SMTP_PASSWORD_ENV, AUTHORITIES_FILE]);
    assert!(open.files()[1].1.contains("-----BEGIN CERTIFICATE-----"));
    assert_eq!(ways().files().len(), 1, "an app without hosts gets no list of authorities");
}
