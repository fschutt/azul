//! The rules: what they match, what they plan, the file, and the Sieve they compile to.

use super::*;
use crate::store::IndexEntry;

fn entry(from: &str, to: &str, subject: &str, size: u64) -> IndexEntry {
    IndexEntry {
        uid: 1,
        message_id: String::from("m1@example.org"),
        date: String::new(),
        from: from.to_string(),
        to: to.to_string(),
        subject: subject.to_string(),
        flags: Vec::new(),
        size,
        path: String::new(),
        remote: String::new(),
        on_drive_since: None,
        references: Vec::new(),
        vouch: None,
    }
}

const NEWSLETTER: &[u8] = b"From: Garden Weekly <news@garden.example.net>\r\nTo: ada@example.org\r\nCc: Ben <ben@example.org>,\r\n  dana@example.net\r\nSubject: Bulbs\r\nList-Id: <weekly.garden.example.net>\r\nX-Spam-Score: 6.4\r\nContent-Type: text/plain\r\n\r\nSale.\r\n";

fn facts() -> Facts {
    Facts::of(
        &entry("Garden Weekly <news@garden.example.net>", "ada@example.org", "Bulbs, frost and a sale", 0),
        NEWSLETTER,
    )
}

fn rule(name: &str, conditions: Vec<Condition>, actions: Vec<Action>) -> Rule {
    Rule {
        id: name.to_string(),
        name: name.to_string(),
        enabled: true,
        all: true,
        conditions,
        actions,
        stop: false,
    }
}

fn set(rules: Vec<Rule>) -> RuleSet {
    RuleSet {
        format: FORMAT.to_string(),
        version: VERSION,
        rules,
    }
}

#[test]
fn the_facts_of_a_message_are_its_addresses_its_headers_and_its_score() {
    let f = facts();
    assert_eq!(f.from, "news@garden.example.net");
    assert_eq!(f.to, vec!["ada@example.org", "ben@example.org", "dana@example.net"], "To and the folded Cc");
    assert_eq!(f.spam_score, Some(6.4));
    assert!(f.headers.iter().any(|(n, v)| n == "list-id" && v.contains("weekly.garden")));
    assert!(!f.has_attachment);
    assert_eq!(f.size, NEWSLETTER.len() as u64, "the size of the bytes when the line has none");
}

#[test]
fn every_condition_looks_at_its_own_fact() {
    let f = facts();
    let holds = |c: Condition| c.holds(&f);
    assert!(holds(Condition::From { how: Match::Contains, value: String::from("GARDEN") }));
    assert!(holds(Condition::From { how: Match::Domain, value: String::from("garden.example.net") }));
    assert!(!holds(Condition::From { how: Match::Domain, value: String::from("example.net") }), "the domain is the whole domain");
    assert!(holds(Condition::From { how: Match::StartsWith, value: String::from("news@") }));
    assert!(holds(Condition::From { how: Match::EndsWith, value: String::from(".net") }));
    assert!(holds(Condition::From { how: Match::Equals, value: String::from("News@Garden.example.net") }));
    assert!(holds(Condition::To { how: Match::Equals, value: String::from("dana@example.net") }), "Cc counts");
    assert!(holds(Condition::Subject { how: Match::Contains, value: String::from("frost") }));
    assert!(holds(Condition::ListId { value: String::from("weekly.garden") }));
    assert!(holds(Condition::Header { name: String::from("List-ID"), how: Match::Contains, value: String::from("garden") }));
    assert!(holds(Condition::SizeOver { bytes: 100 }) && !holds(Condition::SizeOver { bytes: 100_000 }));
    assert!(holds(Condition::SizeUnder { bytes: 100_000 }));
    assert!(holds(Condition::SpamScoreOver { score: 5 }) && !holds(Condition::SpamScoreOver { score: 7 }));
    assert!(!holds(Condition::HasAttachment));
}

#[test]
fn a_rule_wants_all_its_conditions_or_any_of_them_and_a_rule_that_is_off_wants_nothing() {
    let f = facts();
    let yes = Condition::Subject { how: Match::Contains, value: String::from("bulbs") };
    let no = Condition::Subject { how: Match::Contains, value: String::from("invoice") };
    let mut r = rule("r", vec![yes.clone(), no.clone()], vec![Action::MarkRead]);
    assert!(!r.matches(&f));
    r.all = false;
    assert!(r.matches(&f));
    r.enabled = false;
    assert!(!r.matches(&f));
}

#[test]
fn the_plan_is_every_matching_rules_actions_once_up_to_a_stop() {
    let f = facts();
    let list = Condition::ListId { value: String::from("garden") };
    let rules = set(vec![
        rule("lists", vec![list.clone()], vec![Action::MoveTo { folder: String::from("Lists") }, Action::MarkRead]),
        rule("again", vec![list.clone()], vec![Action::MarkRead, Action::Tag { tag: String::from("newsletter") }]),
        Rule { stop: true, ..rule("spam", vec![Condition::SpamScoreOver { score: 5 }], vec![Action::Delete]) },
        rule("never reached", vec![list], vec![Action::Flag]),
    ]);
    assert_eq!(
        plan(&rules, &f),
        vec![
            Action::MoveTo { folder: String::from("Lists") },
            Action::MarkRead,
            Action::Tag { tag: String::from("newsletter") },
            Action::Delete,
        ]
    );
    assert!(plan(&set(vec![]), &f).is_empty());
}

#[test]
fn rules_are_a_file_that_is_read_back_and_checked() {
    let rules = set(vec![rule(
        "invoices",
        vec![Condition::From { how: Match::Domain, value: String::from("shop.example.net") }],
        vec![Action::MoveTo { folder: String::from("Receipts") }],
    )]);
    let text = rules.to_json();
    assert!(text.contains("\"format\": \"azmail.rules\"") && text.contains("\"kind\": \"move_to\""), "{text}");
    assert_eq!(RuleSet::from_json(&text).unwrap(), rules);
    assert!(RuleSet::from_json("{}").is_err(), "no format");
    assert!(RuleSet::from_json(&text.replace("\"version\": 1", "\"version\": 9")).unwrap_err().contains("version 9"));
    for (change, why) in [
        (rules.to_json().replace("shop.example.net", ""), "empty text"),
        (rules.to_json().replace("Receipts", "Re\\nceipts"), "a line break in a folder"),
        (rules.to_json().replace("move_to", "forward").replace("\"folder\": \"Receipts\"", "\"address\": \"not an address\""), "a bad address"),
    ] {
        assert!(RuleSet::from_json(&change).is_err(), "{why}");
    }
    let mut nothing = rules.clone();
    nothing.rules[0].actions.clear();
    assert!(nothing.check().unwrap_err().contains("does nothing"));
    let mut bad_header = rules;
    bad_header.rules[0].conditions = vec![Condition::Header { name: String::from("x y"), how: Match::Equals, value: String::from("a") }];
    assert!(bad_header.check().is_err());
}

#[test]
fn a_script_has_the_extensions_it_needs_and_the_flags_before_the_filing() {
    let rules = set(vec![Rule {
        stop: true,
        ..rule(
            "news \"and\" lists",
            vec![
                Condition::ListId { value: String::from("garden") },
                Condition::From { how: Match::Domain, value: String::from("Garden.Example.net") },
                Condition::SpamScoreOver { score: 5 },
            ],
            vec![
                Action::MoveTo { folder: String::from("Lists/Garden") },
                Action::MarkRead,
                Action::Tag { tag: String::from("newsletter") },
                Action::Forward { address: String::from("me@example.net") },
            ],
        )
    }]);
    let script = to_sieve(&rules);
    assert!(script.starts_with(BEGIN) && script.trim_end().ends_with(END), "{script}");
    assert!(
        script.contains("require [\"comparator-i;ascii-numeric\", \"copy\", \"fileinto\", \"imap4flags\", \"mailbox\", \"relational\"];"),
        "{script}"
    );
    assert!(script.contains("# rule: news \"and\" lists"), "the name is a comment");
    assert!(script.contains("if allof (header :contains \"list-id\" \"garden\", address :domain :is \"from\" \"garden.example.net\", header :value \"gt\" :comparator \"i;ascii-numeric\" \"x-spam-score\" \"5\") {"), "{script}");
    let flags = script.find("addflag \"\\\\Seen\"").unwrap();
    let filing = script.find("fileinto :create \"Lists/Garden\"").unwrap();
    assert!(flags < filing, "the flag is set before the message is filed: {script}");
    assert!(script.contains("addflag \"newsletter\";") && script.contains("redirect :copy \"me@example.net\";"));
    assert!(script.contains("    stop;\n}"), "{script}");
}

#[test]
fn a_rule_that_is_off_is_not_in_the_script_and_no_rules_make_an_empty_block() {
    let mut off = rule("off", vec![Condition::HasAttachment], vec![Action::Flag]);
    off.enabled = false;
    let script = to_sieve(&set(vec![off]));
    assert_eq!(script, format!("{BEGIN}\n{END}\n"));
    assert!(!script.contains("require"));
}

#[test]
fn a_text_with_a_quote_or_a_wildcard_cannot_break_out_of_its_string() {
    let rules = set(vec![rule(
        "tricky",
        vec![Condition::Subject { how: Match::StartsWith, value: String::from("a\"; fileinto \"x*?\\") }],
        vec![Action::Delete],
    )]);
    let script = to_sieve(&rules);
    // The quote is escaped, the wildcards are escaped, the star of "starts with" is the pattern's own.
    assert!(script.contains("header :matches \"subject\" \"a\\\"; fileinto \\\"x\\\\*\\\\?\\\\\\\\*\""), "{script}");
    assert!(script.contains("fileinto :specialuse \"\\\\Trash\" \"Trash\";"));
}
