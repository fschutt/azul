use super::*;
use crate::mail_check::Line;

fn all() -> Vec<MailTest> {
    let mut all = vec![
        MailTest::Answers,
        MailTest::Version,
        MailTest::Listens(25),
        MailTest::Domain("example.org".to_string()),
        MailTest::Key { selector: "s1".to_string(), domain: "example.org".to_string() },
        MailTest::Mail { from: 1, to: 2 },
        MailTest::Incoming,
        MailTest::Signature,
        MailTest::Stranger,
        MailTest::Calendar,
        MailTest::Contacts,
        MailTest::Certificate,
    ];
    for way in [Way::Imap, Way::Smtp] {
        all.push(MailTest::SignIn { mailbox: 2, way });
    }
    for family in [Family::V4, Family::V6] {
        all.push(MailTest::Port { port: 465, family });
    }
    all
}

#[test]
fn the_window_finds_each_test_by_its_name() {
    for test in all() {
        assert_eq!(MailTest::of(&test.name()), Some(test.clone()), "{}", test.name());
    }
    assert_eq!(MailTest::of("port 25 from the moon"), None);
}

#[test]
fn a_server_that_does_not_run_is_said_first() {
    let mut names: Vec<String> = all().iter().map(MailTest::name).collect();
    names.sort();
    assert_eq!(names[0], MailTest::Answers.name());
}

#[test]
fn the_surer_answer_of_two_looks_counts() {
    let bad = || Finding::Bad("no answer".into());
    let mut all = Round::default();
    all.note(MailTest::Calendar, Finding::NotTested("away".into()));
    all.note(MailTest::Calendar, bad());
    assert_eq!(all.get(&MailTest::Calendar), Some(&bad()));
    all.note(MailTest::Calendar, Finding::NotTested("away".into()));
    assert!(all.has_bad());
    let mut later = Round::default();
    later.note(MailTest::Calendar, Finding::Works);
    all.and(later);
    all.note(MailTest::Calendar, bad());
    assert_eq!(all.get(&MailTest::Calendar), Some(&Finding::Works));
}

#[test]
fn the_mail_of_a_person_and_the_records_in_dns_are_not_compared() {
    let testers = ["azlin-check-1-a@example.org".to_string(), "azlin-check-1-b@example.org".to_string()];
    let line = |proof| Line { proof, found: Found::Bad, words: Words::new("azworkspace-mailcheck-no-answer"), text: String::new() };
    let sign_in = |address: &str| line(Proof::SignIn { address: address.to_string(), way: Way::Smtp });
    let checked = Checked { lines: vec![sign_in(&testers[1]), sign_in("ada@example.org"), line(Proof::Spf), line(Proof::Others)] };
    let mut round = Round::default();
    round.note_mail(&checked, &testers);
    let findings = round.findings();
    let names: Vec<&str> = findings.iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["sign-in of test mailbox 2 over SMTP"]);
    let Some(Finding::Bad(why)) = findings.get(names[0]) else { panic!("{findings:?}") };
    assert_eq!(why.to_string(), "The mail test did not finish.");
}
