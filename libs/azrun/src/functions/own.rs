//! The program that a site brings, from its file to a host that runs it.
//!
//! A stranger wrote this program, so nothing of it is shared with another site. Each version that brings one has
//!
//! - a host for itself, which reads the files of this version and no other, and has a memory cap of its own ([`Caps::functions_of_one_site`]);
//! - a folder for its compiled program, which only its own compiler and its own host can write. A folder for all sites would let a compiler that was
//!   broken open leave machine code there for another site.
//!
//! The program is compiled before the first host starts, by a process that does this and nothing else: it holds no secret, has no way to another file
//! than the program and its folder, works behind everybody who serves a visitor, and is ended at its limits ([`ProgramLimits`]). The host and the folder go
//! when the version ends.
//!
//! [`Caps::functions_of_one_site`]: crate::cap::Caps::functions_of_one_site

use std::{
    fs,
    io::{self, BufRead, BufReader, Read},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, ExitStatus},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, RecvTimeoutError},
        Arc, Mutex, TryLockError,
    },
    thread,
    time::{Duration, Instant},
};

use rustix::process::{setpriority_process, Pid};
use serde_json::{json, Value};

use super::{
    host::{locked, Host, Launch, Sandboxes},
    pool::NoStart,
    turns::Waited,
};
use crate::{
    cap::End,
    child,
    room::{self, Spent},
    sys,
    walls::Walls,
};

/// How often a compiler is looked at while it works.
const LOOK_EVERY: Duration = Duration::from_millis(20);
/// How long a compiler may take to end after its last word.
const LAST_STEP: Duration = Duration::from_secs(2);
/// The most bytes of what a compiler says.
const MOST_WORDS: u64 = 64 * 1024;
/// The most letters of a sentence about a program. Names from inside the program may stand in it.
const MOST_WHY: usize = 500;
/// How far a compiler stands behind the processes that serve visitors (`nice`).
const BEHIND: i32 = 15;

/// What the server gives for the program of a site before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProgramLimits {
    /// The most bytes of the file.
    pub file_bytes: u64,
    /// The time that the processors may work for its compiler. It counts nothing while others have the processors: a program is not over this limit because the
    /// server is busy. While the system does not say this time, the one of the clock counts for it.
    pub compile_time: Duration,
    /// How long its compiler may take by the clock. Over it the server was too busy, and the next try is soon.
    pub compile_wait: Duration,
    /// How long its host may take until it is ready.
    pub ready_wait: Duration,
    /// The most memory of its compiler.
    pub compile_bytes: u64,
}

impl Default for ProgramLimits {
    fn default() -> ProgramLimits {
        ProgramLimits { file_bytes: azlin_sdt::sitemeta_web::MODULE_MOST_BYTES, compile_time: Duration::from_secs(60), compile_wait: Duration::from_secs(600), ready_wait: Duration::from_secs(60), compile_bytes: 768 << 20 }
    }
}

/// The last word of a compiler, one line of JSON on its output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Word {
    Compiled,
    /// The program is none that can run here: the same comes of the next try.
    Broken(String),
    /// Something else was in the way, for example a full disk.
    Failed(String),
}

impl Word {
    /// The line without its end.
    #[cfg(any(test, all(feature = "sandbox", target_os = "linux")))]
    pub(super) fn line(&self) -> String {
        match self {
            Word::Compiled => json!({ "compiled": true }),
            Word::Broken(why) => json!({ "broken": why }),
            Word::Failed(why) => json!({ "failed": why }),
        }
        .to_string()
    }

    fn read(line: &str) -> Option<Word> {
        let value: Value = serde_json::from_str(line).ok()?;
        let why = |key: &str| Some(value.get(key)?.as_str()?.chars().map(|letter| if letter.is_control() { ' ' } else { letter }).take(MOST_WHY).collect::<String>());
        if value.get("compiled").is_some() { Some(Word::Compiled) } else { why("broken").map(Word::Broken).or_else(|| why("failed").map(Word::Failed)) }
    }
}

/// How the work of a compiler came to its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Came {
    /// The process ended.
    Ended(End),
    /// It was ended here: it took more of the processors than it may, or more memory.
    TooLong,
    TooMuch,
    /// It was ended here, because it got too little of the processors for too long.
    NoTurn,
    /// It was ended here, because the system did not say what it takes: its memory, for which it has no cap, or the time of the processors.
    NotMeasured,
    /// It was ended here, because the version ended.
    Unneeded,
}

/// What a compiler has taken until now.
#[derive(Clone, Copy, Debug)]
struct Used {
    processors: Worked,
    clock: Duration,
    memory: Memory,
}

/// The time that the processors worked for a compiler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Worked {
    Known(Duration),
    /// The system does not say it now: what it said last, and the time of the clock since then.
    Assumed(Duration),
}

/// What the system said last of the time of the processors, and when.
#[derive(Clone, Copy, Debug)]
struct LastSaid {
    time: Duration,
    at: Instant,
}

impl LastSaid {
    fn next(&mut self, spent: Spent, now: Instant) -> Worked {
        match spent {
            Spent::Known(time) => {
                *self = LastSaid { time, at: now };
                Worked::Known(time)
            }
            Spent::Gone | Spent::NotKnown => Worked::Assumed(self.time.saturating_add(now.saturating_duration_since(self.at))),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Memory {
    Kib(u64),
    /// The system does not say it, and it keeps the limit itself.
    Capped,
    /// The system has not said it for so long, and nobody else keeps the limit. A process that ends has no memory for a moment before it is gone.
    NotKnownFor(Duration),
}

impl Used {
    /// The limit that it went over. The system keeps the one for the memory too, where the caps are in force: this one is for the others.
    fn over(&self, limits: &ProgramLimits) -> Option<Came> {
        match self.memory {
            Memory::Kib(kib) if kib > limits.compile_bytes >> 10 => return Some(Came::TooMuch),
            Memory::NotKnownFor(time) if time > LAST_STEP => return Some(Came::NotMeasured),
            Memory::Kib(_) | Memory::Capped | Memory::NotKnownFor(_) => {}
        }
        match self.processors {
            Worked::Known(time) if time > limits.compile_time => Some(Came::TooLong),
            // Nobody knows that the program is over its limit, so it is tried again soon and not after an hour.
            Worked::Assumed(time) if time > limits.compile_time => Some(Came::NotMeasured),
            Worked::Known(_) | Worked::Assumed(_) => (self.clock > limits.compile_wait).then_some(Came::NoTurn),
        }
    }
}

/// What follows from the end of a compiler and its last word.
fn verdict(called: &str, limits: &ProgramLimits, word: Option<Word>, came: Came) -> Result<(), NoStart> {
    let memory = || NoStart::OverLimit(format!("compiling {called} took more memory than the {} MiB that a program of a site may take", limits.compile_bytes >> 20));
    match (came, word) {
        (Came::TooLong, _) => Err(NoStart::OverLimit(format!("compiling {called} took longer than the {} seconds of a processor that a program of a site may take", limits.compile_time.as_secs()))),
        (Came::NoTurn, _) => Err(NoStart::Failed(format!("{called} was not compiled in {} seconds: the server had too little time for it", limits.compile_wait.as_secs()))),
        (Came::NotMeasured, _) => Err(NoStart::Failed(format!("{called} was not compiled: the server cannot measure what its compiler takes"))),
        (Came::TooMuch, _) => Err(memory()),
        (Came::Unneeded, _) => Err(over()),
        (Came::Ended(_), Some(Word::Compiled)) => Ok(()),
        (Came::Ended(_), Some(Word::Broken(why))) => Err(NoStart::Broken(format!("{called} cannot run: {why}"))),
        (Came::Ended(_), Some(Word::Failed(why))) => Err(NoStart::Failed(format!("{called} was not compiled: {why}"))),
        (Came::Ended(how), None) => Err(match how {
            End::OwnCap { .. } => memory(),
            // Nobody knows whether the program did it: the memory of others was in the way, somebody ended it by hand, or the compiler has a fault. Only a
            // compiler that says so calls a program broken.
            End::AppCap { .. } | End::FunctionsCap { .. } | End::AllAppsCap { .. } | End::ServerMemory | End::Status(_) | End::CauseNotRead(_) | End::NotKnown => NoStart::Failed(format!("{called} was not compiled: {how}")),
        }),
    }
}

fn over() -> NoStart {
    NoStart::Failed("this version has ended".to_string())
}

/// The folder of one version for its compiled program. It is removed when the last one who uses it is gone.
#[derive(Debug)]
pub(super) struct Folder(PathBuf);

impl Folder {
    fn new(path: PathBuf) -> Result<Folder, String> {
        fs::DirBuilder::new().mode(0o700).create(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(Folder(path))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.0) {
            if error.kind() != io::ErrorKind::NotFound {
                eprintln!("azrun: the compiled program of a version that ended is still there: {}: {error}", self.0.display());
            }
        }
    }
}

/// Makes the folder in which each version gets its own one, without what an earlier runner left there.
pub(super) fn fresh(dir: &Path) -> Result<(), String> {
    let wrong = |error: io::Error| format!("{}: {error}", dir.display());
    match fs::remove_dir_all(dir) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(wrong(error)),
        Ok(()) | Err(_) => {}
    }
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(wrong)
}

/// How far the program of a version is.
enum Stand {
    NotCompiled,
    Compiled,
    Runs(Arc<Host>),
}

/// The program of one version.
pub(super) struct Own {
    site: String,
    tree: PathBuf,
    module: PathBuf,
    /// What the site calls it.
    called: String,
    folder: Arc<Folder>,
    /// Held while the program is compiled and its host starts: whoever comes meanwhile waits for the same host.
    stand: Mutex<Stand>,
    over: AtomicBool,
}

impl Own {
    pub(super) fn new(site: &str, tree: &Path, module: &str, called: &str, folder: PathBuf) -> Result<Own, String> {
        Ok(Own {
            site: site.to_string(),
            tree: tree.to_path_buf(),
            module: tree.join(module),
            called: called.to_string(),
            folder: Arc::new(Folder::new(folder)?),
            stand: Mutex::new(Stand::NotCompiled),
            over: AtomicBool::new(false),
        })
    }

    /// The host of this program, which is started when it is not there.
    ///
    /// # Errors
    ///
    /// [`NoStart::NotMade`] when the program has to be compiled first ([`Own::make_ready`]), and [`NoStart::Failed`] when the host cannot be started.
    pub(super) fn host(&self, with: &Sandboxes) -> Result<Arc<Host>, NoStart> {
        let made = self.host_at(&mut locked(&self.stand), with);
        // Whoever ended the version while this worked did not wait for it.
        if self.over.load(Ordering::SeqCst) {
            if let Stand::Runs(host) = &*locked(&self.stand) {
                host.leave();
            }
            return Err(over());
        }
        made
    }

    /// Compiles the program, when it is not compiled yet.
    ///
    /// # Errors
    ///
    /// [`NoStart`], with the name that the site has for the program, or with the limit that it went over.
    pub(super) fn make_ready(&self, with: &Sandboxes) -> Result<(), NoStart> {
        let made = self.compiled(&mut locked(&self.stand), with);
        if self.over.load(Ordering::SeqCst) { Err(over()) } else { made }
    }

    fn compiled(&self, stand: &mut Stand, with: &Sandboxes) -> Result<(), NoStart> {
        match stand {
            Stand::NotCompiled => {
                self.compile(with)?;
                *stand = Stand::Compiled;
                Ok(())
            }
            Stand::Compiled | Stand::Runs(_) => Ok(()),
        }
    }

    fn host_at(&self, stand: &mut Stand, with: &Sandboxes) -> Result<Arc<Host>, NoStart> {
        match stand {
            Stand::Runs(host) if !host.gone() => return Ok(Arc::clone(host)),
            // What it had compiled is still there.
            Stand::Runs(_) => *stand = Stand::Compiled,
            Stand::Compiled => {}
            // Not here: a compiler has pauses and a line of its own, and whoever starts a sandbox holds one of the places of all sites.
            Stand::NotCompiled => return Err(NoStart::NotMade(format!("{} is not compiled", self.called))),
        }
        let launch = self.to_serve(with);
        let place = with.caps.functions_of_one_site(with.caps.one_site_mib(), &|refused| launch.say(refused));
        let host = super::host::start_host(launch, place, Arc::clone(&with.caps), Arc::clone(&with.refusals), Some(Arc::clone(&self.folder)), &with.arrivals)?;
        if let Err(why) = host.wait_ready(with.limits.ready_wait) {
            host.end();
            // The compiled program may be damaged: the compiler looks at it again.
            *stand = Stand::NotCompiled;
            return Err(NoStart::NotMade(why));
        }
        *stand = Stand::Runs(Arc::clone(&host));
        Ok(host)
    }

    /// The process that compiles: it reads the program and writes the folder of this version.
    fn to_compile(&self, with: &Sandboxes) -> Launch {
        Launch {
            who: format!("the compiler of {} ({})", self.site, self.called),
            azrun: with.program.clone(),
            words: vec!["--task".into(), "compile".into(), "--module".into(), self.module.clone().into(), "--cache".into(), self.folder.0.clone().into()],
            home: self.folder.0.clone(),
            walls: Walls { run: vec![with.program.clone()], read: vec![self.module.clone()], write: vec![self.folder.0.clone()], bind: Vec::new(), connect: Vec::new() },
            landlock: with.landlock,
            // It holds no call of a visitor, and it is done again.
            mark: room::Mark::OneOfSeveral,
        }
    }

    /// The host: it reads the tree of this version, and nothing of `/proc`, where the other processes of the runner are. What it has to know of its own
    /// memory comes with each order.
    fn to_serve(&self, with: &Sandboxes) -> Launch {
        Launch {
            who: format!("the engine of {} ({})", self.site, self.called),
            azrun: with.program.clone(),
            words: vec!["--module".into(), self.module.clone().into(), "--cache".into(), self.folder.0.clone().into(), "--socket".into(), with.socket.clone().into()],
            home: self.folder.0.clone(),
            walls: Walls { run: vec![with.program.clone()], read: vec![self.tree.clone()], write: vec![self.folder.0.clone()], bind: Vec::new(), connect: Vec::new() },
            landlock: with.landlock,
            mark: room::Mark::OfAnApp,
        }
    }

    /// The version has ended. Its host goes when the last call is over. This does not wait for a compiler that works: whoever started it ends it.
    pub(super) fn over(&self) {
        self.over.store(true, Ordering::SeqCst);
        let stand = match self.stand.try_lock() {
            Ok(stand) => stand,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        if let Stand::Runs(host) = &*stand {
            host.leave();
        }
    }

    fn compile(&self, with: &Sandboxes) -> Result<(), NoStart> {
        let limits = &with.limits;
        let file = fs::symlink_metadata(&self.module).map_err(|error| format!("{}: {error}", self.module.display()))?;
        if !file.is_file() {
            return Err(NoStart::Broken(format!("{} is no file", self.called)));
        }
        if file.len() > limits.file_bytes {
            return Err(NoStart::OverLimit(format!("{} has {} bytes, and a program of a site may have {}", self.called, file.len(), limits.file_bytes)));
        }
        let _turn = match with.turns.wait(&self.site, &self.over) {
            Waited::Turn(turn) => turn,
            Waited::Over => return Err(over()),
        };
        if self.over.load(Ordering::SeqCst) {
            return Err(over());
        }
        let launch = self.to_compile(with);
        let place = with.caps.functions_of_one_site(limits.compile_bytes >> 20, &|refused| launch.say(refused));
        let mut begun = launch.begin(place, &with.caps, Arc::clone(&with.refusals))?;
        // Its threads begin later and stand where it stands.
        if let Err(error) = setpriority_process(Some(Pid::from_child(&begun.child)), BEHIND) {
            launch.say(&format!("it does not stand behind the others: {error}"));
        }
        drop(begun.child.stdin.take());
        let words = match begun.child.stdout.take().ok_or_else(|| "the compiler has no output".to_string()).and_then(words_of) {
            Ok(words) => words,
            Err(why) => {
                // drop: it was ended here
                let _ = end(&mut begun.child);
                return Err(why.into());
            }
        };
        let (word, stopped) = self.watch(begun.child.id(), begun.place.cap_mib().is_some(), &words, limits);
        let status = match stopped {
            Some(_) => end(&mut begun.child),
            None => by_itself(&mut begun.child),
        };
        verdict(&self.called, limits, word, stopped.unwrap_or_else(|| Came::Ended(begun.place.how(status))))
    }

    /// Waits for the last word of a compiler, or for the first limit that it goes over. `capped`: the system keeps the limit for its memory.
    fn watch(&self, pid: u32, capped: bool, words: &Receiver<Word>, limits: &ProgramLimits) -> (Option<Word>, Option<Came>) {
        let began = Instant::now();
        let mut measured = began;
        let mut said = LastSaid { time: Duration::ZERO, at: began };
        let mut last = None;
        loop {
            match words.recv_timeout(LOOK_EVERY) {
                Ok(word) => last = Some(word),
                Err(RecvTimeoutError::Disconnected) => return (last, None),
                Err(RecvTimeoutError::Timeout) => {}
            }
            let stopped = if self.over.load(Ordering::SeqCst) {
                Some(Came::Unneeded)
            } else {
                let memory = match child::rss_kib(pid) {
                    Some(kib) => {
                        measured = Instant::now();
                        Memory::Kib(kib)
                    }
                    None if capped => Memory::Capped,
                    None => Memory::NotKnownFor(measured.elapsed()),
                };
                Used { processors: said.next(room::spent(pid), Instant::now()), clock: began.elapsed(), memory }.over(limits)
            };
            if stopped.is_some() {
                return (last, stopped);
            }
        }
    }
}

/// Reads what a compiler says. The channel closes when its output does.
fn words_of(output: ChildStdout) -> Result<Receiver<Word>, String> {
    let (tell, told) = channel();
    thread::Builder::new()
        .name("azrun-compiler-words".to_string())
        .spawn(move || {
            for word in BufReader::new(output.take(MOST_WORDS)).lines().map_while(Result::ok).filter_map(|line| Word::read(&line)) {
                if tell.send(word).is_err() {
                    return;
                }
            }
        })
        .map_err(|error| format!("cannot start a thread: {error}"))?;
    Ok(told)
}

/// Ends a process with all that it started.
fn end(child: &mut Child) -> Option<ExitStatus> {
    sys::signal_group(child.id(), true);
    child.wait().ok()
}

/// Waits for the end of a process whose output has ended. One that stays is ended.
fn by_itself(child: &mut Child) -> Option<ExitStatus> {
    let until = Instant::now() + LAST_STEP;
    while Instant::now() < until {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) => thread::sleep(Duration::from_millis(2)),
            Err(_) => break,
        }
    }
    end(child)
}

#[cfg(test)]
#[path = "own_test.rs"]
mod tests;
