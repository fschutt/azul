//! The box of a native job on a Mac.
//!
//! macOS has no containers, so the box is put together: a sandbox profile that the kernel keeps ([`crate::mac_profile`]), a user of its own where the
//! administrator has made one ([`crate::mac_user`]), limits that azci watches, and a folder of its own that is copied in and out. A virtual machine for
//! each job holds more; where there is none the job runs here, and what is missing is told ([`Gap`]).
//!
//! The order of a job:
//! 1. what an earlier job left is ended and removed (azci itself can have been ended in the middle of one);
//! 2. the files are copied to a folder that only this job has. azci opens it before the first program of the job starts, and from then on reads and writes
//!    the files from the open folder ([`crate::mac_files`]);
//! 3. the profile is tried: a program has to start in it, and must not read a file beside the folder. If one of the two fails, the job does not start;
//! 4. the program runs, while its time, memory, processes, log and disk are watched;
//! 5. everything that the job started is ended, also what left its process group. While azci finds one, it does not read what the job wrote;
//! 6. what the job changed is copied back. No link is followed, and a file that has a name outside of the folder is not taken. When something else is in
//!    the place of the folder by then, no file comes back, and the step is red.
//!    A CI job has more steps: 4 to 6 come again for each, and what azci itself changed between two steps goes in before the next;
//! 7. the folder is removed.
//!
//! When azci itself is ended in the middle, a guard does 5 and 7 ([`Guard`]).
//!
//! **How its programs end.** With a user of its own every program of the job is found and ended: it cannot become another user. For a job that runs as the
//! person macOS has no such sure sign. azci asks the kernel of each process of the person whether its sandbox lets it write in the folder of this job and
//! refuses it the folder above ([`is_of_job`]). An app of the person in a wide sandbox may write in both, and one in a narrow sandbox in none. But a
//! program that splits in two and ends, again and again, has a new number at each look and is not found. So such a job can leave a program behind. It
//! stays in its sandbox, and the person hears of it before the yes ([`GOES_ON`]).

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    fmt, fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use azlin_beneath::{Foreign, Modes, Stopped, Who};
use azlin_run_program::{
    process::{Ended, Runs, What},
    variables::{NotSet, Variables},
    Cap, End, Env, Input, Output, Program, Run, Running, Time as Within,
};

use crate::{
    fsio,
    mac_ask::{self, Planted},
    mac_files::{all_below, carried_in, copied_in, opened, opened_in, rel, taken_away, taken_out, Bits, List, Opens},
    mac_profile::{self, Net, Reach},
    mac_room::Need,
    mac_shared::{self, Shared},
    mac_start,
    mac_user::{self, JobUser, Tools},
    own_end::{BoxEnd, Left, Limit, Lost, NoAnswer, NoBox, NotStarted, Refused},
    own_limits::{Limits, Watch, Writes},
    private, system,
};

/// The folder of the jobs below the store, when they have no user of their own.
pub static FOLDER: &str = "mac-box";
/// Below the folder of a job: its files, and its home with the temporary files.
static FILES: &str = "files";
static HOME: &str = "home";
/// What azci puts there for the job to read.
static SEEN: &str = "seen";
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
/// A file beside the folder of the job, which the try of the profile must not be able to read.
static PLANTED: &str = "planted";
static LOCK: &str = "lock";
/// The copy of azci that starts each program of a job, and the file with the variables for it.
static START: &str = "azci-start";
static VARIABLES: &str = "variables";
/// What the person hears of a job without a user of its own: before the yes, and with each job.
pub static GOES_ON: &str = "A program that it starts can go on running after the job.";
/// How the folder of a job begins, before its number.
const JOB: &str = "job-";
const LOCK_WAIT: Duration = Duration::from_secs(6 * 3600);
const TRY_WAIT: Duration = Duration::from_secs(20);
const LOOK: Duration = Duration::from_millis(500);
/// How long the end of all programs may take.
const END_WAIT: Duration = Duration::from_secs(30);

/// Whose job it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sender {
    /// Of the person who owns this Mac.
    Own(Yes),
    /// Of another one, whom the owner lets run jobs here. It needs the user of its own.
    #[allow(dead_code, reason = "no network hands a job of a member to a Mac yet, and the tests ask what it would get")]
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
    /// It runs as the person, so the sandbox alone keeps it from the files and the programs of the person. Example: a token that a terminal has in its
    /// environment is told to every program of that user, and only two rules that the profile does not have close it.
    NoUser(mac_user::Lack),
    /// It runs on the kernel of this Mac.
    NoMachine,
    /// Some programs of macOS do not start in a sandbox, or end at once. Those that become the administrator when they start: `ps`, `top`, `crontab`. And
    /// `nohup`, which says "can't detach from console": the right that it wants shows the environment of all other programs too.
    NoPs,
    /// Its share of the processors is not limited: it only gives way to others.
    NoShare,
}

impl Gap {
    /// The line that each job begins with.
    pub fn of_this_job(&self) -> String {
        match self {
            Gap::NoUser(_) => format!("This job runs as you. Only the macOS sandbox keeps it from your files. {GOES_ON}"),
            Gap::NoMachine | Gap::NoPs | Gap::NoShare => format!("this job has {self}"),
        }
    }
}

impl fmt::Display for Gap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Gap::NoUser(lack) => write!(f, "no user of its own, so only the sandbox keeps it from your files and from the passwords in your other programs, and a program that it starts can go on running after the job: {lack}"),
            Gap::NoMachine => f.write_str("no virtual machine of its own: it shares the kernel of this Mac"),
            Gap::NoPs => f.write_str("no `ps`, `top`, `crontab` and `nohup`: these programs of macOS do not work in a sandbox"),
            Gap::NoShare => f.write_str("no limit of the processors: it only gives way to others"),
        }
    }
}

/// A job of one program.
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

    fn opens(&self) -> Opens {
        match self {
            User::Separate(_) => Opens::ForGroup,
            User::Person { .. } => Opens::No,
        }
    }
}

/// As whom a job of this sender runs, and what it lacks. Without a user of their own the jobs of others do not run.
pub fn user_for(sender: Sender, found: Result<JobUser, mac_user::Lack>, me: u32) -> Result<(User, Vec<Gap>), NoBox> {
    let gaps = vec![Gap::NoShare, Gap::NoMachine, Gap::NoPs];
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
    /// Not even a small program of the system starts in it.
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

/// What a box is made of.
pub struct Making<'a> {
    pub store: &'a Path,
    /// The files of the job: they are copied in, and what changed comes back.
    pub files: &'a Path,
    /// The folders with git objects that the job reads beside its files: it gets a copy of them.
    pub objects: &'a [PathBuf],
    pub net: Net,
    pub limits: Limits,
    /// The room on the disk that it needs before it starts.
    pub need: Need,
    pub sender: Sender,
    pub trying: Trying,
    pub stop: &'a dyn Fn() -> bool,
}

/// Whether the box is made to try it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trying {
    Yes,
    /// A job runs in it: none does while the last try says that something gets out.
    No,
}

/// How long a program may run, and the limit that this is.
pub type Time = (Duration, Limit);

/// What watches a program that runs.
pub struct Watching<'a> {
    pub time: Time,
    /// The file that its output goes to.
    pub log: &'a Path,
    pub stop: &'a dyn Fn() -> bool,
    /// Gets the number of the program when it has started.
    pub started: &'a mut dyn FnMut(u32),
}

/// A box that stands, for one program after the other. It goes when this is dropped, and a guard takes it away when azci is ended.
///
/// All programs of a step have ended before azci reads what it wrote, so a program that a step leaves running does not live until the next one.
pub struct Stand {
    user: User,
    /// The folder of the jobs, and the one of this job in it.
    base: PathBuf,
    job: PathBuf,
    /// The files of the job. This is the folder that azci made, opened before any program of the job ran: whatever the job puts in its place later, azci
    /// goes on reading and writing here.
    own: Foreign,
    /// The files outside: they go in from here and come back to here.
    outside: Foreign,
    limits: Limits,
    reach: Reach,
    variables: Variables,
    /// The files outside as they were when azci last looked: what is other then goes in before the next step.
    known: RefCell<List>,
    shared: RefCell<Shared>,
    guard: Option<Guard>,
    /// What its files took on the disk when it began, and the most since, in MB.
    begun: u64,
    most: Cell<u64>,
    lock: fsio::Lock,
    down: Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Down {
    NotYet,
    Is,
}

impl Stand {
    /// Makes the box and tries it.
    ///
    /// # Errors
    ///
    /// A lock does not hold, the disk has no room, or an earlier job cannot be taken away. No program of the job has run then.
    pub fn up(making: &Making, say: &mut dyn FnMut(&str)) -> Result<Stand, NotStarted> {
        let me = may_start()?;
        match making.trying {
            Trying::Yes => {}
            Trying::No => {
                // before the first job after a set-up, an update of azci or of macOS, or a start of this Mac
                crate::lock_try::before_a_job(making.store, "macos", making.stop, say)?;
                say(&crate::lock_told::Locks::native(making.store).line());
            }
        }
        let (user, gaps) = user_for(making.sender, mac_user::look(me), me)?;
        if let (User::Person { .. }, Some(variable)) = (&user, holds(crate::environment::variable_names().into_iter())) {
            // the kernel leaves the environment of an azci out that is signed with `restrict`
            match Planted::start()?.environment() {
                mac_ask::Seen::Planted => return Err(NoBox::AzciHolds { variable }.into()),
                mac_ask::Seen::Closed => {}
            }
        }
        for gap in &gaps {
            say(&gap.of_this_job());
        }
        let base = match &user {
            User::Separate(user) => user.place.clone(),
            User::Person { .. } => {
                let base = making.store.join(FOLDER);
                private::make_folder(&base).map_err(|e| fsio::io_error(&base, &e))?;
                base
            }
        };
        let base = base.canonicalize().map_err(|e| fsio::io_error(&base, &e))?;
        let lock = alone(&base.join(LOCK), making.stop)?;
        swept(&base, &user)?;
        let limits = making.need.fits(&base, making.limits)?;
        let job = base.join(name());
        let tools = Tools::here();
        let temporary = match &user {
            User::Separate(account) => account.temporary.clone(),
            User::Person { .. } => Vec::new(),
        };
        let files = job.join(FILES);
        let reach = Reach { job: job.clone(), files: files.clone(), home: job.join(HOME), seen: job.join(SEEN), tools: tools.folder(), temporary, net: making.net };
        let variables = variables(&job, &tools)?;
        let shared = Shared::begin()?.into();
        let outside = Foreign::open_chosen(making.files, Who::Job).map_err(sentence)?;
        // when one of these fails, an empty folder stays, and the next job takes it away
        made(&job, user.opens())?;
        made(&files, user.opens())?;
        let own = Foreign::open(&files, Who::Job).map_err(sentence)?;
        // from here on what is made goes with it, also when the rest fails
        let mut stand = Stand { user, base, job, own, outside, limits, reach, variables, known: RefCell::default(), shared, guard: None, begun: 0, most: Cell::new(0), lock, down: Down::NotYet };
        stand.furnish(making.objects)?;
        Ok(stand)
    }

    fn opens(&self) -> Opens {
        self.user.opens()
    }

    fn furnish(&mut self, objects: &[PathBuf]) -> Result<(), NotStarted> {
        let opens = self.opens();
        let (home, seen) = (self.job.join(HOME), self.seen());
        for folder in [&home, &self.temp(), &seen, &seen.join(PROGRAMS)] {
            made(folder, opens)?;
        }
        for (file, text, bits) in [(self.base.join(PLANTED), "planted", Bits::FILE), (home.join(".gitconfig"), GIT, Bits::FILE), (seen.join(PROGRAMS).join("mktemp"), MKTEMP, Bits::PROGRAM)] {
            private::write(&file, text).map_err(|e| fsio::io_error(&file, &e))?;
            opened(&file, opens, bits)?;
        }
        let azci = std::env::current_exe().map_err(|e| format!("the program of azci is not known: {e}"))?;
        // on one volume this copies no bytes
        self.puts(&azci, &[START])?;
        self.guard = Some(Guard::start(&self.user, &self.job, &self.lock)?);
        copied_in(&self.outside, &self.own, opens)?;
        self.objects(objects)?;
        self.known = all_below(&self.outside, u64::MAX)?.into();
        let inside = |rest: Vec<OsString>| self.inside(rest);
        tried(&inside, &home.join(".gitconfig"), &self.base.join(PLANTED)).map_err(NoBox::Profile)?;
        match self.user {
            User::Separate(_) => closed_to_job(&inside, &seen.join(PROGRAMS).join("ask"), opens)?,
            // it is open, and the person has said yes to that
            User::Person { .. } => {}
        }
        self.begun = self.takes()?;
        self.most.set(self.begun);
        Ok(())
    }

    /// A place takes the objects of its commit from a folder that the job cannot read: the job gets a copy of them beside its files. What the `.git` among
    /// the files says of such folders is not asked, because an earlier job can have written it. Example: `alternates` names `~/.ssh/objects`.
    fn objects(&self, named: &[PathBuf]) -> Result<(), String> {
        if named.is_empty() {
            return Ok(());
        }
        let mut text = String::new();
        for (number, objects) in named.iter().enumerate() {
            let own = self.job.join(format!("objects-{number}"));
            made(&own, self.opens())?;
            let from = Foreign::open_chosen(objects, Who::Job).map_err(sentence)?;
            copied_in(&from, &Foreign::open(&own, Who::Job).map_err(sentence)?, self.opens())?;
            text.push_str(&format!("{}\n", own.display()));
        }
        // an earlier job can have left a link of this name, or one in the place of a folder on the way: the first is replaced, the second is an error
        let list = rel(Path::new(".git/objects/info/alternates"))?;
        self.own.write(&list, &mut text.as_bytes(), Modes { file: Bits::FILE.mode(self.opens()), folders: Bits::FOLDER.mode(self.opens()) }).map_err(sentence)?;
        opened_in(&self.own, &list, self.opens(), Bits::FILE)
    }

    /// Where the files of the job lie in the box, for a program that runs in it. azci itself reads and writes them from the open folder.
    pub fn files(&self) -> PathBuf {
        self.job.join(FILES)
    }

    pub fn home(&self) -> PathBuf {
        self.job.join(HOME)
    }

    /// For temporary files, from step to step.
    pub fn temp(&self) -> PathBuf {
        self.home().join("temp")
    }

    /// The folder where azci puts what the job reads and does not write.
    pub fn seen(&self) -> PathBuf {
        self.job.join(SEEN)
    }

    /// Puts a program of azci before those of the system, under all of these names.
    pub fn puts(&self, from: &Path, names: &[&str]) -> Result<(), String> {
        for name in names {
            let to = self.seen().join(PROGRAMS).join(name);
            fs::copy(from, &to).map_err(|e| fsio::io_error(&to, &e))?;
            opened(&to, self.opens(), Bits::PROGRAM)?;
        }
        Ok(())
    }

    /// The words that start a program in the box, with the variables that azci makes and no other.
    fn inside(&self, rest: Vec<OsString>) -> Vec<OsString> {
        let mut words = self.user.words();
        words.extend(["/usr/bin/env".into(), "-i".into()]);
        words.extend(self.variables.iter().map(|(name, value)| {
            let mut word = name.to_owned();
            word.push("=");
            word.push(value);
            word
        }));
        words.extend(mac_profile::words(&self.reach));
        words.extend(rest);
        words
    }

    /// The command that runs `words` in the folder of the files. More variables go in by a file: the words of a program are open to all users of this Mac.
    ///
    /// # Errors
    ///
    /// The file cannot be written, or a variable has a name that no shell takes.
    pub fn command(&self, words: &[&str], more: &Variables) -> Result<Command, String> {
        let list = self.seen().join(VARIABLES);
        private::write(&list, mac_start::list(more)?).map_err(|e| fsio::io_error(&list, &e))?;
        // what azci put there since the last step is for its own user alone until now
        for entry in fs::read_dir(self.seen()).map_err(|e| fsio::io_error(&self.seen(), &e))?.flatten().filter(|entry| entry.path().is_file()) {
            opened(&entry.path(), self.opens(), Bits::FILE)?;
        }
        let words = self.inside([self.seen().join(PROGRAMS).join(START).into(), mac_start::WORD.into(), list.into()].into_iter().chain(words.iter().map(Into::into)).collect());
        let mut command = mac_profile::command(&words).ok_or("no program")?;
        command.current_dir(self.files()).stdin(Stdio::null());
        Ok(command)
    }

    /// Runs a program to its end, with everything that it starts, and brings back what it wrote.
    pub fn run(&self, command: Command, watching: &mut Watching, told: &mut Vec<String>) -> BoxEnd {
        self.ran(command, watching, told).unwrap_or_else(BoxEnd::from)
    }

    fn ran(&self, mut command: Command, watching: &mut Watching, told: &mut Vec<String>) -> Result<BoxEnd, NotStarted> {
        // the program that starts gets the path of the folder
        self.own.still_there().map_err(sentence)?;
        carried_in(&self.outside, &self.own, &self.known.borrow(), self.opens())?;
        let before = all_below(&self.own, u64::MAX)?;
        let has = match &self.user {
            User::Separate(_) => 0,
            // the kernel counts all processes of the user
            User::Person { uid } => processes().map_err(|why| format!("the processes of this Mac are not known: {why}"))?.iter().filter(|one| one.uid == *uid).count() as u64,
        };
        limited(&mut command, self.limits, has);
        let child = command.spawn().map_err(|e| NotStarted::NoProgram { program: command.get_program().to_string_lossy().into_owned(), why: e.to_string() })?;
        (watching.started)(child.id());
        self.shared.borrow_mut().saw(child.id());
        let mut end = self.watched(child, watching);
        if now_of_job(&self.user, &self.job).is_ok_and(|there| !there.is_empty()) {
            told.push("programs that the step left running were ended with it".to_string());
        }
        match end_all(&self.user, &self.job) {
            Left::Nothing => {}
            // a program that still runs could change a file while azci copies it, so the files of the job stay where they are
            Left::Programs => return Ok(BoxEnd::NoAnswer(NoAnswer::Box(Lost::GoesOn))),
        }
        // a list that cannot be read leaves them there, and the person is told
        match processes().and_then(|lives| self.shared.borrow().removed(&self.user, &lives)) {
            Ok(left) => told.extend(left),
            Err(why) => told.push(format!("shared memory that the job made can still be here: {why}")),
        }
        match self.brought_back(&before) {
            Ok(left) => told.extend(left),
            Err(why) => {
                told.push(format!("what the job wrote did not come back: {why}"));
                if end == BoxEnd::Passed {
                    end = BoxEnd::NotStarted(NotStarted::NotReady(format!("the step passed, and its files are not here: {why}")));
                }
            }
        }
        *self.known.borrow_mut() = all_below(&self.outside, u64::MAX)?;
        self.most.set(self.most.get().max(self.takes()?));
        Ok(end)
    }

    /// Copies what the job changed to the files outside. What stays in its folder, in sentences.
    ///
    /// # Errors
    ///
    /// The folder of the files is not in its place, so the job got around its sandbox, or the files are too many or too large.
    fn brought_back(&self, before: &List) -> Result<Vec<String>, String> {
        self.own.still_there().map_err(sentence)?;
        match self.user {
            User::Separate(_) => {
                // nobody but azci and this user gets through the folder above. Files of azci are there too, which the user may not change: a file that cannot be
                // read is told below
                let words: Vec<OsString> = self.user.words().into_iter().chain(["/bin/chmod", "-R", "-P", "ugo+rwX"].map(Into::into)).chain([self.files().into()]).collect();
                quiet(&words)?;
            }
            User::Person { .. } => {}
        }
        let left = taken_out(&self.own, &self.outside, before, self.limits)?;
        taken_away(&self.own, &self.outside, before)?;
        Ok(left)
    }

    fn takes(&self) -> Result<u64, String> {
        counted(&du(&self.user, &self.job)).map(|(megabytes, _)| megabytes)
    }

    /// The megabytes by which the job has grown.
    pub fn grew(&self) -> u64 {
        self.most.get().saturating_sub(self.begun)
    }

    /// Ends and removes everything of the job. `Err`: what stays, and no other job starts before it is gone.
    fn cleared(&mut self) -> Result<(), String> {
        let done = cleared(&self.job, &self.user).and_then(|()| emptied(&self.user));
        self.down = Down::Is;
        self.guard = None;
        done.map_err(|why| format!("what the job left is still here, and no other job starts before it is gone: {why}"))
    }

    /// Takes the box down, and says what stays.
    pub fn down(mut self) -> Vec<String> {
        self.cleared().err().into_iter().collect()
    }
}

impl Drop for Stand {
    fn drop(&mut self) {
        match self.down {
            Down::Is => {}
            Down::NotYet => {
                if let Err(why) = self.cleared() {
                    eprintln!("AzCI: {why}");
                }
            }
        }
    }
}

/// Runs a job of one program in its box: for the try of it.
pub fn run(wanted: &Wanted, say: &mut dyn FnMut(&str)) -> Ran {
    let mut told = Vec::new();
    let making = Making { store: wanted.store, files: wanted.files, objects: &[], net: wanted.net, limits: wanted.limits, need: Need::of_a_try(wanted.limits), sender: wanted.sender, trying: Trying::Yes, stop: wanted.stop };
    let stand = match Stand::up(&making, say) {
        Ok(stand) => stand,
        Err(why) => return Ran { end: why.into(), told },
    };
    let end = (|| -> Result<BoxEnd, NotStarted> {
        let output = private::create(wanted.log).map_err(|e| fsio::io_error(wanted.log, &e))?;
        let errors = output.try_clone().map_err(|e| fsio::io_error(wanted.log, &e))?;
        let program = stand.files().join(wanted.program).display().to_string();
        let words: Vec<&str> = std::iter::once(program.as_str()).chain(wanted.args.iter().copied()).collect();
        let mut command = stand.command(&words, &Variables::none())?;
        command.stdout(output).stderr(errors);
        let minutes = wanted.limits.minutes;
        let mut watching = Watching { time: (Duration::from_secs(minutes * 60), Limit::JobTime { minutes }), log: wanted.log, stop: wanted.stop, started: &mut |_| {} };
        Ok(stand.run(command, &mut watching, &mut told))
    })();
    told.extend(stand.down());
    Ran { end: end.unwrap_or_else(BoxEnd::from), told }
}

/// One job at a time: "all programs of the user" are those of one job.
fn alone(lock: &Path, stop: &dyn Fn() -> bool) -> Result<fsio::Lock, NoBox> {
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

/// Makes a folder of azci in the folder of the jobs.
fn made(folder: &Path, opens: Opens) -> Result<(), String> {
    private::make_folder(folder).map_err(|e| fsio::io_error(folder, &e))?;
    opened(folder, opens, Bits::FOLDER)
}

/// Why a step in the folder of a job was not made, as a sentence.
fn sentence(why: Stopped) -> String {
    why.to_string()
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
    // A program that has left the sight of azci can go on running and change the names in the folder. As the job user it reaches no more with that than
    // before. For a job that ran as the person the two programs below have the rights of the person, so they get a sandbox of their own.
    // They get the real path: macOS compares the rule with the path as it is written, before it follows a link in it.
    let (before, place) = match user {
        User::Separate(_) => (user.words(), job.to_path_buf()),
        User::Person { .. } => {
            let place = real_place(job)?;
            (mac_profile::cleaning(&place), place)
        }
    };
    // files that nobody may remove: a job can set that on its own files
    let open = |program: &str, words: &[&str]| -> Result<(), String> {
        let mut words: Vec<OsString> = before.iter().cloned().chain([program.into()]).chain(words.iter().map(Into::into)).collect();
        words.push(place.as_path().into());
        // not all of them belong to this user, so it reports an error also when all went well: what stays is found below
        quiet(&words).map(drop)
    };
    // a flag can hold the rights, and the rights the flags of what lies deeper: so the flags twice
    open("/usr/bin/chflags", &["-R", "-P", "nouchg,nouappnd"])?;
    open("/bin/chmod", &["-R", "-P", "-N"])?;
    open("/bin/chmod", &["-R", "-P", "u+rwX,g+rwX"])?;
    open("/usr/bin/chflags", &["-R", "-P", "nouchg,nouappnd"])?;
    match user {
        User::Separate(_) => open("/bin/rm", &["-rf"])?,
        // the step below goes by the open folders and through no link
        User::Person { .. } => {}
    }
    crate::own_lane::remove_tree(job)
}

/// Where the folder of a job really lies. Links are followed in the folders above it, which belong to azci, and not at its own name.
fn real_place(job: &Path) -> Result<PathBuf, String> {
    let (Some(above), Some(name)) = (job.parent(), job.file_name()) else { return Err(format!("{} is no folder of a job", job.display())) };
    Ok(above.canonicalize().map_err(|e| fsio::io_error(above, &e))?.join(name))
}

/// How long a program of the system may take that goes through all files of a job, for example `chmod -R`.
const TREE_WAIT: Duration = Duration::from_secs(15 * 60);
/// How long one may take that answers a question, for example `id`.
const ANSWER_WAIT: Duration = Duration::from_secs(60);

fn of_the_system<'a>(program: &Path, words: impl Iterator<Item = &'a std::ffi::OsStr>, time: Duration) -> Run {
    Run::new(Program::file(program), words, Env::Empty, Within::AtMost(time)).folder("/")
}

/// Runs a small program of the system to its end, without its output. Whether it passed.
pub fn quiet(words: &[OsString]) -> Result<bool, String> {
    let (program, rest) = words.split_first().ok_or("no program")?;
    let run = of_the_system(Path::new(program), rest.iter().map(OsString::as_os_str), TREE_WAIT).out(Output::Dropped).err(Output::Dropped);
    run.run().map(|ran| ran.went_well()).map_err(|why| why.to_string())
}

/// What a program of the system says when it is asked. One that fails or does not answer in time is an error.
pub fn said(program: &str, words: &[&str]) -> Result<String, String> {
    let run = of_the_system(Path::new(program), words.iter().map(std::ffi::OsStr::new), ANSWER_WAIT).err(Output::Dropped);
    let ran = run.run().map_err(|why| why.to_string())?;
    if ran.went_well() { Ok(ran.out.text().trim().to_string()) } else { Err(format!("{program} {}", ran.end)) }
}

/// A process of azci beside the job: when azci is ended in the middle of it, by whatever signal, this one ends the job and removes its folder. It hears of
/// it because the system closes the pipe between the two.
///
/// `None` only while it is dropped.
struct Guard(Option<Running>);

/// The hidden word of the guard, and what it reads when the job has ended as it should.
pub const GUARD: &str = "__mac-guard";
const DONE: u8 = b'.';
const SEPARATE: &str = "separate";
const PERSON: &str = "person";

impl Guard {
    /// `lock` is the one of the jobs: the guard holds it too, so that no other job starts while it still ends this one.
    fn start(user: &User, job: &Path, lock: &fsio::Lock) -> Result<Guard, String> {
        let lock = lock.handle().map_err(|e| format!("the lock of the jobs: {e}"))?;
        let program = std::env::current_exe().map_err(|e| format!("the program of azci is not known: {e}"))?;
        let kind = match user {
            User::Separate(_) => SEPARATE,
            User::Person { .. } => PERSON,
        };
        let words: [std::ffi::OsString; 4] = [GUARD.into(), kind.into(), user.uid().to_string().into(), job.as_os_str().to_owned()];
        let lives = Within::NoLimit { because: "it waits as long as the job runs, and hears by the end of its input that azci is gone" };
        // it has a session of its own, so Ctrl+C at the terminal ends azci and not the guard
        let run = Run::new(Program::file(program), words, Env::Empty, lives).folder("/").input(Input::Written).out(Output::File(lock)).err(Output::Dropped);
        run.start().map(|guard| Guard(Some(guard))).map_err(|why| format!("the guard of the job: {why}"))
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        use std::io::Write;
        let Some(mut guard) = self.0.take() else { return };
        // drop: a guard that does not hear it ends a job that has ended
        let _ = guard.input().take().map(|mut to| to.write_all(&[DONE]));
        // drop: it is waited for so that no ended process stays in the list, and how it ended changes nothing here
        let _ = guard.wait();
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

/// The variables that azci makes for each program of a job. The environment of azci itself does not go along. Example: a `GITHUB_TOKEN` in the terminal
/// where azci was started is not there for the job.
fn variables(job: &Path, tools: &Tools) -> Result<Variables, String> {
    let home = job.join(HOME);
    let mut path = OsString::from(job.join(SEEN).join(PROGRAMS));
    for folder in [home.join(".cargo/bin"), home.join(".local/bin")].into_iter().chain(tools.programs()).chain(["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from)) {
        path.push(":");
        path.push(folder);
    }
    let own = [
        ("PATH", path),
        ("HOME", home.clone().into()),
        ("TMPDIR", home.join("temp").into()),
        ("LANG", "en_US.UTF-8".into()),
        ("SHELL", "/bin/bash".into()),
        ("CARGO_HOME", home.join(".cargo").into()),
        ("RUSTUP_HOME", home.join(".rustup").into()),
        // its other way asks a service of the system for the certificates, which is closed to a job
        ("RUSTUP_USE_CURL", "1".into()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        // the files belong to azci, and git would refuse them for that
        ("GIT_CONFIG_COUNT", "1".into()),
        ("GIT_CONFIG_KEY_0", "safe.directory".into()),
        ("GIT_CONFIG_VALUE_0", "*".into()),
    ];
    let mut all = Variables::none();
    for (name, value) in own.into_iter().chain(tools.variables().map(|(name, value)| (name, value.into()))) {
        all.set(name, value).map_err(|why| not_set(name, why))?;
    }
    Ok(all)
}

/// Why a variable does not get into the environment of a job, as a sentence.
pub fn not_set(name: &str, why: NotSet) -> String {
    match why {
        NotSet::BadName => format!("a variable cannot have the name {name:?}"),
        NotSet::BadValue => format!("the value of the variable {name} has a zero byte"),
        NotSet::OthersCouldRead => format!("other programs of the user could read the secret in the variable {name}"),
    }
}

/// Whether azci itself makes the variable for each program of a job on a Mac.
pub fn is_made_here(name: &str) -> bool {
    ["PATH", "HOME", "TMPDIR", "TEMP", "TMP", "LANG", "SHELL", "USER", "LOGNAME", "PWD", "CARGO_HOME", "RUSTUP_HOME", "SDKROOT", "DEVELOPER_DIR"].contains(&name)
}

/// A small program in the box, for a try of it.
fn small(words: &[OsString]) -> Result<Run, String> {
    let (program, rest) = words.split_first().ok_or("no program")?;
    Ok(of_the_system(Path::new(program), rest.iter().map(OsString::as_os_str), TRY_WAIT).out(Output::Dropped))
}

/// Tries the profile: a program starts behind it and reads a file of the job, and it does not read the one beside the folder.
fn tried(inside: &dyn Fn(Vec<OsString>) -> Vec<OsString>, may: &Path, may_not: &Path) -> Result<(), NoProfile> {
    let reads = |file: &Path| -> Result<(bool, String), NoProfile> {
        let run = small(&inside(vec!["/bin/cat".into(), file.into()])).map_err(NoProfile::NothingStarts)?;
        let ran = run.err(Output::Kept(Cap::first(4096))).run().map_err(|why| NoProfile::NothingStarts(why.to_string()))?;
        match ran.end {
            End::Code(code) => Ok((code == 0, ran.err.text().trim().chars().take(400).collect())),
            // a program that did not get to its end has not shown that the file is closed
            End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => Err(NoProfile::NothingStarts(format!("a small program {}", ran.end))),
        }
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
    let ran = small(&words)?.err(Output::Dropped).run().map_err(|e| format!("the try of the environment: {e}"))?;
    fs::remove_file(program).map_err(|e| fsio::io_error(program, &e))?;
    judged(ran.end).map_err(|why| NoBox::Profile(why).into())
}

/// Only the one code that says "closed" lets the job start.
fn judged(end: End) -> Result<(), NoProfile> {
    match end {
        End::Code(code) if code == i32::from(mac_ask::Seen::Closed.code()) => Ok(()),
        End::Code(code) if code == i32::from(mac_ask::Seen::Planted.code()) => Err(NoProfile::SeesEnvironment),
        End::Code(_) | End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => Err(NoProfile::NothingStarts("the program that asks for the environment of others did not answer".to_string())),
    }
}

impl Stand {
    /// Waits for the program and looks at its limits.
    fn watched(&self, mut child: Child, watching: &Watching) -> BoxEnd {
        let (limits, user, base, job, mut shared) = (self.limits, &self.user, &self.base, &self.job, self.shared.borrow_mut());
        let until = Instant::now() + watching.time.0;
        // it looks at the free room and at the log; the files of the job are counted here, by the user who may read them
        let writes = Writes { boxes: base.clone(), ..Writes::default() };
        let mut watch = Watch::new(limits, writes, watching.log.to_path_buf());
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
            if (watching.stop)() {
                break BoxEnd::Cancelled;
            }
            if Instant::now() > until {
                break BoxEnd::Limit(watching.time.1.clone());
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
            let words = du(user, job);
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

/// The words that count the files of a job, as the user who may read them.
fn du(user: &User, job: &Path) -> Vec<OsString> {
    user.words().into_iter().chain(["/usr/bin/du", "-a", "-k", "-x", "-P"].map(Into::into)).chain([job.into()]).collect()
}

/// Runs `du -a`: the megabytes, and the number of the files.
fn counted(words: &[OsString]) -> Result<(u64, u64), String> {
    let (program, rest) = words.split_first().ok_or("no program")?;
    let run = of_the_system(Path::new(program), rest.iter().map(OsString::as_os_str), TREE_WAIT).err(Output::Dropped);
    let (said, ran) = run.read_by(|out| summed(out)).map_err(|why| format!("du: {why}"))?;
    match ran.end {
        // a file that went while it was counted makes `du` fail too, so any code is good
        End::Code(_) => said,
        // it stopped on the way, and what it counted until then is too small
        End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => Err(said.err().unwrap_or_else(|| format!("du {}", ran.end))),
    }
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
    listed(&said("/bin/ps", &["-axo", "pid=,uid=,rss=,stat="])?)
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

/// The two folders by which a sandbox is known: a program of the job may write in the first and not in the second. The job can take neither of them away.
struct Marks {
    inside: PathBuf,
    beside: PathBuf,
}

impl Marks {
    fn of(job: &Path) -> Result<Marks, String> {
        Ok(Marks { inside: job.to_path_buf(), beside: job.parent().ok_or("the job has no folder")?.to_path_buf() })
    }
}

/// What the kernel says of a process and a folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum May {
    Yes,
    No,
    /// It gave no answer: the process is gone, or is not one that this user may ask about.
    NotKnown,
}

/// Whether a process is of the job: it is in a sandbox that opens the folder of the job and not the one above. What is not known is not of the job, and is
/// left alone.
fn is_of_job(sandboxed: May, inside: May, beside: May) -> bool {
    matches!((sandboxed, inside, beside), (May::Yes, May::Yes, May::No))
}

/// Signals programs of a job that runs as the person. Which process it is gets noted before the sandbox is asked, and looked at again right before the
/// signal. Example: program 812 of the job ends, and the editor of the person starts and gets the number 812. It started later, so it gets no signal.
fn signal_ours(there: &[Process], marks: &Marks, signal: Signal) {
    for one in there {
        let Ok(process) = azlin_run_program::process::Process::of(one.pid) else { continue };
        if one.pid == std::process::id() || !in_box(one.pid, marks) {
            continue;
        }
        match signal {
            Signal::Stop => match process.runs() {
                Runs::Yes => stop(one.pid),
                Runs::No | Runs::NotKnown(_) => {}
            },
            // whatever the answer is, the next look at the list says who is left
            Signal::Kill => match process.end(What::TheProcess) {
                Ended::Told | Ended::Gone | Ended::NoGroup | Ended::NotItsGroup | Ended::Failed(_) => {}
            },
        }
    }
}

/// The megabytes that these programs take together.
fn megabytes(there: &[Process]) -> u64 {
    there.iter().map(|one| one.memory).sum::<u64>() / 1024
}

/// Ends the programs of the job, until none is found twice in a row. Each is stopped first, so that it starts no other while the list is gone through.
/// What `Left::Nothing` says of a job that runs as the person is in the text at the top of this file.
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

/// Stops a process, so that it starts no other while the list is gone through.
#[cfg(unix)]
fn stop(pid: u32) {
    let Some(pid) = i32::try_from(pid).ok().filter(|pid| *pid > 1) else { return };
    // SAFETY: plain numbers. One that is gone gives an error, and the next look says who is left.
    unsafe { libc::kill(pid, libc::SIGSTOP) };
}

#[cfg(not(unix))]
fn stop(_: u32) {}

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
    let write = |folder: &Path| {
        let Ok(folder) = std::ffi::CString::new(folder.as_os_str().as_bytes()) else { return May::NotKnown };
        // SAFETY: the texts end with a zero and live until the call returns; the path is the one argument that the filter PATH takes.
        match unsafe { sandbox_check(pid, c"file-write-data".as_ptr(), PATH | NO_REPORT, folder.as_ptr()) } {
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

#[cfg(test)]
#[path = "mac_box_test.rs"]
mod tests;
