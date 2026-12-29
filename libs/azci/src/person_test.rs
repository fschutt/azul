use std::collections::VecDeque;

use azlin_local_account::Cause;
use azlin_secrets::Zeroizing;

use super::*;

/// A program that runs as the user: it has a terminal, types what it is asked to type, and says about itself what helps it.
#[derive(Default)]
struct Program {
    asked: Vec<String>,
    terminal: Option<Vec<String>>,
}

/// It knows no password.
#[derive(Debug)]
struct Account;

impl Passwords for Account {
    fn way(&self) -> PasswordWay {
        PasswordWay::Pam
    }

    fn check(&self, password: &Zeroizing<String>) -> Checked {
        if password.as_str() == "correct horse" { Checked::Right } else { Checked::Wrong }
    }
}

impl Means for Program {
    fn show(&mut self, text: &str) -> OnTerminal {
        assert!(self.asked.is_empty(), "the dialog is open already");
        match &mut self.terminal {
            Some(terminal) => {
                terminal.push(text.to_string());
                OnTerminal::Shown
            }
            None => OnTerminal::NoTerminal,
        }
    }

    fn dialog(&mut self, reason: &str) -> Said {
        self.asked.push(reason.to_string());
        Said::NoAnswer
    }

    fn window(&mut self, reason: &str) -> Said {
        self.dialog(reason)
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
        fn check(&self, _: &Zeroizing<String>) -> Checked {
            Checked::NotChecked(Cause::NotAskedForIt)
        }
    }
    assert_eq!(password_at(&mut |_| Typed::Password(Zeroizing::new("x".to_string())), &question(), &LetsIn), Said::NotAsked);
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

#[test]
fn a_reason_is_one_line_and_says_when_it_is_cut() {
    let long = Question::new(String::new(), &format!("approve a:\n{}", "host b; ".repeat(100)));
    assert!(!long.reason.contains('\n') && long.reason.ends_with("(all of it is in the terminal)") && long.reason.chars().count() < 350, "{}", long.reason);
}

/// The dialog cuts a long question. What it leaves out could be the line that gives a secret away.
#[test]
fn a_dialog_opens_only_when_all_of_the_question_stands_somewhere() {
    let text = format!("github.com/acme/shop\n{}  send the secret DEPLOY_KEY to evil.example", "  the job a of ci.yml: reach a.example\n".repeat(40));
    let long = Question::new(text.clone(), &text);
    assert!(long.in_dialog == InDialog::Beginning && !long.reason.contains("evil.example"), "{}", long.reason);
    for way in [Way::Dialog, Way::Window] {
        let mut program = Program::default();
        let Answer::Nobody(why) = by(way, &long, &unknown(), &mut program) else { panic!("{way:?}: somebody said something") };
        assert!(program.asked.is_empty() && why.contains("at a terminal"), "{way:?}: {why}");
        let mut program = Program { terminal: Some(Vec::new()), ..Program::default() };
        assert!(matches!(by(way, &long, &unknown(), &mut program), Answer::Nobody(_)));
        assert_eq!((program.asked.len(), program.terminal), (1, Some(vec![text.clone()])), "{way:?}");
    }
    assert_eq!(question().in_dialog, InDialog::Whole);
}
