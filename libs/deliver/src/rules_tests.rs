//! The rule file: defaults, caps, and every refusal.

use crate::rules::{
    mailbox_id, Backlog, MailboxRule, Rules, DEFAULT_DELAY_SECONDS, MAX_DELAY_SECONDS,
    MAX_FILE_BYTES, MAX_MAILBOXES, MAX_MESSAGE_BYTES, MAX_POLL_SECONDS, MIN_POLL_SECONDS,
};

fn mailbox(address: &str) -> MailboxRule {
    MailboxRule {
        address: address.to_string(),
        login: address.to_string(),
        password_file: format!("/etc/azlin/mailboxes/{address}.secret"),
        delete_after_sync: true,
        delay_seconds: DEFAULT_DELAY_SECONDS,
        backlog: Backlog::Undecided,
    }
}

fn parse(json: &str) -> Result<crate::rules::Loaded, String> {
    Rules::parse(json.as_bytes())
}

#[test]
fn a_file_from_the_types_reads_back_unchanged() {
    let rules = Rules::with_mailboxes(vec![mailbox("anna@example.org"), mailbox("bo@example.org")]);
    let loaded = Rules::parse(rules.to_json().as_bytes()).unwrap();
    assert_eq!(loaded.rules, rules);
    assert!(loaded.notes.is_empty() && loaded.drift.is_empty());
}

#[test]
fn a_short_file_gets_the_defaults_of_the_contract() {
    let loaded = parse(
        r#"{"version":1,"mailboxes":[{"address":"a@b.c","login":"a@b.c","password_file":"/x"}]}"#,
    )
    .unwrap();
    let rules = loaded.rules;
    assert_eq!(rules.jmap, "http://127.0.0.1:8080");
    assert_eq!(rules.poll_seconds, 20);
    assert_eq!(rules.spool_max_bytes, 1 << 30);
    assert_eq!(rules.min_free_bytes, 512 << 20);
    assert_eq!(rules.max_message_bytes, 50 << 20);
    let m = &rules.mailboxes[0];
    assert!(m.delete_after_sync);
    assert_eq!((m.delay_seconds, m.backlog), (86_400, Backlog::Undecided));
}

#[test]
fn a_file_of_a_newer_version_or_none_is_refused_with_its_code() {
    assert_eq!(
        parse(r#"{"version":2}"#).err().as_deref(),
        Some("rules-bad:version")
    );
    assert_eq!(
        parse(r#"{"version":0}"#).err().as_deref(),
        Some("rules-bad:version")
    );
    assert_eq!(parse(r#"{}"#).err().as_deref(), Some("rules-bad:json"));
    assert_eq!(parse("not json").err().as_deref(), Some("rules-bad:json"));
    assert_eq!(
        Rules::parse(&vec![b' '; MAX_FILE_BYTES + 1])
            .err()
            .as_deref(),
        Some("rules-too-big")
    );
}

#[test]
fn stalwart_must_be_on_this_computer() {
    for url in [
        "http://192.0.2.1:8080",
        "https://127.0.0.1:8080",
        "http://mail.example.org",
        "",
    ] {
        assert_eq!(
            parse(&format!(r#"{{"version":1,"jmap":"{url}"}}"#))
                .err()
                .as_deref(),
            Some("rules-bad:jmap"),
            "{url}"
        );
    }
    assert!(parse(r#"{"version":1,"jmap":"http://[::1]:8080"}"#).is_ok());
}

#[test]
fn values_over_their_caps_are_cut_and_named() {
    let loaded = parse(
        r#"{"version":1,"poll_seconds":1,"spool_max_bytes":1,"max_message_bytes":99999999999,
            "mailboxes":[{"address":"a@b.c","login":"a","password_file":"/x","delay_seconds":99999999}]}"#,
    )
    .unwrap();
    assert_eq!(loaded.rules.poll_seconds, MIN_POLL_SECONDS);
    assert_eq!(loaded.rules.max_message_bytes, MAX_MESSAGE_BYTES);
    assert_eq!(loaded.rules.mailboxes[0].delay_seconds, MAX_DELAY_SECONDS);
    for field in [
        "poll_seconds",
        "spool_max_bytes",
        "max_message_bytes",
        "delay_seconds",
    ] {
        assert!(
            loaded.notes.contains(&format!("rules-cut:{field}")),
            "{field}: {:?}",
            loaded.notes
        );
    }
    let slow = parse(r#"{"version":1,"poll_seconds":999999}"#).unwrap();
    assert_eq!(slow.rules.poll_seconds, MAX_POLL_SECONDS);
}

#[test]
fn more_mailboxes_than_the_cap_are_cut() {
    let boxes: Vec<MailboxRule> = (0..MAX_MAILBOXES + 5)
        .map(|i| mailbox(&format!("u{i}@example.org")))
        .collect();
    let json = Rules::with_mailboxes(boxes).to_json();
    let loaded = Rules::parse(json.as_bytes());
    // The file itself may be over the size cap: either way nothing crashes and nothing is read whole.
    match loaded {
        Ok(l) => {
            assert_eq!(l.rules.mailboxes.len(), MAX_MAILBOXES);
            assert!(l.notes.contains(&"rules-cut:mailboxes".to_string()));
        }
        Err(code) => assert_eq!(code, "rules-too-big"),
    }
}

#[test]
fn a_bad_address_login_or_password_file_is_named() {
    let with = |m: &str| format!(r#"{{"version":1,"mailboxes":[{m}]}}"#);
    for address in ["", "no-at", "a@@b", "@b.c", "a@", "a b@c.d", "a@b\\u0000.c"] {
        let json = with(&format!(
            r#"{{"address":"{address}","login":"x","password_file":"/p"}}"#
        ));
        assert_eq!(
            parse(&json).err().as_deref(),
            Some("rules-bad:mailboxes.address"),
            "{address}"
        );
    }
    assert_eq!(
        parse(&with(
            r#"{"address":"a@b.c","login":"","password_file":"/p"}"#
        ))
        .err()
        .as_deref(),
        Some("rules-bad:mailboxes.login")
    );
    assert_eq!(
        parse(&with(
            r#"{"address":"a@b.c","login":"a","password_file":"relative"}"#
        ))
        .err()
        .as_deref(),
        Some("rules-bad:mailboxes.password_file")
    );
    let twice = with(
        r#"{"address":"a@b.c","login":"a","password_file":"/p"},{"address":"A@B.C","login":"a","password_file":"/q"}"#,
    );
    assert_eq!(
        parse(&twice).err().as_deref(),
        Some("rules-bad:mailboxes.address")
    );
}

#[test]
fn deleting_the_backlog_without_the_rule_is_drift_and_the_choice_names_are_stable() {
    let json = r#"{"version":1,"mailboxes":[{"address":"a@b.c","login":"a","password_file":"/p","delete_after_sync":false,"backlog":"copy_delete"}]}"#;
    let loaded = parse(json).unwrap();
    assert_eq!(loaded.drift, vec!["delete-without-rule".to_string()]);
    for (word, choice) in [
        ("undecided", Backlog::Undecided),
        ("copy", Backlog::Copy),
        ("copy_delete", Backlog::CopyDelete),
    ] {
        let json = format!(
            r#"{{"version":1,"mailboxes":[{{"address":"a@b.c","login":"a","password_file":"/p","backlog":"{word}"}}]}}"#
        );
        assert_eq!(parse(&json).unwrap().rules.mailboxes[0].backlog, choice);
    }
    assert!(parse(r#"{"version":1,"mailboxes":[{"address":"a@b.c","login":"a","password_file":"/p","backlog":"all"}]}"#).is_err());
}

#[test]
fn the_mailbox_id_is_eight_digits_of_the_lowercase_address_and_unknown_keys_are_ignored() {
    assert_eq!(mailbox_id("Anna@Example.org").len(), 8);
    assert_eq!(
        mailbox_id("Anna@Example.org"),
        mailbox_id(" anna@example.org ")
    );
    assert_ne!(mailbox_id("a@example.org"), mailbox_id("b@example.org"));
    assert!(parse(r#"{"version":1,"added_later":{"x":1}}"#).is_ok());
}
