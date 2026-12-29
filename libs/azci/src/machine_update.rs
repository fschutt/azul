//! The update of azci on this machine, in the order of [`azlin_update_flow::flow`]: tested before, the old program kept, the new one put in, tested after,
//! back by itself when something is worse.
//!
//! The program that runs this is the OLD one: it is in memory and goes on when its file is replaced. If the new program crashes at
//! its start, the old one is still there to put its own file back.
//! Only a program that was checked against a signed text gets here: `release::stage` put it beside the old one as `azci.next`.
//!
//! When the machine goes down in the middle, a small service (`azci-update`) starts the KEPT program at the next boot, and it takes the update up
//! (`azci update --continue`). A machine without a service manager does that at the next `azci update`.
//!
//! Jobs that run go on: the process that watches a job is not the listener. Where the system would end them with the listener, the update waits for them.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use azlin_update_flow::{
    check::{short, Finding, Findings},
    flow::{self, BackAlone, Bench, Closed, End, Hands, NotBegun, Opened, Overtime, Report, Task, Trouble, When},
    journal::{Journal, Place, Stage},
    lock::{self, NoTurn, Turn},
    said::Said,
};

use crate::{clock::now_ms, job::Store, mesh::net::release, node_bring};

/// The service that takes an update up after the machine went down.
pub const UNIT_NAME: &str = "azci-update";
/// How long one test may take: the first job of a new program can fetch its engine.
const TEST_TIME: Duration = Duration::from_secs(600);
/// How long an update waits for jobs that would end with the listener.
const JOBS_TIME: Duration = Duration::from_secs(1800);
/// How long the listener may take until it says that it serves.
const LISTENER_TIME: Duration = Duration::from_secs(60);
const LOOK: Duration = Duration::from_millis(500);

/// The files of an update, beside the program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Files {
    pub program: PathBuf,
    /// The new program, before it is put in.
    pub new: PathBuf,
    /// The old program.
    pub prev: PathBuf,
    /// The new program after a way back: a process that it started still finds its own file. The next update takes it away.
    pub failed: PathBuf,
    /// The serial of the release: of the one in place, and of the one that comes.
    pub serial: PathBuf,
    pub new_serial: PathBuf,
    /// The folder of the record and of the lock. It is beside the program, so root and a person who update the same program share one lock.
    pub state: PathBuf,
}

impl Files {
    pub fn of(program: &Path) -> Files {
        let beside = |end: &str| {
            let mut name = program.as_os_str().to_os_string();
            name.push(end);
            PathBuf::from(name)
        };
        Files {
            program: program.to_path_buf(),
            new: beside(".next"),
            prev: beside(".prev"),
            failed: beside(".failed"),
            serial: program.with_file_name(".azci.serial"),
            new_serial: program.with_file_name(".azci.serial.new"),
            state: program.with_file_name(".azci.update"),
        }
    }

    /// The files of the program that runs, whichever name its file has now.
    pub fn of_this_process() -> Result<Files, String> {
        let own = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("the file of this program is not known: {e}"))?;
        Ok(Files::of(&program_of(&own)))
    }
}

/// The names that the file of a running azci can get: the kept one, the one that was sent, the old one in the moment of the swap, and the new one after a
/// way back.
const ENDS: [&str; 4] = [".prev", ".new", ".next", ".failed"];

/// The place of the program whose file is `own` now.
fn program_of(own: &Path) -> PathBuf {
    own.to_str().and_then(|path| ENDS.iter().find_map(|end| path.strip_suffix(end))).map_or_else(|| own.to_path_buf(), PathBuf::from)
}

/// The machine around the program: what is tested, and what is started again. The tests of this module have a made-up one.
pub trait Machine {
    /// Tests the program at `program`.
    fn test(&mut self, program: &Path, when: When) -> Findings;
    /// Waits until no job runs that would end with the listener.
    ///
    /// # Errors
    ///
    /// Jobs still run, so the update waits for them.
    fn wait_for_jobs(&mut self) -> Result<(), String>;
    /// Starts the services of azci again, with `program`.
    ///
    /// # Errors
    ///
    /// The service that failed to start.
    fn restart(&mut self, program: &Path) -> Result<(), String>;
    /// Makes sure that `kept` takes the update up when the machine starts again.
    ///
    /// # Errors
    ///
    /// Writing the file of the service failed.
    fn watch_over(&mut self, kept: &Path) -> Result<(), String>;
    /// The update is over.
    fn end_watch(&mut self);
}

struct Program<'a> {
    files: Files,
    machine: &'a mut dyn Machine,
}

fn named(path: &Path, e: &std::io::Error) -> String {
    format!("{}: {e}", path.display())
}

/// Gives the bytes of `from` to `to` in one step: whatever happens, `to` is whole, the old or the new one. `from` stays.
fn give(from: &Path, to: &Path) -> Result<(), String> {
    let mut name = to.as_os_str().to_os_string();
    name.push(".part");
    let part = PathBuf::from(name);
    let done = fs::copy(from, &part).and_then(|_| fs::File::open(&part)?.sync_all()).map_err(|e| named(&part, &e)).and_then(|()| fs::rename(&part, to).map_err(|e| named(to, &e)));
    if done.is_err() {
        let _ = fs::remove_file(&part); // drop: a part of a copy; the error is told
    }
    done
}

/// The names in the folder of `path` are on the disk.
fn sync_folder(path: &Path) -> Result<(), String> {
    if cfg!(unix) {
        let folder = path.parent().unwrap_or(path);
        fs::File::open(folder).and_then(|folder| folder.sync_all()).map_err(|e| named(folder, &e))?;
    }
    Ok(())
}

/// Puts `new` in the place of `program`. The file of the old program keeps a name, `prev`: a process of azci that runs starts its own file by the name that
/// the system knows for it. Where the system cannot swap two names, that is a rename.
fn swap(files: &Files) -> Result<(), String> {
    if exchange(&files.new, &files.program) {
        // `new` is the old file now, and `prev` a copy with the same bytes
        fs::rename(&files.new, &files.prev).map_err(|e| named(&files.prev, &e))?;
    } else {
        fs::rename(&files.new, &files.program).map_err(|e| named(&files.program, &e))?;
    }
    sync_folder(&files.program)
}

/// Puts the kept program back. The file of the new one keeps a name, `failed`, for the processes that it started: with a deleted file they could start
/// nothing more. Comes twice when it was broken off: with the old program in place it changes nothing.
fn swap_back(files: &Files) -> Result<(), String> {
    let same = |one: &Path, other: &Path| matches!((crate::runtime::sha256(one), crate::runtime::sha256(other)), (Ok(one), Ok(other)) if one == other);
    if !same(&files.program, &files.prev) {
        give(&files.prev, &files.new)?;
        if exchange(&files.new, &files.program) {
            fs::rename(&files.new, &files.failed).map_err(|e| named(&files.failed, &e))?;
        } else {
            fs::rename(&files.new, &files.program).map_err(|e| named(&files.program, &e))?;
        }
    }
    sync_folder(&files.program)
}

/// Swaps two names in one step; false where the system or the disk cannot.
#[cfg(target_os = "linux")]
fn exchange(one: &Path, other: &Path) -> bool {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let (Ok(one), Ok(other)) = (CString::new(one.as_os_str().as_bytes()), CString::new(other.as_os_str().as_bytes())) else { return false };
    // SAFETY: both paths end with a zero byte and live until the call is over; the call changes two names and no memory.
    unsafe { libc::syscall(libc::SYS_renameat2, libc::AT_FDCWD, one.as_ptr(), libc::AT_FDCWD, other.as_ptr(), libc::RENAME_EXCHANGE) == 0 }
}

#[cfg(not(target_os = "linux"))]
fn exchange(_one: &Path, _other: &Path) -> bool {
    false
}

/// Whether a process of any user runs from this file. Linux answers "text file busy" when such a file is opened for writing, and the question uses that.
fn runs_from(file: &Path) -> bool {
    matches!(fs::OpenOptions::new().write(true).open(file), Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy)
}

impl Program<'_> {
    /// Jobs and settings are files that the old and the new program both read, so azci can stay open: a job that comes in during the update is there after
    /// a way back too.
    fn stays_open() -> Closed {
        Closed::NotNeeded("the jobs and the settings stay where they are".into())
    }
}

impl Hands for Program<'_> {
    fn begins(&mut self, _journal: &Journal) {}

    /// Each step ends by itself in time ([`Overtime::EndsItself`]): this says how long the slowest one of a stage waits.
    fn limit(&self, stage: Stage) -> Duration {
        match stage {
            Stage::Keeping => JOBS_TIME + TEST_TIME,
            Stage::Known | Stage::PutIn | Stage::Opened | Stage::OldInPlace => TEST_TIME * 2,
            Stage::Closing | Stage::PuttingIn | Stage::Opening | Stage::GoingBack => TEST_TIME,
        }
    }

    fn test(&mut self, when: When, _before: &Findings) -> Findings {
        self.machine.test(&self.files.program, when)
    }

    fn may_begin(&mut self, _before: &Findings) -> Result<(), Said> {
        if self.files.new.is_file() {
            Ok(())
        } else {
            Err(format!("{} is missing", self.files.new.display()).into())
        }
    }

    fn close(&mut self) -> Closed {
        Program::stays_open()
    }

    fn closed(&mut self) -> Closed {
        Program::stays_open()
    }

    fn open(&mut self) -> Opened {
        Opened::Answers
    }

    fn keep(&mut self) -> Result<String, Said> {
        self.machine.wait_for_jobs()?;
        give(&self.files.program, &self.files.prev)?;
        sync_folder(&self.files.prev)?;
        self.machine.watch_over(&self.files.prev)?;
        Ok(self.files.prev.display().to_string())
    }

    fn put_in(&mut self) -> Result<(), Said> {
        swap(&self.files)?;
        Ok(self.machine.restart(&self.files.program)?)
    }

    /// The new program goes on in the memory of the listener until [`Hands::start_old`] starts that again.
    fn put_back(&mut self) -> Result<(), Said> {
        Ok(swap_back(&self.files)?)
    }

    fn start_old(&mut self) -> Result<(), Said> {
        Ok(self.machine.restart(&self.files.program)?)
    }

    /// Always yes: the jobs and the settings are files that both programs read.
    fn back_alone(&mut self) -> BackAlone {
        BackAlone::Yes
    }

    fn to_type(&self) -> String {
        "azci update --continue".to_string()
    }

    fn trouble(&mut self, trouble: &Trouble) {
        eprintln!("AzCI: the update does not get on ({}, start {}). To go on with it: {}", trouble.stage.word(), trouble.starts, trouble.to_type);
    }

    fn tidy(&mut self, end: &End) {
        match end {
            End::Done { .. } => {
                if self.files.new_serial.is_file() {
                    let _ = fs::rename(&self.files.new_serial, &self.files.serial); // drop: the next look at the release writes it, the bytes say which one it is
                }
                if !runs_from(&self.files.failed) {
                    let _ = fs::remove_file(&self.files.failed); // drop: not there, or the next good update takes it
                }
            }
            End::StayedOld { .. } | End::WentBack { .. } => {
                for left in [&self.files.new, &self.files.new_serial] {
                    let _ = fs::remove_file(left); // drop: not there, or the next update writes over it
                }
            }
            // a person looks at it: everything stays
            End::Undecided { .. } | End::Broken { .. } => return,
        }
        self.machine.end_watch();
    }
}

/// Why no update was made.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum NoUpdate {
    /// This process runs the program that an update took back. It only finishes its jobs; the named program is the one that updates.
    TakenBack(PathBuf),
    Turn(NoTurn),
    NotBegun(NotBegun),
}

impl std::fmt::Display for NoUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NoUpdate::TakenBack(program) => write!(f, "this program was taken back by an update: use {}", program.display()),
            NoUpdate::Turn(why) => write!(f, "{why}"),
            NoUpdate::NotBegun(why @ NotBegun::Unfinished(_)) => write!(f, "{why}: azci update --continue ends it"),
            NoUpdate::NotBegun(why @ NotBegun::Unreadable(_)) => write!(f, "{why}"),
        }
    }
}

/// Takes the turn of the updates of this program.
pub fn turn(files: &Files) -> Result<Turn, NoUpdate> {
    let own = std::env::current_exe().and_then(fs::canonicalize).unwrap_or_default();
    turn_of(&own, files)
}

/// The turn for the process whose file is `own`.
fn turn_of(own: &Path, files: &Files) -> Result<Turn, NoUpdate> {
    if own == files.failed {
        return Err(NoUpdate::TakenBack(files.program.clone()));
    }
    lock::take(&files.state).map_err(NoUpdate::Turn)
}

/// Brings the program that stands as [`Files::new`] into the place of the one that runs.
pub fn bring(turn: &Turn, files: Files, from: &str, to: &str, machine: &mut dyn Machine, on: &mut dyn FnMut(Stage)) -> Result<Report, NoUpdate> {
    let task = Task { part: "azci".to_string(), from: from.to_string(), to: to.to_string() };
    let place = Place::new(&files.state);
    flow::run(turn, &task, &mut Program { files, machine }, &mut Bench { place: &place, clock: &now_ms, on, overtime: Overtime::EndsItself }).map_err(NoUpdate::NotBegun)
}

/// The update that was broken off here, or that waits for a person.
///
/// # Errors
///
/// Its record cannot be read.
pub fn unfinished(files: &Files) -> Result<Option<Journal>, String> {
    Place::new(&files.state).read()
}

/// Takes up the update that was broken off; `None` when there is none.
pub fn go_on(files: Files, machine: &mut dyn Machine, on: &mut dyn FnMut(Stage)) -> Result<Option<Report>, NoUpdate> {
    let turn = turn(&files)?;
    let place = Place::new(&files.state);
    flow::resume(&turn, &mut Program { files, machine }, &mut Bench { place: &place, clock: &now_ms, on, overtime: Overtime::EndsItself }).map_err(NoUpdate::NotBegun)
}

// ---------------------------------------------------------------------------------------------------------------
// this machine

/// The machine that this process runs on.
pub struct ThisMachine<'a> {
    pub store: &'a Store,
    /// The process of the listener before it was started again.
    listener_was: Option<u32>,
    jobs_time: Duration,
    /// Root updates the program of a person: the jobs, the store and the services are the person's, and root leaves no files there.
    by_sudo: bool,
}

const BY_SUDO: &str = "sudo runs the update, and the jobs are yours: azci update tests them";

impl<'a> ThisMachine<'a> {
    pub fn new(store: &'a Store) -> ThisMachine<'a> {
        ThisMachine { store, listener_was: None, jobs_time: JOBS_TIME, by_sudo: crate::private::is_by_sudo() }
    }
}

/// Runs `command` for at most `time`; an error is what it said last.
fn ends_well(mut command: Command, time: Duration) -> Result<String, String> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = crate::system::when_free(|| command.spawn()).map_err(|e| format!("it does not start: {e}"))?;
    let (out, err) = (reader(child.stdout.take()), reader(child.stderr.take()));
    let began = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if began.elapsed() < time => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) | Err(_) => {
                end_group(child.id());
                let _ = child.kill(); // drop: it ended in this moment
                let _ = child.wait(); // drop: it was ended above, and this only takes its entry away
                return Err(format!("no end after {} s", time.as_secs()));
            }
        }
    };
    // a process that it left behind can hold the pipe open: what it said until now is enough
    let said = |from: std::sync::mpsc::Receiver<String>| from.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    let (out, err) = (said(out), said(err));
    if status.success() {
        return Ok(out);
    }
    let last = err.lines().chain(out.lines()).rev().find(|line| !line.trim().is_empty()).unwrap_or("it said nothing").to_string();
    Err(short(&format!("{status}: {last}")))
}

/// The most that is read of what a test says.
const MOST_SAID: u64 = 64 << 10;

fn reader(from: Option<impl std::io::Read + Send + 'static>) -> std::sync::mpsc::Receiver<String> {
    use std::io::Read;
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut from) = from {
            let _ = from.by_ref().take(MOST_SAID).read_to_end(&mut bytes); // drop: what was read until then is shown
            let _ = std::io::copy(&mut from, &mut std::io::sink()); // drop: the rest is only taken so that the program is not held up
        }
        let _ = send.send(String::from_utf8_lossy(&bytes).into_owned()); // drop: nobody waits any more
    });
    receive
}

#[cfg(unix)]
fn end_group(leader: u32) {
    if let Ok(group) = i32::try_from(leader) {
        // SAFETY: a signal to the group that `ends_well` made for its child.
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
}

#[cfg(not(unix))]
fn end_group(_leader: u32) {}

/// Whether the program says what it is.
fn starts(program: &Path) -> Finding {
    let mut command = Command::new(program);
    command.arg("--version");
    Finding::of(ends_well(command, Duration::from_secs(30)).and_then(|said| if said.trim_start().starts_with("azci ") { Ok(()) } else { Err(format!("it says {:?} to --version", short(&said))) }))
}

/// Whether the program runs a small job in the sandbox.
#[cfg(unix)]
fn runs_a_job(program: &Path, store: &Store) -> Finding {
    let mut command = Command::new("sh");
    command.arg("-c").arg(crate::node::smoke_script_for(&crate::shell::quote(&program.display().to_string()))).env("AZCI_HOME", &store.root).envs(crate::nodehome::pairs());
    Finding::of(ends_well(command, TEST_TIME).and_then(|said| if said.contains("hello from AzCI") { Ok(()) } else { Err("the job did not say its line".to_string()) }))
}

#[cfg(not(unix))]
fn runs_a_job(_program: &Path, _store: &Store) -> Finding {
    Finding::NotTested("the small job needs a Unix shell".into())
}

/// Tests whether the program can start the sandbox of a native job. On a machine that forbids it the test fails before and after the update alike.
fn makes_a_box(program: &Path) -> Finding {
    let mut command = Command::new(program);
    command.arg(crate::own_box::TRY);
    Finding::of(ends_well(command, Duration::from_secs(60)).map(drop))
}

impl Machine for ThisMachine<'_> {
    fn test(&mut self, program: &Path, when: When) -> Findings {
        let mut out = Findings::default();
        out.note("start", starts(program));
        if self.by_sudo {
            out.note("job", Finding::NotTested(BY_SUDO.into()));
            return out;
        }
        out.note("job", runs_a_job(program, self.store));
        if cfg!(target_os = "linux") {
            out.note("native box", makes_a_box(program));
        }
        services::test(self.store, when, self.listener_was, &mut out);
        out
    }

    fn wait_for_jobs(&mut self) -> Result<(), String> {
        if self.by_sudo || !services::end_jobs() {
            return Ok(());
        }
        let began = Instant::now();
        loop {
            let running = crate::update::running_here(self.store);
            if running == 0 {
                return Ok(());
            }
            if began.elapsed() >= self.jobs_time {
                return Err(format!("{running} jobs still run after {} minutes: nothing was changed", self.jobs_time.as_secs() / 60));
            }
            std::thread::sleep(LOOK);
        }
    }

    fn restart(&mut self, program: &Path) -> Result<(), String> {
        if self.by_sudo {
            return Ok(());
        }
        self.listener_was = services::listener();
        services::restart(self.store, program)
    }

    fn watch_over(&mut self, kept: &Path) -> Result<(), String> {
        if self.by_sudo { Ok(()) } else { services::watch_over(self.store, kept) }
    }

    fn end_watch(&mut self) {
        if !self.by_sudo {
            services::end_watch(self.store);
        }
    }
}

mod services {
    use super::*;
    use crate::{
        mesh::{listener, net::util::Home},
        service::{self, Manager, Unit},
    };

    /// Whether the jobs of this machine end when its listener is started again.
    pub fn end_jobs() -> bool {
        match listener::manager_here() {
            // the unit says KillMode=process
            Some(Manager::Systemd) | None => false,
            Some(Manager::Launchd | Manager::Schtasks) => true,
        }
    }

    /// The process of the listener.
    pub fn listener() -> Option<u32> {
        listener::serving(&Home::open().ok()?).map(|beat| beat.pid)
    }

    /// The units of azci that systemd holds for this user, without the one of the update.
    fn others() -> Vec<String> {
        if listener::manager_here() != Some(Manager::Systemd) {
            return Vec::new();
        }
        let Some(home) = crate::nodehome::home_folder() else { return Vec::new() };
        let names = fs::read_dir(home.join(".config/systemd/user")).into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok());
        let own = |name: &String| name.starts_with("azci-") && name.ends_with(".service") && ![UNIT_NAME, listener::UNIT_NAME].iter().any(|not| name.strip_suffix(".service") == Some(not));
        let mut units: Vec<String> = names.filter(own).take(50).collect();
        units.sort();
        units
    }

    fn systemctl(words: &[&str]) -> Result<String, String> {
        let words: Vec<String> = ["systemctl", "--user"].iter().chain(words).map(ToString::to_string).collect();
        service::ask_for_real(&words)
    }

    pub fn test(store: &Store, when: When, was: Option<u32>, out: &mut Findings) {
        if listener::is_installed_here(store) || listener().is_some() {
            out.note("listener", serves(store, when, was));
        }
        for unit in others() {
            // a service that a person had stopped stays stopped, and the test passes
            let state = systemctl(&["show", "-p", "ActiveState", "--value", &unit]);
            out.note(&unit, match state.as_deref().map(str::trim) {
                Ok("active" | "activating") => Finding::Works,
                Ok(other) => Finding::Bad(other.into()),
                Err(why) => Finding::NotTested(why.as_str().into()),
            });
        }
    }

    /// Whether the listener serves and lets the members in. After it was started again another process has to say so.
    fn serves(store: &Store, when: When, was: Option<u32>) -> Finding {
        let began = Instant::now();
        let mut last = "it does not serve".to_string();
        loop {
            if let Some(beat) = Home::open().ok().as_ref().and_then(listener::serving) {
                match beat.lets_in.trouble() {
                    Some(why) => last = short(&format!("it lets nobody in: {why}")),
                    None if when != When::Before && Some(beat.pid) == was => last = "it was not started again".to_string(),
                    None => return Finding::Works,
                }
            }
            if when == When::Before || began.elapsed() >= LISTENER_TIME {
                return if listener::waits_for_a_network(store) { Finding::NotTested("this machine is in no network yet".into()) } else { Finding::Bad(last.into()) };
            }
            std::thread::sleep(LOOK);
        }
    }

    pub fn restart(store: &Store, program: &Path) -> Result<(), String> {
        listener::restart_with(store, program).map_err(|why| format!("the listener: {why}"))?;
        for unit in others() {
            systemctl(&["try-restart", &unit]).map_err(|why| format!("{unit}: {why}"))?;
        }
        Ok(())
    }

    /// Writes and enables the service that goes on with the update after a restart of the machine. Until then this process does the work.
    fn unit(store: &Store, kept: &Path) -> Result<Unit, String> {
        Ok(Unit {
            name: UNIT_NAME.to_string(),
            program: kept.to_path_buf(),
            args: vec!["update".to_string(), "--continue".to_string()],
            folder: store.root.clone(),
            env: service::env_for(store, &crate::nodehome::node_dir()?),
            about: "azci: ends an update that was broken off".to_string(),
        })
    }

    pub fn watch_over(store: &Store, kept: &Path) -> Result<(), String> {
        let (Some(manager), Some(home)) = (listener::manager_here(), crate::nodehome::home_folder()) else { return Ok(()) };
        let unit = unit(store, kept)?;
        let Some(file) = service::unit_path(manager, &home, &unit) else { return Ok(()) };
        // without a service of its own azci has no boot to take care of: the next `azci update` takes it up
        if !listener::is_installed_here(store) && others().is_empty() {
            return Ok(());
        }
        fs::create_dir_all(file.parent().unwrap_or(&home)).and_then(|()| fs::write(&file, service::unit_text(manager, &unit))).map_err(|e| named(&file, &e))?;
        match manager {
            Manager::Systemd => systemctl(&["daemon-reload"]).and_then(|_| systemctl(&["enable", UNIT_NAME])).map(drop).map_err(|why| format!("{UNIT_NAME}: {why}")),
            // launchd reads the folder at the next login
            Manager::Launchd | Manager::Schtasks => Ok(()),
        }
    }

    pub fn end_watch(store: &Store) {
        let (Some(manager), Some(home)) = (listener::manager_here(), crate::nodehome::home_folder()) else { return };
        let Some(file) = unit(store, Path::new("/")).ok().and_then(|unit| service::unit_path(manager, &home, &unit)).filter(|file| file.is_file()) else { return };
        if manager == Manager::Systemd {
            // without --now, because this process may be that service itself
            let _ = systemctl(&["disable", UNIT_NAME]); // drop: a service that is left finds no update and ends
        }
        let _ = fs::remove_file(&file); // drop: a service that is left finds no update and ends
        if manager == Manager::Systemd {
            let _ = systemctl(&["daemon-reload"]); // drop: the file is gone, systemd hears it at the next reload
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// what a person reads

/// The step as a line of the command line.
pub fn step_line(stage: Stage) -> &'static str {
    match stage {
        Stage::Known => "tests before the update",
        Stage::Closing | Stage::Keeping => "keeps the program of now",
        Stage::PuttingIn => "puts the new program in",
        Stage::PutIn | Stage::Opening | Stage::Opened => "tests after the update",
        Stage::GoingBack => "goes back",
        Stage::OldInPlace => "starts the old program and tests it",
    }
}

/// The end as lines of the command line.
pub fn end_lines(report: &Report) -> Vec<String> {
    let (from, to) = (&report.from, &report.to);
    let mut lines = match &report.end {
        End::Done { copy, tests } => {
            let mut lines = vec![format!("azci {from} -> {to}, {} tests good", tests.good), format!("the old program is {copy}")];
            lines.extend(tests.bad_before.iter().map(|name| format!("{name}: did not work before the update either")));
            lines.extend(tests.not_tested.iter().map(|(name, why)| format!("{name}: not tested, {why}")));
            lines
        }
        End::StayedOld { why } => vec![format!("azci {from} stays: {why}")],
        End::WentBack { why, .. } => vec![format!("azci {from} runs again. {to} was not good: {why}")],
        End::Undecided { why, loses, to_type, .. } => vec![format!("azci {to} runs and is not good: {why}. Going back loses {loses}"), format!("To test it again: {to_type}")],
        End::Broken { why, back, copy, to_type, .. } => {
            let mut lines = vec![format!("azci {to} was not good: {why}"), format!("azci {from} did not come back: {back}")];
            lines.extend(copy.iter().map(|copy| format!("the old program is {copy}")));
            lines.push(format!("To try it again: {to_type}"));
            lines
        }
    };
    if let flow::Record::NotWritten(why) = &report.record {
        lines.push(format!("the end was not written down: {why}"));
    }
    lines
}

/// The end for the JSON of the command line.
pub fn end_json(report: &Report) -> serde_json::Value {
    let (good, worse, copy) = match &report.end {
        End::Done { tests, copy } => (Some(tests), None, Some(copy.clone())),
        End::WentBack { why, tests } => (Some(tests), Some(why.to_string()), None),
        End::StayedOld { why } => (None, Some(why.to_string()), None),
        End::Undecided { why, copy, .. } => (None, Some(why.to_string()), Some(copy.clone())),
        End::Broken { why, back, copy, .. } => (None, Some(format!("{why}; {back}")), copy.clone()),
    };
    serde_json::json!({
        "end": report.end.word(), "from": report.from, "to": report.to, "why": worse, "previous": copy, "tests": good,
        "took_ms": report.took.iter().map(|(stage, ms)| (stage.word().to_string(), serde_json::Value::from(*ms))).collect::<serde_json::Map<_, _>>(),
    })
}

/// The JSON of an update that was made.
pub fn answer(report: &Report, base: &str, program: &Path) -> serde_json::Value {
    let done = matches!(report.end, End::Done { .. });
    let mut out = serde_json::json!({"v": 1, "ok": done, "updated": done, "source": base, "file": program.display().to_string()});
    if let (Some(out), serde_json::Value::Object(end)) = (out.as_object_mut(), end_json(report)) {
        out.extend(end);
    }
    out
}

/// Says a step as it begins, beside the answer.
pub fn say_step(stage: Stage) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "AzCI: {}", step_line(stage)); // drop: a terminal that went away ends no update
}

/// Says the end, unless the JSON has said it, and gives the exit code: 0 when the new program runs.
pub fn say_end(report: &Report, was_said: bool) -> u8 {
    if !was_said {
        for line in end_lines(report) {
            crate::say(&line);
        }
    }
    u8::from(!matches!(report.end, End::Done { .. }))
}

/// Ignores the hang-up signal, so that an update goes on when the ssh connection of the person breaks.
pub fn stay_without_a_terminal() {
    #[cfg(unix)]
    // SAFETY: SIG_IGN is no function of ours, and the call changes one entry of this process.
    unsafe {
        libc::signal(libc::SIGHUP, libc::SIG_IGN);
    }
}

/// The word that a listener starts for an order of the owner: `azci __take-release RUN`.
pub const TAKE_RELEASE: &str = "__take-release";

/// `azci __take-release RUN`: what `azci update --apply` does, with the answer in the file for the machine that ordered it.
pub fn take_release(store: &Store, args: &[String]) -> Result<u8, String> {
    let [run] = args else { return Err(format!("usage: azci {TAKE_RELEASE} RUN")) };
    if !is_run(run) {
        return Err(format!("usage: azci {TAKE_RELEASE} RUN"));
    }
    stay_without_a_terminal();
    let files = Files::of_this_process()?;
    let turn = turn(&files).map_err(|why| why.to_string())?;
    keep_answer(&files, &running(run))?;
    let answer = match crate::mesh::net::cli::take_release(store, &turn, &files) {
        Ok(Some(report)) => named_run(run, answer(&report, "", &files.program)),
        Ok(None) => serde_json::json!({"v": 1, "run": run, "end": node_bring::CURRENT}),
        Err(why) => not_begun(run, &why),
    };
    keep_answer(&files, &answer)?;
    Ok(0)
}

fn running(run: &str) -> serde_json::Value {
    serde_json::json!({"v": 1, "run": run, "end": node_bring::RUNNING})
}

fn keep_answer(files: &Files, answer: &serde_json::Value) -> Result<(), String> {
    crate::fsio::write_private(&files.state.join(node_bring::ANSWER), format!("{answer}\n"))
}

/// The answer of the last ordered update; `None` before the first one.
pub fn kept_answer(files: &Files) -> Option<String> {
    crate::fsio::read_capped(&files.state.join(node_bring::ANSWER), 64 << 10).ok().map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// `azci __take-new RUN SHA384` on a node: puts the program in that was sent as `azci.new`. The answer is also kept in a file, for the one who sent it and
/// lost the connection.
pub fn take_new(store: &Store, args: &[String]) -> Result<u8, String> {
    let (run, sha384) = match args {
        [can] if can == node_bring::CAN => return Ok(0),
        [run, sha384] if is_run(run) && sha384.len() == 96 && sha384.bytes().all(|b| b.is_ascii_hexdigit()) => (run, sha384),
        _ => return Err(format!("usage: azci {} RUN SHA384", node_bring::COMMAND)),
    };
    stay_without_a_terminal();
    let files = Files::of_this_process()?;
    let turn = match turn(&files) {
        Ok(turn) => turn,
        // the file belongs to the update that runs
        Err(why) => {
            crate::say_json(&not_begun(run, &why.to_string()));
            return Ok(1);
        }
    };
    keep_answer(&files, &running(run))?;
    let (answer, code) = match put_sent(&turn, &files, sha384, &mut ThisMachine::new(store)) {
        Ok(report) => (named_run(run, answer(&report, "", &files.program)), u8::from(!matches!(report.end, End::Done { .. }))),
        Err(why) => (not_begun(run, &why), 1),
    };
    let kept = keep_answer(&files, &answer);
    crate::say_json(&answer);
    // the one who asked has the answer; only a lost connection would need the file
    if let Err(why) = kept {
        eprintln!("AzCI: the answer was not kept: {why}");
    }
    Ok(code)
}

/// The word of a run is made by the azci that sends: letters, digits and `-`.
pub fn is_run(word: &str) -> bool {
    (1..=64).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn not_begun(run: &str, why: &str) -> serde_json::Value {
    serde_json::json!({"v": 1, "run": run, "end": node_bring::NOT_BEGUN, "why": why})
}

fn named_run(run: &str, mut answer: serde_json::Value) -> serde_json::Value {
    if let Some(answer) = answer.as_object_mut() {
        answer.insert("run".to_string(), run.into());
    }
    answer
}

/// Puts the program in that was sent. It is copied first: another one can be sent while this one is tested.
fn put_sent(turn: &Turn, files: &Files, sha384: &str, machine: &mut dyn Machine) -> Result<Report, String> {
    // before anything is written: the files of an update that was broken off are still needed
    if let Some(open) = unfinished(files)? {
        return Err(NoUpdate::NotBegun(NotBegun::Unfinished(Box::new(open))).to_string());
    }
    let mut sent = files.program.as_os_str().to_os_string();
    sent.push(".new");
    let sent = PathBuf::from(sent);
    let (from, to) = (release::version_of(&files.program).unwrap_or_else(|_| "?".to_string()), release::version_of(&sent)?);
    let _ = fs::remove_file(&files.new_serial); // drop: of a release that was not put in; a sent program has no serial
    release::stage(&sent, &files.program, &to, release::Digest::Id(&format!("sha384:{sha384}"))).map_err(|why| why.to_string())?;
    let report = bring(turn, files.clone(), &from, &to, machine, &mut say_step).map_err(|why| why.to_string())?;
    if matches!(report.end, End::Done { .. }) {
        let _ = fs::remove_file(&sent); // drop: a second copy of the program that runs now
    }
    Ok(report)
}

/// An update that was broken off ended now: the one who sent the program reads that in the same file.
fn tell_sender(files: &Files, report: &Report) {
    let file = files.state.join(node_bring::ANSWER);
    let Some(kept) = kept_answer(files).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()) else { return };
    let Some(run) = kept.get("run").and_then(serde_json::Value::as_str).filter(|run| is_run(run) && kept.get("end").and_then(serde_json::Value::as_str) == Some(node_bring::RUNNING)) else { return };
    let _ = crate::fsio::write_private(&file, format!("{}\n", named_run(run, answer(report, "", &files.program)))); // drop: `azci update` on the machine says it too
}

/// `azci update --continue`: takes up the update that was broken off. The kept program does it, when it is there: the new one may be the fault.
pub fn continue_command(store: &Store, json_out: bool) -> Result<u8, String> {
    stay_without_a_terminal();
    let files = Files::of_this_process()?;
    let Some(journal) = unfinished(&files)? else {
        services::end_watch(store);
        crate::say("no update is open on this machine");
        return Ok(0);
    };
    let own = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| format!("the file of this program is not known: {e}"))?;
    let kept = journal.copy.as_ref().map(PathBuf::from).and_then(|kept| fs::canonicalize(kept).ok());
    if let Some(kept) = kept.filter(|kept| *kept != own) {
        let mut command = Command::new(&kept);
        command.args(["update", "--continue"]).args(json_out.then_some("--json"));
        let status = command.status().map_err(|e| format!("{}: {e}", kept.display()))?;
        return Ok(status.code().and_then(|code| u8::try_from(code).ok()).unwrap_or(1));
    }
    let Some(report) = go_on(files.clone(), &mut ThisMachine::new(store), &mut say_step).map_err(|why| why.to_string())? else {
        return Ok(0);
    };
    tell_sender(&files, &report);
    if json_out {
        crate::say_json(&answer(&report, "", &files.program));
    }
    Ok(say_end(&report, json_out))
}

#[cfg(all(test, unix))]
#[path = "machine_update_test.rs"]
pub(crate) mod tests;
