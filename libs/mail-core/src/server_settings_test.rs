//! The mail server a team drive names (mode B): the file is read and checked, and an Azlin account becomes
//! one that reads the drive and sends through the server.

use super::*;
use crate::account::{AuthKind, AzlinLink, Protocol, Security as AccountSecurity};

const FILE: &str = r#"{
  "format": 1,
  "kind": "server",
  "mode": "drive",
  "domain": "example.org",
  "mail_host": "mail.example.org",
  "mailboxes": [
    { "address": "anna@example.org", "login": "anna@example.org", "name": "Anna" },
    { "address": "Ben@Example.org" }
  ],
  "submission": { "host": "mail.example.org", "port": 465, "security": "tls" },
  "imap": { "host": "mail.example.org", "port": 993, "security": "tls" },
  "secret": "keyring",
  "something_new": 7
}
"#;

fn azlin_account(email: &str) -> Account {
    Account {
        id: crate::account::account_id(email).expect("an address"),
        email: email.to_string(),
        name: String::new(),
        username: email.to_string(),
        imap: Server { host: String::new(), port: 0 },
        smtp: Server { host: String::from("localhost"), port: 25 },
        security: AccountSecurity::Tls,
        auth: AuthKind::Password,
        protocol: Protocol::Imap,
        folder: None,
        azlin: Some(AzlinLink { at: crate::account::DriveAt::Bucket, token_url: String::new(), drive_id: String::from("d_1") }),
    }
}

fn plain_account(email: &str) -> Account {
    Account { azlin: None, ..azlin_account(email) }
}

#[test]
fn the_file_is_read_with_its_mailboxes_and_its_submission() {
    let file = ServerSettings::parse(FILE.as_bytes()).expect("a file");
    assert_eq!(file.mode, MailMode::Drive);
    assert_eq!(file.domain, "example.org");
    assert_eq!(file.submission, Endpoint { host: String::from("mail.example.org"), port: 465, security: Security::Tls });
    assert_eq!(file.imap.as_ref().map(|e| e.port), Some(993));
    assert_eq!(file.mailboxes.len(), 2);
    assert_eq!(file.mailboxes[0].name, "Anna");
    assert_eq!(file.mailboxes[1].login, "Ben@Example.org", "no login: the address");
    assert!(!file.cut);
    assert!(file.mailbox("BEN@example.ORG").is_some(), "an address is found in any case");
    assert!(file.mailbox("cleo@example.org").is_none());
}

#[test]
fn a_file_of_another_format_or_kind_or_with_a_secret_is_not_read() {
    let with = |from: &str, to: &str| FILE.replace(from, to);
    let refused = |text: String| ServerSettings::parse(text.as_bytes()).expect_err("refused");
    assert!(refused(with("\"format\": 1", "\"format\": 2")).contains("format is 2"));
    assert!(refused(with("\"kind\": \"server\"", "\"kind\": \"mailbox\"")).contains("no description"));
    assert!(refused(with("\"secret\": \"keyring\"", "\"secret\": \"hunter2\"")).contains("secret"));
    assert!(ServerSettings::parse(b"not json").is_err());
    assert!(ServerSettings::parse(b"{}").expect_err("no format").contains("format"));
}

#[test]
fn a_host_or_a_port_that_cannot_be_used_is_refused() {
    let refused = |from: &str, to: &str| ServerSettings::parse(FILE.replace(from, to).as_bytes()).expect_err("refused");
    assert!(refused("\"port\": 465", "\"port\": 0").contains("port"));
    assert!(refused("\"host\": \"mail.example.org\", \"port\": 465", "\"host\": \"mail example.org\", \"port\": 465")
        .contains("no host name"));
    assert!(refused("\"address\": \"anna@example.org\"", "\"address\": \"anna\"").contains("no address"));
}

#[test]
fn a_big_file_is_not_read_and_a_long_list_of_mailboxes_is_cut() {
    let big = format!("{FILE}{}", " ".repeat(MAX_BYTES));
    assert!(ServerSettings::parse(big.as_bytes()).expect_err("too big").contains("more than"));
    let boxes: Vec<String> = (0..MAX_MAILBOXES + 5)
        .map(|n| format!("{{ \"address\": \"user{n}@example.org\" }}"))
        .collect();
    let text = format!(
        "{{ \"format\": 1, \"kind\": \"server\", \"mode\": \"drive\", \"mailboxes\": [{}], \"submission\": {{ \"host\": \"mail.example.org\", \"port\": 587, \"security\": \"starttls\" }} }}",
        boxes.join(",")
    );
    let file = ServerSettings::parse(text.as_bytes()).expect("a file");
    assert_eq!(file.mailboxes.len(), MAX_MAILBOXES);
    assert!(file.cut, "the file says it was cut");
    assert_eq!(file.submission.security, Security::Starttls);
}

#[test]
fn an_azlin_account_of_a_listed_mailbox_sends_through_the_servers_submission() {
    let file = ServerSettings::parse(FILE.as_bytes()).expect("a file");
    let account = azlin_account("anna@example.org");
    let Adopted::Changed(changed) = adopt(&account, &SendSettings::default(), &file) else {
        panic!("a change");
    };
    let (account, send) = *changed;
    assert_eq!(account.smtp, Server { host: String::from("mail.example.org"), port: 465 });
    assert_eq!(send.route, SendRoute::Submission);
    assert_eq!(send.tls, TlsPolicy::Implicit);
    assert!(send.azlin_submission);
    assert!(account.is_azlin(), "the mail is still read from the drive");
    // The second time there is nothing to do.
    assert_eq!(adopt(&account, &send, &file), Adopted::Unchanged);
}

#[test]
fn starttls_on_port_587_keeps_the_required_policy() {
    let text = FILE.replace("\"port\": 465, \"security\": \"tls\"", "\"port\": 587, \"security\": \"starttls\"");
    let file = ServerSettings::parse(text.as_bytes()).expect("a file");
    let Adopted::Changed(changed) = adopt(&azlin_account("anna@example.org"), &SendSettings::default(), &file) else {
        panic!("a change");
    };
    assert_eq!(changed.1.tls, TlsPolicy::Required);
    assert_eq!(changed.0.smtp.port, 587);
}

#[test]
fn an_account_the_file_does_not_concern_is_left_alone() {
    let file = ServerSettings::parse(FILE.as_bytes()).expect("a file");
    let send = SendSettings::default();
    assert_eq!(adopt(&plain_account("anna@example.org"), &send, &file), Adopted::Unchanged, "no Azlin account");
    assert_eq!(adopt(&azlin_account("cleo@example.org"), &send, &file), Adopted::Unchanged, "not listed");
    let server = ServerSettings::parse(FILE.replace("\"mode\": \"drive\"", "\"mode\": \"server\"").as_bytes()).expect("a file");
    assert_eq!(server.mode, MailMode::Server);
    assert_eq!(adopt(&azlin_account("anna@example.org"), &send, &server), Adopted::Unchanged, "mode server");
}

/// A relay with its key, a server of one's own: the drive's file does not take them away.
#[test]
fn a_way_to_send_the_person_chose_stays() {
    let file = ServerSettings::parse(FILE.as_bytes()).expect("a file");
    let account = azlin_account("anna@example.org");
    let own = SendRoute::Smtp { host: String::from("smtp.example.net"), port: 587 };
    for (route, azlin_submission) in [(own.clone(), false), (own, true), (SendRoute::Submission, false)] {
        let send = SendSettings { route, azlin_submission, ..SendSettings::default() };
        assert_eq!(adopt(&account, &send, &file), Adopted::Unchanged, "{:?}", send.route);
    }
}

/// The mailbox password goes to no server outside the account's own domain because a file says so.
#[test]
fn a_server_outside_the_accounts_domain_is_refused() {
    let account = azlin_account("anna@example.org");
    let with = |host: &str| {
        let mut file = ServerSettings::parse(FILE.as_bytes()).expect("a file");
        file.submission.host = host.to_string();
        adopt(&account, &SendSettings::default(), &file)
    };
    for host in ["mail.example.net", "badexample.org", "example.org.evil.net", "org"] {
        assert_eq!(with(host), Adopted::ServerElsewhere(host.to_string()));
    }
    for host in ["example.org", "Mail.Example.org", "a.b.example.org"] {
        assert!(matches!(with(host), Adopted::Changed(_)), "{host}");
    }
}

#[test]
fn a_login_that_is_not_the_address_is_said_and_changes_nothing() {
    let text = FILE.replace("\"login\": \"anna@example.org\"", "\"login\": \"anna\"");
    let file = ServerSettings::parse(text.as_bytes()).expect("a file");
    assert_eq!(
        adopt(&azlin_account("anna@example.org"), &SendSettings::default(), &file),
        Adopted::LoginDiffers(String::from("anna"))
    );
}

#[test]
fn the_switch_is_saved_only_when_it_is_on() {
    let off = serde_json::to_string(&SendSettings::default()).expect("json");
    assert!(!off.contains("azlin_submission"), "{off}");
    let on = SendSettings { azlin_submission: true, ..SendSettings::default() };
    let text = serde_json::to_string(&on).expect("json");
    assert!(text.contains("\"azlin_submission\":true"), "{text}");
    let back: SendSettings = serde_json::from_str(&text).expect("settings");
    assert!(back.azlin_submission);
}

/// The bytes the Workspace app's `mail_settings_file` writes for `example.org` with one mailbox (JSON without spaces, the
/// struct's field order, `imap` always there, `login` and `name` left out when they say nothing). A field that drifts in
/// the writer fails its own test there (`the_file_is_where_azmail_looks_and_has_exactly_these_bytes`).
const WORKSPACE_BYTES: &str = concat!(
    r#"{"format":1,"kind":"server","mode":"drive","domain":"example.org","mail_host":"mail.example.org","#,
    r#""mailboxes":[{"address":"anna@example.org"}],"#,
    r#""submission":{"host":"mail.example.org","port":465,"security":"tls"},"#,
    r#""imap":{"host":"mail.example.org","port":993,"security":"tls"},"secret":"keyring"}"#,
    "\n"
);

#[test]
fn the_bytes_the_workspace_writes_are_read() {
    let file = ServerSettings::parse(WORKSPACE_BYTES.as_bytes()).expect("the Workspace's file");
    assert_eq!(file.mode, MailMode::Drive);
    assert_eq!(file.domain, "example.org");
    assert_eq!(file.mail_host, "mail.example.org");
    assert_eq!(file.submission, Endpoint { host: String::from("mail.example.org"), port: 465, security: Security::Tls });
    assert_eq!(
        file.imap,
        Some(Endpoint { host: String::from("mail.example.org"), port: 993, security: Security::Tls })
    );
    assert_eq!(file.mailboxes.len(), 1);
    assert_eq!(file.mailboxes[0].address, "anna@example.org");
    assert_eq!(file.mailboxes[0].login, "anna@example.org");
    assert_eq!(file.mailboxes[0].name, "");
    assert!(!file.cut);
}

/// The writer's own defaults (submission 465 and IMAP 993, both TLS) and mailboxes with and without a name: what it writes is
/// read here as written.
#[test]
fn what_the_workspace_writer_makes_is_read_as_written() {
    use azworkspace_core::{
        limits::Limits,
        mail_settings::{mail_settings_file, MailMode as WriterMode, MailServerSettings},
    };
    let limits = Limits::default();
    let mailboxes = vec![
        MailServerSettings::login("anna@example.org", Some("Anna")),
        MailServerSettings::login("ben@example.org", None),
    ];
    let settings =
        MailServerSettings::for_domain("Example.ORG", WriterMode::Drive, mailboxes, &limits).expect("settings");
    let written = mail_settings_file(&settings, &limits).expect("the file");
    assert_eq!(written.path, SETTINGS_FILE);
    let read = ServerSettings::parse(&written.bytes).expect("read");
    assert_eq!(read.mode, MailMode::Drive);
    assert_eq!(read.domain, settings.domain);
    assert_eq!(read.mail_host, settings.mail_host);
    assert_eq!(read.submission.host, settings.submission.host);
    assert_eq!(read.submission.port, settings.submission.port);
    assert_eq!(read.submission.security, Security::Tls);
    let imap = read.imap.as_ref().expect("imap");
    assert_eq!((imap.host.as_str(), imap.port, imap.security), ("mail.example.org", 993, Security::Tls));
    assert_eq!(read.mailboxes.len(), 2);
    assert_eq!(read.mailbox("anna@example.org").map(|m| m.name.as_str()), Some("Anna"));
    assert_eq!(read.mailbox("ben@example.org").map(|m| m.login.as_str()), Some("ben@example.org"));
    // The mode the writer names "server" is the one that is no business of an Azlin account.
    let server = MailServerSettings::for_domain("example.org", WriterMode::Server, Vec::new(), &limits).expect("settings");
    let bytes = mail_settings_file(&server, &limits).expect("the file").bytes;
    assert_eq!(ServerSettings::parse(&bytes).expect("read").mode, MailMode::Server);
}

/// The bucket holds `.azlin/` itself: a drive layer's folder refuses that name, a bucket does not.
#[cfg(feature = "encryption")]
#[test]
fn the_file_is_read_from_the_bucket_and_a_bucket_with_none_names_no_server() {
    use azul_storage::{meta::MemoryBucket, Drive};
    let bucket = MemoryBucket::new();
    assert_eq!(read(&bucket), Ok(None));
    bucket.put(SETTINGS_FILE, FILE.as_bytes()).expect("put");
    let file = read(&bucket).expect("readable").expect("a file");
    assert_eq!(file.submission.port, 465);
    assert_eq!(file.mailboxes.len(), 2);
    bucket.put(SETTINGS_FILE, FILE.replace("\"format\": 1", "\"format\": 9").as_bytes()).expect("put");
    let why = read(&bucket).expect_err("refused");
    assert!(why.contains("format is 9"), "{why}");
}

#[cfg(feature = "encryption")]
#[test]
fn a_file_over_the_limit_is_refused_before_it_is_taken() {
    use azul_storage::{meta::MemoryBucket, Drive};
    let bucket = MemoryBucket::new();
    bucket.put(SETTINGS_FILE, &vec![b' '; MAX_BYTES + 1]).expect("put");
    assert!(read(&bucket).is_err());
}
