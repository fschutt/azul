//! The box of a native job on a Mac.
//!
//! macOS has no containers, so the box is put together: a sandbox profile that the kernel keeps ([`crate::mac_profile`]), a user of its own where the
//! administrator has made one ([`crate::mac_user`]), limits that azci watches, and a folder of its own that is copied in and out. A virtual machine for
//! each job holds more; where there is none the job runs here, and what is missing is told ([`Gap`]).
//!
//! The order of a job:
//! 1. what an earlier job left is ended and removed (azci itself can have been ended in the middle of one);
//! 2. the files are copied to a folder that only this job has;
//! 3. the profile is tried: a program has to start in it, and must not read a file beside the folder. Without that nothing of the job starts;
//! 4. the program runs, while its time, memory, processes, log and disk are watched;
//! 5. everything that the job started is ended, also what left its process group. While one of them is left nothing is read;
//! 6. what the job changed is copied back. No link is followed, and a file that has a name outside of the folder is not taken;
//! 7. the folder is removed.
//!
//! When azci itself is ended in the middle, a guard does 5 and 7 ([`Guard`]).
//!
//! Every program of the job is found by one of two marks that it cannot put off: its user, or its sandbox. The kernel is asked of each process whether
//! its sandbox lets it write a file in the folder of this job, and refuses it one beside that folder ([`is_of_job`]). An app of the person in a wide
//! sandbox may write both, and one in a narrow sandbox none.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsString,
    fmt, fs,
    path::{Component, Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use crate::{
    fsio,
    mac_ask::{self, Planted},
    mac_profile::{self, Net, Reach},
    mac_shared::{self, Shared},
    mac_user::{self, JobUser, Tools},
    own_end::{BoxEnd, Left, Limit, Lost, NoAnswer, NoBox, NotStarted, Refused},
    own_limits::{self, Limits, Watch, Writes},
    private, system,
};

/// The folder of the jobs below the store, when they have no user of their own.
pub static FOLDER: &str = "mac-box";
/// Below the folder of a job: its files, and its home with the temporary files.
static FILES: &str = "files";
static HOME: &str = "home";
/// Programs of azci that stand before those of the system.
static PROGRAMS: &str = "programs";
/// `mktemp` of macOS does not ask for TMPDIR but the system for the folder of the user, which a job does not have when it runs as the person.
static MKTEMP: &str = r#"#!/bin/sh
flags= prefix=tmp folder=$TMPDIR
while getopts dqut:p: flag; do
  case $flag in
    t) prefix=$OPTARG;;
    p) folder=$OPTARG;;
    d|q|u) flags="$flags -$flag";;
    *) exit 1;;
  esac
done
shift $((OPTIND - 1))
[ $# -gt 0 ] || set -- "$folder/$prefix.XXXXXXXXXX"
exec /usr/bin/mktemp $flags "$@"
"#;
/// git of the job obeys the files of the job only: what the system and the person have set stays closed. The files belong to azci, and git would refuse
/// them for that.
static GIT: &str = "[safe]\n\tdirectory = *\n";
/// The file that shows whose sandbox a process is in. The job may write it, and nobody reads it.
static MARK: &str = "mark";
/// A file beside the folder of the job, which the try of the profile must not be able to read.
static PLANTED: &str = "planted";
static LOCK: &str = "lock";
/// How the folder of a job begins, before its number.
const JOB: &str = "job-";
const LOCK_WAIT: Duration = Duration::from_secs(6 * 3600);
const TRY_WAIT: Duration = Duration::from_secs(20);
const LOOK: Duration = Duration::from_millis(500);
/// How long the end of all programs may take.
const END_WAIT: Duration = Duration::from_secs(30);
/// The most names of files that are told one by one.
const MOST_TOLD: usize = 20;

/// Whose job it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    /// Of the person who owns this Mac.
    Own(Yes),
    /// Of another one, whom the owner lets run jobs here. It needs the user of its own.
    #[allow(dead_code)]
    Member,
}

/// Whether the person has said for the repository that its jobs may run without a user of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Yes {
    Said,
    NotSaid,
}

/// What a job on this Mac does not have. It is told with each job, in the check and in the list of the node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gap {
    /// It runs as the person: only the sandbox keeps it from the files of the person, and nothing from the words and variables of the person's programs.
    NoUser(mac_user::Lack),
    /// It runs on the kernel of this Mac.
    NoMachine,
    /// The kernel tells it the numbers and names of all processes, and the sandbox does not look at that call.
    SeesNumbers,
    /// Its share of the processors is not limited: it only gives way to others.
    NoShare,
}

impl fmt::Display for Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Gap::NoUser(lack) => write!(f, "no user of its own, only the sandbox, so it can read passwords in the environment of your other programs: {lack}"),
            Gap::NoMachine => f.write_str("no virtual machine of its own: it shares the kernel of this Mac"),
            Gap::SeesNumbers => f.write_str("no list of processes of its own: it sees the names and numbers of other programs"),
            Gap::NoShare => f.write_str("no limit of the processors: it only gives way to others"),
        }
    }
}

/// A job, as it is asked for.
pub struct Wanted<'a> {
    pub store: &'a Path,
    /// The files of the job: they are copied in, and what changed comes back.
    pub files: &'a Path,
    /// The program, below the files.
    pub program: &'a Path,
    pub args: &'a [&'a str],
    pub net: Net,
    pub limits: Limits,
    pub sender: Sender,
    pub log: &'a Path,
    pub stop: &'a dyn Fn() -> bool,
}

/// How it went.
#[derive(Debug)]
pub struct Ran {
    pub end: BoxEnd,
    pub gaps: Vec<Gap>,
    /// What the job wrote and did not get out, or what stays here, in sentences.
    pub told: Vec<String>,
}

/// As whom the programs of the job run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum User {
    Separate(JobUser),
    Person { uid: u32 },
}

impl User {
    /// The words before a program that runs as this user.
    pub fn words(&self) -> Vec<OsString> {
        match self {
            User::Separate(_) => mac_user::as_job_user(),
            User::Person { .. } => Vec::new(),
        }
    }

    fn uid(&self) -> u32 {
        match self {
            User::Separate(user) => user.uid,
            User::Person { uid } => *uid,
        }
    }
}

/// As whom a job of this sender runs, and what it lacks. Without a user of their own the jobs of others do not run.
pub fn user_for(sender: Sender, found: Result<JobUser, mac_user::Lack>, me: u32) -> Result<(User, Vec<Gap>), NoBox> {
    let gaps = vec![Gap::NoShare, Gap::SeesNumbers, Gap::NoMachine];
    match (found, sender) {
        (Ok(user), Sender::Own(Yes::Said | Yes::NotSaid) | Sender::Member) => Ok((User::Separate(user), gaps)),
        (Err(lack), Sender::Own(Yes::NotSaid)) => Err(NoBox::NoYes(lack)),
        (Err(lack), Sender::Own(Yes::Said)) => Ok((User::Person { uid: me }, std::iter::once(Gap::NoUser(lack)).chain(gaps).collect())),
        (Err(lack), Sender::Member) => Err(NoBox::NoUser(lack)),
    }
}

/// What a job here lacks now, for the check and the list of the node. `Err`: no job runs here.
pub fn gaps_here() -> Result<Vec<Gap>, NotStarted> {
    let me = may_start()?;
    Ok(user_for(Sender::Own(Yes::Said), mac_user::look(me), me)?.1)
}

/// What has to be so before anything of a job is touched. The number of this user.
fn may_start() -> Result<u32, NotStarted> {
    if !cfg!(target_os = "macos") {
        return Err(NoBox::System.into());
    }
    if !cfg!(target_arch = "aarch64") {
        return Err(NoBox::IntelMac.into());
    }
    let me = crate::native_linux::current_uid();
    if me == 0 {
        return Err(Refused::Root.into());
    }
    if !Path::new(mac_profile::PROGRAM).is_file() {
        return Err(NoBox::Profile(NoProfile::Missing).into());
    }
    Ok(me)
}

/// Why the sandbox profile does not stand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoProfile {
    /// This macOS has no `sandbox-exec`.
    Missing,
    /// Nothing starts in it.
    NothingStarts(String),
    /// A program in it read a file that it must not read.
    Open,
    /// The user of the job reads the environment of the person's programs.
    SeesEnvironment,
}

impl fmt::Display for NoProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoProfile::Missing => write!(f, "this macOS has no {}", mac_profile::PROGRAM),
            NoProfile::NothingStarts(why) => write!(f, "no program starts behind the sandbox profile: {why}"),
            NoProfile::Open => f.write_str("the sandbox profile does not hold: a program behind it read a file beside the folder of the job"),
            NoProfile::SeesEnvironment => f.write_str("the user of the job does not hold: a program of it read the environment of a program of yours"),
        }
    }
}

/// Runs a job in its box.
pub fn run(wanted: &Wanted, say: &mut dyn FnMut(&str)) -> Ran {
    let mut ran = Ran { end: BoxEnd::Cancelled, gaps: Vec::new(), told: Vec::new() };
    ran.end = held(wanted, &mut ran.gaps, &mut ran.told, say).unwrap_or_else(BoxEnd::from);
    ran
}

fn held(wanted: &Wanted, gaps: &mut Vec<Gap>, told: &mut Vec<String>, say: &mut dyn FnMut(&str)) -> Result<BoxEnd, NotStarted> {
    let me = may_start()?;
    let (user, lacks) = user_for(wanted.sender, mac_user::look(me), me)?;
    if let (User::Person { .. }, Some(variable)) = (&user, holds(std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()))) {
        // the kernel leaves the environment of an azci out that is signed with `restrict`
        match Planted::start()?.environment() {
            mac_ask::Seen::Planted => return Err(NoBox::AzciHolds { variable }.into()),
            mac_ask::Seen::Closed => {}
        }
    }
    for gap in &lacks {
        say(&format!("this job has {gap}"));
    }
    *gaps = lacks;
    let base = match &user {
        User::Separate(user) => user.place.clone(),
        User::Person { .. } => {
            let base = wanted.store.join(FOLDER);
            private::make_folder(&base).map_err(|e| fsio::io_error(&base, &e))?;
            base
        }
    };
    let base = base.canonicalize().map_err(|e| fsio::io_error(&base, &e))?;
    let lock = alone(&base.join(LOCK), wanted.stop)?;
    swept(&base, &user)?;
    own_limits::disk_has_room(&base, wanted.limits, &base)?;
    let job = base.join(name());
    let ran = in_folder(wanted, &user, &base, &job, &lock, told);
    // whatever happened, nothing of the job stays: what does is told, and the next job does not start before it is gone
    if let Err(why) = cleared(&job, &user).and_then(|()| emptied(&user)) {
        told.push(format!("what the job left is still here, and no other job starts before it is gone: {why}"));
    }
    ran
}

/// One job at a time: "all programs of the user" are those of one job.
fn alone(lock: &Path, stop: &dyn Fn() -> bool) -> Result<fs::File, NoBox> {
    let until = Instant::now() + LOCK_WAIT;
    loop {
        if let Some(held) = fsio::lock_file_for(lock, Duration::from_secs(1))? {
            return Ok(held);
        }
        if stop() {
            return Err(NoBox::Cancelled);
        }
        if Instant::now() > until {
            return Err(NoBox::Made("another native job has run for too long on this Mac".to_string()));
        }
    }
}

fn name() -> String {
    format!("{JOB}{}-{}", crate::clock::now_ms(), std::process::id())
}

/// Whether a path is the folder of a job. Only such a one is ever removed with all that is in it.
fn is_job_folder(path: &Path, user: &User) -> bool {
    let above = match user {
        User::Separate(user) => path.parent() == Some(&user.place),
        User::Person { .. } => path.parent().and_then(Path::file_name).is_some_and(|name| name == FOLDER),
    };
    let named = path.file_name().and_then(|name| name.to_str()).and_then(|name| name.strip_prefix(JOB));
    above && path.is_absolute() && named.is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit() || byte == b'-'))
}

/// Ends and removes what earlier jobs left. A job does not start beside it.
fn swept(base: &Path, user: &User) -> Result<(), NoBox> {
    if let User::Separate(_) = user {
        // also what has no folder any more
        match end_all(user, base) {
            Left::Nothing => {}
            Left::Programs => return Err(NoBox::Lost(Lost::GoesOn)),
        }
    }
    let entries = fs::read_dir(base).map_err(|e| fsio::io_error(base, &e))?;
    for entry in entries {
        let entry = entry.map_err(|e| fsio::io_error(base, &e))?;
        if entry.file_name() == LOCK {
            continue;
        }
        if entry.file_name() == PLANTED {
            fs::remove_file(entry.path()).map_err(|e| fsio::io_error(&entry.path(), &e))?;
            continue;
        }
        cleared(&entry.path(), user)?;
    }
    mac_shared::swept(user)?;
    Ok(emptied(user)?)
}

/// Empties the folders for temporary files of the job user. Those of a person are never touched.
fn emptied(user: &User) -> Result<(), String> {
    let User::Separate(account) = user else { return Ok(()) };
    for folder in &account.temporary {
        if !mac_user::is_temporary(folder) {
            return Err(format!("{} is no folder for temporary files of a user", folder.display()));
        }
        let run = |words: &[&str], last: &[&str]| -> Result<bool, String> {
            let words: Vec<OsString> = user.words().into_iter().chain(words.iter().map(Into::into)).chain([folder.into()]).chain(last.iter().map(Into::into)).collect();
            quiet(&words)
        };
        run(&["/usr/bin/chflags", "-R", "-P", "nouchg,nouappnd"], &[])?;
        run(&["/bin/chmod", "-R", "-P", "-N"], &[])?;
        run(&["/bin/chmod", "-R", "-P", "u+rwX"], &[])?;
        run(&["/usr/bin/chflags", "-R", "-P", "nouchg,nouappnd"], &[])?;
        if !run(&["/usr/bin/find", "-P"], &["-mindepth", "1", "-delete"])? {
            return Err(format!("{} cannot be emptied", folder.display()));
        }
    }
    Ok(())
}

/// Ends the programs of the job in this folder, and removes it.
fn cleared(job: &Path, user: &User) -> Result<(), String> {
    if !is_job_folder(job, user) {
        return Err(format!("{} is no folder of a job, and azci does not touch it: remove it yourself", job.display()));
    }
    match end_all(user, job) {
        Left::Nothing => {}
        Left::Programs => return Err(format!("programs of the job in {} do not end", job.display())),
    }
    if fs::symlink_metadata(job).is_err() {
        return Ok(());
    }
    // files that nobody may remove: a job can set that on its own files
    let open = |program: &str, words: &[&str]| -> Result<(), String> {
        let mut words: Vec<OsString> = user.words().into_iter().chain([program.into()]).chain(words.iter().map(Into::into)).collect();
        words.push(job.into());
        // not all of them belong to this user, so its code says nothing: what stays is found below
        quiet(&words).map(drop)
    };
    // a flag can hold the rights, and the rights the flags of what lies deeper: so the flags twice
    open("/usr/bin/chflags", &["-R", "-P", "nouchg,nouappnd"])?;
    open("/bin/chmod", &["-R", "-P", "-N"])?;
    open("/bin/chmod", &["-R", "-P", "u+rwX,g+rwX"])?;
    open("/usr/bin/chflags", &["-R", "-P", "nouchg,nouappnd"])?;
    match user {
        User::Separate(_) => open("/bin/rm", &["-rf"])?,
        User::Person { .. } => {}
    }
    crate::own_lane::remove_tree(job)
}

/// Runs a small program of the system to its end, without its output. Whether it passed.
pub fn quiet(words: &[OsString]) -> Result<bool, String> {
    let mut command = mac_profile::command(words).ok_or("no program")?;
    command.current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.status().map(|status| status.success()).map_err(|e| format!("{}: {e}", words[0].to_string_lossy()))
}

fn in_folder(wanted: &Wanted, user: &User, base: &Path, job: &Path, lock: &fs::File, told: &mut Vec<String>) -> Result<BoxEnd, NotStarted> {
    let made = |path: &Path| private::make_folder(path).map_err(|e| fsio::io_error(path, &e));
    let (files, home, programs) = (job.join(FILES), job.join(HOME), job.join(PROGRAMS));
    let opens = match user {
        User::Separate(_) => Opens::ForGroup,
        User::Person { .. } => Opens::No,
    };
    for folder in [job, &files, &home, &programs] {
        made(folder)?;
        opened(folder, opens, Bits::FOLDER)?;
    }
    for (file, text, bits) in [(job.join(MARK), "", Bits::FILE), (base.join(PLANTED), "planted", Bits::FILE), (home.join(".gitconfig"), GIT, Bits::FILE), (programs.join("mktemp"), MKTEMP, Bits::PROGRAM)] {
        private::write(&file, text).map_err(|e| fsio::io_error(&file, &e))?;
        opened(&file, opens, bits)?;
    }
    let before = copied_in(wanted.files, &files, opens)?;
    let program = files.join(wanted.program);
    let tools = Tools::here();
    let temporary = match user {
        User::Separate(account) => account.temporary.clone(),
        User::Person { .. } => Vec::new(),
    };
    let reach = Reach { job: job.to_path_buf(), tools: tools.folder(), temporary, net: wanted.net };
    let variables = variables(&programs, &home, &tools);
    let inside = |rest: Vec<OsString>| -> Vec<OsString> {
        let mut words = user.words();
        words.extend(["/usr/bin/env".into(), "-i".into()]);
        words.extend(variables.iter().map(|(name, value)| {
            let mut word = OsString::from(format!("{name}="));
            word.push(value);
            word
        }));
        words.extend(mac_profile::words(&reach));
        words.extend(rest);
        words
    };
    tried(&inside, &job.join(MARK), &base.join(PLANTED)).map_err(NoBox::Profile)?;
    match user {
        User::Separate(_) => closed_to_job(&inside, &programs.join("ask"), opens)?,
        // it is open, and the person has said yes to that
        User::Person { .. } => {}
    }
    let words = inside(std::iter::once(program.into_os_string()).chain(wanted.args.iter().map(Into::into)).collect());
    let output = private::create(wanted.log).map_err(|e| fsio::io_error(wanted.log, &e))?;
    let errors = output.try_clone().map_err(|e| fsio::io_error(wanted.log, &e))?;
    let mut command = mac_profile::command(&words).ok_or_else(|| "no program".to_string())?;
    command.current_dir(&files).stdin(Stdio::null()).stdout(output).stderr(errors);
    let has = match user {
        User::Separate(_) => 0,
        // the kernel counts all processes of the user
        User::Person { uid } => processes().map_err(|why| format!("the processes of this Mac are not known: {why}"))?.iter().filter(|one| one.uid == *uid).count() as u64,
    };
    limited(&mut command, wanted.limits, has);
    let mut shared = Shared::begin()?;
    // first the guard: there is no moment in which the job runs and nobody would end it
    let guard = Guard::start(user, job, lock)?;
    let child = command.spawn().map_err(|e| NotStarted::NoProgram { program: wanted.program.display().to_string(), why: e.to_string() })?;
    shared.saw(child.id());
    let mut end = watched(child, wanted, user, base, job, &mut shared);
    match end_all(user, job) {
        Left::Nothing => {}
        // what one of them writes meanwhile could be anything, so nothing is taken
        Left::Programs => return Ok(BoxEnd::NoAnswer(NoAnswer::Box(Lost::GoesOn))),
    }
    drop(guard);
    // a list that cannot be read leaves them there, and the person is told
    match processes().and_then(|lives| shared.removed(user, &lives)) {
        Ok(left) => told.extend(left),
        Err(why) => told.push(format!("shared memory that the job made can still be here: {why}")),
    }
    if let User::Separate(_) = user {
        let words: Vec<OsString> = user.words().into_iter().chain(["/bin/chmod", "-R", "-P", "u+rwX,go+rX"].map(Into::into)).chain([files.clone().into()]).collect();
        // files of azci are there too, which it may not change: a file that cannot be read is told below
        quiet(&words)?;
    }
    match taken_out(&files, wanted.files, &before, wanted.limits) {
        Ok(left) => told.extend(left),
        Err(why) => {
            told.push(format!("what the job wrote did not come back: {why}"));
            if end == BoxEnd::Passed {
                end = BoxEnd::NotStarted(NotStarted::NotReady(format!("the step passed, and its files are not here: {why}")));
            }
        }
    }
    Ok(end)
}

/// A process of azci beside the job: when azci is ended in the middle of it, by whatever signal, this one ends the job and removes its folder. It hears of
/// it because the system closes the pipe between the two.
struct Guard(Child);

/// The hidden word of the guard, and what it reads when the job has ended as it should.
pub const GUARD: &str = "__mac-guard";
const DONE: u8 = b'.';
const SEPARATE: &str = "separate";
const PERSON: &str = "person";

impl Guard {
    /// `lock` is the one of the jobs: the guard holds it too, so that no other job starts while it still ends this one.
    fn start(user: &User, job: &Path, lock: &fs::File) -> Result<Guard, String> {
        let lock = lock.try_clone().map_err(|e| format!("the lock of the jobs: {e}"))?;
        let program = std::env::current_exe().map_err(|e| format!("the program of azci is not known: {e}"))?;
        let mut command = Command::new(program);
        let kind = match user {
            User::Separate(_) => SEPARATE,
            User::Person { .. } => PERSON,
        };
        command.args([GUARD, kind, &user.uid().to_string()]).arg(job).env_clear().current_dir("/").stdin(Stdio::piped()).stdout(lock).stderr(Stdio::null());
        away_from_terminal(&mut command);
        command.spawn().map(Guard).map_err(|e| format!("the guard of the job does not start: {e}"))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        use std::io::Write;
        // drop: a guard that does not hear it ends a job that has ended
        let _ = self.0.stdin.take().map(|mut to| to.write_all(&[DONE]));
        let _ = self.0.wait();
    }
}

/// `azci __mac-guard KIND UID FOLDER`.
pub fn guard(args: &[String]) -> Result<u8, String> {
    use std::io::Read;
    let [kind, uid, job] = args else { return Err(format!("{GUARD} KIND UID FOLDER")) };
    let uid = uid.parse().map_err(|_| "no number of a user".to_string())?;
    let user = match kind.as_str() {
        SEPARATE => User::Separate(JobUser { uid, place: PathBuf::from(mac_user::PLACE), temporary: Vec::new() }),
        PERSON => User::Person { uid },
        _ => return Err("no such kind of user".to_string()),
    };
    let mut said = [0u8; 1];
    match std::io::stdin().read(&mut said) {
        Ok(1) if said[0] == DONE => Ok(0),
        // the end of the pipe, or an error of it: azci is gone. The temporary files of the job user go before the next job
        Ok(_) | Err(_) => cleared(Path::new(job), &user).map(|()| 0),
    }
}

#[cfg(unix)]
fn away_from_terminal(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: between the fork and the start of the program one system call is made.
    unsafe {
        command.pre_exec(|| if libc::setsid() < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) });
    }
}

#[cfg(not(unix))]
fn away_from_terminal(_: &mut Command) {}

/// The environment of the job. Nothing of the one of this user goes along.
fn variables(programs: &Path, home: &Path, tools: &Tools) -> Vec<(&'static str, OsString)> {
    let mut path = OsString::from(programs);
    for folder in tools.programs().into_iter().chain(["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from)) {
        path.push(":");
        path.push(folder);
    }
    let own = [("PATH", path), ("HOME", home.into()), ("TMPDIR", home.into()), ("LANG", "en_US.UTF-8".into()), ("GIT_CONFIG_NOSYSTEM", "1".into())];
    own.into_iter().chain(tools.variables().map(|(name, value)| (name, value.into()))).collect()
}

/// Tries the profile: a program starts behind it and reads a file of the job, and it does not read the one beside the folder.
fn tried(inside: &dyn Fn(Vec<OsString>) -> Vec<OsString>, may: &Path, may_not: &Path) -> Result<(), NoProfile> {
    let reads = |file: &Path| -> Result<(bool, String), NoProfile> {
        let words = inside(vec!["/bin/cat".into(), file.into()]);
        let none = || NoProfile::NothingStarts("no program".to_string());
        let mut command = mac_profile::command(&words).ok_or_else(none)?;
        command.current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = command.spawn().map_err(|e| NoProfile::NothingStarts(e.to_string()))?;
        let until = Instant::now() + TRY_WAIT;
        while child.try_wait().map_err(|e| NoProfile::NothingStarts(e.to_string()))?.is_none() {
            if Instant::now() > until {
                // drop: the entry of a process that just goes; the end of all programs of the job comes after it
                let _ = child.kill();
                return Err(NoProfile::NothingStarts("a small program did not end".to_string()));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let said = child.wait_with_output().map_err(|e| NoProfile::NothingStarts(e.to_string()))?;
        Ok((said.status.success(), String::from_utf8_lossy(&said.stderr).trim().chars().take(400).collect()))
    };
    let (starts, why) = reads(may)?;
    if !starts {
        return Err(NoProfile::NothingStarts(why));
    }
    if reads(may_not)?.0 { Err(NoProfile::Open) } else { Ok(()) }
}

/// The first variable of this azci that holds a password by its name.
fn holds(mut names: impl Iterator<Item = String>) -> Option<String> {
    names.find(|name| crate::job_run::withheld(name))
}

/// Tries with each job that its user does not read the environment of the person's programs: the sandbox does not hold that, only the kernel does.
fn closed_to_job(inside: &dyn Fn(Vec<OsString>) -> Vec<OsString>, program: &Path, opens: Opens) -> Result<(), NotStarted> {
    let planted = Planted::start()?;
    let azci = std::env::current_exe().map_err(|e| format!("the program of azci is not known: {e}"))?;
    // on one volume this copies no bytes
    fs::copy(&azci, program).map_err(|e| fsio::io_error(program, &e))?;
    opened(program, opens, Bits::PROGRAM)?;
    let words = inside(vec![program.into(), mac_ask::WORD.into(), planted.pid().to_string().into()]);
    let mut command = mac_profile::command(&words).ok_or_else(|| "no program".to_string())?;
    let status = command.current_dir("/").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|e| format!("the try of the environment: {e}"))?;
    fs::remove_file(program).map_err(|e| fsio::io_error(program, &e))?;
    judged(status.code()).map_err(|why| NoBox::Profile(why).into())
}

/// Only the one code that says "closed" lets the job start.
fn judged(code: Option<i32>) -> Result<(), NoProfile> {
    match code {
        Some(code) if code == i32::from(mac_ask::Seen::Closed.code()) => Ok(()),
        Some(code) if code == i32::from(mac_ask::Seen::Planted.code()) => Err(NoProfile::SeesEnvironment),
        Some(_) | None => Err(NoProfile::NothingStarts("the program that asks for the environment of others did not answer".to_string())),
    }
}

/// Waits for the program and looks at its limits.
fn watched(mut child: Child, wanted: &Wanted, user: &User, base: &Path, job: &Path, shared: &mut Shared) -> BoxEnd {
    let limits = wanted.limits;
    let until = Instant::now() + Duration::from_secs(limits.minutes * 60);
    // it looks at the free room and at the log; the files of the job are counted here, by the user who may read them
    let writes = Writes { boxes: base.to_path_buf(), ..Writes::default() };
    let mut watch = Watch::new(limits, writes, wanted.log.to_path_buf());
    let mut looked = Instant::now();
    let mut count = Count::new();
    let over = loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return match (status.code(), system::signal_of(&status)) {
                    (Some(code), _) => code_of(code),
                    (None, Some(signal)) => BoxEnd::Signal(signal),
                    (None, None) => BoxEnd::NoAnswer(NoAnswer::NotKnown),
                }
            }
            Ok(None) => {}
            Err(_) => break BoxEnd::NoAnswer(NoAnswer::NotKnown),
        }
        if (wanted.stop)() {
            break BoxEnd::Cancelled;
        }
        if Instant::now() > until {
            break BoxEnd::Limit(Limit::JobTime { minutes: limits.minutes });
        }
        if let Some(limit) = watch.over() {
            break BoxEnd::Limit(limit);
        }
        if let Some(limit) = count.over(user, job, limits) {
            break BoxEnd::Limit(limit);
        }
        if looked.elapsed() >= LOOK {
            looked = Instant::now();
            match now_of_job(user, job) {
                Ok(there) if megabytes(&there) > limits.memory => break BoxEnd::Limit(Limit::Memory { megabytes: limits.memory }),
                Ok(there) => there.iter().for_each(|one| shared.saw(one.pid)),
                Err(why) => break BoxEnd::Limit(Limit::NotCounted(why)),
            }
            match shared.has(user) {
                Ok(has) if has > mac_shared::MOST => break BoxEnd::Limit(Limit::SharedObjects { most: mac_shared::MOST as u64 }),
                Ok(_) => {}
                Err(why) => break BoxEnd::Limit(Limit::NotCounted(why)),
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    match end_all(user, job) {
        Left::Nothing => {}
        Left::Programs => return BoxEnd::NoAnswer(NoAnswer::Box(Lost::GoesOn)),
    }
    let until = Instant::now() + Duration::from_secs(10);
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
    over
}

/// Counts the files of the job again and again, beside everything else.
struct Count {
    runs: Option<std::thread::JoinHandle<Result<(u64, u64), String>>>,
    began: Instant,
    next: Instant,
}

const COUNT_EVERY: Duration = Duration::from_secs(10);

impl Count {
    fn new() -> Count {
        let now = Instant::now();
        Count { runs: None, began: now, next: now + COUNT_EVERY }
    }

    fn over(&mut self, user: &User, job: &Path, limits: Limits) -> Option<Limit> {
        if self.runs.is_none() && Instant::now() >= self.next {
            let words: Vec<OsString> = user.words().into_iter().chain(["/usr/bin/du", "-a", "-k", "-x", "-P"].map(Into::into)).chain([job.into()]).collect();
            self.began = Instant::now();
            match std::thread::Builder::new().name("azci-count".to_string()).spawn(move || counted(&words)) {
                Ok(runs) => self.runs = Some(runs),
                Err(e) => return Some(Limit::NotCounted(e.to_string())),
            }
        }
        let done = self.runs.take_if(|runs| runs.is_finished())?;
        // a large tree is counted less often
        self.next = Instant::now() + COUNT_EVERY.max(self.began.elapsed() * 10);
        match done.join().unwrap_or_else(|_| Err("the count ended".to_string())) {
            Ok((takes, _)) if takes > limits.disk => Some(Limit::Disk { takes, most: limits.disk }),
            Ok((_, has)) if has > limits.files => Some(Limit::Files { has, most: limits.files }),
            Ok(_) => None,
            Err(why) => Some(Limit::NotCounted(why)),
        }
    }
}

/// Runs `du -a`: the megabytes, and the number of the files.
fn counted(words: &[OsString]) -> Result<(u64, u64), String> {
    let mut command = mac_profile::command(words).ok_or("no program")?;
    let mut child = command.current_dir("/").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("du: {e}"))?;
    let out = child.stdout.take().ok_or("du has no output")?;
    let said = summed(std::io::BufReader::new(out));
    // a file that went while it was counted makes `du` fail too, so its code alone says nothing. Without a last line it did not get through
    child.wait().map_err(|e| format!("du: {e}"))?;
    said
}

/// The lines of `du -a -k`: one for each file, and at last the folder itself with the sum. Names can hold ends of lines, so only a line that begins with
/// a number counts; a job that names its files so makes the count larger, never smaller.
fn summed(from: impl std::io::BufRead) -> Result<(u64, u64), String> {
    let (mut files, mut most) = (0u64, None);
    for line in from.split(b'\n') {
        let line = line.map_err(|e| format!("du: {e}"))?;
        let digits = line.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let number = std::str::from_utf8(&line[..digits]).ok().and_then(|text| text.parse::<u64>().ok());
        if let Some(kilobytes) = number {
            files += 1;
            // the sum is never smaller than a part of it
            most = Some(most.map_or(kilobytes, |most: u64| most.max(kilobytes)));
        }
    }
    most.map(|kilobytes| (kilobytes / 1024, files)).ok_or_else(|| "du said nothing".to_string())
}

fn code_of(code: i32) -> BoxEnd {
    if code == 0 {
        return BoxEnd::Passed;
    }
    u8::try_from(code).ok().and_then(std::num::NonZeroU8::new).map_or(BoxEnd::NoAnswer(NoAnswer::NotKnown), BoxEnd::Code)
}

// ---------------------------------------------------------------------------------------------------------------
// the processes

/// A line of `ps`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    pub uid: u32,
    /// Its memory in KB.
    pub memory: u64,
    pub state: State,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Lives,
    /// It has ended, and its parent has not asked how.
    Ended,
}

/// Reads `ps -axo pid=,uid=,rss=,stat=`. A line that is none is an error: a process that is not seen is not ended.
pub fn listed(text: &str) -> Result<Vec<Process>, String> {
    let one = |line: &str| -> Option<Process> {
        let mut words = line.split_whitespace();
        let (pid, uid, memory) = (words.next()?.parse().ok()?, words.next()?.parse::<i64>().ok()?, words.next()?.parse().ok()?);
        let state = if words.next()?.starts_with('Z') { State::Ended } else { State::Lives };
        // the user nobody has the number -2, and some versions print it so
        Some(Process { pid, uid: uid as u32, memory, state })
    };
    let lines = text.lines().filter(|line| !line.trim().is_empty());
    let all = lines.map(|line| one(line).ok_or_else(|| format!("ps said {line:?}"))).collect::<Result<Vec<_>, _>>()?;
    if all.is_empty() { Err("ps said nothing".to_string()) } else { Ok(all) }
}

fn processes() -> Result<Vec<Process>, String> {
    let said = Command::new("/bin/ps").args(["-axo", "pid=,uid=,rss=,stat="]).stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| format!("ps: {e}"))?;
    if said.status.success() { listed(&String::from_utf8_lossy(&said.stdout)) } else { Err("ps failed".to_string()) }
}

/// The processes of the job in this folder. `in_box` says whether a process is in the sandbox of that folder.
fn of_job(all: &[Process], user: &User, in_box: &dyn Fn(u32) -> bool) -> Vec<Process> {
    let uid = user.uid();
    let lives = all.iter().filter(|one| one.uid == uid && one.state == State::Lives && one.pid > 1);
    match user {
        User::Separate(_) => lives.copied().collect(),
        User::Person { .. } => lives.filter(|one| in_box(one.pid)).copied().collect(),
    }
}

fn now_of_job(user: &User, job: &Path) -> Result<Vec<Process>, String> {
    let marks = Marks::of(job)?;
    Ok(of_job(&processes()?, user, &|pid| in_box(pid, &marks)))
}

/// The two files by which a sandbox is known.
struct Marks {
    inside: PathBuf,
    beside: PathBuf,
}

impl Marks {
    fn of(job: &Path) -> Result<Marks, String> {
        Ok(Marks { inside: job.join(MARK), beside: job.parent().ok_or("the job has no folder")?.join(PLANTED) })
    }
}

/// What the kernel says of a process and a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum May {
    Yes,
    No,
    /// It gave no answer: the process is gone, or is not one that this user may ask about.
    NotKnown,
}

/// Whether a process is of the job: it is in a sandbox that opens the file in the folder and refuses the one beside it. What is not known is not of the
/// job, and is left alone.
fn is_of_job(sandboxed: May, inside: May, beside: May) -> bool {
    matches!((sandboxed, inside, beside), (May::Yes, May::Yes, May::No))
}

/// When a process started, as the kernel has it: together with its number no other process has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Start(u64, u64);

/// Whether the number still belongs to the process that was looked at.
fn is_same(before: Option<Start>, now: Option<Start>) -> bool {
    matches!((before, now), (Some(before), Some(now)) if before == now)
}

#[cfg(target_os = "macos")]
fn started(pid: u32) -> Option<Start> {
    let pid = libc::c_int::try_from(pid).ok()?;
    let size = libc::c_int::try_from(size_of::<libc::proc_bsdinfo>()).ok()?;
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    // SAFETY: the buffer is as big as `size` says, and the call writes at most that many bytes into it.
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, info.as_mut_ptr().cast(), size) };
    if got < size {
        return None;
    }
    // SAFETY: the call wrote the whole struct, and a zeroed one is a valid value of it anyway.
    let info = unsafe { info.assume_init() };
    Some(Start(info.pbi_start_tvsec, info.pbi_start_tvusec))
}

#[cfg(not(target_os = "macos"))]
fn started(_: u32) -> Option<Start> {
    None
}

/// Signals programs of a job that runs as the person. The start is read before the sandbox is asked and again right before the signal: a number that went to
/// another process in between has another start. Between that last look and the signal lies one system call, and macOS has no handle that would close it.
fn signal_ours(there: &[Process], marks: &Marks, signal: Signal) {
    for one in there {
        let before = started(one.pid);
        if in_box(one.pid, marks) && is_same(before, started(one.pid)) {
            signalled(one.pid, signal);
        }
    }
}

/// The megabytes that these programs take together.
fn megabytes(there: &[Process]) -> u64 {
    there.iter().map(|one| one.memory).sum::<u64>() / 1024
}

/// Ends all programs of the job, until none is found twice in a row. Each is stopped first, so that it starts no other while the list is gone through.
fn end_all(user: &User, job: &Path) -> Left {
    let until = Instant::now() + END_WAIT;
    let mut empty = 0;
    while Instant::now() < until {
        let Ok(there) = now_of_job(user, job) else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        if there.is_empty() {
            empty += 1;
            if empty == 2 {
                return Left::Nothing;
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }
        empty = 0;
        match user {
            User::Separate(_) => {
                // the number -1 means all that this user may signal, and it may signal only its own
                let words: Vec<OsString> = user.words().into_iter().chain(["/bin/kill", "-KILL", "-1"].map(Into::into)).collect();
                if let Err(why) = quiet(&words) {
                    eprintln!("AzCI: {why}");
                }
            }
            User::Person { .. } => {
                let Ok(marks) = Marks::of(job) else { return Left::Programs };
                for signal in [Signal::Stop, Signal::Kill] {
                    signal_ours(&there, &marks, signal);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Left::Programs
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    Stop,
    Kill,
}

#[cfg(unix)]
fn signalled(pid: u32, signal: Signal) {
    let Some(pid) = i32::try_from(pid).ok().filter(|pid| *pid > 1 && *pid != std::process::id() as i32) else { return };
    let number = match signal {
        Signal::Stop => libc::SIGSTOP,
        Signal::Kill => libc::SIGKILL,
    };
    // SAFETY: plain numbers. One that is gone gives an error, and the next look says who is left.
    unsafe { libc::kill(pid, number) };
}

#[cfg(not(unix))]
fn signalled(_: u32, _: Signal) {}

/// Whether the process is in the sandbox of the job with these marks.
#[cfg(target_os = "macos")]
fn in_box(pid: u32, marks: &Marks) -> bool {
    use std::os::unix::ffi::OsStrExt;
    extern "C" {
        /// In libSystem since 10.5, without a header. 0: allowed, 1: refused; without an operation 1 means "in a sandbox".
        fn sandbox_check(pid: libc::pid_t, operation: *const libc::c_char, filter: libc::c_int, ...) -> libc::c_int;
    }
    const NO_FILTER: libc::c_int = 0;
    const PATH: libc::c_int = 1;
    /// The question itself does not come into the log of the system.
    const NO_REPORT: libc::c_int = 0x4000_0000;
    let Ok(pid) = libc::pid_t::try_from(pid) else { return false };
    let write = |file: &Path| {
        let Ok(file) = std::ffi::CString::new(file.as_os_str().as_bytes()) else { return May::NotKnown };
        // SAFETY: the texts end with a zero and live until the call returns; the path is the one argument that the filter PATH takes.
        match unsafe { sandbox_check(pid, c"file-write-data".as_ptr(), PATH | NO_REPORT, file.as_ptr()) } {
            0 => May::Yes,
            1 => May::No,
            _ => May::NotKnown,
        }
    };
    // SAFETY: without an operation the call takes no more arguments.
    let sandboxed = match unsafe { sandbox_check(pid, std::ptr::null(), NO_FILTER | NO_REPORT) } {
        0 => May::No,
        1 => May::Yes,
        _ => May::NotKnown,
    };
    is_of_job(sandboxed, write(&marks.inside), write(&marks.beside))
}

#[cfg(not(target_os = "macos"))]
fn in_box(_: u32, _: &Marks) -> bool {
    false
}

/// The limits that the kernel keeps, a session of its own away from the terminal of the person, and a low rank. `has`: the processes that the user has
/// already.
#[cfg(unix)]
fn limited(command: &mut Command, limits: Limits, has: u64) {
    use std::os::unix::process::CommandExt;
    let set = [
        (libc::RLIMIT_CORE as i32, 0),
        (libc::RLIMIT_FSIZE as i32, limits.disk << 20),
        (libc::RLIMIT_NOFILE as i32, limits.open),
        (libc::RLIMIT_NPROC as i32, has + limits.processes),
    ];
    // SAFETY: between the fork and the start of the program only system calls are made, with plain numbers and a struct on the stack.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            libc::umask(0o022);
            for (what, most) in set {
                let mut there: libc::rlimit = std::mem::zeroed();
                if libc::getrlimit(what as _, &mut there) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                let most = (most as libc::rlim_t).min(there.rlim_max);
                let limit = libc::rlimit { rlim_cur: most, rlim_max: most };
                if libc::setrlimit(what as _, &limit) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            if libc::setpriority(libc::PRIO_PROCESS, 0, 10) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(not(unix))]
fn limited(_: &mut Command, _: Limits, _: u64) {}

// ---------------------------------------------------------------------------------------------------------------
// the files

/// Sets the bits of a file and looks at them again: macOS can say "done" and leave a bit away.
#[cfg(unix)]
pub fn set_bits(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, PermissionsExt::from_mode(mode)).map_err(|e| fsio::io_error(path, &e))?;
    let has = fs::metadata(path).map_err(|e| fsio::io_error(path, &e))?.permissions().mode() & 0o7777;
    if has == mode { Ok(()) } else { Err(format!("{}: its rights are {has:o} and not {mode:o}", path.display())) }
}

/// Whether the group of the job user gets the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opens {
    ForGroup,
    No,
}

/// What a file or a folder gets when it is opened for the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Bits {
    person: u32,
    group: u32,
}

impl Bits {
    const FOLDER: Bits = Bits { person: 0o700, group: 0o070 };
    const FILE: Bits = Bits { person: 0o600, group: 0o060 };
    const PROGRAM: Bits = Bits { person: 0o700, group: 0o070 };
}

fn opened(path: &Path, opens: Opens, bits: Bits) -> Result<(), String> {
    let mode = match opens {
        Opens::ForGroup => bits.person | bits.group,
        Opens::No => bits.person,
    };
    #[cfg(unix)]
    set_bits(path, mode)?;
    #[cfg(not(unix))]
    let _ = (path, mode);
    Ok(())
}

/// What a file was right after it was copied in.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Seen {
    Folder,
    Link(PathBuf),
    /// The inode and the time that no program can set are in it: a file that the job wrote anew is another one, whatever it says of itself.
    File { size: u64, inode: u64, touched: (i64, i64) },
    Other,
}

#[cfg(unix)]
fn seen(path: &Path, meta: &fs::Metadata) -> Result<Seen, String> {
    use std::os::unix::fs::MetadataExt;
    Ok(if meta.is_dir() {
        Seen::Folder
    } else if meta.is_file() {
        Seen::File { size: meta.len(), inode: meta.ino(), touched: (meta.ctime(), meta.ctime_nsec()) }
    } else if meta.file_type().is_symlink() {
        Seen::Link(fs::read_link(path).map_err(|e| fsio::io_error(path, &e))?)
    } else {
        Seen::Other
    })
}

#[cfg(not(unix))]
fn seen(_: &Path, _: &fs::Metadata) -> Result<Seen, String> {
    Err("this system has no such box".to_string())
}

type List = BTreeMap<PathBuf, Seen>;

/// Everything below a folder, by its path there, a folder before what is in it.
fn all_below(top: &Path, most: u64) -> Result<List, String> {
    let mut list = List::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(below) = todo.pop() {
        let at = top.join(&below);
        for entry in fs::read_dir(&at).map_err(|e| fsio::io_error(&at, &e))? {
            let entry = entry.map_err(|e| fsio::io_error(&at, &e))?;
            let (path, rel) = (entry.path(), below.join(entry.file_name()));
            let meta = fs::symlink_metadata(&path).map_err(|e| fsio::io_error(&path, &e))?;
            let what = seen(&path, &meta)?;
            if what == Seen::Folder {
                todo.push(rel.clone());
            }
            list.insert(rel, what);
            if list.len() as u64 > most {
                return Err(format!("more than {most} files"));
            }
        }
    }
    Ok(list)
}

#[cfg(unix)]
fn link_to(target: &Path, at: &Path) -> Result<(), String> {
    std::os::unix::fs::symlink(target, at).map_err(|e| fsio::io_error(at, &e))
}

#[cfg(not(unix))]
fn link_to(_: &Path, at: &Path) -> Result<(), String> {
    Err(format!("{}: no links here", at.display()))
}

/// Copies the files of the job into its folder. On APFS a copy takes no room until one of the two changes. What the job then finds there.
fn copied_in(from: &Path, to: &Path, opens: Opens) -> Result<List, String> {
    for (rel, what) in all_below(from, u64::MAX)? {
        let (old, new) = (from.join(&rel), to.join(&rel));
        match what {
            Seen::Folder => {
                fs::create_dir(&new).map_err(|e| fsio::io_error(&new, &e))?;
                opened(&new, opens, Bits::FOLDER)?;
            }
            Seen::Link(target) => link_to(&target, &new)?,
            Seen::File { .. } => {
                fs::copy(&old, &new).map_err(|e| fsio::io_error(&old, &e))?;
                #[cfg(unix)]
                let runs = std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&new).map_err(|e| fsio::io_error(&new, &e))?.permissions()) & 0o100 != 0;
                #[cfg(not(unix))]
                let runs = false;
                opened(&new, opens, if runs { Bits::PROGRAM } else { Bits::FILE })?;
            }
            // a pipe or a socket belongs to the program that made it
            Seen::Other => {}
        }
    }
    all_below(to, u64::MAX)
}

/// Whether a link at `rel` stays in the folder, by its words alone.
fn stays_inside(rel: &Path, target: &Path) -> bool {
    let mut deep = rel.components().count().saturating_sub(1);
    target.components().all(|part| match part {
        Component::Normal(_) => {
            deep += 1;
            true
        }
        Component::CurDir => true,
        Component::ParentDir if deep > 0 => {
            deep -= 1;
            true
        }
        Component::ParentDir | Component::RootDir | Component::Prefix(_) => false,
    })
}

/// Copies what the job changed back to `to`. All programs of the job have ended, so nothing changes any more while it is read. Gives what did not come.
fn taken_out(from: &Path, to: &Path, before: &List, limits: Limits) -> Result<Vec<String>, String> {
    let now = all_below(from, limits.files)?;
    let names = names_of(from, &now)?;
    let mut left = Vec::new();
    let mut room = limits.disk << 20;
    let changed: BTreeSet<&PathBuf> = now.iter().filter(|(rel, what)| before.get(*rel) != Some(what)).map(|(rel, _)| rel).collect();
    for rel in changed {
        let (new, at) = (from.join(rel), to.join(rel));
        if let Some(link) = link_on_the_way(to, rel) {
            left.push(format!("{}: {} is a link", rel.display(), link.display()));
            continue;
        }
        let there = fs::symlink_metadata(&at).ok();
        let folder_there = there.as_ref().is_some_and(fs::Metadata::is_dir);
        match &now[rel] {
            Seen::Folder if folder_there => {}
            Seen::Folder => {
                gone(&at, there.is_some())?;
                fs::create_dir(&at).map_err(|e| fsio::io_error(&at, &e))?;
            }
            Seen::Link(_) | Seen::File { .. } if folder_there => left.push(format!("{}: a folder of this name is here", rel.display())),
            Seen::Link(target) if stays_inside(rel, target) => {
                gone(&at, there.is_some())?;
                link_to(target, &at)?;
            }
            Seen::Link(_) => left.push(format!("{}: a link that leads out of the folder", rel.display())),
            Seen::File { inode, .. } if names.get(inode).is_some_and(|names| *names == Names::AlsoOutside) => {
                left.push(format!("{}: the file has another name outside of the folder", rel.display()));
            }
            Seen::File { size, .. } => {
                room = room.checked_sub(*size).ok_or("the files are more than the job may have")?;
                gone(&at, there.is_some())?;
                if let Err(e) = fs::copy(&new, &at) {
                    left.push(format!("{}: {e}", rel.display()));
                    continue;
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mode = fs::symlink_metadata(&new).map_err(|e| fsio::io_error(&new, &e))?.permissions().mode() & 0o755 | 0o600;
                    fs::set_permissions(&at, fs::Permissions::from_mode(mode)).map_err(|e| fsio::io_error(&at, &e))?;
                }
            }
            Seen::Other => left.push(format!("{}: no file, no folder and no link", rel.display())),
        }
    }
    let more = left.len().saturating_sub(MOST_TOLD);
    left.truncate(MOST_TOLD);
    let mut told: Vec<String> = left.into_iter().map(|line| format!("not taken from the job: {line}")).collect();
    if more > 0 {
        told.push(format!("not taken from the job: {more} more"));
    }
    Ok(told)
}

fn gone(at: &Path, there: bool) -> Result<(), String> {
    if there { fs::remove_file(at).map_err(|e| fsio::io_error(at, &e)) } else { Ok(()) }
}

/// The first folder on the way to `rel` that is a link.
fn link_on_the_way(top: &Path, rel: &Path) -> Option<PathBuf> {
    let mut at = PathBuf::new();
    for part in rel.parent()?.components() {
        at.push(part);
        if fs::symlink_metadata(top.join(&at)).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Some(at);
        }
    }
    None
}

/// Where the names of a file lie.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Names {
    AllInside,
    /// The job has given a file of somebody else a name in its folder, or its own file one outside.
    AlsoOutside,
}

/// Of each file, whether all of its names are in the folder.
#[cfg(unix)]
fn names_of(top: &Path, list: &List) -> Result<BTreeMap<u64, Names>, String> {
    use std::os::unix::fs::MetadataExt;
    let mut inside: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    for (rel, what) in list {
        if let Seen::File { inode, .. } = what {
            let path = top.join(rel);
            let all = fs::symlink_metadata(&path).map_err(|e| fsio::io_error(&path, &e))?.nlink();
            let entry = inside.entry(*inode).or_insert((0, all));
            entry.0 += 1;
        }
    }
    Ok(inside.into_iter().map(|(inode, (found, all))| (inode, if found >= all { Names::AllInside } else { Names::AlsoOutside })).collect())
}

#[cfg(not(unix))]
fn names_of(_: &Path, _: &List) -> Result<BTreeMap<u64, Names>, String> {
    Ok(BTreeMap::new())
}

#[cfg(test)]
#[path = "mac_box_test.rs"]
mod tests;
