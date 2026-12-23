use super::*;

fn ways() -> Outside {
    Outside { mail: DoorLink { socket: PathBuf::from("/var/lib/azproxy/relay/00.sock"), user: "v3".to_string(), password: "pw3".to_string(), port: None } }
}

fn open() -> Outside {
    let mut open = ways();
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
    assert!(!format!("{:?}", ways()).contains("pw3"));
    for wrong in [json!({}), json!({ "mail": {} }), json!({ "mail": { "socket": "a.sock", "user": "v3", "password": "p" } }), json!({ "mail": { "socket": "/a/../b", "user": "v3", "password": "p" } }), json!({ "mail": { "socket": "/a", "user": "v 3", "password": "p" } }), json!({ "mail": { "socket": "/a", "user": "v3", "password": "p\"\n" } })] {
        assert!(Outside::from_json(&wrong).is_err(), "{wrong}");
    }
}

#[test]
fn an_app_finds_its_mail_under_the_names_that_software_knows() {
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    let mut plain = vec![pair("MAIL_HOST", "smtp.mailgun.org"), pair("MAIL_ENCRYPTION", "tls"), pair("SMTP_HOST", "smtp.example.org"), pair("TZ", "UTC")];
    let mut hidden = vec![pair("MAIL_PASSWORD", "of the owner"), pair("MAILER_DSN", "smtp://a:b@smtp.example.org"), pair("SMTP_PASSWORD", "x"), pair("APP_SECRET", "y")];
    assert!(names(&mut plain.clone(), &mut hidden.clone(), &ways()).is_err(), "no port is open");
    names(&mut plain, &mut hidden, &open()).unwrap();
    plain.sort();
    hidden.sort();
    assert_eq!(plain, [pair("MAIL_ENCRYPTION", ""), pair("MAIL_HOST", "127.0.0.1"), pair("SMTP_HOST", "127.0.0.1"), pair("SMTP_PORT", "20000"), pair("SMTP_USER", "v3"), pair("TZ", "UTC")]);
    assert_eq!(hidden, [pair("APP_SECRET", "y"), pair("MAILER_DSN", "smtp://v3:pw3@127.0.0.1:20000"), pair("MAIL_PASSWORD", "pw3"), pair("SMTP_PASSWORD", "pw3")]);
    let (mut plain, mut hidden) = (Vec::new(), Vec::new());
    names(&mut plain, &mut hidden, &open()).unwrap();
    assert_eq!((plain.len(), hidden.len()), (3, 1), "a name that the version does not have is not added: {plain:?}");
}
