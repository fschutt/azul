//! One program at a time works on a data folder. Two would write over each other: each keeps a whole list in its memory and writes it
//! back. A second one asks the first to come to the front, and ends.
//!
//! The system's file lock says who has the folder ([`begin`]); it is free again when the program ends, however that happens. The question
//! is a file beside the lock, which the first program takes away: that is its answer. The file can hold a wish: what the second program was
//! started for (`AzWorkspace --deploy FOLDER`), and the first one does it.

use std::{
    fs::{File, TryLockError},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// How long the first program has for its answer.
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
/// How often the second one looks for it.
const LOOK: Duration = Duration::from_millis(50);

/// The most bytes of a wish.
const WISH_MAX: u64 = 16 * 1024;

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
        self.asked().is_some()
    }

    /// The same with the wish of the other program: empty when the window only comes to the front.
    #[must_use]
    pub fn asked(&self) -> Option<String> {
        let mut wish = Vec::new();
        let read = File::open(&self.question).ok()?.take(WISH_MAX).read_to_end(&mut wish);
        std::fs::remove_file(&self.question).ok()?;
        // drop: a wish that cannot be read, or is no text, still brings the window to the front
        Some(read.ok().and_then(|_| String::from_utf8(wish).ok()).unwrap_or_default())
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
    begin_within(root, app, "", ANSWERS_WITHIN)
}

/// The same for a program that was started to do something: a program that has the folder already gets `wish` and does it.
pub fn begin_with(root: &Path, app: &str, wish: &str) -> Start {
    begin_within(root, app, wish, ANSWERS_WITHIN)
}

fn begin_within(root: &Path, app: &str, wish: &str, answers_within: Duration) -> Start {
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
        Err(TryLockError::WouldBlock) => ask(lock, question, wish, answers_within),
    }
}

fn open(root: &Path, app: &str) -> std::io::Result<File> {
    azul_storage::durable::create_private_dirs(root)?;
    File::options().write(true).create(true).truncate(false).open(root.join(format!(".{app}.lock")))
}

/// Asks the program that has the folder to come to the front. One that is just ending leaves the folder to this one.
fn ask(lock: File, question: PathBuf, wish: &str, answers_within: Duration) -> Start {
    // It is there with all of the wish, or not at all: the first program may look at any moment.
    let written = question.with_extension(format!("to-front-{}", std::process::id()));
    if std::fs::write(&written, wish).and_then(|()| std::fs::rename(&written, &question)).is_err() {
        let _ = std::fs::remove_file(&written); // drop: a file that was not made is not there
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
    hold_or_hand_over(name, root, app, "")
}

/// The same for a program that was started to do something: the one that has the files gets `wish` ([`watch_wishes`]).
#[cfg(feature = "azul")]
#[must_use]
pub fn hold_or_hand_over(name: &str, root: &Path, app: &str, wish: &str) -> Option<Holder> {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return None;
    }
    match begin_with(root, app, wish) {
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

/// What an app does with the wish of a second program: its own state, the window, the wish.
#[cfg(feature = "azul")]
pub type OnWish = fn(&mut azul::callbacks::RefAny, &mut azul::callbacks::CallbackInfo, &str) -> azul::callbacks::Update;

/// What the timer keeps.
#[cfg(feature = "azul")]
struct Watched {
    holder: Holder,
    wishes: Option<(azul::callbacks::RefAny, OnWish)>,
}

/// Keeps the folder until the app ends, and brings the window to the front when a second program asks for it.
#[cfg(feature = "azul")]
pub fn watch(holder: Holder, info: &mut azul::callbacks::CallbackInfo) {
    watch_with(Watched { holder, wishes: None }, info);
}

/// The same for an app that takes wishes: `on_wish` gets `app` and what the second program was started for.
#[cfg(feature = "azul")]
pub fn watch_wishes(holder: Holder, info: &mut azul::callbacks::CallbackInfo, app: azul::callbacks::RefAny, on_wish: OnWish) {
    watch_with(Watched { holder, wishes: Some((app, on_wish)) }, info);
}

#[cfg(feature = "azul")]
fn watch_with(watched: Watched, info: &mut azul::callbacks::CallbackInfo) {
    use azul::{
        callbacks::RefAny,
        task::{Timer, TimerId},
        time::{Duration as AzDuration, SystemTimeDiff},
    };
    let timer = Timer::create(RefAny::new(watched), look, info.get_system_time_fn())
        .with_interval(AzDuration::System(SystemTimeDiff::from_millis(ASKED_EVERY_MS)));
    info.add_timer(TimerId::unique(), timer);
}

/// How often the first program looks whether it is asked, ms.
#[cfg(feature = "azul")]
const ASKED_EVERY_MS: u64 = 500;

#[cfg(feature = "azul")]
extern "C" fn look(mut watched: azul::callbacks::RefAny, mut info: azul::callbacks::TimerCallbackInfo) -> azul::callbacks::TimerCallbackReturn {
    use azul::callbacks::{TimerCallbackReturn, Update};
    let asked = watched.downcast_ref::<Watched>().and_then(|watched| Some((watched.holder.asked()?, watched.wishes.clone())));
    let Some((wish, wishes)) = asked else {
        return TimerCallbackReturn::continue_unchanged();
    };
    info.callback_info.raise_window();
    let after = match wishes {
        Some((mut app, on_wish)) if !wish.is_empty() => on_wish(&mut app, &mut info.callback_info, &wish),
        Some(_) | None => Update::DoNothing,
    };
    match after {
        Update::DoNothing => TimerCallbackReturn::continue_unchanged(),
        Update::RefreshDom | Update::RefreshDomAllWindows => TimerCallbackReturn::continue_and_refresh_dom(),
    }
}

#[cfg(test)]
#[path = "one_program_test.rs"]
mod one_program_test;
