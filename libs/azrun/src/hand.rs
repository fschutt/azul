//! The work in the folders of a site, each piece in a process of its own: `azrun hand`.
//!
//! An app writes what it likes into its folders. To count the files there, to copy them for a preview, to name them for another server or to delete them,
//! somebody has to walk through what the app made. azrun has the apps of all sites, so it does not do that itself:
//!
//! - It takes long. Example: an app makes 2,000,000 empty files. Only the count of this site waits for them.
//! - It can end the process that does it. Example: names that take more memory than there is. The hand ends, and azrun writes a line into the log of the site.
//! - It can go wrong. The hand can open the folders of this one site and no others, whatever the app puts there.
//!
//! What such a process has:
//!
//! | | |
//! |---|---|
//! | Files | the folders of the task, to read them or to write there, and the libraries of the system |
//! | Programs, ports, sockets | none |
//! | Memory | [`crate::cap::HAND_MIB`], without the swap |
//! | Time | [`Task::longest`] |
//!
//! azrun writes the task as one line of JSON to the standard input of the process. The answer comes over its standard output: [`BEGIN`], then the lines of
//! the answer, then the line [`DONE`], or [`WRONG`] with a sentence. An answer without its last line is none: who asked takes the worst for true. A folder
//! that could not be counted is full, and a preview whose files could not be copied does not start.
//!
//! No caller holds a lock that other sites need while he waits here.

use std::{
    collections::BTreeSet,
    fmt,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Condvar, Mutex, PoisonError, Weak},
    thread,
    time::{Duration, Instant},
};

use azlin_contain::Wall;
use azul_storage::beneath::theirs;
use serde_json::{json, Value};

use crate::{
    cap::{Caps, End, Group},
    engine::{self, Engine},
    files, gone, mounts,
    quota::{self, Usage},
    sys,
    walls::Walls,
};

/// The word of the command line that starts a hand.
pub static COMMAND_WORD: &str = "hand";

/// The first line of an answer.
static BEGIN: &str = "azrun hand";
/// The last line of an answer.
static DONE: &str = "done";
/// How the last line begins when the task could not be done; the reason follows.
static WRONG: &str = "wrong ";

/// The longest text of a task.
const MOST_ASKED: u64 = 1024 * 1024;
/// The bytes of a list of files: a server that asks another one for it takes no longer answer (`MAX_ANSWER_BYTES` in libs/azproxy).
pub const MOST_LISTED: usize = 16 * 1024 * 1024;
/// The bytes of every other answer, and what an answer may have beside a list.
const MOST_SAID: usize = 64 * 1024;

/// How many hands work at the same moment for somebody who waits, and how many for nobody, all sites together.
const PLACES_FOR_WAITERS: usize = 4;
const PLACES_FOR_NOBODY: usize = 2;
/// How long a task waits for a place.
const PATIENCE: Duration = Duration::from_secs(60);

/// How often somebody looks whether there is something to delete, and how long a thing rests that could not be deleted.
const LOOK: Duration = Duration::from_secs(5);
const REST: Duration = Duration::from_secs(3600);
/// The things that are deleted in one go.
const MOST_EMPTIED: usize = 100_000;

/// What a hand does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Task {
    /// Adds up the bytes and the files of each folder.
    Count { folders: Vec<PathBuf>, most: usize },
    /// Says whether a file lies in the folder.
    HasFiles { folder: PathBuf, most: usize },
    /// Names the files of the folder.
    List { folder: PathBuf },
    /// Copies the folder.
    Copy { from: PathBuf, to: PathBuf, most_bytes: u64, most: usize },
    /// Deletes some of what is at `name` in the folder.
    Clear { folder: PathBuf, name: String },
}

/// Whether somebody waits for a task: a server, or a person who looks at a preview.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Waits {
    Somebody,
    Nobody,
}

impl Task {
    /// Its word in the line of JSON.
    const fn word(&self) -> &'static str {
        match self {
            Task::Count { .. } => "count",
            Task::HasFiles { .. } => "has-files",
            Task::List { .. } => "list",
            Task::Copy { .. } => "copy",
            Task::Clear { .. } => "clear",
        }
    }

    const fn waits(&self) -> Waits {
        match self {
            Task::Count { .. } | Task::Clear { .. } => Waits::Nobody,
            Task::HasFiles { .. } | Task::List { .. } | Task::Copy { .. } => Waits::Somebody,
        }
    }

    /// How long it may take.
    const fn longest(&self) -> Duration {
        Duration::from_secs(match self {
            Task::HasFiles { .. } => 60,
            Task::List { .. } => 120,
            Task::Count { .. } => 300,
            Task::Copy { .. } | Task::Clear { .. } => 600,
        })
    }

    /// The bytes that its answer may have.
    const fn most_said(&self) -> usize {
        match self {
            Task::List { .. } => MOST_LISTED + MOST_SAID,
            Task::Count { .. } | Task::HasFiles { .. } | Task::Copy { .. } | Task::Clear { .. } => MOST_SAID,
        }
    }

    /// What the process may touch.
    fn walls(&self, program: &Path) -> Walls {
        let (read, write) = match self {
            Task::Count { folders, .. } => (folders.clone(), Vec::new()),
            Task::HasFiles { folder, .. } | Task::List { folder } => (vec![folder.clone()], Vec::new()),
            Task::Copy { from, to, .. } => (vec![from.clone()], vec![to.clone()]),
            Task::Clear { folder, .. } => (Vec::new(), vec![folder.clone()]),
        };
        Walls { run: vec![program.to_path_buf()], read, write, bind: Vec::new(), connect: Vec::new() }
    }

    /// The line for the hand; `None` for a path that is no text.
    fn text(&self) -> Option<String> {
        let mut line = match self {
            Task::Count { folders, most } => json!({ "folders": folders.iter().map(|folder| folder.to_str()).collect::<Option<Vec<_>>>()?, "most": most }),
            Task::HasFiles { folder, most } => json!({ "folder": folder.to_str()?, "most": most }),
            Task::List { folder } => json!({ "folder": folder.to_str()? }),
            Task::Copy { from, to, most_bytes, most } => json!({ "from": from.to_str()?, "to": to.to_str()?, "most_bytes": most_bytes, "most": most }),
            Task::Clear { folder, name } => json!({ "folder": folder.to_str()?, "name": name }),
        };
        line["do"] = json!(self.word());
        Some(line.to_string())
    }

    /// The task of such a line.
    fn read(text: &str) -> Option<Task> {
        let line: Value = serde_json::from_str(text).ok()?;
        let path = |key: &str| line[key].as_str().map(PathBuf::from);
        let number = |key: &str| line[key].as_u64();
        let most = || number("most").and_then(|most| usize::try_from(most).ok());
        match line["do"].as_str()? {
            "count" => Some(Task::Count { folders: line["folders"].as_array()?.iter().map(|folder| folder.as_str().map(PathBuf::from)).collect::<Option<_>>()?, most: most()? }),
            "has-files" => Some(Task::HasFiles { folder: path("folder")?, most: most()? }),
            "list" => Some(Task::List { folder: path("folder")? }),
            "copy" => Some(Task::Copy { from: path("from")?, to: path("to")?, most_bytes: number("most_bytes")?, most: most()? }),
            "clear" => Some(Task::Clear { folder: path("folder")?, name: line["name"].as_str()?.to_string() }),
            _ => None,
        }
    }
}

/// Why there is no answer.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoAnswer {
    /// The hand did what it could and says why that was not enough: the folder has more files than are taken.
    Said(String),
    /// Too many others were at work for as long as a task waits.
    Busy,
    /// It took longer than it may.
    TooLong(Duration),
    /// It said more than it may.
    TooMuch,
    /// It ended before it was done.
    Ended(End),
    /// It could not be started.
    NotStarted(String),
}

impl fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoAnswer::Said(why) => f.write_str(why),
            NoAnswer::Busy => write!(f, "azrun works in the folders of too many sites at this moment, and {} seconds were not enough", PATIENCE.as_secs()),
            NoAnswer::TooLong(limit) => write!(f, "the work in the folder took longer than {} seconds and was ended", limit.as_secs()),
            NoAnswer::TooMuch => f.write_str("the folder has more or longer names than are taken"),
            NoAnswer::Ended(how) => write!(f, "the process that works in the folder ended before it was done: {how}"),
            NoAnswer::NotStarted(why) => write!(f, "the process that works in the folder cannot be started: {why}"),
        }
    }
}

impl From<NoAnswer> for String {
    fn from(why: NoAnswer) -> String {
        why.to_string()
    }
}

/// The hands at work.
#[derive(Debug, Default)]
struct AtWork {
    /// For whom, and what. A site has one hand for each kind of work, so that it cannot take the places of the others.
    tasks: BTreeSet<(String, &'static str)>,
    for_waiters: usize,
    for_nobody: usize,
}

/// A place among the hands at work; it is free again when this is dropped.
struct Working<'a> {
    hands: &'a Hands,
    task: (String, &'static str),
    waits: Waits,
}

impl Drop for Working<'_> {
    fn drop(&mut self) {
        let mut at_work = self.hands.at_work.lock().unwrap_or_else(PoisonError::into_inner);
        at_work.tasks.remove(&self.task);
        *at_work.count(self.waits) -= 1;
        self.hands.free.notify_all();
    }
}

impl AtWork {
    fn count(&mut self, waits: Waits) -> &mut usize {
        match waits {
            Waits::Somebody => &mut self.for_waiters,
            Waits::Nobody => &mut self.for_nobody,
        }
    }
}

/// Starts the hands of a runner.
#[derive(Debug)]
pub struct Hands {
    home: PathBuf,
    /// The program and its first words: this program and [`COMMAND_WORD`].
    command: Vec<String>,
    engine: Engine,
    caps: Arc<Caps>,
    at_work: Mutex<AtWork>,
    free: Condvar,
}

impl Hands {
    /// The hands of the runner whose home this is, and a thread that deletes what lies in `HOME/gone` ([`gone`]) as long as they are there.
    ///
    /// # Errors
    ///
    /// The error of the system when this program does not find itself.
    pub fn start(home: &Path, engine: &Engine, caps: &Arc<Caps>) -> io::Result<Arc<Hands>> {
        let program = std::env::current_exe()?.to_str().ok_or(io::ErrorKind::InvalidFilename)?.to_string();
        Ok(Hands::start_as(home, engine, caps, vec![program, COMMAND_WORD.to_string()]))
    }

    /// [`Hands::start`] with another command than the one of azrun: the program of the tests has other words.
    pub(crate) fn start_as(home: &Path, engine: &Engine, caps: &Arc<Caps>, command: Vec<String>) -> Arc<Hands> {
        let hands = Arc::new(Hands { home: home.to_path_buf(), command, engine: engine.clone(), caps: Arc::clone(caps), at_work: Mutex::default(), free: Condvar::new() });
        let still = Arc::downgrade(&hands);
        crate::fault::begun("azrun", "the deletion of old folders", thread::Builder::new().name("azrun-gone".to_string()).spawn(move || {
            let mut resting = Resting::default();
            crate::fault::again("azrun", "the deletion of old folders", &|| still.strong_count() == 0, &mut || clear_what_is_gone(&still, &mut resting));
        }));
        hands
    }

    /// The bytes and the files of each of `folders`, in their order, counting at most `most` entries in each. A folder that is not there is empty.
    ///
    /// # Errors
    ///
    /// [`NoAnswer`]: nobody knows then how much they hold.
    pub fn count(&self, site: &str, folders: &[PathBuf], most: usize) -> Result<Vec<Usage>, NoAnswer> {
        let there = folders.iter().map(|folder| is_there(folder)).collect::<Result<Vec<bool>, _>>()?;
        let asked: Vec<PathBuf> = folders.iter().zip(&there).filter(|(_, there)| **there).map(|(folder, _)| folder.clone()).collect();
        let text = if asked.is_empty() { String::new() } else { self.ask(site, &Task::Count { folders: asked, most })? };
        let mut lines = text.lines();
        let counted = there.into_iter().map(|there| if there { read_usage(lines.next()?) } else { Some(Usage { bytes: 0, files: 0, complete: true }) });
        counted.collect::<Option<_>>().ok_or_else(half_an_answer)
    }

    /// Whether a file, or a link, lies in the folder, however deep. A folder that is not there has none.
    ///
    /// # Errors
    ///
    /// [`NoAnswer`]: nobody may take the folder for empty then.
    pub fn has_files(&self, site: &str, folder: &Path, most: usize) -> Result<bool, NoAnswer> {
        if !is_there(folder)? {
            return Ok(false);
        }
        match self.ask(site, &Task::HasFiles { folder: folder.to_path_buf(), most })?.trim_end() {
            "yes" => Ok(true),
            "no" => Ok(false),
            _ => Err(half_an_answer()),
        }
    }

    /// A line `BYTES MODIFIED PATH` for each file of the folder ([`crate::files`]).
    ///
    /// # Errors
    ///
    /// [`NoAnswer`].
    pub fn list(&self, site: &str, folder: &Path) -> Result<String, NoAnswer> {
        self.ask(site, &Task::List { folder: folder.to_path_buf() })
    }

    /// Copies the folder `from` to `to`, at most `most_bytes` bytes and `most` entries.
    ///
    /// # Errors
    ///
    /// [`NoAnswer`]: a part of it may be there then.
    pub fn copy(&self, site: &str, from: &Path, to: &Path, most_bytes: u64, most: usize) -> Result<(), NoAnswer> {
        mounts::make_private_dir(to).map_err(|error| NoAnswer::Said(format!("{}: {error}", to.display())))?;
        self.ask(site, &Task::Copy { from: from.to_path_buf(), to: to.to_path_buf(), most_bytes, most }).map(drop)
    }

    /// Waits for a place for `task`.
    fn place(&self, site: &str, task: &Task) -> Result<Working<'_>, NoAnswer> {
        let (waits, until) = (task.waits(), Instant::now() + PATIENCE);
        let most = match waits {
            Waits::Somebody => PLACES_FOR_WAITERS,
            Waits::Nobody => PLACES_FOR_NOBODY,
        };
        let key = (site.to_string(), task.word());
        let mut at_work = self.at_work.lock().unwrap_or_else(PoisonError::into_inner);
        while *at_work.count(waits) >= most || at_work.tasks.contains(&key) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(NoAnswer::Busy);
            }
            at_work = self.free.wait_timeout(at_work, left).unwrap_or_else(PoisonError::into_inner).0;
        }
        *at_work.count(waits) += 1;
        at_work.tasks.insert(key.clone());
        Ok(Working { hands: self, task: key, waits })
    }

    /// Has `task` done and returns the lines of the answer.
    fn ask(&self, site: &str, task: &Task) -> Result<String, NoAnswer> {
        self.ask_within(site, task, task.longest())
    }

    fn ask_within(&self, site: &str, task: &Task, longest: Duration) -> Result<String, NoAnswer> {
        let not_started = |why: String| NoAnswer::NotStarted(why);
        // The walls of the kernel keep the hand to the folders of this site. Where no app starts without them, no hand does.
        engine::may_start(engine::kept(&self.engine)).map_err(|why| not_started(why.to_string()))?;
        let line = task.text().ok_or_else(|| not_started("the path of the folder is no text".to_string()))?;
        let _working = self.place(site, task)?;
        let place = self.caps.hand().map_err(|error| not_started(error.to_string()))?;
        let mut ear = None;
        let (mut child, place) = place.start(|group| {
            let (child, heard) = self.begin(task, group)?;
            ear = Some(heard);
            Ok(child)
        }).map_err(|error| not_started(error.to_string()))?;
        // It is refused what an engine is refused. It is our own program, so a refused call is one that the list lacks or the work of somebody who broke in.
        let watched = ear.map(|ear: sys::Ear| {
            let site = site.to_string();
            ear.count(child.id(), move |refused| say(&format!("the process that works in the folders of {site} asked for {refused}, which it never needs, and was refused")))
        });
        let answer = match watched {
            Some(Err(error)) => Err(not_started(format!("its walls: {error}"))),
            Some(Ok(_)) | None => hear(&mut child, &line, task.most_said(), longest),
        };
        // Whatever it said: it is over now.
        sys::signal_group(child.id(), true);
        let how = place.how(child.wait().ok());
        match answer {
            Ok(text) => the_lines_of(&text).unwrap_or(Err(NoAnswer::Ended(how))),
            Err(why) => Err(why),
        }
    }

    /// Starts the process for `task`.
    fn begin(&self, task: &Task, group: Option<&Group>) -> io::Result<(Child, sys::Ear)> {
        let (program, words) = self.command.split_first().ok_or(io::ErrorKind::InvalidInput)?;
        let mut command = Command::new(program);
        command.args(words).env_clear().env("LANG", "C.UTF-8").current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit());
        if let Some(group) = group {
            group.enter(&mut command)?;
        }
        let (rules, ear) = sys::rules(&task.walls(Path::new(program)), azlin_syscalls::Who::Engine)?;
        sys::own_group(&mut command, Some(rules));
        Ok((command.spawn()?, ear))
    }
}

/// A line for the log of azrun.
fn say(text: &str) {
    // drop: not `eprintln!`, which panics when nobody reads the standard error any more
    let _ = writeln!(io::stderr(), "azrun: {text}");
}

fn half_an_answer() -> NoAnswer {
    NoAnswer::Said("the answer of the process that works in the folder cannot be read".to_string())
}

/// Whether there is something at `folder`. An error is not taken for an empty folder.
fn is_there(folder: &Path) -> Result<bool, NoAnswer> {
    match folder.metadata() {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(NoAnswer::Said(format!("{}: {error}", folder.display()))),
    }
}

/// Gives the process its task and reads what it says, at most `most` bytes and for at most `longest`.
fn hear(child: &mut Child, line: &str, most: usize, longest: Duration) -> Result<String, NoAnswer> {
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return Err(NoAnswer::NotStarted("it has no input or no output".to_string())) };
    let (tell, told) = mpsc::channel();
    let pid = child.id();
    thread::scope(|scope| {
        let reader = thread::Builder::new().name("azrun-hand".to_string()).spawn_scoped(scope, move || {
            // drop: a process that ended before it read its task gives no answer, and that is what is told
            let _ = stdin.write_all(line.as_bytes());
            drop(stdin);
            let mut said = Vec::new();
            let read = stdout.take(most as u64 + 1).read_to_end(&mut said);
            // drop: whoever waited too long has gone
            let _ = tell.send(read.map(|_| said));
        });
        if let Err(error) = reader {
            return Err(NoAnswer::NotStarted(format!("the system gave no thread: {error}")));
        }
        let said = told.recv_timeout(longest);
        // With the process its output ends, and the thread above with it.
        sys::signal_group(pid, true);
        match said {
            Err(_) => Err(NoAnswer::TooLong(longest)),
            Ok(Err(error)) => Err(NoAnswer::NotStarted(error.to_string())),
            Ok(Ok(said)) if said.len() > most => Err(NoAnswer::TooMuch),
            Ok(Ok(said)) => Ok(String::from_utf8_lossy(&said).into_owned()),
        }
    })
}

/// The lines between the first and the last one of an answer; `None` when it has no end.
fn the_lines_of(said: &str) -> Option<Result<String, NoAnswer>> {
    let (_, answer) = said.split_once(&format!("\n{BEGIN}\n"))?;
    let answer = answer.strip_suffix('\n')?;
    let (lines, last) = answer.rsplit_once('\n').map_or(("", answer), |(lines, last)| (&answer[..=lines.len()], last));
    if last == DONE {
        return Some(Ok(lines.to_string()));
    }
    last.strip_prefix(WRONG).map(|why| Err(NoAnswer::Said(why.to_string())))
}

/// What could not be deleted, and since when it rests.
#[derive(Debug, Default)]
struct Resting(std::collections::BTreeMap<String, Instant>);

/// Deletes what lies in `HOME/gone`, a piece at a time, until the hands are gone.
fn clear_what_is_gone(hands: &Weak<Hands>, resting: &mut Resting) {
    loop {
        {
            let Some(hands) = hands.upgrade() else { return };
            let folder = gone::folder(&hands.home);
            let names = theirs::Folder::open(&folder).and_then(|open| open.names(MOST_SAID)).map(|found| found.names).unwrap_or_default();
            let names: Vec<String> = names.into_iter().filter_map(|name| name.into_string().ok()).collect();
            resting.0.retain(|name, since| names.contains(name) && since.elapsed() < REST);
            for name in names.into_iter().filter(|name| !resting.0.contains_key(name)).collect::<Vec<_>>() {
                // The rest of a large one comes in the next round, after a piece of each other one.
                if let Err(why) = hands.ask("", &Task::Clear { folder: folder.clone(), name: name.clone() }) {
                    say(&format!("{} cannot be deleted, and is tried again in an hour: {why}", folder.join(&name).display()));
                    resting.0.insert(name, Instant::now());
                }
            }
        }
        thread::sleep(LOOK);
    }
}

fn say_usage(usage: Usage) -> String {
    format!("{} {} {}\n", usage.bytes, usage.files, if usage.complete { "all" } else { "part" })
}

fn read_usage(line: &str) -> Option<Usage> {
    let mut words = line.split(' ');
    let (bytes, files, complete) = (words.next()?.parse().ok()?, words.next()?.parse().ok()?, words.next()?);
    let complete = match complete {
        "all" => true,
        "part" => false,
        _ => return None,
    };
    words.next().is_none().then_some(Usage { bytes, files, complete })
}

/// Counts the bytes that go through it, and refuses what is over `left`.
struct Capped<W> {
    out: W,
    left: usize,
}

impl<W: Write> Write for Capped<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.left = self.left.checked_sub(bytes.len()).ok_or(io::ErrorKind::FileTooLarge)?;
        self.out.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// The process itself: reads its task, does it and says the answer. Returns its exit code. The kernel keeps it to the folders of the task since before it
/// began.
pub fn work(asked: impl Read, out: impl Write) -> i32 {
    let mut out = BufWriter::new(out);
    let done = (|| -> io::Result<()> {
        let mut text = String::new();
        asked.take(MOST_ASKED).read_to_string(&mut text)?;
        write!(out, "\n{BEGIN}\n")?;
        let outcome = Task::read(&text).ok_or_else(|| "it does not know this task".to_string()).and_then(|task| act(&task, &mut out));
        match outcome {
            Ok(()) => writeln!(out, "{DONE}")?,
            // The sentence can hold the name of a file, which can hold anything.
            Err(why) => writeln!(out, "{WRONG}{}", why.replace(char::is_control, "?"))?,
        }
        out.flush()
    })();
    i32::from(done.is_err())
}

/// Does `task` and writes the lines of its answer.
fn act(task: &Task, out: &mut impl Write) -> Result<(), String> {
    let gone = |error: io::Error| format!("the answer cannot be written: {error}");
    match task {
        Task::Count { folders, most } => folders.iter().try_for_each(|folder| {
            let usage = quota::usage(folder, *most);
            // Each line at once: what was counted until now is worth something.
            out.write_all(say_usage(usage).as_bytes()).and_then(|()| out.flush()).map_err(gone)
        }),
        Task::HasFiles { folder, most } => {
            let found = mounts::has_files(folder, *most).map_err(|error| format!("{}: {error}", folder.display()))?;
            out.write_all(if found { b"yes\n" } else { b"no\n" }).map_err(gone)
        }
        Task::List { folder } => {
            let mut out = Capped { out, left: MOST_LISTED };
            files::write_list(folder, &mut out)
        }
        Task::Copy { from, to, most_bytes, most } => mounts::copy_tree(from, to, *most_bytes, *most),
        Task::Clear { folder, name } => {
            let open = theirs::Folder::open(folder).map_err(|refused| format!("{}: {refused}", folder.display()))?;
            open.clear(name, MOST_EMPTIED).map(drop).map_err(|refused| refused.to_string())
        }
    }
}

#[cfg(test)]
#[path = "hand_test.rs"]
mod tests;
