//! The settings file of the mail server for AzMail: the exact bytes, the cap, that no secret is in
//! the file, and that what the writer wrote the reader reads back.

use crate::{
    limits::Limits,
    mail_settings::{mail_settings_file, MailEndpoint, MailMode, MailServerSettings, MailboxLogin, Security, MAIL_SERVER_SETTINGS_FILE, MAIL_SETTINGS_DIR, MAIL_SETTINGS_MAX_BYTES},
};

fn settings() -> MailServerSettings {
    let mailboxes = vec![MailServerSettings::login("anna@example.org", Some("Anna")), MailServerSettings::login("ben@example.org", None)];
    MailServerSettings::for_domain("Example.ORG", MailMode::Drive, mailboxes, &Limits::default()).unwrap()
}

#[test]
fn the_file_is_where_azmail_looks_and_has_exactly_these_bytes() {
    let file = mail_settings_file(&settings(), &Limits::default()).unwrap();
    assert_eq!(file.path, ".azlin/mail/settings/server.json");
    assert_eq!(file.path, MAIL_SERVER_SETTINGS_FILE);
    assert!(file.path.starts_with(MAIL_SETTINGS_DIR));
    let text = String::from_utf8(file.bytes).unwrap();
    let expected = concat!(
        r#"{"format":1,"kind":"server","mode":"drive","domain":"example.org","mail_host":"mail.example.org","#,
        r#""mailboxes":[{"address":"anna@example.org","name":"Anna"},{"address":"ben@example.org"}],"#,
        r#""submission":{"host":"mail.example.org","port":465,"security":"tls"},"#,
        r#""imap":{"host":"mail.example.org","port":993,"security":"tls"},"secret":"keyring"}"#,
        "\n"
    );
    assert_eq!(text, expected);
}

#[test]
fn what_the_writer_wrote_the_reader_reads_back_and_ignores_fields_it_does_not_know() {
    let limits = Limits::default();
    let original = settings();
    let file = mail_settings_file(&original, &limits).unwrap();
    assert_eq!(MailServerSettings::parse(&file.bytes, &limits).unwrap(), original);
    let mut value: serde_json::Value = serde_json::from_slice(&file.bytes).unwrap();
    value["somebody_elses"] = serde_json::json!({ "a": 1 });
    assert_eq!(MailServerSettings::parse(value.to_string().as_bytes(), &limits).unwrap(), original);
}

#[test]
fn the_file_holds_no_secret_and_says_where_the_secret_comes_from() {
    let text = String::from_utf8(mail_settings_file(&settings(), &Limits::default()).unwrap().bytes).unwrap();
    assert!(text.contains("\"secret\":\"keyring\""));
    for word in ["password", "token", "private", "key\":"] {
        assert!(!text.to_ascii_lowercase().contains(word), "{word}");
    }
}

#[test]
fn starttls_on_587_and_the_server_mode_are_written_by_their_names() {
    let limits = Limits::default();
    let mut settings = settings();
    settings.mode = MailMode::Server;
    settings.submission = MailEndpoint { host: "mail.example.org".to_string(), port: 587, security: Security::Starttls };
    let text = String::from_utf8(mail_settings_file(&settings, &limits).unwrap().bytes).unwrap();
    assert!(text.contains("\"mode\":\"server\"") && text.contains("\"port\":587") && text.contains("\"security\":\"starttls\""), "{text}");
    assert_eq!(MailServerSettings::parse(text.as_bytes(), &limits).unwrap(), settings);
}

fn refused(change: impl FnOnce(&mut MailServerSettings)) -> String {
    let mut settings = settings();
    change(&mut settings);
    let limits = Limits::default();
    let words = mail_settings_file(&settings, &limits).unwrap_err();
    assert_eq!(words.key, "azworkspace-mail-settings-bad");
    words.get("field").unwrap_or_default().to_string()
}

#[test]
fn a_file_with_a_wrong_field_is_refused_by_that_field() {
    assert_eq!(refused(|s| s.format = 2), "format");
    assert_eq!(refused(|s| s.kind = "google".to_string()), "kind");
    assert_eq!(refused(|s| s.domain = "Example.org".to_string()), "domain");
    assert_eq!(refused(|s| s.mail_host = "mail example.org".to_string()), "mail_host");
    assert_eq!(refused(|s| s.submission.host = "-".repeat(70)), "submission.host");
    assert_eq!(refused(|s| s.imap.host = String::new()), "imap.host");
    assert_eq!(refused(|s| s.submission.port = 0), "submission.port");
    assert_eq!(refused(|s| s.imap.port = 0), "imap.port");
    // a mailbox of another domain, a login with a space, a name with a control character
    assert_eq!(refused(|s| s.mailboxes[0].address = "anna@example.net".to_string()), "mailboxes.address");
    assert_eq!(refused(|s| s.mailboxes[0].address = "Anna@example.org".to_string()), "mailboxes.address");
    assert_eq!(refused(|s| s.mailboxes[0].login = "anna smith".to_string()), "mailboxes.login");
    assert_eq!(refused(|s| s.mailboxes[0].name = Some("An\nna".to_string())), "mailboxes.name");
    assert_eq!(refused(|s| s.mailboxes[0].name = Some(String::new())), "mailboxes.name");
}

#[test]
fn more_mailboxes_than_the_cap_are_refused_and_the_cap_is_said() {
    let limits = Limits { users: 2, ..Limits::default() };
    let mailboxes: Vec<MailboxLogin> = (0..3).map(|n| MailServerSettings::login(&format!("user{n}@example.org"), None)).collect();
    let words = MailServerSettings::for_domain("example.org", MailMode::Drive, mailboxes, &limits).unwrap_err();
    assert_eq!(words.get("field"), Some("mailboxes"));
}

#[test]
fn bytes_that_are_not_the_file_or_are_too_big_are_refused() {
    let limits = Limits::default();
    assert_eq!(MailServerSettings::parse(b"not json", &limits).unwrap_err().get("field"), Some("json"));
    assert_eq!(MailServerSettings::parse(b"{}", &limits).unwrap_err().get("field"), Some("json"));
    assert_eq!(MailServerSettings::parse(&vec![b' '; MAIL_SETTINGS_MAX_BYTES + 1], &limits).unwrap_err().get("field"), Some("size"));
    // a file of another format is refused by the reader too
    let mut value: serde_json::Value = serde_json::from_slice(&mail_settings_file(&settings(), &limits).unwrap().bytes).unwrap();
    value["format"] = serde_json::json!(9);
    assert_eq!(MailServerSettings::parse(value.to_string().as_bytes(), &limits).unwrap_err().get("field"), Some("format"));
}

#[test]
fn a_domain_that_is_no_domain_is_refused() {
    let words = MailServerSettings::for_domain("not a domain", MailMode::Drive, Vec::new(), &Limits::default()).unwrap_err();
    assert_eq!(words.key, "azworkspace-dns-name-invalid");
}

/// A thousand people fit into what AzMail reads.
#[test]
fn a_big_team_fits_into_the_file() {
    let limits = Limits { users: 1000, ..Limits::default() };
    let mailboxes = (0..1000).map(|n| MailServerSettings::login(&format!("first.lastname{n:04}@example.org"), None)).collect();
    let settings = MailServerSettings::for_domain("example.org", MailMode::Drive, mailboxes, &limits).unwrap();
    let file = mail_settings_file(&settings, &limits).unwrap();
    assert!(file.bytes.len() < MAIL_SETTINGS_MAX_BYTES, "{}", file.bytes.len());
}
