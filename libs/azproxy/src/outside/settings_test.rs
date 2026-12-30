use std::os::unix::fs::PermissionsExt;

use azul_storage::testing::TempDir;

use super::*;

const HOST: &str = "blog.example.org";

fn given(user: Value, password: Value) -> Value {
    json!({ "server": { "host": "Mail.Example.org", "port": 587, "user": user, "password": password, "from": "blog@example.org" }, "per_hour": 30 })
}

#[test]
fn the_settings_are_one_private_file_and_come_back_as_they_were() {
    let dir = TempDir::new("mail-settings");
    assert_eq!(stand(&Store::new(dir.path()), HOST), Stand::NotSetUp);
    let settings = MailSettings::from_json(&given(json!("blog"), json!("s3cret \"pass\"")), None).unwrap();
    assert_eq!((settings.server.host.as_str(), settings.server.port, settings.per_hour), ("mail.example.org", 587, 30));
    keep(&Store::new(dir.path()), HOST, &settings).unwrap();
    assert_eq!(stand(&Store::new(dir.path()), HOST), Stand::Set(Box::new(settings.clone())));
    let file = dir.path().join("secrets").join(HOST).join(FILE);
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!settings.to_json(false).to_string().contains("s3cret"), "a screen never gets the password");
    assert_eq!(settings.to_json(false)["server"]["password"], true);
    forget(&Store::new(dir.path()), HOST).unwrap();
    forget(&Store::new(dir.path()), HOST).unwrap();
    assert_eq!(stand(&Store::new(dir.path()), HOST), Stand::NotSetUp);
    assert!(forget(&Store::new(dir.path()), "../other").is_err());
}

#[test]
fn a_damaged_file_is_not_a_site_without_mail() {
    let dir = TempDir::new("mail-settings");
    let folder = dir.path().join("secrets").join(HOST);
    for text in ["", "{", "{}", r#"{"server":{"host":"m.example.org","from":"no address"}}"#] {
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(FILE), text).unwrap();
        fs::set_permissions(folder.join(FILE), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(matches!(stand(&Store::new(dir.path()), HOST), Stand::Unreadable { .. }), "{text:?}");
    }
    // A file that others can read may have been read by them, so it is not used.
    let settings = MailSettings::from_json(&given(Value::Null, Value::Null), None).unwrap();
    keep(&Store::new(dir.path()), HOST, &settings).unwrap();
    fs::set_permissions(folder.join(FILE), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(stand(&Store::new(dir.path()), HOST), Stand::Unreadable { .. }));
}

#[test]
fn a_password_that_is_kept_goes_to_no_other_server_and_no_other_user() {
    let before = MailSettings::from_json(&given(json!("blog"), json!("pw")), None).unwrap();
    let same = MailSettings::from_json(&given(json!("blog"), json!(true)), Some(&before)).unwrap();
    assert_eq!(same.server.password.as_ref().map(|text| text.as_str()), Some("pw"));
    let mut elsewhere = given(json!("blog"), json!(true));
    elsewhere["server"]["host"] = json!("mail.example.com");
    assert!(MailSettings::from_json(&elsewhere, Some(&before)).is_err());
    assert!(MailSettings::from_json(&given(json!("shop"), json!(true)), Some(&before)).is_err());
    assert!(MailSettings::from_json(&given(json!("blog"), json!(true)), None).is_err());
}

#[test]
fn settings_that_cannot_be_right_are_refused() {
    assert!(MailSettings::from_json(&json!({}), None).is_err());
    assert!(MailSettings::from_json(&given(json!("blog"), Value::Null), None).is_err(), "a user without a password");
    for per_hour in [json!(0), json!(-1), json!("many"), json!(MOST_PER_HOUR + 1)] {
        let mut value = given(Value::Null, Value::Null);
        value["per_hour"] = per_hour;
        assert!(MailSettings::from_json(&value, None).is_err(), "{value}");
    }
    for host in ["", "mail example", "mail.example.org\r\nQUIT", "a/b"] {
        let mut value = given(Value::Null, Value::Null);
        value["server"]["host"] = json!(host);
        assert!(MailSettings::from_json(&value, None).is_err(), "{host:?}");
    }
    let mut value = given(Value::Null, Value::Null);
    value["per_hour"] = Value::Null;
    assert_eq!(MailSettings::from_json(&value, None).unwrap().per_hour, PER_HOUR);
}

#[test]
fn the_mails_of_a_preview_go_out_only_when_the_owner_says_so() {
    let mut value = given(Value::Null, Value::Null);
    assert_eq!(MailSettings::from_json(&value, None).unwrap().previews, Previews::Hold);
    for previews in Previews::ALL {
        value["previews"] = json!(previews.word());
        let settings = MailSettings::from_json(&value, None).unwrap();
        assert_eq!(settings.previews, previews);
        assert_eq!(MailSettings::from_json(&settings.to_json(true), None).unwrap(), settings);
    }
    for word in [json!("sent"), json!(true), json!("")] {
        value["previews"] = word;
        assert!(MailSettings::from_json(&value, None).is_err(), "{value}");
    }
}
