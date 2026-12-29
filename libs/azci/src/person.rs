//! The yes of a person: before an azci.json is approved, before the commit of an action is taken that its tag did not name before, before a secret goes to
//! a job that no approval covers, and before one is shown.
//!
//! A program that runs as the same user can make a terminal, type into it and leave out every variable that an agent has. So the answer is one that
//! such a program does not have: the dialog of the system (macOS, and Windows from a build with a window), or the password of the account (Linux).
//! A computer that has neither takes a typed "yes". That is weaker, and the question says so ([`Weaker`]): then a known agent is not asked at all.
//!
//! The question comes at the moment of such a yes. azci starts, lists and runs jobs without one.

use std::{fmt, io::Write, time::Duration};

use azlin_local_account::{
    dialog::{self, Said},
    has_password,
    terminal::{Terminal, Typed},
    Checked, HasPassword, OfTheSystem, Passwords, Way as PasswordWay,
};

use crate::{agent::Caller, textfmt::one_line};

/// A question waits so long.
const PATIENCE: Duration = Duration::from_secs(120);
/// So many wrong passwords.
const MOST_TRIES: usize = 3;
/// The dialog of the system shows no more than a few lines.
const MOST_REASON_CHARS: usize = 300;

/// How much of a question the dialog of the system shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum InDialog {
    Whole,
    /// It is too long. The rest is on the terminal only.
    Beginning,
}

/// What a person is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// All of it, for the terminal.
    pub text: String,
    /// The same in one sentence that begins with a verb, for the dialog of the system.
    pub reason: String,
    pub in_dialog: InDialog,
}

impl Question {
    /// A reason that is too long for the dialog says so at its end.
    pub fn new(text: String, reason: &str) -> Question {
        let line = one_line(reason, usize::MAX);
        if line.chars().count() > MOST_REASON_CHARS {
            let reason = format!("{}... (all of it is in the terminal)", line.chars().take(MOST_REASON_CHARS).collect::<String>());
            Question { text, reason, in_dialog: InDialog::Beginning }
        } else {
            Question { text, reason: line, in_dialog: InDialog::Whole }
        }
    }
}

/// What came of it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum Answer {
    Yes,
    No,
    /// Nobody was asked, or nobody showed himself, and why.
    Nobody(String),
}

/// Asks a [`Question`].
pub type Ask<'a> = &'a mut dyn FnMut(&Question) -> Answer;

/// Why a computer takes a typed "yes".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weaker {
    /// Whoever uses this account comes in with a key.
    NoPassword,
    /// This azci has no window, and the system has no other way.
    NoDialog,
}

impl fmt::Display for Weaker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let why = match self {
            Weaker::NoPassword => "this account has no password to ask for",
            Weaker::NoDialog => "this computer has no dialog to ask with",
        };
        write!(f, "{why}: every program of this account can type the yes too")
    }
}

/// How this computer asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// The dialog of macOS.
    Dialog,
    /// The password of the account, at the terminal.
    Password,
    /// The dialog of the system, which opens from a window of azci.
    Window,
    Typed(Weaker),
}

impl Way {
    /// Only the system and the build of azci decide it. A variable or a file of this user, which a program could set, is left out on purpose.
    pub fn of_this_computer() -> Way {
        if dialog::is_on_this_system() {
            return Way::Dialog;
        }
        match (OfTheSystem.way(), has_password()) {
            (PasswordWay::Pam, HasPassword::Yes | HasPassword::NotKnown) => Way::Password,
            (PasswordWay::Pam, HasPassword::No) => Way::Typed(Weaker::NoPassword),
            (PasswordWay::None, _) if cfg!(all(windows, feature = "gui")) => Way::Window,
            (PasswordWay::None, _) => Way::Typed(Weaker::NoDialog),
        }
    }
}

/// Whether a question stands on the terminal of the run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[must_use]
pub enum OnTerminal {
    Shown,
    /// The run has none, or it takes nothing.
    NoTerminal,
}

/// The ways of a computer to its person.
trait Means {
    /// Writes the whole question to the terminal, before a dialog opens that shows one sentence of it.
    fn show(&mut self, text: &str) -> OnTerminal;
    fn dialog(&mut self, reason: &str) -> Said;
    fn window(&mut self, reason: &str) -> Said;
    /// `None`: there is no terminal.
    fn password(&mut self, question: &Question) -> Option<Said>;
    fn typed(&mut self, text: &str) -> Option<bool>;
}

/// Asks the person at this computer. `caller`: who called azci, as far as it says so.
fn ask(question: &Question, caller: &Caller) -> Answer {
    #[cfg(feature = "test-hooks")]
    if let Some(answer) = of_the_test() {
        return answer;
    }
    by(Way::of_this_computer(), question, caller, &mut Here)
}

/// [`ask`] for the caller of this process.
pub fn asks(question: &Question) -> Answer {
    ask(question, &crate::agent::strict_caller())
}

/// The person of a test run (`secrets-smoke.sh`). A build for users has none, whatever its variables say.
#[cfg(feature = "test-hooks")]
fn of_the_test() -> Option<Answer> {
    std::env::var("AZCI_TEST_PERSON").ok().map(|word| if word == "yes" { Answer::Yes } else { Answer::Nobody("nobody is there".to_string()) })
}

/// Whether the person can read all of the question before the dialog takes the yes.
fn is_readable(question: &Question, means: &mut dyn Means) -> Result<(), Answer> {
    match (means.show(&question.text), question.in_dialog) {
        (OnTerminal::Shown, _) | (OnTerminal::NoTerminal, InDialog::Whole) => Ok(()),
        (OnTerminal::NoTerminal, InDialog::Beginning) => Err(Answer::Nobody("this question is longer than the dialog of this computer shows: start this at a terminal, where all of it stands".to_string())),
    }
}

fn by(way: Way, question: &Question, caller: &Caller, means: &mut dyn Means) -> Answer {
    let nobody = |why: &str| Answer::Nobody(why.to_string());
    let said = match way {
        Way::Dialog | Way::Window => {
            if let Err(unread) = is_readable(question, means) {
                return unread;
            }
            if way == Way::Dialog { means.dialog(&question.reason) } else { means.window(&question.reason) }
        }
        Way::Password => match means.password(question) {
            Some(said) => said,
            None => return nobody("a person confirms this at a terminal"),
        },
        Way::Typed(_) if caller.is_agent() => return nobody("a person confirms this at a terminal"),
        Way::Typed(weaker) => {
            return match means.typed(&format!("{}\n{weaker}\nAllow this? Type yes:", question.text)) {
                Some(true) => Answer::Yes,
                Some(false) => Answer::No,
                None => nobody("a person confirms this at a terminal"),
            }
        }
    };
    match said {
        Said::Yes => Answer::Yes,
        Said::No => Answer::No,
        Said::NotHim => nobody("the fingerprint or the password was not accepted"),
        Said::NoAnswer => nobody("nobody answered the question"),
        Said::NotAsked => nobody("this computer could not ask: confirm it at its own screen"),
    }
}

/// This computer.
struct Here;

impl Means for Here {
    fn show(&mut self, text: &str) -> OnTerminal {
        crate::secrets::show_on_the_terminal(text)
    }

    fn dialog(&mut self, reason: &str) -> Said {
        dialog::ask(reason, PATIENCE)
    }

    fn window(&mut self, reason: &str) -> Said {
        window::ask(reason)
    }

    fn password(&mut self, question: &Question) -> Option<Said> {
        let mut terminal = Terminal::of_this_run()?;
        let text = Question { text: crate::terminal::plain(&question.text), ..question.clone() };
        Some(password_at(&mut |line| terminal.ask_hidden(line, PATIENCE), &text, &OfTheSystem))
    }

    fn typed(&mut self, text: &str) -> Option<bool> {
        crate::secrets::ask_on_the_terminal(text)
    }
}

/// Asks for the password a few times. `ask` shows a line and takes what is typed.
fn password_at(ask: &mut dyn FnMut(&str) -> Typed, question: &Question, passwords: &dyn Passwords) -> Said {
    let mut line = format!("{}\r\nAllow this? Password of this computer: ", question.text.replace('\n', "\r\n"));
    for _ in 0..MOST_TRIES {
        let password = match ask(&line) {
            Typed::Password(password) => password,
            Typed::Closed => return Said::No,
            Typed::NoAnswer => return Said::NoAnswer,
            Typed::Broken => return Said::NotAsked,
        };
        match passwords.check(&password) {
            Checked::Right => return Said::Yes,
            Checked::Wrong => line = "Password of this computer: ".to_string(),
            Checked::LockedOut => return Said::NotHim,
            Checked::NotChecked(_) => return Said::NotAsked,
        }
    }
    Said::NotHim
}

/// The dialog that opens from a window of azul. The window ends its process, so it gets one of its own: `azci __person`, with the reason on its stdin.
pub mod window {
    use std::{
        io::Read,
        process::{Command, Stdio},
    };

    use super::{Said, Write};

    /// The exit codes of the process: none of them is one that a program ends with by chance.
    pub const YES: u8 = 71;
    pub const NO: u8 = 72;
    pub const NOT_HIM: u8 = 73;
    pub const NO_ANSWER: u8 = 74;
    pub const NOT_ASKED: u8 = 75;
    const MOST_REASON_BYTES: u64 = 4096;

    pub fn code(said: Said) -> u8 {
        match said {
            Said::Yes => YES,
            Said::No => NO,
            Said::NotHim => NOT_HIM,
            Said::NoAnswer => NO_ANSWER,
            Said::NotAsked => NOT_ASKED,
        }
    }

    pub fn of_code(code: Option<i32>) -> Said {
        let is = |known: u8| code == Some(i32::from(known));
        [Said::Yes, Said::No, Said::NotHim, Said::NoAnswer].into_iter().find(|said| is(self::code(*said))).unwrap_or(Said::NotAsked)
    }

    pub fn ask(reason: &str) -> Said {
        let Ok(program) = std::env::current_exe() else { return Said::NotAsked };
        let Ok(mut child) = Command::new(program).arg("__person").stdin(Stdio::piped()).stdout(Stdio::null()).spawn() else { return Said::NotAsked };
        let told = child.stdin.take().is_some_and(|mut to| to.write_all(reason.as_bytes()).is_ok());
        match child.wait() {
            Ok(status) if told => of_code(status.code()),
            Ok(_) | Err(_) => Said::NotAsked,
        }
    }

    /// `azci __person`
    pub fn command() -> u8 {
        let mut reason = String::new();
        let is_read = std::io::stdin().take(MOST_REASON_BYTES).read_to_string(&mut reason).is_ok();
        code(if is_read { crate::keychain::person_at_the_window(reason) } else { Said::NotAsked })
    }
}

#[cfg(test)]
#[path = "person_test.rs"]
mod tests;
