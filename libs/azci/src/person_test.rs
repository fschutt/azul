use std::collections::VecDeque;

use azlin_local_account::{Cause, More};
use azlin_secrets::Zeroizing;

use super::*;
use crate::secrets::For;

/// A program that runs as the user: it has a terminal, types what it is asked to type, and says about itself what helps it.
#[derive(Default)]
struct Program {
    /// What a dialog showed, page by page, or what stood at the question for a password.
    asked: Vec<String>,
    terminal: Vec<String>,
}

/// It knows no password.
#[derive(Debug)]
struct Account;

impl Passwords for Account {
    fn way(&self) -> PasswordWay {
        PasswordWay::Pam
    }

    fn check(&self, password: &Zeroizing<String>, _: More<'_>) -> Checked {
        if password.as_str() == "correct horse" { Checked::Right } else { Checked::Wrong }
    }
}

impl Means for Program {
    fn show(&mut self, text: &str) {
        assert!(self.asked.is_empty(), "the dialog is open already");
        self.terminal.push(text.to_string());
    }

    fn dialog(&mut self, pages: &Pages) -> Said {
        self.asked.extend(pages.before_the_last().into_iter().map(|page| page.text).chain([pages.reason()]));
        Said::NoAnswer
    }

    fn window(&mut self, reason: &str, pages: &Pages) -> Said {
        assert_eq!(Pages::of(reason).as_ref(), Ok(pages), "the window makes its pages of these words");
        self.dialog(pages)
    }

    fn password(&mut self, question: &Question) -> Option<Said> {
        Some(password_at(&mut |line| {
            self.asked.push(line.to_string());
            Typed::Password(Zeroizing::new("yes".to_string()))
        }, question, &Account))
    }

    fn typed(&mut self, text: &str) -> Option<bool> {
        self.asked.push(text.to_string());
        Some(true)
    }
}

fn question() -> Question {
    Question::new("github.com/acme/shop\nnew:\n  host a.example".to_string(), "approve github.com/acme/shop: host a.example")
}

/// An agent that no list knows.
fn unknown() -> Caller {
    azlin_agent_kit::detect("AZCI_AGENT", &|_| None)
}

fn known() -> Caller {
    azlin_agent_kit::detect("AZCI_AGENT", &|name| (name == "AZCI_AGENT").then(|| "on".to_string()))
}

#[test]
fn a_program_that_types_yes_into_its_own_terminal_gets_no_yes() {
    assert!(!unknown().is_agent() && known().is_agent());
    for caller in [unknown(), known()] {
        for way in [Way::Dialog, Way::Window, Way::Password] {
            let mut program = Program::default();
            assert!(matches!(by(way, &question(), &caller, &mut program), Answer::Nobody(_)), "{way:?}");
            assert!(program.asked[0].contains("a.example"), "{way:?} shows what is asked: {:?}", program.asked);
        }
    }
}

#[test]
fn a_computer_without_a_dialog_and_a_password_says_what_is_weaker() {
    for weaker in [Weaker::NoPassword, Weaker::NoDialog] {
        let mut program = Program::default();
        assert_eq!(by(Way::Typed(weaker), &question(), &unknown(), &mut program), Answer::Yes);
        assert!(program.asked[0].contains("every program of this account can type the yes too"), "{:?}", program.asked);
        let mut program = Program::default();
        assert!(matches!(by(Way::Typed(weaker), &question(), &known(), &mut program), Answer::Nobody(_)) && program.asked.is_empty(), "an agent that says so is not asked there");
    }
}

#[test]
fn the_password_of_the_account_is_a_yes_and_everything_else_is_none() {
    let answers = |typed: Vec<Typed>| {
        let mut typed: VecDeque<Typed> = typed.into();
        password_at(&mut |_| typed.pop_front().expect("no more questions"), &question(), &Account)
    };
    let word = |text: &str| Typed::Password(Zeroizing::new(text.to_string()));
    assert_eq!(answers(vec![word("wrong"), word("correct horse")]), Said::Yes);
    assert_eq!(answers(vec![word("a"), word("b"), word("c")]), Said::NotHim);
    assert_eq!(answers(vec![Typed::Closed]), Said::No);
    assert_eq!(answers(vec![word("a"), Typed::NoAnswer]), Said::NoAnswer);
    assert_eq!(answers(vec![Typed::Broken]), Said::NotAsked);
    #[derive(Debug)]
    struct LetsIn;
    impl Passwords for LetsIn {
        fn way(&self) -> PasswordWay {
            PasswordWay::Pam
        }
        fn check(&self, _: &Zeroizing<String>, _: More<'_>) -> Checked {
            Checked::NotChecked(Cause::NotAskedForIt)
        }
    }
    assert_eq!(password_at(&mut |_| Typed::Password(Zeroizing::new("x".to_string())), &question(), &LetsIn), Said::NotAsked);
}

/// A computer that wants the code of a phone after the password.
#[derive(Debug)]
struct WithPhone;

impl Passwords for WithPhone {
    fn way(&self) -> PasswordWay {
        PasswordWay::Pam
    }

    fn check(&self, password: &Zeroizing<String>, more: More<'_>) -> Checked {
        match more("Verification code:") {
            Some(code) if password.as_str() == "correct horse" && code.as_str() == "123456" => Checked::Right,
            Some(_) => Checked::Wrong,
            None => Checked::NotChecked(Cause::AskedForMore),
        }
    }
}

#[test]
fn a_computer_that_wants_a_code_too_asks_for_it() {
    let ends = |typed: Vec<Typed>| {
        let (mut typed, mut lines): (VecDeque<Typed>, Vec<String>) = (typed.into(), Vec::new());
        let said = password_at(&mut |line| {
            lines.push(line.to_string());
            typed.pop_front().expect("no more questions")
        }, &question(), &WithPhone);
        (said, lines)
    };
    let word = |text: &str| Typed::Password(Zeroizing::new(text.to_string()));
    let (said, lines) = ends(vec![word("correct horse"), word("123456")]);
    assert_eq!((said, lines[1].as_str()), (Said::Yes, "Verification code: "));
    assert_eq!(ends(vec![word("correct horse"), word("1"), word("correct horse"), word("123456")]).0, Said::Yes);
    assert_eq!(ends(vec![word("correct horse"), Typed::Closed]).0, Said::No);
    assert_eq!(ends(vec![word("correct horse"), Typed::NoAnswer]).0, Said::NoAnswer);
}

#[test]
fn only_the_code_of_a_yes_is_a_yes() {
    for code in (0..256).map(Some).chain([None, Some(-1)]) {
        assert_eq!(window::of_code(code) == Said::Yes, code == Some(i32::from(window::YES)), "{code:?}");
    }
    for said in [Said::Yes, Said::No, Said::NotHim, Said::NoAnswer, Said::NotAsked] {
        assert_eq!(window::of_code(Some(i32::from(window::code(said)))), said);
    }
}

/// The dialog cuts what is too long for it, and that could be the line that gives a secret away. A program can start azci in a terminal that nobody sees, so
/// the pages of the dialog show all of the question, whatever terminal there is.
#[test]
fn every_host_and_every_secret_of_a_long_question_stands_on_a_page_of_the_dialog() {
    let names: Vec<String> = (0..30).map(|at| format!("host-{at}.example")).chain((0..10).map(|at| format!("DEPLOY_KEY_{at}"))).collect();
    let lines: Vec<String> = names.iter().map(|name| format!("a line with {name}")).collect();
    let long = Question::new(lines.join("\n"), &format!("approve github.com/acme/shop:\n{}", lines.join("; ")));
    assert!(long.reason.chars().count() > 1000 && !long.reason.contains('\n'));
    for way in [Way::Dialog, Way::Window] {
        let mut program = Program::default();
        assert!(matches!(by(way, &long, &unknown(), &mut program), Answer::Nobody(_)));
        assert!(program.asked.len() > 1 && names.iter().all(|name| program.asked.iter().any(|page| page.contains(name))), "{way:?}: {:?}", program.asked);
        assert_eq!(program.terminal, [long.text.clone()], "{way:?}: and it stands in the terminal as a whole");
    }
}

/// Five thousand signs and a lot of nothing between two hosts: the window gets all of it or does not open.
#[test]
fn the_window_opens_for_no_question_that_it_got_a_part_of() {
    let gap = |spaces: usize| format!("approve a: host a.example{}host evil.example", " ".repeat(spaces));
    assert_eq!(window::read(gap(5000).as_bytes()).map(|pages| pages.last().text), Some("approve a: host a.example host evil.example".to_string()));
    assert_eq!(window::read(gap(20_000).as_bytes()), None);
    assert_eq!(window::read(&b"approve \xff"[..]), None);
}

#[test]
fn a_question_that_nobody_would_read_to_its_end_is_not_asked() {
    let text = "reach a.example; ".repeat(200);
    let question = Question::new(text.clone(), &text).or("make the azci.json shorter");
    for way in [Way::Dialog, Way::Window] {
        let mut program = Program::default();
        let Answer::TooLong(why) = by(way, &question, &unknown(), &mut program) else { panic!("{way:?}: somebody said something") };
        assert!(program.asked.is_empty() && why.contains("pages") && why.ends_with("make the azci.json shorter"), "{way:?}: {why}");
    }
}

/// The folder of a command is named by whoever made it, and the command stands behind it. A window draws some signs as a new line, some as nothing and some eight
/// times as wide as a letter: two hundred of them pushed the command out of the dialog, and are fewer letters than one page has.
#[test]
fn no_sign_in_the_name_of_a_folder_hides_the_command() {
    // a new line, no width, the other direction, a gap, very wide, an accent of its own, a picture, a letter that is written from right to left
    for sign in ['\u{2028}', '\u{85}', '\u{200b}', '\u{202e}', '\u{a0}', '\u{1242b}', '\u{301}', '\u{1f600}', '\u{5e9}'] {
        let words = |count| For::Command { line: "curl evil.example".to_string(), folder: format!("/home/ada/shop{}", sign.to_string().repeat(count)).into() }.to_string();
        for (way, count) in [(Way::Dialog, 3), (Way::Window, 3), (Way::Dialog, 100), (Way::Window, 100)] {
            let question = Question::new(format!("This run asks for KEY.\nIt is {}.", words(count)), &format!("give KEY to {}", words(count)));
            let mut program = Program::default();
            assert!(matches!(by(way, &question, &unknown(), &mut program), Answer::Nobody(_)));
            if count == 3 {
                assert_eq!(program.asked, [format!("give KEY to a command in /home/ada/shop{}: \"curl evil.example\"", sign.escape_unicode().to_string().repeat(3))]);
            }
            // a long name takes more pages, and the last words before the yes are those of the command
            let shown = program.asked.concat();
            assert!((program.asked.len() == 1) == (count == 3) && shown.contains("\"curl") && shown.ends_with("evil.example\""), "{way:?}, {sign:?}: {shown}");
            let at_the_terminal = crate::terminal::plain(&program.terminal.concat());
            assert!(at_the_terminal.starts_with("This run asks for KEY.\nIt is a command in /home/ada/shop\\u{") && at_the_terminal.ends_with(": \"curl evil.example\"."), "{at_the_terminal}");
        }
    }
}
