//! The question before a CI job gets secrets (`AzWorkspace ci-secrets`): the person shows who he is, as in the window ([`crate::ws_proof`]).
//!
//! Somebody has to sit at the terminal that the run was started in. Without one the job gets nothing, at once: a run that nobody watches does
//! not wait for an answer. Linux asks for the password there, and the other systems open their own dialog.

use std::{
    fs::File,
    io::{BufRead, BufReader, Write},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use azul::{
    biometric::BiometricResult,
    prelude::*,
    time::{Duration as Interval, SystemTimeDiff},
};
use azworkspace_core::{
    local_account::{Checked, OfTheSystem, Passwords, Way},
    secret_stores::Zeroizing,
    words::Words,
};

use crate::ws_look;

/// The dialog of the system waits this long.
const PATIENCE: Duration = Duration::from_secs(120);
/// So many wrong passwords.
const MOST_TRIES: usize = 3;

/// How a question of azci ended.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum End {
    /// The values went to azci.
    Given,
    /// The run has no terminal, so nobody sits there.
    Nobody,
    /// This computer has no way to ask.
    CannotAsk,
    SaidNo,
    NotHim,
    NoAnswer,
    /// The secrets go to a program and not onto a screen.
    ToATerminal,
    /// The person showed himself or had not to, and there was another reason.
    NotGiven(String),
}

impl End {
    /// What azci reads after its [`azci::keeper::SAYS`]; `None`: it has the values.
    fn why(&self) -> Option<&str> {
        match self {
            End::Given => None,
            End::Nobody => Some("nobody is there to confirm that the job gets its secrets: start the run in a terminal"),
            End::CannotAsk => Some("this computer cannot ask for your password, so the job gets no secrets"),
            End::SaidNo => Some("the question about the secrets was closed"),
            End::NotHim => Some("fingerprint or password was not accepted, so the job gets no secrets"),
            End::NoAnswer => Some("nobody answered the question about the secrets"),
            End::ToATerminal => Some("the secrets go to azci and not to a terminal"),
            End::NotGiven(why) => Some(why),
        }
    }

    /// The exit code, after the reason went to stderr.
    pub(crate) fn code(&self) -> i32 {
        let _sent = std::io::stdout().flush();
        self.why().map_or(0, |why| {
            eprintln!("{}{why}", azci::keeper::SAYS);
            1
        })
    }
}

/// What is done after the yes.
pub(crate) type Then = Box<dyn FnOnce() -> End>;

/// The terminal of the run. A pipe in front of this program is none.
pub(crate) fn terminal() -> Option<File> {
    let name = if cfg!(windows) { "CONIN$" } else { "/dev/tty" };
    File::options().read(true).write(true).open(name).ok()
}

/// Does `then` once the person has shown himself. Where the system opens the dialog, the program ends with the answer.
pub(crate) fn first(terminal: Option<File>, names: &[String], then: Then) -> End {
    #[cfg(feature = "test-hooks")]
    if let Some(person) = Stand::of_the_test() {
        return match person {
            Stand::SaysYes => then(),
            Stand::IsAway => End::Nobody,
        };
    }
    let Some(terminal) = terminal else { return End::Nobody };
    match OfTheSystem.way() {
        Way::Pam => match by_password(terminal, names, &OfTheSystem) {
            End::Given => then(),
            no => no,
        },
        // a dialog of the system is on every other one
        Way::None if cfg!(target_os = "linux") => End::CannotAsk,
        Way::None => by_system(names, then),
    }
}

/// The person of a test (`scripts/ci/workspace_ci_secrets.sh`). A build for users has none, whatever its variables say.
#[cfg(feature = "test-hooks")]
enum Stand {
    SaysYes,
    IsAway,
}

#[cfg(feature = "test-hooks")]
impl Stand {
    fn of_the_test() -> Option<Stand> {
        match std::env::var("AZWORKSPACE_TEST_PERSON").ok()?.as_str() {
            "yes" => Some(Stand::SaysYes),
            _ => Some(Stand::IsAway),
        }
    }
}

/// The terminal shows nothing of what is typed, as long as this is there.
struct Hidden(File);

impl Hidden {
    fn set(terminal: &File, to: &str) -> bool {
        terminal.try_clone().is_ok_and(|tty| Command::new("stty").arg(to).stdin(Stdio::from(tty)).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success()))
    }

    fn of(terminal: &File) -> Option<Hidden> {
        let kept = terminal.try_clone().ok()?;
        Hidden::set(terminal, "-echo").then_some(Hidden(kept))
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        let _shown = Hidden::set(&self.0, "echo");
    }
}

/// [`End::Given`]: the password of the local account was right.
fn by_password(mut terminal: File, names: &[String], passwords: &dyn Passwords) -> End {
    let (Some(_hidden), Ok(typed)) = (Hidden::of(&terminal), terminal.try_clone()) else { return End::CannotAsk };
    let mut typed = BufReader::new(typed);
    for _ in 0..MOST_TRIES {
        if write!(terminal, "{}a CI job asks for {}. Password of this computer: ", azci::keeper::SAYS, names.join(", ")).is_err() {
            return End::CannotAsk;
        }
        let mut line = Zeroizing::new(String::new());
        let read = typed.read_line(&mut line);
        let _next_line = writeln!(terminal);
        let password = Zeroizing::new(line.trim_end_matches(['\r', '\n']).to_string());
        if read.is_err() || password.is_empty() {
            return End::SaidNo;
        }
        match passwords.check(&password) {
            Checked::Right => return End::Given,
            Checked::Wrong => {}
            Checked::LockedOut => return End::NotHim,
            Checked::NotChecked(_) => return End::CannotAsk,
        }
    }
    End::NotHim
}

// ---- the dialog of the system, which opens from a window ----

struct Asking {
    why: Words,
    since: Instant,
    then: Option<Then>,
}

fn by_system(names: &[String], then: Then) -> End {
    let asking = Asking { why: Words::new("azworkspace-ci-secrets-reason").arg("names", names.join(", ")), since: Instant::now(), then: Some(then) };
    let mut config = AppConfig::create().with_theme("flora");
    let _words = crate::l10n::register(&mut config);
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = "AzWorkspace".into();
    window.window_state.size.dimensions = LogicalSize::create(460.0, 140.0);
    window.create_callback = Some(Callback::create(on_open)).into();
    App::create(RefAny::new(asking), config).run(window);
    // the window was closed without an answer
    End::SaidNo
}

fn ends(end: &End) -> ! {
    std::process::exit(end.code())
}

extern "C" fn layout(mut data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let why = data.downcast_ref::<Asking>().map(|asking| ws_look::say(&asking.why)).unwrap_or_default();
    Dom::create_body()
        .with_css("padding: 24px;")
        .with_child(Dom::create_p_with_text(why.as_str()))
        .with_callback(EventFilter::Window(WindowEventFilter::BiometricResult), data.clone(), on_answer)
        .with_callback(EventFilter::Window(WindowEventFilter::CloseRequested), data, on_close)
}

extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(why) = data.downcast_ref::<Asking>().map(|asking| asking.why.clone()) else { return Update::DoNothing };
    crate::ws_person::ask(&mut info, &why);
    let timer = Timer::create(data, on_wait, info.get_system_time_fn()).with_interval(Interval::System(SystemTimeDiff::from_millis(500)));
    info.add_timer(TimerId::unique(), timer);
    Update::RefreshDom
}

extern "C" fn on_answer(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some(result) = info.get_biometric_result().into_option() else { return Update::DoNothing };
    let Some(then) = data.downcast_mut::<Asking>().and_then(|mut asking| asking.then.take()) else { return Update::DoNothing };
    ends(&match result {
        BiometricResult::Authenticated | BiometricResult::FellBackToPasscode => then(),
        BiometricResult::Unavailable | BiometricResult::NotEnrolled | BiometricResult::Error => End::CannotAsk,
        BiometricResult::Cancelled => End::SaidNo,
        BiometricResult::Failed | BiometricResult::LockedOut => End::NotHim,
    })
}

extern "C" fn on_close(_: RefAny, _: CallbackInfo) -> Update {
    ends(&End::SaidNo)
}

extern "C" fn on_wait(mut data: RefAny, _: TimerCallbackInfo) -> TimerCallbackReturn {
    if data.downcast_ref::<Asking>().is_some_and(|asking| asking.since.elapsed() >= PATIENCE) {
        ends(&End::NoAnswer);
    }
    TimerCallbackReturn::continue_unchanged()
}

#[cfg(test)]
#[path = "ws_ci_ask_test.rs"]
mod ws_ci_ask_test;
