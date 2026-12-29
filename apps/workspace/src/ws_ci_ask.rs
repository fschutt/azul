//! The question before a CI job gets secrets (`AzWorkspace ci-secrets`): the person shows who he is, as in the window ([`crate::ws_proof`]).
//!
//! Somebody has to sit at the terminal that the run was started in. Without one the job gets nothing, at once: a run that nobody watches does
//! not wait for an answer. Linux asks for the password there, and the other systems open their own dialog.

use std::{
    io::Write,
    time::{Duration, Instant},
};

use azci::keeper::{Asker, For};
use azul::{
    biometric::BiometricResult,
    prelude::*,
    time::{Duration as Interval, SystemTimeDiff},
};
use azworkspace_core::{
    local_account::{Checked, OfTheSystem, Passwords, Way},
    local_account_terminal::{Terminal, Typed},
    words::Words,
};

use crate::ws_look;

/// The question waits this long.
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

/// What the person reads before the yes. Another program of the same account can ask at the same moment, so the names alone are not enough. It can say of
/// itself that it is a run of yours too: the question names the program, and says whose word the rest is.
#[derive(Clone, Debug)]
pub(crate) struct Asked {
    /// The names of the secrets, with the repository, the environment and the store that they are of.
    pub(crate) names: String,
    /// What the program says that they are for.
    pub(crate) purpose: For,
    pub(crate) asker: Asker,
}

impl Asked {
    fn words(&self) -> Words {
        let words = match &self.purpose {
            For::NotSaid => Words::new("azworkspace-ci-secrets-reason"),
            // in quotes, with every sign that is not shown written out
            For::Command { line, folder } => Words::new("azworkspace-ci-secrets-command").arg("command", format!("{line:?}")).arg("folder", folder.display().to_string()),
            For::Workflow { what, repository } => Words::new("azworkspace-ci-secrets-workflow").arg("what", what.clone()).arg("repository", repository.clone()),
        };
        let program = match &self.asker {
            Asker::Program(_) => self.asker.to_string(),
            Asker::NotKnown => ws_look::say(&Words::new("azworkspace-ci-secrets-no-program")),
        };
        words.arg("names", self.names.clone()).arg("program", program)
    }

    /// The same for the terminal, in the language of azci.
    fn line(&self) -> String {
        format!("{}{} asks for {}. It says that this is {}. Password of this computer: ", azci::keeper::SAYS, self.asker, self.names, self.purpose)
    }
}

/// Does `then` once the person has shown himself. Where the system opens the dialog, the program ends with the answer.
pub(crate) fn first(terminal: Option<Terminal>, asked: &Asked, then: Then) -> End {
    #[cfg(feature = "test-hooks")]
    if let Some(person) = Stand::of_the_test() {
        return match person {
            Stand::SaysYes => then(),
            Stand::IsAway => End::Nobody,
        };
    }
    let Some(mut terminal) = terminal else { return End::Nobody };
    match OfTheSystem.way() {
        Way::Pam => match by_password(&mut terminal, asked, &OfTheSystem) {
            End::Given => then(),
            no => no,
        },
        // a dialog of the system is on every other one
        Way::None if cfg!(target_os = "linux") => End::CannotAsk,
        Way::None => by_system(asked, then),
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

/// [`End::Given`]: the password of the local account was right.
fn by_password(terminal: &mut Terminal, asked: &Asked, passwords: &dyn Passwords) -> End {
    let question = asked.line();
    for _ in 0..MOST_TRIES {
        let password = match terminal.ask_hidden(&question, PATIENCE) {
            Typed::Password(password) => password,
            Typed::Closed => return End::SaidNo,
            Typed::NoAnswer => return End::NoAnswer,
            Typed::Broken => return End::CannotAsk,
        };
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

fn by_system(asked: &Asked, then: Then) -> End {
    let asking = Asking { why: asked.words(), since: Instant::now(), then: Some(then) };
    let mut config = AppConfig::create().with_theme("flora");
    let _words = crate::l10n::register(&mut config);
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = "AzWorkspace".into();
    window.window_state.size.dimensions = LogicalSize::create(460.0, 140.0);
    window.create_callback = Some(Callback::create(on_open)).into();
    azlin_app_identity::this_app!().create_app(RefAny::new(asking), config).run(window);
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
