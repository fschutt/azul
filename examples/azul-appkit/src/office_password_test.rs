use std::sync::Arc;

use azoffice::package::Refusal;

use super::*;

fn ask() -> PasswordAsk {
    PasswordAsk::new("budget.xlsx", Arc::new(vec![1, 2, 3]))
}

fn english() -> crate::l10n::FluentWordsGuard {
    crate::l10n::keep(&crate::l10n::sources(&[]))
}

#[test]
fn only_a_protected_file_asks_and_a_wrong_password_asks_again_with_a_note() {
    let bytes = Arc::new(vec![9_u8; 4]);
    let first = PasswordAsk::from_refusal(&Refusal::Encrypted, "a.docx", bytes.clone()).expect("a protected file asks");
    assert!(!first.is_wrong());
    assert_eq!(first.name(), "a.docx");
    let again = PasswordAsk::from_refusal(&Refusal::WrongPassword, "a.docx", bytes.clone()).expect("a wrong password asks again");
    assert!(again.is_wrong());
    for other in [Refusal::NotAZip, Refusal::Unreadable(String::from("x")), Refusal::Unsupported { what: String::from("a thing") }] {
        assert!(PasswordAsk::from_refusal(&other, "a.docx", bytes.clone()).is_none(), "{other:?} is no question");
    }
}

#[test]
fn what_is_typed_is_kept_until_ok_and_handed_over_once() {
    let mut ask = ask();
    assert!(!ask.can_open());
    ask.type_text("freedom");
    assert!(ask.can_open());
    assert_eq!(ask.typed(), "freedom");
    ask.type_text("freedom2");
    let answer = ask.answer().expect("a password is typed");
    assert_eq!((answer.name.as_str(), answer.password.as_str()), ("budget.xlsx", "freedom2"));
    assert_eq!(answer.bytes.as_slice(), &[1, 2, 3], "the file comes back with the answer");
}

#[test]
fn ok_with_nothing_typed_keeps_the_question_and_opens_nothing() {
    let mut slot = Some(ask());
    assert!(take_answer(&mut slot).is_none());
    assert!(slot.is_some(), "the dialog stays");
    slot.as_mut().expect("asked").type_text("x");
    let answer = take_answer(&mut slot).expect("typed");
    assert_eq!(answer.password, "x");
    assert!(slot.is_none(), "the question is gone: the answer is the only place the password is");
    assert!(take_answer(&mut slot).is_none(), "no question, no answer");
}

#[test]
fn a_password_is_cut_at_the_most_office_takes_and_the_note_says_so() {
    let _words = english();
    let mut ask = ask();
    ask.type_text(&"ä".repeat(MAX_CHARS));
    assert_eq!(ask.typed().chars().count(), MAX_CHARS);
    assert_eq!(ask.note(), None, "exactly the most is no problem");
    ask.type_text(&"ä".repeat(MAX_CHARS + 40));
    assert_eq!(ask.typed().chars().count(), MAX_CHARS, "cut by characters, not by bytes");
    let said = crate::l10n::t_args("kit-office-password-too-long", &[("max", crate::l10n::Arg::from(MAX_CHARS))]);
    assert_eq!(ask.note().as_deref(), Some(said.as_str()));
    assert!(said.contains("255"), "the note names the most: {said}");
    ask.type_text("short");
    assert_eq!(ask.note(), None, "the note goes with the long text");
}

#[test]
fn the_note_after_a_wrong_password_goes_when_a_new_one_is_typed() {
    let _words = english();
    let mut ask = PasswordAsk::from_refusal(&Refusal::WrongPassword, "a.xls", Arc::new(Vec::new())).expect("asks");
    assert_eq!(ask.note().as_deref(), Some("That password does not open the file."));
    ask.type_text("n");
    assert_eq!(ask.note(), None);
    // an empty field is no new try
    let mut empty = PasswordAsk::from_refusal(&Refusal::WrongPassword, "a.xls", Arc::new(Vec::new())).expect("asks");
    empty.type_text("");
    assert!(empty.is_wrong());
}

#[test]
fn the_prompt_names_the_file_in_english_and_german() {
    let _words = english();
    assert_eq!(ask().prompt(), "budget.xlsx is protected with a password. Enter the password to open it.");
    let _language = crate::l10n::set_locale("de-DE");
    let german = ask().prompt();
    let title = crate::l10n::t("kit-office-password-title");
    let _language = crate::l10n::set_locale("en-US");
    assert_eq!(german, "budget.xlsx ist mit einem Passwort geschützt. Passwort eingeben, um die Datei zu öffnen.");
    assert_eq!(title, "Passwort");
}

#[test]
fn the_password_never_shows_in_the_debug_text() {
    let mut ask = ask();
    ask.type_text("hunter2-secret");
    let said = format!("{ask:?}");
    assert!(!said.contains("hunter2"), "{said}");
    assert!(said.contains("budget.xlsx"));
    let answer = ask.answer().expect("typed");
    let said = format!("{answer:?}");
    assert!(!said.contains("hunter2"), "{said}");
}
