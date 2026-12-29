//! One program at a time works on a data folder. Two would write over each other: each keeps a whole list in its memory and writes it
//! back. A second one asks the first to come to the front, and ends.
//!
//! The system's file lock says who has the folder ([`begin`]); it is free again when the program ends, however that happens. The question
//! is a file beside the lock, one for each program that asks, and the first program takes it away: that is its answer. The file can hold a
//! wish: what the second program was started for (`AzWorkspace --deploy FOLDER`), and the first one does it.

use std::{
    fs::{File, TryLockError},
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use azul_storage::durable;

/// How long the first program has for its answer.
const ANSWERS_WITHIN: Duration = Duration::from_secs(5);
/// How often the second one looks for it.
const LOOK: Duration = Duration::from_millis(50);

/// A question that is older than this has nobody who waits for its answer.
const FORGOTTEN: Duration = Duration::from_secs(60);

/// The most bytes of a wish: the longest path of any system has room in it.
const WISH_MAX: usize = 128 * 1024;

/// This program has the folder, as long as this lives.
#[derive(Debug)]
pub struct Holder {
    _lock: File,
    questions: Questions,
}

/// What another program asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The window comes to the front.
    Front,
    /// The same, and the window does this.
    Wish(String),
}

impl Holder {
    /// What other programs have asked for since the last look, in the order in which they came. Asking is answering: each of them ends then.
    #[must_use]
    pub fn asked(&self) -> Vec<Asked> {
        self.questions.waiting().into_iter().filter_map(|question| take(&question)).collect()
    }
}

/// The questions about one app in one folder: a file for each program that asks.
#[derive(Clone, Debug)]
struct Questions {
    root: PathBuf,
    /// How the name of each of them begins.
    begins: String,
}

impl Questions {
    fn of(root: &Path, app: &str) -> Questions {
        Questions { root: root.to_path_buf(), begins: format!(".{app}.to-front-") }
    }

    /// The one of this program.
    fn own(&self) -> PathBuf {
        self.root.join(format!("{}{}", self.begins, std::process::id()))
    }

    /// The files that are there, the oldest first. Anything that is no plain file is none of them.
    fn waiting(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(&self.root) else { return Vec::new() };
        let mut found: Vec<(SystemTime, PathBuf)> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_str().is_some_and(|name| name.strip_prefix(self.begins.as_str()).is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))))
            .filter_map(|entry| {
                let about = std::fs::symlink_metadata(entry.path()).ok().filter(std::fs::Metadata::is_file)?;
                Some((about.modified().unwrap_or(SystemTime::UNIX_EPOCH), entry.path()))
            })
            .collect();
        found.sort();
        found.into_iter().map(|(_, path)| path).collect()
    }

    /// Takes away what nobody waits for any more: the program that asked was ended before its answer.
    fn drop_forgotten(&self) {
        for question in self.waiting() {
            let age = std::fs::symlink_metadata(&question).and_then(|about| about.modified()).ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age >= FORGOTTEN) {
                let _ = std::fs::remove_file(&question); // drop: a file that is gone already is not there
            }
        }
    }
}

/// Reads a question and takes it away. One that cannot be read stays, so that its program hears no yes.
fn take(question: &Path) -> Option<Asked> {
    let mut wish = Vec::new();
    File::open(question).ok()?.take(WISH_MAX as u64).read_to_end(&mut wish).ok()?;
    std::fs::remove_file(question).ok()?;
    match String::from_utf8(wish) {
        Ok(wish) if wish.is_empty() => Some(Asked::Front),
        Ok(wish) => Some(Asked::Wish(wish)),
        // no program of ours writes such a file
        Err(_) => None,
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
    let questions = Questions::of(root, app);
    let lock = match open(root, app) {
        Ok(file) => file,
        Err(e) => return Start::Unguarded(e),
    };
    match lock.try_lock() {
        Ok(()) => {
            // a question to a program that has just ended is one to this one, as long as somebody waits for the answer
            questions.drop_forgotten();
            Start::First(Holder { _lock: lock, questions })
        }
        Err(TryLockError::Error(e)) => Start::Unguarded(e),
        Err(TryLockError::WouldBlock) => ask(lock, questions, wish, answers_within),
    }
}

fn open(root: &Path, app: &str) -> std::io::Result<File> {
    durable::open_private(&root.join(format!(".{app}.lock")), File::options().write(true).create(true).truncate(false))
}

/// Asks the program that has the folder to come to the front. One that is just ending leaves the folder to this one.
fn ask(lock: File, questions: Questions, wish: &str, answers_within: Duration) -> Start {
    let question = questions.own();
    if wish.len() > WISH_MAX {
        return Start::Hangs;
    }
    // It is there with all of the wish, or not at all: the first program may look at any moment. (While it is written it has another name, and
    // `Questions::waiting` takes a name that ends in a number only.)
    if durable::replace_cache_private(&question, wish.as_bytes()).is_err() {
        return Start::Hangs;
    }
    let asked = Instant::now();
    while asked.elapsed() < answers_within {
        std::thread::sleep(LOOK);
        if !question.exists() {
            return Start::IsOpen;
        }
        if lock.try_lock().is_ok() {
            // this program's own question; the ones of other programs are answered by its window
            let _ = std::fs::remove_file(&question); // drop: it is this program's, and nobody else takes it now
            return Start::First(Holder { _lock: lock, questions });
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
    go_on_or_end(name, root, || begin_with(root, app, wish))
}

/// Does what `begin` says ([`begin_with`]): this program goes on, or it ends here with words. An app whose test runs its own start without a
/// window hands that start in.
#[cfg(feature = "azul")]
#[must_use]
pub fn go_on_or_end(name: &str, root: &Path, begin: impl FnOnce() -> Start) -> Option<Holder> {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return None;
    }
    match begin() {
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
    let Some((asked, wishes)) = watched.downcast_ref::<Watched>().map(|watched| (watched.holder.asked(), watched.wishes.clone())) else {
        return TimerCallbackReturn::continue_unchanged();
    };
    if asked.is_empty() {
        return TimerCallbackReturn::continue_unchanged();
    }
    info.callback_info.raise_window();
    let mut is_changed = false;
    for one in asked {
        let after = match (one, &wishes) {
            (Asked::Wish(wish), Some((app, on_wish))) => on_wish(&mut app.clone(), &mut info.callback_info, &wish),
            (Asked::Wish(_), None) | (Asked::Front, _) => Update::DoNothing,
        };
        is_changed |= match after {
            Update::DoNothing => false,
            Update::RefreshDom | Update::RefreshDomAllWindows => true,
        };
    }
    if is_changed { TimerCallbackReturn::continue_and_refresh_dom() } else { TimerCallbackReturn::continue_unchanged() }
}

#[cfg(test)]
#[path = "one_program_test.rs"]
mod one_program_test;
