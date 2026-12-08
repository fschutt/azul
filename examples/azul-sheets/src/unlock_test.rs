//! A protected workbook is a question for the password and not a failure; the right password opens it and the file is not written back.

use azoffice::open::Origin;
use azul_appkit::{job::Token, l10n::t_text};

use super::*;
use crate::{checked_xlsx, checked_xlsx_with, run_job, JobDone, Unchecked};

/// `e2e_files/marlow_budget.xlsx`, protected with the password `open-sesame` (Office's own form, so the test reads what Excel writes).
const LOCKED: &[u8] = include_bytes!("../e2e_files/locked.xlsx");
const PASSWORD: &str = "open-sesame";

fn state() -> AppState {
    AppState::new(std::env::temp_dir())
}

/// The protected file as a file on the disk, in a folder of its own.
fn locked_file(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("azsheets-unlock-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temp folder");
    let file = dir.join("budget.xlsx");
    std::fs::write(&file, LOCKED).expect("the file");
    file
}

#[test]
fn only_a_protected_file_is_a_question() {
    assert!(asks_for_a_password(&Refusal::Encrypted));
    assert!(asks_for_a_password(&Refusal::WrongPassword));
    for other in [Refusal::NotAZip, Refusal::Unreadable("x".into()), Refusal::Unsupported { what: "a thing".into() }] {
        assert!(!asks_for_a_password(&other), "{other:?}");
    }
}

#[test]
fn a_protected_workbook_asks_a_wrong_password_asks_again_and_the_right_one_opens_it() {
    let _words = crate::l10n::in_english();
    assert!(matches!(checked_xlsx_with(LOCKED, None), Err(Unchecked::Asks(Refusal::Encrypted))));
    assert!(matches!(checked_xlsx_with(LOCKED, Some("not-it")), Err(Unchecked::Asks(Refusal::WrongPassword))));
    let opened = checked_xlsx_with(LOCKED, Some(PASSWORD)).ok().expect("the right password opens the file");
    assert_eq!(opened.origin, Origin::Decrypted);
    // a file that is no workbook is a sentence, not a question
    assert!(matches!(checked_xlsx_with(b"plain text", None), Err(Unchecked::Said(_))));
    // the plain entry still says the sentence of the kit, never a panic
    let said = checked_xlsx(LOCKED).err().expect("a sentence");
    assert!(t_text(&said).contains("protected with a password"), "{}", t_text(&said));
}

#[test]
fn the_job_of_a_protected_file_hands_the_question_back_and_the_password_opens_it_from_the_same_bytes() {
    let _words = crate::l10n::in_english();
    let path = locked_file("job");
    let JobDone::Asks { path: asked, in_place, refusal, bytes } = run_job(Job::Import { path: path.clone(), in_place: true }, &Token::free()) else {
        panic!("a protected file is a question");
    };
    assert_eq!((asked, in_place, refusal), (path.clone(), true, Refusal::Encrypted));
    assert_eq!(bytes.len(), LOCKED.len(), "the file comes back, so the disk is not read twice");
    // the file may be gone from the disk now: the answer reads the bytes the question kept
    let JobDone::Asks { refusal, .. } =
        run_job(Job::ImportProtected { path: path.clone(), in_place: true, bytes: bytes.clone(), password: "not-it".into() }, &Token::free())
    else {
        panic!("a wrong password asks again");
    };
    assert_eq!(refusal, Refusal::WrongPassword);
    let JobDone::Loaded(Ok(book)) = run_job(Job::ImportProtected { path, in_place: true, bytes, password: PASSWORD.into() }, &Token::free()) else {
        panic!("the right password opens the workbook");
    };
    assert!(book.imported);
    assert!(book.left_alone, "a protected file is never written back: the copy has another form");
    assert!(book.sidecar.origin.is_none());
}

#[test]
fn the_question_is_asked_once_and_a_second_protected_file_says_to_answer_the_first() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    ask_for_password(&mut s, &Refusal::Encrypted, PathBuf::from("/a/one.xlsx"), true, Arc::new(vec![1]));
    let ask = s.password_ask.as_ref().expect("the dialog is open");
    assert_eq!((ask.name(), ask.is_wrong()), ("one.xlsx", false));
    assert_eq!(s.unlock, Some(Unlock { path: PathBuf::from("/a/one.xlsx"), in_place: true }));
    ask_for_password(&mut s, &Refusal::Encrypted, PathBuf::from("/a/two.xlsx"), false, Arc::new(vec![2]));
    assert_eq!(s.password_ask.as_ref().map(PasswordAsk::name), Some("one.xlsx"), "the first question stays");
    assert_eq!(s.unlock.as_ref().map(|u| u.path.clone()), Some(PathBuf::from("/a/one.xlsx")));
    assert_eq!(s.message, "two.xlsx is protected with a password too. Answer the question about the other file first, then open this one again.");
    s.password_ask = None;
    s.unlock = None;
    ask_for_password(&mut s, &Refusal::WrongPassword, PathBuf::from("/a/one.xlsx"), true, Arc::new(vec![1]));
    assert!(s.password_ask.as_ref().is_some_and(PasswordAsk::is_wrong), "a wrong password asks again, with its note");
    s.password_ask = None;
    s.unlock = None;
    ask_for_password(&mut s, &Refusal::NotAZip, PathBuf::from("/a/one.xlsx"), true, Arc::new(vec![1]));
    assert!(s.password_ask.is_none() && s.unlock.is_none(), "a refusal that is no question opens no dialog");
}

#[test]
fn cancel_forgets_the_file_and_says_so() {
    let _words = crate::l10n::in_english();
    let mut s = state();
    ask_for_password(&mut s, &Refusal::Encrypted, PathBuf::from("/a/one.xlsx"), true, Arc::new(vec![1]));
    let _ = s.cancelled("one.xlsx");
    assert!(s.unlock.is_none());
    assert_eq!(s.message, "Cancelled.");
}
