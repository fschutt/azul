use super::*;

/// One outcome of each kind.
fn all() -> Vec<Outcome> {
    vec![
        Outcome::Sent { answer: "250 2.0.0 Ok: queued as 4XYZ".to_string() },
        Outcome::Held { to: "anna@example.net".to_string() },
        Outcome::Changing,
        Outcome::Refused(No::Door(Reason::Address)),
        Outcome::Refused(No::Door(Reason::Form)),
        Outcome::Refused(No::Server { step: Step::Recipient, code: 550, words: "5.1.1 no such user".to_string() }),
        Outcome::Refused(No::Server { step: Step::Login, code: 535, words: "5.7.8 wrong password for owner-login".to_string() }),
        Outcome::Away { step: Step::Connect, why: "mail.example.org: connection refused".to_string() },
        Outcome::NotSetUp,
        Outcome::Unreadable { why: "damaged".to_string() },
        Outcome::LimitReached(Limit::Hour),
        Outcome::LimitReached(Limit::Recipients),
        Outcome::LimitReached(Limit::Size),
        Outcome::Unknown { why: "connection reset".to_string() },
        Outcome::GivenUp,
    ]
}

#[test]
fn every_kind_has_a_word_of_its_own_and_comes_back_from_it() {
    for kind in Kind::ALL {
        assert_eq!(Kind::of_word(kind.word()), Some(kind));
        assert!(all().iter().any(|outcome| outcome.kind() == kind), "{kind:?}");
    }
    let mut words: Vec<&str> = Kind::ALL.iter().map(|kind| kind.word()).collect();
    words.sort_unstable();
    words.dedup();
    assert_eq!(words.len(), Kind::ALL.len());
    assert_eq!(Kind::of_word("delivered"), None, "a word that is not known is no good answer");
}

#[test]
fn only_a_mail_that_was_sent_or_belongs_to_a_preview_has_a_good_answer() {
    for outcome in all() {
        let reply = outcome.reply();
        let good = reply.starts_with('2');
        assert_eq!(good, matches!(outcome.kind(), Kind::Sent | Kind::Held), "{outcome:?}: {reply}");
        assert!(reply.len() < 300 && !reply.contains(['\r', '\n']) && reply.as_bytes()[3] == b' ', "{reply}");
    }
    assert_eq!(all()[0].reply(), "250 2.0.0 Ok: queued as 4XYZ");
}

/// The words go to logs, and the address is for the owner alone.
#[test]
fn a_mail_that_was_held_names_nobody() {
    let held = Outcome::Held { to: "anna@example.net".to_string() };
    assert!(![held.reply(), held.detail(), held.to_json().to_string()].iter().any(|words| words.contains("anna") || words.contains('@')));
    assert!(held.detail().contains("preview"));
}

#[test]
fn an_app_is_never_told_to_send_an_unknown_mail_again() {
    // An app that keeps its mails for later tries again after a 4xx and gives up after a 5xx.
    assert!(Outcome::Unknown { why: String::new() }.reply().starts_with('5'));
    assert!(Outcome::LimitReached(Limit::Hour).reply().starts_with('4'));
}

#[test]
fn what_the_server_says_about_the_login_is_not_for_the_app() {
    let outcome = Outcome::Refused(No::Server { step: Step::Login, code: 535, words: "5.7.8 wrong password for owner-login".to_string() });
    assert!(!outcome.reply().contains("owner-login") && outcome.reply().starts_with("451 "), "{}", outcome.reply());
    assert!(outcome.detail().contains("535 5.7.8 wrong password"), "the owner reads it: {}", outcome.detail());
    let away = Outcome::Away { step: Step::Connect, why: "mail.example.org: connection refused".to_string() };
    assert!(!away.reply().contains("mail.example.org"));
}
