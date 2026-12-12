use azul_localai::sorter::{builtin_rules, Action};

use crate::ui_ai_rules::{describe, set_enabled, set_sensitivity};

#[test]
fn the_five_rules_come_off_and_a_toggle_turns_one_on() {
    let mut rules = builtin_rules();
    assert_eq!(rules.len(), 5);
    assert!(rules.iter().all(|r| !r.enabled));
    set_enabled(&mut rules, "invoice", true);
    assert_eq!(rules.iter().filter(|r| r.enabled).map(|r| r.id.as_str()).collect::<Vec<_>>(), ["invoice"]);
    set_enabled(&mut rules, "invoice", false);
    set_enabled(&mut rules, "no-such-rule", true);
    assert!(rules.iter().all(|r| !r.enabled));
}

#[test]
fn a_sensitivity_is_held_between_0_and_100_and_a_number_that_is_none_is_zero() {
    let mut rules = builtin_rules();
    for (value, want) in [(70.4, 70), (70.5, 71), (-5.0, 0), (250.0, 100), (f64::NAN, 0), (f64::INFINITY, 100), (f64::NEG_INFINITY, 0)] {
        set_sensitivity(&mut rules, "meeting", value);
        assert_eq!(rules.iter().find(|r| r.id == "meeting").unwrap().sensitivity, want, "{value}");
    }
    assert_eq!(rules.iter().find(|r| r.id == "invoice").unwrap().sensitivity, 50, "the others stay");
}

#[test]
fn what_a_rule_does_is_said_in_english() {
    let _words = crate::l10n::in_english();
    assert_eq!(describe(&Action::Label { name: "Invoices".into() }), "Adds the label \"Invoices\"");
    assert_eq!(describe(&Action::Category { name: "promotions".into() }), "Sorts it into Promotions");
    assert_eq!(describe(&Action::Category { name: "my own".into() }), "Sorts it into my own");
    assert_eq!(describe(&Action::Folder { name: "Receipts".into() }), "Suggests filing it in \"Receipts\"");
    assert_eq!(describe(&Action::Archive), "Suggests archiving it");
    assert_eq!(describe(&Action::MarkRead), "Suggests marking it as read");
}

#[test]
fn the_built_in_rules_have_names_in_both_languages() {
    for lang in [None, Some("de-DE")] {
        let _words = match lang {
            None => crate::l10n::in_english(),
            Some(tag) => azul_appkit::l10n::keep_in(&crate::l10n::sources(), tag),
        };
        for key in ["azmail-ai-rule-invoice", "azmail-ai-rule-newsletter", "azmail-ai-rule-needs-reply", "azmail-ai-rule-meeting", "azmail-ai-rule-personal"] {
            let said = azul_appkit::l10n::t(key);
            assert_ne!(said, key, "{key} has words in {lang:?}");
        }
    }
}
