//! The machine that runs a program of another machine. The job folder holds:
//!
//! ```text
//! <job folder>/exe           this is such a job
//!              work          the files that came, the program among them: the folder it starts in, and the one that goes back
//!              own/home,tmp  the rest that it may write
//!              told          what the first process of the box says before the program starts
//! ```
//!
//! `azci __exe-job CODE` watches the program: it ends it when the sender says so, when its time is over and when it takes more than it gets, ends
//! everything that it left running, takes the files that changed (`exe_back`), removes what the program had, and writes how it went. When that process is killed itself, the job reads as lost.
//!
//! The walls are those of the system: `exe_jail_linux.rs`, `exe_jail_windows.rs`. Other systems take no program.

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use crate::{
    clock::now_ms,
    defender::{At, Since},
    disk_guard,
    exe_ask::{Ability, Ask, FileSays, Kind, No},
    exe_list,
    fsio::{io_error, write_whole},
    job::{Job, Printed, Spec, State, Status, Store},
    own_end::Left,
    exe_back, own_limits, runner,
};

#[cfg(target_os = "linux")]
use crate::exe_jail_linux as jail;
#[cfg(windows)]
use crate::exe_jail_windows as jail;
#[cfg(not(any(target_os = "linux", windows)))]
use crate::exe_jail_none as jail;

/// The hidden verb of the process that watches the job.
pub const VERB: &str = "__exe-job";
/// What a person reads who allows such programs.
pub const HOW: &str = jail::HOW;
const LOOK: Duration = Duration::from_millis(100);
/// How often the files of the job are counted.
const COUNT_EVERY: Duration = Duration::from_secs(2);
/// The most files that go back.
const MOST_BACK: usize = 19_999;

/// What a program gets of the machine.
// each system reads what it has: Windows knows no signals, and on macOS azci refuses programs of other machines
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Most {
    pub cpus: u64,
    /// In MB, of all processes of the job together.
    pub memory: u64,
    pub processes: u64,
    /// Files that one process has open.
    pub open: u64,
    /// In MB: everything in the folders of the job.
    pub disk: u64,
    pub files: u64,
    /// In MB.
    pub log: u64,
}

/// What the walls get to start a program.
// each system reads what it has: Windows knows no signals, and on macOS azci refuses programs of other machines
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct Plan<'a> {
    pub job: &'a Path,
    pub program: PathBuf,
    pub words: &'a [String],
    /// Those of the sender. The walls add what the system needs.
    pub variables: &'a [(String, String)],
    /// Only Windows has any, and `Ask` refuses them for a program of another system.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub abilities: &'a [Ability],
    pub work: PathBuf,
    pub home: PathBuf,
    pub tmp: PathBuf,
    pub log: PathBuf,
    pub most: Most,
    pub seconds: u64,
}

/// How the first process ended, as the walls say it.
// each system reads what it has: Windows knows no signals, and on macOS azci refuses programs of other machines
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum First {
    Runs,
    /// The program ended with this code, which has 32 bits on Windows.
    Code(i32),
    Signal(i32),
    /// The program never started.
    NotStarted(String),
    /// It took more than it may have, and how much that is.
    Over(String),
}

/// How the job ended.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ended {
    Code(i32),
    Signal(i32),
    Cancelled,
    /// It took more than it gets, or its time is over.
    Stopped(String),
    NotStarted(String),
}

/// Whether this machine can hold a program of another one, and what is missing.
pub fn walls() -> Result<(), String> {
    jail::stands()
}

/// What a pong says about programs, for the machine that asks (`sender`).
pub fn pong_part(store: Option<&Store>, sender: &str) -> serde_json::Value {
    let refuses = store.map_or(Err(No::Off), |store| admit(&store.root, sender)).err();
    serde_json::json!({"os": std::env::consts::OS, "arch": std::env::consts::ARCH, "build": crate::system::windows_build(), "refuses": refuses.map(|no| no.to_json())})
}

/// Whether the programs of this sender run here. The list comes first, so a machine that is not on it hears only that.
fn admit(root: &Path, sender: &str) -> Result<(), No> {
    exe_list::admit(root, sender)?;
    walls().map_err(No::NoWalls)
}

/// Whether this machine takes the job with this command. Asked before a file is fetched, and again before the program starts.
pub fn takes(root: &Path, sender: &str, command: &str) -> Result<Ask, No> {
    admit(root, sender)?;
    let ask = Ask::parse(command).map_err(No::Question)?;
    fits(ask.kind)?;
    Ok(ask)
}

fn fits(program: Kind) -> Result<(), No> {
    let machine = Kind::here().ok_or_else(|| No::NoWalls("azci has no name for its processor".to_string()))?;
    if machine == program { Ok(()) } else { Err(No::Wrong { program, machine }) }
}

/// Whether this machine takes any other job. On Windows azci has no engine yet that runs the shell of a job, so it says so before a file moves.
pub fn other_jobs() -> Result<(), No> {
    if cfg!(windows) { Err(No::OnlyPrograms) } else { Ok(()) }
}

fn mark(job: &Job, name: &str) -> PathBuf {
    job.dir.join(name)
}

/// Whether the job is a program of another machine.
pub fn is_one(job: &Job) -> bool {
    mark(job, "exe").is_file()
}

/// Makes the folder of the job from the files that `fill` writes and starts the process that watches it.
pub fn start(store: &Store, spec: &Spec, secrets: &[u8], sender: &str, fill: &mut dyn FnMut(&Path) -> Result<(), String>) -> Result<Job, String> {
    let ask = takes(&store.root, sender, &spec.command).map_err(|no| no.to_string())?;
    if !secrets.is_empty() {
        return Err(No::Secrets.to_string());
    }
    disk_guard::admit(store)?;
    crate::retention::admit(store)?;
    let job = store.create(spec).map_err(|e| format!("new job: {e}"))?;
    let began = Since::now();
    let made = (|| -> Result<(), String> {
        crate::private::write(&mark(&job, "exe"), sender).map_err(|e| format!("the job folder: {e}"))?;
        fill(&job.work())?;
        // the folder goes back to the sender, and a link in it could lead anywhere
        if let Some(link) = crate::ci_box::link_inside(&job.work())? {
            return Err(format!("the files of the program hold the link {}", link.strip_prefix(job.work()).unwrap_or(&link).display()));
        }
        let program = job.work().join(&ask.program);
        if !fs::symlink_metadata(&program).is_ok_and(|meta| meta.is_file()) {
            return Err(format!("the files have no {}", ask.program));
        }
        // the question says what the file is, and the file itself has the last word
        match Kind::of_file(&program)? {
            FileSays::Program(kind) => fits(kind).map_err(|no| no.to_string()),
            FileSays::Library | FileSays::Other | FileSays::NoProgram => Err(format!("{} is no program that this machine starts", ask.program)),
        }
    })();
    made.and_then(|()| runner::spawn_process(store, &job, VERB, &[], &job.log_path())).map_err(|why| runner::failed(&job, began.instead_of(why, At::Job(&job.dir))))?;
    Ok(job)
}

/// `azci __exe-job CODE`: runs the program to its end and writes how it went.
pub fn supervise(store: &Store, job: &Job) -> Result<(), String> {
    let mut state = State::new(Status::Running);
    state.started_ms = now_ms();
    job.beat();
    job.write_state(&state).map_err(|e| e.to_string())?;
    let _heartbeat = runner::Heartbeat::start(job, Duration::from_millis(runner::BEAT_EVERY_MS));
    let printed_from = job.log_bytes();
    let began = Since::now();
    let (mut ended, mut changed) = run(store, job).unwrap_or_else(|why| (Ended::NotStarted(why), Vec::new()));
    if let Ended::NotStarted(why) = ended {
        ended = Ended::NotStarted(began.instead_of(why, At::Job(&job.dir)));
    }
    if let Some(stopped) = began.said(At::Job(&job.dir)) {
        eprintln!("AzCI: {stopped}");
        // the error that Windows gave for it says less. A program that ended by itself keeps its code
        ended = match ended {
            Ended::NotStarted(_) => Ended::NotStarted(stopped),
            Ended::Stopped(_) => Ended::Stopped(stopped),
            Ended::Code(_) | Ended::Signal(_) | Ended::Cancelled => ended,
        };
    }
    // whoever reads the files of the job from here on reads those of azci, or none
    if let Err(why) = exe_back::exchange(&job.dir) {
        changed.clear();
        ended = Ended::Stopped(format!("its folder could not be taken from it: {why}"));
    }
    clean(job);
    let printed_to = job.log_bytes();
    let said = match &ended {
        Ended::Code(code) => crash(*code),
        Ended::Signal(signal) => Some(format!("signal {} ended the program", crate::system::signal_text(*signal))),
        Ended::Cancelled => Some("the program was ended: the job was cancelled".to_string()),
        Ended::Stopped(why) => Some(format!("the program was ended: {why}")),
        Ended::NotStarted(why) => Some(format!("the program did not start: {why}")),
    };
    if let Some(said) = said {
        eprintln!("AzCI: {said}");
    }
    let listed = write_whole(&mark(job, "outputs"), changed.iter().map(|name| format!("{name}\0")).collect::<String>());
    settle(&mut state, &ended);
    if listed.is_err() && state.status == Status::Passed {
        // without the list the files of the job would be missing in silence
        (state.status, state.exit) = (Status::Failed, Some(1));
    }
    state.printed = match ended {
        Ended::NotStarted(why) => Printed::NotStarted(why),
        Ended::Code(_) | Ended::Signal(_) | Ended::Cancelled | Ended::Stopped(_) => Printed::Between(printed_from, printed_to),
    };
    state.ended_ms = now_ms();
    job.write_state(&state).map_err(|e| e.to_string())?;
    listed
}

/// Windows ends a program that broke a rule with one of its own numbers in place of an exit code, for example c0000005 for a wrong address, and prints no text.
fn crash(code: i32) -> Option<String> {
    let number = code.cast_unsigned();
    let why = match number {
        0xC000_0005 => "it used memory that is not its own",
        0xC000_00FD => "its stack was full",
        0xC000_0135 => "a DLL that it needs is not there; name it with --with",
        0xC000_0139 => "a DLL that it needs has another version",
        0xC000_0374 => "it broke its own memory",
        0xC000_0409 => "it ended itself after an error (abort)",
        _ => "",
    };
    match number {
        0xC000_0000.. if why.is_empty() => Some(format!("Windows ended the program with the number {number:#010X}")),
        0xC000_0000.. => Some(format!("Windows ended the program: {why} ({number:#010X})")),
        _ => None,
    }
}

/// Only a program that ended by itself with 0 passed.
fn settle(state: &mut State, ended: &Ended) {
    (state.status, state.exit, state.signal) = match ended {
        Ended::Code(0) => (Status::Passed, Some(0), None),
        Ended::Code(code) => (Status::Failed, Some(*code), None),
        Ended::Signal(signal) => (Status::Failed, Some(128 + signal), Some(*signal)),
        Ended::Cancelled => (Status::Cancelled, None, None),
        Ended::Stopped(_) => (Status::Failed, Some(124), None),
        Ended::NotStarted(_) => (Status::Failed, Some(127), None),
    };
}

/// Removes what the program had. A folder that stays costs only room on the disk, so the log says it and the job keeps its result.
fn clean(job: &Job) {
    if let Err(why) = exe_back::clean(&job.dir, &jail::remove) {
        eprintln!("AzCI: what the program of job {} had is not all gone: {why}", job.code);
    }
}

/// Runs the program, ends all that it left, and says how it ended and which files it wrote.
fn run(store: &Store, job: &Job) -> Result<(Ended, Vec<String>), String> {
    let ask = Ask::parse(&job.spec().command)?;
    let work = fs::canonicalize(job.work()).map_err(|e| io_error(&job.work(), &e))?;
    let (home, tmp) = (mark(job, "own").join("home"), mark(job, "own").join("tmp"));
    for folder in [&home, &tmp] {
        fs::create_dir_all(folder).map_err(|e| io_error(folder, &e))?;
    }
    let program = work.join(&ask.program);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).map_err(|e| io_error(&program, &e))?;
    }
    let most = jail::most()?;
    let own = [work.clone(), mark(job, "own")];
    own_limits::disk_has_room(&store.root, own_limits::Limits { disk: most.disk, ..own_limits::Limits::small() }, &job.dir).map_err(|why| why.to_string())?;
    let came = exe_back::came(&work)?;
    let plan = Plan { job: &job.dir, program, words: &ask.words, variables: &ask.variables, abilities: &ask.abilities, work: work.clone(), home, tmp, log: job.log_path(), most, seconds: ask.seconds };
    if job.cancel_requested() {
        return Ok((Ended::Cancelled, Vec::new()));
    }
    for ability in &ask.abilities {
        eprintln!("AzCI: {}", ability.said());
    }
    let mut raised = jail::raise(&plan)?;
    let ended = watch(store, job, &ask, most, &own, &mut raised);
    // also after the program ended by itself: what it started may go on
    if raised.end() == Left::Programs {
        return Ok((Ended::Stopped("processes that it left behind could not be ended".to_string()), Vec::new()));
    }
    let ended = ended?;
    match exe_back::take(&job.dir, &job.work(), &came, most.disk, MOST_BACK) {
        Ok(back) => {
            if let Some(said) = back.sentence() {
                eprintln!("AzCI: {said}");
            }
            Ok((ended, back.files))
        }
        Err(why) => Ok((Ended::Stopped(format!("its files do not go back: {why}")), Vec::new())),
    }
}

fn watch(store: &Store, job: &Job, ask: &Ask, most: Most, own: &[PathBuf], raised: &mut jail::Raised) -> Result<Ended, String> {
    let (began, mut counted, mut disk) = (Instant::now(), Instant::now(), disk_guard::Watch::start(store));
    let over = |full: &mut disk_guard::Watch| -> Result<Option<String>, String> {
        let (megabytes, files) = own_limits::taken(own, most.files)?;
        Ok(if megabytes > most.disk {
            Some(format!("its files take {megabytes} MB, and it may have {}", most.disk))
        } else if files > most.files {
            Some(format!("it has over {} files", most.files))
        } else {
            full.full()
        })
    };
    loop {
        match raised.look()? {
            First::Runs => {}
            // one that wrote too much and ended before the next look is over the limit all the same
            First::Code(code) => return Ok(over(&mut disk)?.map_or(Ended::Code(code), Ended::Stopped)),
            First::Signal(signal) => return Ok(Ended::Signal(signal)),
            First::NotStarted(why) => return Ok(Ended::NotStarted(why)),
            First::Over(why) => return Ok(Ended::Stopped(why)),
        }
        if job.cancel_requested() {
            return Ok(Ended::Cancelled);
        }
        if began.elapsed().as_secs() >= ask.seconds {
            return Ok(Ended::Stopped(format!("it ran for {} seconds, the time that it had", ask.seconds)));
        }
        if job.log_bytes() > most.log << 20 {
            return Ok(Ended::Stopped(format!("its log is over {} MB", most.log)));
        }
        if counted.elapsed() >= COUNT_EVERY {
            if let Some(why) = over(&mut disk)? {
                return Ok(Ended::Stopped(why));
            }
            counted = Instant::now();
        }
        thread::sleep(LOOK);
    }
}

/// The process that watched the program was killed: what it left running is ended, once.
pub fn reap(job: &Job) {
    let done = mark(job, "reaped");
    if is_one(job) && !done.exists() && jail::end_of(&job.dir) == Left::Nothing {
        // its list of files is not there, so none of them goes back
        if let Err(why) = exe_back::exchange(&job.dir) {
            eprintln!("AzCI: the folder of job {}: {why}", job.code);
        }
        clean(job);
        // drop: with the mark still there the next start of the service goes over this job once more, and finds it clean
        let _ = crate::private::write(&done, "");
    }
}

#[cfg(test)]
#[path = "exe_box_test.rs"]
mod tests;
