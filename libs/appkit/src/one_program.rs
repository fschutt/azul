//! One program at a time works on a data folder. Two would write over each other: each keeps a whole list in its memory and writes it
//! back. A second one asks the first to come to the front, and ends.
//!
//! The system's file lock says who has the folder ([`begin`]); it is free again when the program ends, however that happens. The question
//! is a file beside the lock, which the first program takes away: that is its answer.

use std::{
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// How long the first program has for its answer.
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
/// How often the second one looks for it.
const LOOK: Duration = Duration::from_millis(50);

/// This program has the folder, as long as this lives.
#[derive(Debug)]
pub struct Holder {
    _lock: File,
    question: PathBuf,
}

impl Holder {
    /// Whether another program has asked for the window since the last look. Asking is answering: it ends then.
    #[must_use]
    pub fn is_asked(&self) -> bool {
        std::fs::remove_file(&self.question).is_ok()
    }
}

/// What became of the wish to work on a folder.
#[derive(Debug)]
#[must_use]
pub enum Start {
    First(Holder),
    /// Another program has the folder, and comes to the front.
    IsOpen,
    /// Another program has the folder and does not answer.
    Hangs,
    /// The folder takes no lock (a network disk): nothing says who else works on it.
    Unguarded(std::io::Error),
}

/// Asks for the files of the app `app` (a name of its own: "chat") in the data folder `root`.
pub fn begin(root: &Path, app: &str) -> Start {
    begin_within(root, app, ANSWERS_WITHIN)
}

fn begin_within(root: &Path, app: &str, answers_within: Duration) -> Start {
    let question = root.join(format!(".{app}.to-front"));
    let lock = match open(root, app) {
        Ok(file) => file,
        Err(e) => return Start::Unguarded(e),
    };
    match lock.try_lock() {
        Ok(()) => {
            let holder = Holder { _lock: lock, question };
            let _ = holder.is_asked(); // drop: a question to a program that ended before its answer is not one to this one
            Start::First(holder)
        }
        Err(TryLockError::Error(e)) => Start::Unguarded(e),
        Err(TryLockError::WouldBlock) => ask(lock, question, answers_within),
    }
}

fn open(root: &Path, app: &str) -> std::io::Result<File> {
    azul_storage::durable::create_private_dirs(root)?;
    File::options().write(true).create(true).truncate(false).open(root.join(format!(".{app}.lock")))
}

/// Asks the program that has the folder to come to the front. One that is just ending leaves the folder to this one.
fn ask(lock: File, question: PathBuf, answers_within: Duration) -> Start {
    if File::create(&question).is_err() {
        return Start::Hangs;
    }
    let asked = Instant::now();
    while asked.elapsed() < answers_within {
        std::thread::sleep(LOOK);
        if !question.exists() {
            return Start::IsOpen;
        }
        if lock.try_lock().is_ok() {
            let holder = Holder { _lock: lock, question };
            let _ = holder.is_asked(); // drop: this program's own question
            return Start::First(holder);
        }
    }
    // It is taken back: a program that wakes up later does not jump to the front. When that finds nothing, the answer came just now.
    match std::fs::remove_file(&question) {
        Ok(()) => Start::Hangs,
        Err(_) => Start::IsOpen,
    }
}

/// What an app does before it reads its data folder: this program ends here when another one has the files of `name` (what the window is
/// called, "AzChat") there already. The [`Holder`] goes into [`watch`]. Nothing on a phone, where the system starts an app once. The
/// words of the start are set already ([`crate::l10n::register`]).
#[cfg(feature = "azul")]
#[must_use]
pub fn hold_or_end(name: &str, root: &Path, app: &str) -> Option<Holder> {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return None;
    }
    match begin(root, app) {
        Start::First(holder) => Some(holder),
        Start::IsOpen => {
            println!("{name} is open already: its window comes to the front");
            std::process::exit(0);
        }
        Start::Hangs => {
            eprintln!("{name} is open already and does not answer ({})", root.display());
            if !crate::headless::is_headless() {
                let words = crate::l10n::t_args("kit-open-and-hangs", &[("app", crate::l10n::Arg::from(name))]);
                azul::dialog::MsgBox::ok(name, words.as_str(), azul::dialog::MsgBoxIcon::Warning);
            }
            std::process::exit(1);
        }
        Start::Unguarded(e) => {
            eprintln!("[appkit] {name}: {} takes no lock ({e}): a second {name} on it would write over this one", root.display());
            None
        }
    }
}

/// Keeps the folder until the app ends, and brings the window to the front when a second program asks for it.
#[cfg(feature = "azul")]
pub fn watch(holder: Holder, info: &mut azul::callbacks::CallbackInfo) {
    use azul::{
        callbacks::RefAny,
        task::{Timer, TimerId},
        time::{Duration as AzDuration, SystemTimeDiff},
    };
    let timer = Timer::create(RefAny::new(holder), look, info.get_system_time_fn())
        .with_interval(AzDuration::System(SystemTimeDiff::from_millis(ASKED_EVERY_MS)));
    info.add_timer(TimerId::unique(), timer);
}

/// How often the first program looks whether it is asked, ms.
#[cfg(feature = "azul")]
const ASKED_EVERY_MS: u64 = 500;

#[cfg(feature = "azul")]
extern "C" fn look(mut holder: azul::callbacks::RefAny, mut info: azul::callbacks::TimerCallbackInfo) -> azul::callbacks::TimerCallbackReturn {
    if holder.downcast_ref::<Holder>().is_some_and(|holder| holder.is_asked()) {
        info.callback_info.raise_window();
    }
    azul::callbacks::TimerCallbackReturn::continue_unchanged()
}

#[cfg(test)]
#[path = "one_program_test.rs"]
mod one_program_test;
