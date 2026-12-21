//! The sentences of the set-up and the sign-in: what each problem says, in English and in German
//! (always formal), and that a wrong sign-in says one thing. No window.

use azul_appkit::l10n::set_locale;

use super::*;
use crate::auth::{LoginProblem, SetUpProblem};

#[test]
fn every_problem_has_its_own_sentence_in_english() {
    let _words = crate::l10n::in_english();
    let said = |p: Problem| problem_text(&p);
    assert_eq!(said(Problem::SetUp(SetUpProblem::Empty)), "Fill in every field.");
    assert!(said(Problem::SetUp(SetUpProblem::Short(12))).contains("12"));
    assert!(said(Problem::SetUp(SetUpProblem::Long(1024))).contains("1024"));
    assert!(said(Problem::Login(LoginProblem::Locked(30))).contains("30"));
    assert!(said(Problem::Idle(15)).contains("15"));
    let all = [
        Problem::SetUp(SetUpProblem::Empty),
        Problem::SetUp(SetUpProblem::Email),
        Problem::SetUp(SetUpProblem::Short(12)),
        Problem::SetUp(SetUpProblem::Long(1024)),
        Problem::SetUp(SetUpProblem::Same),
        Problem::SetUp(SetUpProblem::Done),
        Problem::SetUp(SetUpProblem::Failed),
        Problem::Login(LoginProblem::Wrong),
        Problem::Login(LoginProblem::Locked(30)),
        Problem::Login(LoginProblem::Failed),
        Problem::Idle(15),
    ];
    let texts: Vec<String> = all.iter().map(problem_text).collect();
    for (at, text) in texts.iter().enumerate() {
        assert!(!text.is_empty() && !text.contains("azerp-") && !text.contains('{'), "problem {at} says {text:?}");
        assert_eq!(texts.iter().filter(|t| *t == text).count(), 1, "two problems say the same: {text:?}");
    }
}

#[test]
fn a_wrong_sign_in_says_one_thing_whoever_it_was() {
    let _words = crate::l10n::in_english();
    let wrong = problem_text(&Problem::Login(LoginProblem::Wrong));
    assert!(wrong.contains("email address or the password"), "{wrong}");
    assert!(!wrong.to_lowercase().contains("unknown") && !wrong.to_lowercase().contains("no such"), "{wrong}");
}

#[test]
fn the_german_sentences_are_formal() {
    let _words = crate::l10n::in_english();
    let _language = set_locale("de-DE");
    for problem in [
        Problem::SetUp(SetUpProblem::Empty),
        Problem::SetUp(SetUpProblem::Done),
        Problem::SetUp(SetUpProblem::Failed),
        Problem::Login(LoginProblem::Locked(30)),
        Problem::Login(LoginProblem::Failed),
    ] {
        let text = problem_text(&problem);
        let lower = format!(" {} ", text.to_lowercase());
        for informal in [" du ", " dich ", " dein ", " deine ", " dir ", " bitte warte ", " fülle "] {
            assert!(!lower.contains(informal), "informal German: {text}");
        }
    }
    assert!(problem_text(&Problem::Login(LoginProblem::Locked(30))).contains("Sekunden warten"));
    assert!(problem_text(&Problem::SetUp(SetUpProblem::Empty)).starts_with("Füllen Sie"));
    let _language = set_locale("en-US");
}

#[test]
fn a_draft_keeps_what_is_typed_and_cuts_what_is_far_too_long() {
    assert_eq!(bounded("abc", 5), "abc");
    assert_eq!(bounded("abcdef", 3), "abc");
    assert_eq!(bounded("äöüß", 2), "äö", "characters, not bytes");
    assert_eq!(bounded("", 3), "");
}
