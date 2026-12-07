//! File > Info > Rules: the rule the form makes, what a rule says, and the writes of the rules file.

use super::*;
use crate::{
    account::{AzlinLink, Protocol},
    sample::sample_account,
    sync::SyncReport,
};

fn imap() -> Account {
    sample_account()
}

fn folders() -> Vec<String> {
    vec![String::from("Receipts"), String::from("Work/2027")]
}

fn draft(from: &str, subject: &str, action: usize, folder: usize) -> Draft {
    Draft {
        from: from.to_string(),
        subject: subject.to_string(),
        action,
        folder,
    }
}

fn with_ids(ids: &[&str]) -> RuleSet {
    let rule = |id: &str| Rule {
        id: id.to_string(),
        name: String::new(),
        enabled: true,
        all: true,
        conditions: vec![Condition::HasAttachment],
        actions: vec![Action::MarkRead],
        stop: false,
    };
    RuleSet {
        rules: ids.iter().map(|id| rule(id)).collect(),
        ..RuleSet::default()
    }
}

#[test]
fn a_rule_needs_an_address_or_a_word_and_a_folder_when_it_files() {
    crate::l10n::in_english();
    let none = RuleSet::default();
    assert_eq!(build_rule(&draft("", "   ", 1, 0), &folders(), &none), Err("azmail-rules-need-condition"));
    assert_eq!(build_rule(&draft("a@example.org", "", 0, 0), &[], &none), Err("azmail-rules-need-folder"));
    assert_eq!(build_rule(&draft("a@example.org", "", 0, 5), &folders(), &none), Err("azmail-rules-need-folder"));
    assert!(build_rule(&draft("a@example.org", "", 1, 0), &[], &none).is_ok(), "marking read needs no folder");
}

#[test]
fn the_form_makes_the_rule_it_describes() {
    crate::l10n::in_english();
    let rule = build_rule(&draft("  billing@shop.example ", "Invoice", 0, 1), &folders(), &RuleSet::default()).unwrap();
    assert_eq!(rule.id, "r1");
    assert!(rule.enabled && rule.all && !rule.stop);
    assert_eq!(
        rule.conditions,
        vec![
            Condition::From { how: Match::Contains, value: String::from("billing@shop.example") },
            Condition::Subject { how: Match::Contains, value: String::from("Invoice") },
        ]
    );
    assert_eq!(rule.actions, vec![Action::MoveTo { folder: String::from("Work/2027") }]);
    assert_eq!(
        rule.name,
        "If the message is from billing@shop.example and has Invoice in the subject, file it in Work/2027."
    );
    let set = RuleSet { rules: vec![rule], ..RuleSet::default() };
    assert_eq!(set.check(), Ok(()), "what the form makes can run");
}

#[test]
fn each_action_of_the_form_is_one_action_of_the_rule() {
    // The rule is named by what it says.
    crate::l10n::in_english();
    let none = RuleSet::default();
    let action = |n: usize| build_rule(&draft("a@example.org", "", n, 0), &folders(), &none).unwrap().actions;
    assert_eq!(action(1), vec![Action::MarkRead]);
    assert_eq!(action(2), vec![Action::Flag]);
    assert_eq!(action(3), vec![Action::Delete]);
    assert_eq!(action(99), vec![Action::Delete], "an index past the list is the last action");
    assert_eq!(ACTIONS.len(), 4);
}

#[test]
fn a_new_rule_takes_the_first_id_that_is_free() {
    assert_eq!(next_id(&with_ids(&[])), "r1");
    assert_eq!(next_id(&with_ids(&["r1", "r3"])), "r2");
    assert_eq!(next_id(&with_ids(&["r1", "r2"])), "r3");
    assert_eq!(next_id(&with_ids(&["mine"])), "r1");
}

#[test]
fn a_rule_is_said_in_a_sentence() {
    crate::l10n::in_english();
    let mut rule = build_rule(&draft("billing@shop.example", "", 0, 0), &folders(), &RuleSet::default()).unwrap();
    assert_eq!(describe(&rule), "If the message is from billing@shop.example, file it in Receipts.");
    rule.conditions.push(Condition::To { how: Match::Contains, value: String::from("me@example.org") });
    rule.all = false;
    rule.actions = vec![Action::MarkRead, Action::Flag];
    assert_eq!(
        describe(&rule),
        "If the message is from billing@shop.example or is sent to me@example.org, mark it read, star it."
    );
    rule.actions = vec![Action::Tag { tag: String::from("azlin.cat.bills") }, Action::Forward { address: String::from("ben@example.org") }];
    assert!(describe(&rule).ends_with("tag it azlin.cat.bills, forward it to ben@example.org."), "{}", describe(&rule));
}

#[test]
fn a_rule_with_a_condition_the_page_has_no_sentence_for_is_shown_by_its_name() {
    crate::l10n::in_english();
    let mut rule = with_ids(&["r1"]).rules.remove(0);
    rule.conditions = vec![Condition::SizeOver { bytes: 5_000_000 }];
    rule.name = String::from("Big mail out of the way");
    assert_eq!(describe(&rule), "Big mail out of the way");
    rule.name.clear();
    assert!(describe(&rule).starts_with("If the message"), "a rule with no name is said as well as it can be");
}

#[test]
fn only_an_account_with_folders_on_a_server_has_rules_to_run() {
    let pop3 = Account {
        protocol: Protocol::Pop3 { delete_after_download: false },
        ..imap()
    };
    let jmap = Account {
        protocol: Protocol::Jmap { session_url: String::new() },
        ..imap()
    };
    let drive = Account {
        azlin: Some(AzlinLink { token_url: String::new(), drive_id: String::from("d_1") }),
        ..imap()
    };
    assert!(applies_to(&imap()));
    assert!(applies_to(&jmap));
    assert!(!applies_to(&pop3));
    assert!(!applies_to(&drive));
}

#[test]
fn one_write_of_an_account_runs_at_a_time_and_the_newest_change_waits_for_it() {
    let mut writes = Writes::default();
    assert_eq!(writes.offer("a", String::from("one")), Some(String::from("one")), "nothing runs: write now");
    assert_eq!(writes.offer("a", String::from("two")), None, "a write runs: wait");
    assert_eq!(writes.offer("a", String::from("three")), None);
    assert_eq!(writes.offer("b", String::from("other")), Some(String::from("other")), "another account is free");
    assert_eq!(writes.done("a"), Some(String::from("three")), "only the newest change is written next");
    assert_eq!(writes.done("a"), None, "nothing waits: the account is free");
    assert_eq!(writes.offer("a", String::from("four")), Some(String::from("four")));
    assert_eq!(writes.done("b"), None);
    assert_eq!(writes.done("b"), None, "a write that is over twice is no harm");
}

#[test]
fn the_window_says_what_the_rules_did_and_why_they_did_not_run() {
    crate::l10n::in_english();
    let none = SyncReport::default();
    assert!(crate::imap_actions::imap_sentences(&none).is_empty());
    let nothing_to_say = SyncReport {
        rules: Some(crate::rules_run::Outcome { looked_at: 4, ..crate::rules_run::Outcome::default() }),
        ..SyncReport::default()
    };
    assert!(crate::imap_actions::imap_sentences(&nothing_to_say).is_empty(), "mail looked at and left alone is not news");
    let done = SyncReport {
        rules: Some(crate::rules_run::Outcome { looked_at: 4, moved: 1, marked: 2, ..crate::rules_run::Outcome::default() }),
        ..SyncReport::default()
    };
    assert_eq!(crate::imap_actions::imap_sentences(&done), ["Rules: 1 filed, 2 marked, 0 deleted."]);
    let broken = SyncReport {
        rules_problem: Some(String::from("not a rules file")),
        ..SyncReport::default()
    };
    assert_eq!(crate::imap_actions::imap_sentences(&broken), ["The rules did not run: not a rules file"]);
}
