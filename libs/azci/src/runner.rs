//! Running a job: Wasmer, the copy of the checkout, and the supervisor, a second AzCI
//! process that outlives the command line which started it.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use azlin_secrets::Zeroizing;
use azlin_service_parent::guest;

use crate::{
    cgroup, compiled,
    disk_names::Fill,
    end::Full,
    file_worker::{self, AtFault, Lay, Tell, Worker},
    known_files::Known,
    engine::Runtime,
    engine_cache::{self, Prepared},
    engine_lock::{Kept, Lock, Net, Reach, Running, Start},
    github, guest_ca,
    clock::now_ms,
    host_panic,
    job::{Job, Printed, Spec, State, Status, Store, GUEST_HOME},
    job_memory,
    metrics::{self, Channel, Event, Kind, Ring, Sampler},
    package::{FromRegistry, Package},
    profile::{self, Back},
    rights::{self, Asked, Origin},
    safe_tar::{self, NotPacked, Odd},
    secrets::{self, Copied},
    step_place::{Time, Whose},
    step_read::{self, Stands},
    tool_use::{self, Used},
};

pub use crate::runtime::{announced, find_wasmer, WASMER_VERSION};

pub fn run_tool(command: &mut Command) -> Result<Vec<u8>, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let out = command
        .stderr(Stdio::inherit())
        .output()
        .map_err(|e| format!("{name}: {e}"))?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!("{name} failed ({})", out.status))
    }
}

/// Why the engine is not ready for the steps of a job.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unready {
    /// A compiler run took more than the job may have.
    Full(Full, Preparing),
    Failed(String),
}

/// The packages that were compiled for a job when it ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preparing(pub String);

impl Preparing {
    /// The reason of the step that did not come to run.
    pub fn text(&self, full: Full) -> String {
        format!("{}, while preparing {}", full.text(), self.0)
    }
}

/// For the commands that have no step to say it in.
impl From<Unready> for String {
    fn from(why: Unready) -> String {
        match why {
            Unready::Full(full, preparing) => preparing.text(full),
            Unready::Failed(why) => why,
        }
    }
}

/// [`run_tool`] for a run of the engine: a new tag goes into the environment of the engine, its error output is passed on line by
/// line, and the line of a host panic with that tag fails the run whatever the exit code. It may hold as much memory as a step of the job
/// (`limit_mb`), under the same limits of the kernel; `code` names their folder. `engine` makes the command, once for each try to start it.
pub fn run_engine(engine: &dyn Fn() -> Result<Start, String>, code: &str, limit_mb: Option<u64>, preparing: &Preparing) -> Result<Vec<u8>, Unready> {
    let name = engine().map_err(Unready::Failed)?.command().get_program().to_string_lossy().into_owned();
    let failed = |why: String| Unready::Failed(format!("{name}: {why}"));
    let watch = host_panic::Watch::new().map_err(Unready::Failed)?;
    // the limits of the engine that only prepares are nothing that a job says
    let started = in_a_group(code, limit_mb, &mut |_| {}, &|group| {
        let mut start = engine().map_err(std::io::Error::other)?;
        let command = start.command();
        watch.give(command);
        crate::system::ends_with_us(command);
        if let Some(group) = group {
            group.enter(command)?;
        }
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        start.spawn()
    });
    let Started { child: mut running, group } = started.map_err(|e| failed(e.to_string()))?;
    let child = &mut running.child;
    let errors = child.stderr.take().map(|err| {
        let watch = watch.clone();
        thread::spawn(move || watch.pass(err, std::io::stderr()))
    });
    let output = child.stdout.take().map(|mut stdout| {
        thread::spawn(move || {
            let mut out = Vec::new();
            stdout.read_to_end(&mut out).map(|_| out)
        })
    });
    let mut looked = Instant::now();
    let mut full = None;
    let status = loop {
        if let Some(limit) = limit_mb.filter(|_| looked.elapsed() >= job_memory::LOOK_EVERY) {
            looked = Instant::now();
            if job_memory::used_mb(child.id()) > limit {
                full = Some(Full::Memory(limit));
                let _ = child.kill();
                break child.wait();
            }
        }
        match child.try_wait() {
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Ok(Some(status)) => break Ok(status),
            Err(why) => break Err(why),
        }
    };
    // the group ends first: a process that is left in it would hold the pipes open
    let full = full.or(group.map(cgroup::Group::end).and_then(|end| end.full));
    let out = output.map_or(Ok(Ok(Vec::new())), thread::JoinHandle::join);
    // a line that does not come out on the screen is nothing that this depends on; one that was not read can be the one of a host panic
    let errors = match errors.map_or(Copied::Whole, Copied::of) {
        Copied::Whole | Copied::Unwritten(_) => None,
        lost @ (Copied::Unread(_) | Copied::Ended) => lost.trouble(),
    };
    if let Some(full) = full {
        return Err(Unready::Full(full, preparing.clone()));
    }
    if let Some(why) = errors {
        return Err(failed(why));
    }
    let status = status.map_err(|e| failed(e.to_string()))?;
    match watch.found() {
        Some(reason) => Err(failed(reason)),
        None if status.success() => match out {
            Ok(out) => out.map_err(|e| failed(e.to_string())),
            Err(_) => Err(failed("its output could not be read".to_string())),
        },
        None => Err(Unready::Failed(format!("{name} failed ({status})"))),
    }
}

/// An engine that was started, and the limits of the kernel that it is in.
struct Started<T> {
    child: T,
    group: Option<cgroup::Group>,
}

/// Starts an engine inside a folder of its own in the cgroups of this machine, which it enters before it runs. Where there is none it starts
/// without: the caller looks at its memory in both cases. `say` gets the lines for the log of the job, which limits hold or why there are none,
/// each before the start that it is about: what the engine prints comes after them.
fn in_a_group<T>(code: &str, limit_mb: Option<u64>, say: &mut dyn FnMut(&str), start: &dyn Fn(Option<&cgroup::Group>) -> std::io::Result<T>) -> std::io::Result<Started<T>> {
    let memory = limit_mb.map_or(cgroup::Memory::NoLimit, cgroup::Memory::Megabytes);
    in_the_group(cgroup::Source::of_linux().map(|source| cgroup::make_with(&source, code, memory)), say, start)
}

/// [`in_a_group`] with the folder that was made, or why there is none; `None`: a system without cgroups.
fn in_the_group<T>(made: Option<Result<cgroup::Group, String>>, say: &mut dyn FnMut(&str), start: &dyn Fn(Option<&cgroup::Group>) -> std::io::Result<T>) -> std::io::Result<Started<T>> {
    let made = match made {
        None => return Ok(Started { child: start(None)?, group: None }),
        Some(Err(why)) => {
            say(&format!("azci: {}: {why}", cgroup::DIAGNOSTIC));
            return Ok(Started { child: start(None)?, group: None });
        }
        Some(Ok(made)) => made,
    };
    made.lines().iter().for_each(|line| say(line));
    match start(Some(&made)) {
        Ok(child) => Ok(Started { child, group: Some(made) }),
        Err(e) => {
            say(&format!("azci: {}: the engine could not start inside {}: {e}; it runs on the node's own limits", cgroup::DIAGNOSTIC, made.dir.display()));
            made.end().notes.iter().for_each(|note| say(note));
            Ok(Started { child: start(None)?, group: None })
        }
    }
}

/// How long the log of the job is now.
fn length_of(log: &Path) -> std::io::Result<u64> {
    fs::metadata(log).map(|log| log.len())
}

/// The packages every job runs from, as a folder that Wasmer reads like a registry: `wasmer/bash/1.0.26.webc` and
/// `wasmer/coreutils/1.0.27.webc`, the files of the tool store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Base {
    pub folder: PathBuf,
}

/// The base among the tools of a job: both of bash and coreutils, as the files that the base pins, or none.
pub fn base_folder(store: &Store, tools: &[Used]) -> Result<Option<Base>, String> {
    let mut found = Vec::new();
    for base in tool_use::BASE.iter() {
        match tools.iter().find(|used| tool_use::base_of(used).is_some_and(|of| of.tool == base.tool)) {
            Some(used) => found.push((base, used)),
            None => return Ok(None),
        }
    }
    Ok(Some(Base { folder: tool_use::registry(store, &found)? }))
}

/// Where the shell and the programs of a job look for a program. The shell of the guest has a list of its own, but it exports none, so
/// a program that looks one up itself (CMake for Ninja) found nothing; and that list ends with the current folder, where a file of
/// the repository could stand in for a program that is missing.
pub static GUEST_PATH: &str = "/usr/local/bin:/usr/local/sbin:/usr/bin:/usr/sbin:/bin:/sbin";

/// `wasmer run wasmer/bash ...`: the work folder at /work, the network closed.
///
/// With the base, Wasmer is given a folder with the files of bash and coreutils (`--include-webc`), so `wasmer/bash` and its
/// dependency `wasmer/coreutils` are taken from them and not from the registry. It then runs offline, unless the job
/// names a package of the registry with `--use`: that one needs the network.
///
/// `file` is written when the engine takes one of the variables only from a file, for example `FOO=`. It is in a folder that the guest does not see.
pub fn wasmer_line(work: Option<&Path>, spec: &Spec, base: Option<&Base>, file: &Path) -> Result<Vec<String>, String> {
    if let Some(args) = crate::action_js::engine_args(work, spec, base, file) {
        return args;
    }
    let mut wanted = profile::defaults(spec.tools.iter().map(|used| used.name.as_str()));
    let mut args = vec!["run".to_string(), spec.engine.wasmer_flag().to_string()];
    // bash runs the functions of a script on the stack of the program: the 1 MiB of the engine ends at some 300 calls
    if !wanted.flags.iter().any(|flag| flag == "--stack-size") {
        args.extend(["--stack-size".to_string(), "33554432".to_string()]);
    }
    args.extend(wanted.flags);
    args.push("wasmer/bash".to_string());
    if let Some(base) = base {
        args.extend(["--include-webc".to_string(), base.folder.display().to_string()]);
        if !spec.packages.iter().any(Package::is_of_the_registry) {
            args.push("--offline".to_string());
        }
    }
    for package in &spec.packages {
        args.extend(["--use".to_string(), package.to_string()]);
    }
    if let Some(trust) = &spec.trust {
        args.extend(guest_ca::volumes(trust, spec));
        wanted.variables.extend(guest_ca::variables(trust, spec));
    }
    // what the job names stays; the defaults of the tools fill in, and NODE_OPTIONS is a list: its default goes behind the value of the job
    let mut variables = spec.variables.clone();
    for (name, value) in wanted.variables {
        match variables.iter_mut().find(|(there, _)| *there == name) {
            Some((_, named)) if name == "NODE_OPTIONS" => {
                if !named.is_empty() {
                    named.push(' ');
                }
                named.push_str(&value);
            }
            Some(_) => {}
            None => variables.push((name, value)),
        }
    }
    if let Some(shared) = &spec.shared {
        // the home of the tools (`HOME=/tmp` of cargo) is for a guest that has none of its own
        match variables.iter_mut().find(|(name, _)| name == "HOME") {
            Some(home) if spec.variables.iter().all(|(name, _)| name != "HOME") => home.1 = GUEST_HOME.to_string(),
            Some(_) => {}
            None => variables.push(("HOME".to_string(), GUEST_HOME.to_string())),
        }
        args.extend(shared_volumes(shared));
    }
    if !variables.iter().any(|(name, _)| name == "PATH") {
        variables.insert(0, ("PATH".to_string(), GUEST_PATH.to_string()));
    }
    args.extend(guest::words(&variables, &[], file).map_err(|why| why.to_string())?);
    if let Some(seed) = &spec.seed {
        // read-only for the guest: the engine of the pin refuses writes below the mount (--volume-ro)
        args.extend(["--volume-ro".to_string(), format!("{}:{}", seed.display(), crate::cache_seed::GUEST_SEED)]);
    }
    if let Some(work) = work {
        args.extend([
            "--volume".to_string(),
            format!("{}:/work", work.display()),
            "--cwd".to_string(),
            "/work".to_string(),
        ]);
    }
    let mut command = spec.command.clone();
    if spec.variables.iter().any(|(name, _)| name == "GITHUB_ENV") {
        command = format!("{}\n{command}", github::CREATE_FILES);
    }
    // with a package of the registry, Wasmer takes the newest wasmer/bash of all it finds, so the base is not sure to be the shell
    if base.is_none() || spec.packages.iter().any(Package::is_of_the_registry) {
        command = format!("{}{command}", tool_use::SHELL_CHECK);
    }
    // A traced job: Wasmer logs to stderr, so the command's own errors go to stdout.
    if spec.trace {
        command = format!("exec 2>&1\n{command}");
    }
    args.extend(["--".to_string(), "-c".to_string(), command]);
    Ok(args)
}

/// The line of a job whose variables all stand on it.
#[cfg(test)]
pub fn wasmer_args(work: Option<&Path>, spec: &Spec, base: Option<&Base>) -> Vec<String> {
    wasmer_line(work, spec, base, Path::new("/no/folder/variables")).unwrap()
}

/// `/tmp` and the home folder of the guest: a step finds there what the steps before it left.
pub(crate) fn shared_volumes(shared: &Path) -> Vec<String> {
    let folder = |name: &str, at: &str| ["--volume".to_string(), format!("{}:{at}", shared.join(name).display())];
    [folder("tmp", "/tmp"), folder("home", GUEST_HOME)].concat()
}

/// The memory that a job of this kind may use on this machine, in megabytes; `None` for no limit.
fn memory_of(spec: &Spec) -> Result<Option<u64>, String> {
    job_memory::limit_mb(spec.memory_mb, std::env::var(job_memory::MACHINE_VARIABLE).ok().as_deref(), crate::plan::memory_mb())
}

/// Compiles bash and coreutils once, so that parallel jobs do not all do it
/// (`true` is part of bash and would leave coreutils to them). From the registry, when the job does not run from the base. The packages that the job
/// names are compiled too: they are the code of others, so this run has the limits of a step.
pub fn warm_up(store: &Store, engine: &dyn Runtime, like: &Spec) -> Result<(), Unready> {
    let spec = Spec {
        // over its input: the cat of the registry does not know what kind of file /dev/null is
        command: "cat < /dev/null".to_string(),
        trace: false,
        // the values of the job are not for this run, which only compiles
        variables: Vec::new(),
        ..like.clone()
    };
    let base = base_folder(store, &like.tools).map_err(Unready::Failed)?;
    let limit_mb = memory_of(like).map_err(Unready::Failed)?;
    let names = like.packages.iter().map(|package| match package {
        Package::File(path) => Path::new(path).file_name().map_or(path.clone(), |name| name.to_string_lossy().into_owned()),
        Package::Registry(name) => name.clone(),
    });
    let preparing = Preparing(crate::terminal::plain(&["bash".to_string(), "coreutils".to_string()].into_iter().chain(names).collect::<Vec<_>>().join(", ")));
    let lock = Lock::of(store).map_err(Unready::Failed)?;
    let shared = engine_cache::shared(store, engine).map_err(Unready::Failed)?;
    let run = |spec: &Spec| -> Result<Prepared, Unready> {
        let own = Prepared::new(store).map_err(Unready::Failed)?;
        engine_cache::open(&own.folder, &shared).map_err(Unready::Failed)?;
        let variables = own.folder.join(VARIABLES);
        let args = wasmer_line(None, spec, base.as_ref(), &variables).map_err(Unready::Failed)?;
        let registry = Registry::of(spec, base.as_ref(), None).map_err(Unready::Failed)?;
        let reach = reach_of(store, &Asks { lock, spec, base: base.as_ref(), work: None, via: None, registry: registry.as_ref(), own: &own.folder, shared: &shared, variables: &variables }).map_err(Unready::Failed)?;
        let start = || {
            let mut start = engine.command(&args, &reach)?;
            start.command().envs(registry.iter().flat_map(|registry| registry.variables.clone()));
            Ok(start)
        };
        run_engine(&start, &format!("prepare-{}", std::process::id()), limit_mb, &preparing).map(|_| own)
    };
    // the base is signed: what the engine makes of it is for all jobs
    let made = run(&Spec { packages: Vec::new(), ..spec.clone() })?;
    if base.is_some() {
        engine_cache::adopt(&made.folder, &shared).map_err(Unready::Failed)?;
    }
    // the packages of the job are the code of others: whether they run is seen here, and what the engine makes of them goes
    if spec.packages.is_empty() { Ok(()) } else { run(&spec).map(|_| ()) }
}

/// The name of the file with the variables that the engine takes only from a file.
static VARIABLES: &str = "variables";

/// That file of one job. It goes when the engine has ended, however the job came to its end.
struct Variables(PathBuf);

impl Drop for Variables {
    fn drop(&mut self) {
        // drop: most jobs have none, and what stays lies beside the text of the job, which holds the same values
        let _ = fs::remove_file(&self.0);
    }
}

/// Where the engine asks for a package of the registry of Wasmer, and where the package lies.
static REGISTRY: [&str; 2] = ["registry.wasmer.io", "cdn.wasmer.io"];
/// How long the packages of one job may take.
const REGISTRY_SECONDS: u64 = 3600;

/// The door for the packages that the engine itself fetches from the registry of Wasmer. It is open as long as this value lives.
struct Registry {
    door: crate::door::Door,
    /// The engine finds the door by them. The guest does not see them.
    variables: Vec<(String, String)>,
}

impl Registry {
    /// `None` when nothing of the job comes from the registry.
    fn of(spec: &Spec, base: Option<&Base>, via: Option<&crate::door_guest::Via>) -> Result<Option<Registry>, String> {
        if base.is_some() && !spec.packages.iter().any(|package| package.is_of_the_registry()) {
            return Ok(None);
        }
        if via.is_some() {
            return Err("a job with a door takes no package of the registry of Wasmer: the engine would have to go past the door".to_string());
        }
        let (door, variables) = crate::door_guest::for_packages("the registry of Wasmer", &REGISTRY, REGISTRY_SECONDS)?;
        Ok(Some(Registry { door, variables }))
    }
}

/// What the engine is started for.
struct Asks<'a> {
    lock: Lock,
    spec: &'a Spec,
    base: Option<&'a Base>,
    work: Option<&'a Path>,
    via: Option<&'a crate::door_guest::Via>,
    registry: Option<&'a Registry>,
    /// The folder of the engine for this job, and the one with the modules that all jobs share.
    own: &'a Path,
    shared: &'a Path,
    /// Where [`wasmer_line`] wrote the variables that do not stand on the line, if there are any.
    variables: &'a Path,
}

/// What of this machine the engine needs for a run: the folders that [`wasmer_line`] mounts, the files that it names, and where the job may connect to.
fn reach_of(store: &Store, asks: &Asks) -> Result<Reach, String> {
    let Asks { lock, spec, base, work, via, registry, own, shared, variables } = *asks;
    let mut reach = Reach { cache: Some(own.to_path_buf()), kept: Kept::here(store)?, ..Reach::nothing(lock) };
    reach.read.extend([shared, variables].into_iter().filter(|path| path.exists()).map(Path::to_path_buf));
    reach.read.extend(base.map(|base| base.folder.clone()));
    for package in &spec.packages {
        match package {
            Package::Registry(_) => {}
            // the engine says that there is no such package
            Package::File(path) => reach.named.extend(Path::new(path).canonicalize()),
        }
    }
    if let Some(trust) = &spec.trust {
        if trust.read_only { &mut reach.read } else { &mut reach.write }.push(trust.folder.clone());
    }
    reach.read.extend(spec.seed.clone());
    reach.write.extend(work.map(Path::to_path_buf));
    reach.write.extend(spec.shared.iter().flat_map(|shared| [shared.join("tmp"), shared.join("home")]));
    reach.net = match (via, registry) {
        (Some(via), _) => {
            reach.loopback.clone_from(&via.loopback);
            reach.services.clone_from(&via.services);
            Net::Door(via.address.parse().map_err(|_| "the address of the door is none".to_string())?)
        }
        (None, Some(registry)) => Net::Door(registry.door.address()),
        (None, None) => Net::Closed,
    };
    reach.check()?;
    Ok(reach)
}

/// The top folder of the git checkout we are in.
pub fn checkout_root() -> Result<PathBuf, String> {
    let here = crate::git::Repository::at(Path::new(".")).map_err(|why| format!("not in a git checkout: {why}"))?;
    here.top.ok_or_else(|| format!("not in a git checkout: {} is a repository without files", here.folder.display()))
}

/// The files git knows (`git ls-files`) that are on disk now.
pub fn checkout_files(top: &Path) -> Result<Vec<String>, String> {
    listed(top).map(|listed| listed.files)
}

/// The list of git, sorted by what lies on the disk.
pub(crate) struct Listed {
    pub files: Vec<String>,
    /// Names of git where a folder lies: a submodule, for example. No job gets it.
    pub left_out: Vec<String>,
}

pub(crate) fn listed(top: &Path) -> Result<Listed, String> {
    let list = crate::git::out_in(top, &["ls-files", "-z"])?;
    let (mut files, mut left_out): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    // the folder of the last name: no part of it is a link
    let mut real = "";
    for name in list.split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let name = crate::git::file_name(name)?;
        // a file that a merge left with conflicts is in the list once for each side
        if files.last().is_some_and(|last| last == name) {
            continue;
        }
        let folder = name.rsplit_once('/').map_or("", |(folder, _)| folder);
        if folder != real {
            if let Some(link) = crate::step_place::link_on_the_way(top, folder) {
                return Err(behind_a_link(name, link.strip_prefix(top).unwrap_or(&link)));
            }
            real = folder;
        }
        match fs::symlink_metadata(top.join(name)) {
            // a submodule, or a folder in the place of a file that the person deleted. On a Mac also the folder `Ab` in the place of the link `AB`: the
            // job would go without the link, and nobody would know
            Ok(meta) if meta.is_dir() => {
                crate::disk_names::check_beside(&top.join(name)).map_err(|why| format!("{name}: {why}"))?;
                left_out.push(name.to_string());
            }
            Ok(_) => files.push(name.to_string()),
            // deleted and not yet committed
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => {}
            Err(e) => return Err(format!("{name}: {e}")),
        }
    }
    Ok(Listed { files, left_out })
}

/// Git writes no file behind a link, but a disk can take two names of a commit for one, for example on a Mac the link `AB` and the folder `Ab`. The file
/// `Ab/x` is then the one that the link leads to: any file of the person.
fn behind_a_link(name: &str, link: &Path) -> String {
    format!("git has the file {name:?}, and {link:?} is a link here. What is behind a link can be any file of this computer, so no job gets it.\nNext: git status shows what differs from the commit. If the commit has two names that this disk takes for one, rename one of them there")
}

/// The time of a file that was copied for a job: on a Mac that of its source, as a copy that shares its blocks has it.
const TIME_OF_A_COPY: Time = if cfg!(target_os = "macos") { Time::OfSource } else { Time::Now };

/// Copies the checkout's files into a job's work folder.
pub fn copy_checkout(worker: Worker, from: &Path, to: &Path) -> Result<(), String> {
    worker.copy_in(&Known::of(from)?, to)
}

/// Copies the files `names` below `from` into the folder `to`; a link stays a link. The names are those of a commit that anybody can have written, so neither a
/// file behind a link of the checkout is read nor one behind a link of the copy written, and two names that are one on this disk end the copy.
///
/// [`Worker::copy_in`] runs this in a process of its own.
pub(crate) fn copy_files(from: &Path, to: &Path, names: &[String], tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    // the person may have a link to the checkout itself
    let from = from.canonicalize().map_err(|e| crate::fsio::io_error(from, &e))?;
    let mut fill = Fill::new(to, Whose::Azci);
    for name in names {
        tell(Tell::Entry);
        let failed = |why: String| format!("copying {name}: {why}");
        let what = match step_read::below(&from, name).map_err(failed)? {
            // the copy would carry the file it leads to, which can be any file of this computer
            Stands::Link(_) if cfg!(not(unix)) => {
                tell(Tell::Note(format!("{name} is a link and was left out: on this system the files of a job have no links")));
                continue;
            }
            Stands::Folder(_) => return Err(failed("git has a file of this name, and a folder is there".to_string())),
            what @ (Stands::File(_) | Stands::Link(_) | Stands::Other(_) | Stands::Nothing) => what,
        };
        fill.put(name, what, TIME_OF_A_COPY).map_err(failed)?;
    }
    Ok(())
}

/// Unpacks the tar stream on stdin into a job's work folder.
pub fn unpack_stdin(worker: Worker, to: &Path) -> Result<(), String> {
    // the files of a job are the user's of this node only: the closed umask of the process
    file_worker::handle(&std::io::stdin())
        .and_then(|stream| worker.unpack(stream, to, 0o077, safe_tar::Limits::default(), safe_tar::Rule::Files))
        .map(|_| ())
        .map_err(|why| format!("the files of the job are refused: {why}"))
}

/// The files a job wrote that are to come back.
fn wrote(job: &Job, back: &Back) -> Result<Vec<String>, String> {
    let list = fs::read_to_string(job.dir.join("outputs"))
        .map_err(|e| format!("what job {} wrote is not known: {e}", job.code))?;
    Ok(list
        .split_terminator('\0')
        .filter(|name| back.takes(name))
        .map(str::to_string)
        .collect())
}

/// Copies the files a job wrote into the folder `to`. Links are left out. Where `to` has a link and the job made a folder of that name, the folder takes the
/// place of the link. A `.git` stays out: native steps run in this folder afterwards.
pub fn copy_outputs(worker: Worker, job: &Job, to: &Path, back: &Back) -> Result<(), String> {
    use crate::step_place::{git_left_out, names_git};
    let work = job.work();
    let (of_git, names): (Vec<String>, Vec<String>) = wrote(job, back)?.into_iter().partition(|name| names_git(name));
    match of_git.iter().filter(|name| !work.join(name).is_dir()).count() {
        0 => {}
        count => crate::say(&format!("job {}: {}", job.code, git_left_out(count))),
    }
    worker.copy_back(&work, to, &names)
}

/// Copies what a job made at `names` below its folder `work` into the folder `to`. [`Worker::copy_results`] runs this in a process of its own.
pub(crate) fn copy_made(work: &Path, to: &Path, names: &[String], lay: Lay, tell: &mut dyn FnMut(Tell)) -> Result<(), String> {
    for name in names {
        tell(Tell::Entry);
        // a program of the job can still run: what is looked at here is held open, and that is what is copied
        let one = step_read::below(work, name).and_then(|made| match made {
            Stands::Link(_) | Stands::Other(_) => Ok(()),
            Stands::Nothing => Err("it is not there".to_string()),
            made @ (Stands::Folder(_) | Stands::File(_)) => crate::step_place::put_held(to, name, made, lay.whose, lay.other, Time::Now),
        });
        match (one, lay.at_fault) {
            (Ok(()), _) => {}
            (Err(why), AtFault::Ends) => return Err(format!("copying {name}: {why}")),
            (Err(why), AtFault::GoesOn) => tell(Tell::Missing(format!("{name}: {why}"))),
        }
    }
    Ok(())
}

/// The files a job wrote, as a tar stream on stdout.
pub fn pack_outputs(worker: Worker, job: &Job, back: &Back) -> Result<(), String> {
    // a program of the job can still run: what is looked at is held open, and that is what is packed
    let to = file_worker::handle(&std::io::stdout())?;
    worker.pack(&job.work(), &wrote(job, back)?, Odd::LeftOut, &to).map_err(|why| {
        let (NotPacked::File(why) | NotPacked::Stream(why)) = why;
        format!("packing the outputs of job {} failed: {why}", job.code)
    })
}

/// The first `count` bytes of stdin, and not one more: `tar` reads the rest.
#[cfg(unix)]
pub fn read_stdin_start(count: usize) -> Result<Vec<u8>, String> {
    use std::os::fd::AsFd;
    // Rust's own stdin reads ahead into a buffer, so the file below it is read
    let stdin = std::io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .map_err(|e| format!("stdin: {e}"))?;
    let mut bytes = vec![0; count];
    fs::File::from(stdin)
        .read_exact(&mut bytes)
        .map_err(|e| format!("stdin: {e}"))?;
    Ok(bytes)
}

#[cfg(not(unix))]
pub fn read_stdin_start(_: usize) -> Result<Vec<u8>, String> {
    Err("a node is a Linux machine".to_string())
}

/// Creates a job, lets `fill` put the files into its work folder and starts its
/// supervisor, detached. `secrets` are the job's, packed ([`secrets::pack`]).
pub fn start(
    store: &Store,
    spec: &Spec,
    secrets: &[u8],
    asked: Asked<'_>,
    fill: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Job, String> {
    let job = prepare(store, spec, asked, fill)?;
    launch(store, &job, secrets)?;
    Ok(job)
}

/// [`start`] for a job whose sender is known: `origin` is judged, and the audit of a native step names it as its requester (`local`, `ssh`).
pub fn start_from(
    store: &Store,
    spec: &Spec,
    secrets: &[u8],
    origin: Origin<'_>,
    fill: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Job, String> {
    start_in(store, spec, secrets, origin, None, fill)
}

/// [`start_from`] for a job that this node starts from its own `checkout`: the node reads the repository of the job from the
/// `origin` remote of that checkout, before the job starts. A job without a checkout has no repository on record.
pub fn start_in(
    store: &Store,
    spec: &Spec,
    secrets: &[u8],
    origin: Origin<'_>,
    checkout: Option<&Path>,
    fill: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Job, String> {
    let job = prepare(store, spec, Asked::By(origin), fill)?;
    note_origin(&job, match origin {
        Origin::Here => "local",
        Origin::Ssh => "ssh",
        Origin::Member(_) => "member",
    })?;
    if let Some(checkout) = checkout {
        note_repo(&job, checkout)?;
    }
    launch(store, &job, secrets)?;
    Ok(job)
}

/// Notes the repository of a job, as the `origin` remote of the checkout of this node names it. What the job says about itself
/// (its variables) is not read for this.
pub fn note_repo(job: &Job, checkout: &Path) -> Result<(), String> {
    match crate::native_policy::repo_of_remote(checkout) {
        Some(repo) => crate::private::write(&job.dir.join(crate::native_policy::REPO_FILE), &repo).map_err(|e| failed(job, format!("noting the repository of the job: {e}"))),
        None => Ok(()),
    }
}

/// Notes who asked for a job, before its supervisor starts.
pub fn note_origin(job: &Job, origin: &str) -> Result<(), String> {
    crate::private::write(&job.dir.join("origin"), origin).map_err(|e| failed(job, format!("noting the origin of the job: {e}")))
}

/// A job with its files, not yet running. `asked` says who wants it: the settings of this machine are asked before a file is copied.
pub fn prepare(
    store: &Store,
    spec: &Spec,
    asked: Asked<'_>,
    fill: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Job, String> {
    rights::admit(asked, &spec.command)?;
    crate::disk_guard::admit(store)?;
    crate::retention::admit(store)?;
    let job = store.create(spec).map_err(|e| format!("new job: {e}"))?;
    match fill(&job.work()) {
        Ok(()) => Ok(job),
        Err(why) => Err(failed(&job, why)),
    }
}

/// Starts the supervisor of a prepared job. The secrets go to it over its stdin: they are
/// on no command line, in no environment and in no file.
pub fn launch(store: &Store, job: &Job, secrets: &[u8]) -> Result<(), String> {
    spawn_process(store, job, "__supervise", secrets, &job.log_path()).map_err(|why| failed(job, why))
}

/// Starts the process of the hidden verb `verb` for `job`, detached, in a group of its own. What it writes to its error output
/// is appended to the file `errors`.
pub fn spawn_process(store: &Store, job: &Job, verb: &str, secrets: &[u8], errors: &Path) -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    spawn_program(&me, store, job, verb, secrets, errors).map(|_| ())
}

/// Waits for `child` on a thread of its own: in a program that runs long (the listener) every ended child leaves the table of processes.
fn reap(mut child: std::process::Child) {
    let _ = thread::Builder::new().name("reap".to_string()).spawn(move || {
        let _ = child.wait();
    });
}

/// `spawn_process` with the program named; the answer is the process id.
fn spawn_program(program: &Path, store: &Store, job: &Job, verb: &str, secrets: &[u8], errors: &Path) -> Result<u32, String> {
    let log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(errors)
        .map_err(|e| e.to_string())?;
    let mut command = Command::new(program);
    command
        .arg(verb)
        .arg(job.code.to_string())
        .env("AZCI_HOME", &store.root)
        .envs(crate::nodehome::pairs())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(log);
    // its own process group: Ctrl-C in this terminal does not reach the job
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    job.beat();
    let mut supervisor = command.spawn().map_err(|e| format!("starting the job: {e}"))?;
    let pid = supervisor.id();
    // the number of the process that watches or follows the job, for a person who looks for it
    let _ = crate::private::write(&job.dir.join("watch.pid"), pid.to_string());
    let stdin = supervisor.stdin.take();
    reap(supervisor);
    // the supervisor reads to the end before it starts the job
    if let Some(mut stdin) = stdin {
        stdin
            .write_all(secrets)
            .map_err(|e| format!("starting the job: {e}"))?;
    }
    Ok(pid)
}

/// Records that a job could not be started.
pub fn failed(job: &Job, why: String) -> String {
    let mut state = State::new(Status::Failed);
    state.exit = Some(127);
    state.printed = Printed::NotStarted(why.clone());
    let _ = job.write_state(&state);
    let _ = fs::write(job.log_path(), format!("AzCI: {why}\n"));
    why
}

/// The job's secrets, from the process that started this supervisor.
fn secrets_from_stdin() -> Result<secrets::Values, String> {
    let mut packed = Zeroizing::new(Vec::new());
    std::io::stdin()
        .take(secrets::LARGEST_PACK as u64)
        .read_to_end(&mut packed)
        .map_err(|e| format!("reading the job's secrets: {e}"))?;
    secrets::unpack(&packed)
}

/// How long the supervisor waits between two beats.
pub const BEAT_EVERY_MS: u64 = 1_000;

/// Beats for a job on a thread of its own while the supervisor does a long task (compiling the modules of the tools, copying
/// files, waiting for Wasmer). The thread ends when the value is dropped.
pub struct Heartbeat {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Heartbeat {
    pub fn start(job: &Job, every: Duration) -> Heartbeat {
        let stop = Arc::new(AtomicBool::new(false));
        let (job, flag) = (job.clone(), stop.clone());
        let slice = Duration::from_millis(50).min(every);
        let thread = thread::spawn(move || loop {
            let mut waited = Duration::ZERO;
            while waited < every {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                thread::sleep(slice);
                waited += slice;
            }
            if flag.load(Ordering::Relaxed) {
                return;
            }
            job.beat();
        });
        Heartbeat { stop, thread: Some(thread) }
    }
}

impl Drop for Heartbeat {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The supervisor: runs Wasmer, records how it ended, kills it when asked to.
pub fn supervise(store: &Store, job: &Job) -> Result<(), String> {
    let values = secrets_from_stdin();
    let hidden = values.as_ref().ok().map(secrets::hidden).unwrap_or_default();
    let other = values.as_ref().ok().map(secrets::searched).unwrap_or_default();
    // from here on only those that the job gets
    let values = values.map(secrets::for_the_guest);
    // a step of a workflow can ask for more values to be blanked, in what it prints
    let of_a_workflow = job.spec().variables.iter().any(|(name, _)| name == crate::step_plan::IN_A_STEP);
    let blanks = secrets::Blanks::searching(hidden.clone(), of_a_workflow.then(|| job.dir.join(secrets::BLANKED_FILE)), other, job.dir.join(secrets::FOUND_FILE));
    // a program of this machine needs no engine, and none is fetched for it
    let native = crate::native_linux::is_step(&job.spec().command) || crate::own_lane::is_command(job);
    let engine = if native { Err("a native job has no engine".to_string()) } else { find_wasmer(store) }.and_then(|wasmer| crate::engine::select_for(job.spec().engine, &job.spec().tools, wasmer));
    // the numbers of the job: a ring in its folder, unless the owner of the machine turned them off
    let config = metrics::Config::load(&store.root, Some(&job.work()), std::env::var("AZCI_METRICS").ok().as_deref());
    let program = metrics::program_name(&job.spec().command, &hidden);
    let channel = (!config.off).then(|| Channel::new(Ring::open(&job.dir.join("metrics"), config.ring_bytes, hidden.clone())));
    if let (Some(channel), Some(queued)) = (&channel, job.queued_ms()) {
        channel.event_at(Event::new(Kind::Queued, queued));
    }
    let mut state = State::new(Status::Running);
    state.started_ms = now_ms();
    job.beat();
    job.write_state(&state).map_err(|e| e.to_string())?;
    // the beats go on while the modules are compiled and while Wasmer runs
    let _heartbeat = Heartbeat::start(job, Duration::from_millis(BEAT_EVERY_MS));
    // the copies of the log for the storage location, when `ci.toml` names one
    let stream = crate::log_keep::Streamer::start(store, job);

    // the files as they are now, to tell afterwards what the job wrote
    let before = job
        .spec()
        .outputs
        .then(|| crate::speculate::scan(&job.work()));
    // the way to the door of the job, for the engine; a job that came from another machine has none, whatever its command says
    let via = crate::door_guest::take(&job.work());
    // a native step of this node (`@linux PROGRAM ...`): the program of the node's list runs in place of Wasmer
    if crate::native_linux::is_step(&job.spec().command) {
        let ended = supervise_native(store, job, &hidden, channel.as_ref());
        (state.status, state.exit, state.signal, state.full, state.printed) = (ended.status, ended.exit, ended.signal, ended.full, ended.printed);
        return end_job(job, before, state, stream);
    }
    // a command of the own lane (`azci run --native`): bash of this machine runs it in the folder of the caller
    if crate::own_lane::is_command(job) {
        let ended = crate::own_lane::supervise(store, job);
        state.size = job.state().size;
        (state.status, state.exit, state.signal, state.full, state.printed) = (ended.status, ended.exit, ended.signal, ended.full, ended.printed);
        return end_job(job, before, state, stream);
    }
    // threads that copy the output into the log with the secrets blanked
    let mut relays = Vec::new();
    // the compiled modules of the store that the engine was given, and those that were not there: looked at again when the job has ended
    let mut modules = compiled::Modules::default();
    // the tag of the engine run and the host panic its error output reports
    let mut watch: Option<host_panic::Watch> = None;
    // the file of the job is judged once more: what it says becomes the command line of the engine
    let read = job.read_spec().and_then(|spec| Ok(Spec { packages: spec.packages.into_iter().map(|package| package.checked(FromRegistry::here())).collect::<Result<_, _>>()?, ..spec }));
    let memory = read.as_ref().map_err(Clone::clone).and_then(memory_of);
    let limit_mb = memory.as_ref().ok().copied().flatten();
    // the folder of the step in the cgroups of this machine, which the engine enters before it starts
    let mut group: Option<cgroup::Group> = None;
    // the folder of the engine: the steps of one job share it, as they share `/tmp`
    let own = job.spec().shared.as_deref().and_then(Path::parent).map_or_else(|| job.dir.clone(), Path::to_path_buf).join("engine");
    // beside the folder of the job, which the guest sees, and not in it
    let variables = Variables(job.dir.join(VARIABLES));
    // the engine writes into the log from here on; what azci says of the step goes before it, or after its last byte
    let begins = std::cell::Cell::new(0);
    // the door for the packages that the engine fetches: open until the job has ended
    let mut registry = None;
    let child = engine.and_then(|engine| {
        memory?;
        let mut spec = read?;
        let values = values?;
        // the Wasmer of the tool store is the default and is not named; any other engine is named
        if engine.keeps_stored() {
            eprintln!("tools: this job runs on the Wasmer inside AzCI ({})", engine.program().display());
        } else if crate::engine::Choice::in_effect() == crate::engine::Choice::Embedded && crate::engine::needs_napi(&spec.tools) {
            eprintln!("tools: node needs N-API, so this job runs on the Wasmer of the tool store and not on the one inside AzCI");
        }
        if let (Some(channel), false) = (&channel, spec.tools.is_empty()) {
            channel.event(Kind::ToolStart, 0);
        }
        let base = base_folder(store, &spec.tools)?;
        match &base {
            // the job came from an azci with another base: its shell is not the one that was tested with this program
            None if !tool_use::registry_allowed() => {
                return Err("blocker base-pin-unavailable: the job does not carry the bash and coreutils that this azci runs jobs from. The machine that sent it runs another version of azci: update the older one".to_string());
            }
            None => eprintln!("tools: this job does not run from the bash and coreutils of the tool store: Wasmer asks the registry for them"),
            Some(_) => {
                if let Some(package) = spec.packages.iter().find(|package| package.is_of_the_registry()) {
                    eprintln!("tools: the job names {package} of the registry, so it is not offline");
                }
            }
        }
        for used in &spec.tools {
            // not a program: the guest gets it as a folder, below
            if guest_ca::is_bundle(used) {
                continue;
            }
            if used.name == "node" && !engine.has("napi")? {
                if engine.keeps_stored() {
                    return Err("node needs N-API, and the Wasmer inside AzCI has none: without AZCI_ENGINE=embedded this job runs on the Wasmer of the tool store".to_string());
                }
                return Err("node needs a Wasmer with N-API, and the one of this machine is built without it: run the job on x86-64 Linux, or name node-quickjs as its tool".to_string());
            }
            // the base is given to Wasmer in its folder, and not asked for a second time with --use
            if base.is_none() || !tool_use::in_registry(used) {
                let package = tool_use::package(store, &*engine, used)?;
                spec.packages.push(Package::File(package.display().to_string()));
            }
            // the module as the store has it compiled for this machine, where Wasmer looks before it compiles
            compiled::put(store, &*engine, spec.engine, used, &mut modules, &mut |line| eprintln!("tools: {line}"))?;
        }
        // the engine of the store has mounts that a guest only reads; one that AZCI_WASMER names is asked
        let lock = Lock::of(store)?;
        if let Some(warning) = lock.warning() {
            eprintln!("azci: {warning}");
        }
        engine_cache::fill(store, &*engine, spec.engine, lock, &spec.tools, &mut |line| eprintln!("tools: {line}"));
        let shared = engine_cache::shared(store, &*engine)?;
        engine_cache::open(&own, &shared)?;
        let read_only = engine.patch_set(store).is_some() || engine.has("volume-ro").unwrap_or(false);
        spec.trust = Some(guest_ca::trust(store, &spec.tools, &job.dir, via.as_ref().map(|via| via.authority.as_str()), read_only)?);
        if let (Some(channel), false) = (&channel, spec.tools.is_empty()) {
            channel.event(Kind::ToolEnd, 0);
        }
        if !values.is_empty() {
            spec.command = format!("{}\n{}", secrets::READ_FROM_STDIN, spec.command);
        }
        let log = fs::OpenOptions::new()
            .append(true)
            .open(job.log_path())
            .map_err(|e| e.to_string())?;
        let mut args = wasmer_line(Some(&job.work()), &spec, base.as_ref(), &variables.0)?;
        if let Some(via) = &via {
            crate::door_guest::lead(&mut args, via);
        }
        let errors = if spec.trace { fs::File::create(job.trace_path()) } else { log.try_clone() };
        let errors = errors.map_err(|e| e.to_string())?;
        let failed = |e: std::io::Error| format!("starting Wasmer: {e}");
        let work = job.work();
        let registry = &*registry.insert(Registry::of(&spec, base.as_ref(), via.as_ref())?);
        let reach = reach_of(store, &Asks { lock, spec: &spec, base: base.as_ref(), work: Some(&work), via: via.as_ref(), registry: registry.as_ref(), own: &own, shared: &shared, variables: &variables.0 })?;
        // the tag of this run, in the environment of the engine only: the variables of the guest stand on the line and in the file
        let tagged = host_panic::Watch::new()?;
        watch = Some(tagged.clone());
        // Without secrets and without a trace the output goes to the log as it is; the error output always goes through a relay,
        // which looks for the host panic of this run. The trace of a step can be gigabytes: its relay stops at a cap.
        let plain = hidden.is_empty() && !of_a_workflow && !spec.trace;
        let start = |group: Option<&cgroup::Group>| -> std::io::Result<Running> {
            let mut start = engine.command(&args, &reach).map_err(std::io::Error::other)?;
            let command = start.command();
            if let Some(via) = &via {
                let (name, word) = crate::door_guest::word(via);
                command.env(name, word);
            }
            command.envs(registry.iter().flat_map(|registry| registry.variables.clone()));
            if spec.trace {
                command.env("RUST_LOG", crate::speculate::TRACE_FILTER).env("NO_COLOR", "1");
            }
            tagged.give(command);
            crate::system::ends_with_us(command);
            if let Some(group) = group {
                group.enter(command)?;
            }
            begins.set(length_of(&job.log_path())?);
            let out = if plain { Stdio::from(log.try_clone()?) } else { Stdio::piped() };
            command.stdin(if values.is_empty() { Stdio::null() } else { Stdio::piped() }).stdout(out).stderr(Stdio::piped());
            start.spawn()
        };
        let Started { child: mut running, group: entered } = in_a_group(&job.code.text(), limit_mb, &mut |line| eprintln!("{line}"), &start).map_err(failed)?;
        group = entered;
        let child = &mut running.child;
        let cap = spec.trace.then_some((crate::speculate::most_trace_bytes(), crate::speculate::TRACE_CUT));
        if let Some(out) = child.stdout.take() {
            relays.push(secrets::relay(out, log, blanks.clone(), None, None));
        }
        if let Some(err) = child.stderr.take() {
            relays.push(secrets::relay(err, errors, blanks.clone(), cap, Some(tagged)));
        }
        // the values go to the job over its stdin, not on a command line
        if let Some(mut stdin) = child.stdin.take() {
            let exports = secrets::exports(&values);
            thread::spawn(move || stdin.write_all(exports.as_bytes()));
        }
        Ok(running)
    });
    let mut full = None;
    let started = child.as_ref().map(|_| ()).map_err(String::clone);
    // what azci has to say while the engine runs
    let mut late = Vec::new();
    (state.status, state.exit) = match child {
        Err(why) => {
            eprintln!("AzCI: {why}");
            (Status::Failed, Some(127))
        }
        Ok(mut running) => {
            let child = &mut running.child;
            let mut looked = Instant::now();
            let sampler = channel.as_ref().map(|channel| {
                channel.event_at(Event { t_ms: now_ms(), kind: Kind::Start, value: 0, program: program.clone() });
                Sampler::start(child.id(), &job.work(), Duration::from_millis(config.interval_ms), channel.clone())
            });
            let mut disk = crate::disk_guard::Watch::start(store);
            let outcome = loop {
                if let Some(why) = disk.full() {
                    late.push(why);
                    let _ = child.kill();
                    let _ = child.wait();
                    full = Some(Full::Disk);
                    break (Status::Failed, None);
                }
                if job.cancel_requested() {
                    let _ = child.kill();
                    let _ = child.wait();
                    break (Status::Cancelled, None);
                }
                if let Some(limit) = limit_mb.filter(|_| looked.elapsed() >= job_memory::LOOK_EVERY) {
                    looked = Instant::now();
                    if job_memory::used_mb(child.id()) > limit {
                        // drop: a process that is gone by now needs no kill, and the wait after it takes its end
                        let _ = child.kill();
                        // drop: it is ended because of its memory, which is what the job says
                        let _ = child.wait();
                        full = Some(Full::Memory(limit));
                        break (Status::Failed, None);
                    }
                }
                match child.try_wait() {
                    Ok(Some(end)) if end.success() => break (Status::Passed, Some(0)),
                    Ok(Some(end)) => {
                        state.signal = crate::system::signal_of(&end);
                        break (Status::Failed, end.code());
                    }
                    Ok(None) => {}
                    Err(why) => {
                        late.push(format!("waiting for Wasmer: {why}"));
                        break (Status::Failed, None);
                    }
                }
                thread::sleep(Duration::from_millis(50));
            };
            if let Some(sampler) = sampler {
                sampler.finish();
            }
            outcome
        }
    };
    // the engine has ended
    drop(variables);
    // the group ends first: a process that is left in it would hold the pipes open, and the relays read until they close
    let group = group.map(cgroup::Group::end);
    // the whole error output is read before the job is judged: the line of a host panic may come last
    let missing: Vec<String> = relays.into_iter().filter_map(|relay| Copied::of(relay).trouble()).collect();
    state.printed = match started {
        Err(why) => Printed::NotStarted(why),
        // a log whose length is not known is searched to its end
        Ok(()) => Printed::Between(begins.get(), length_of(&job.log_path()).unwrap_or(u64::MAX)),
    };
    late.iter().for_each(|why| eprintln!("AzCI: {why}"));
    for note in group.iter().flat_map(|end| &end.notes) {
        eprintln!("{note}");
    }
    let full = full.or(group.and_then(|end| end.full)).filter(|_| state.status != Status::Cancelled);
    if let Some(full) = full {
        if full != Full::Disk {
            eprintln!("{}", job_memory::line(full));
        }
        // the engine can have ended with any code, also with 0 when the kernel ended another process of the step
        (state.status, state.exit, state.signal, state.full) = (Status::Failed, None, None, Some(full));
    }
    let panic = watch.as_ref().and_then(host_panic::Watch::found);
    if let Some(reason) = &panic {
        eprintln!("AzCI: {}", String::from_utf8_lossy(&secrets::mask(reason.as_bytes(), &hidden)));
    }
    (state.status, state.exit) = host_panic::judge((state.status, state.exit), panic.as_deref());
    if !missing.is_empty() && state.status != Status::Cancelled {
        missing.iter().for_each(|why| eprintln!("AzCI: {why}"));
        (state.status, state.exit, state.signal) = (Status::Failed, None, None);
    }
    if let Some(channel) = &channel {
        channel.event(Kind::End, 0);
        channel.event(Kind::Exit, state.exit.map_or(-1, i64::from));
    }
    for line in modules.after(&own) {
        eprintln!("tools: {line}");
    }
    if let Err(why) = engine_cache::note(store, &own, &job.spec().tools) {
        eprintln!("tools: {why}");
    }
    end_job(job, before, state, stream)
}

/// A native step: the program of the node's list runs in place of Wasmer. The ring gets `Start` with the name of the program, `End` and
/// `Exit` as a step in Wasmer does, so the report shows the wall time and the exit of the step.
fn supervise_native(store: &Store, job: &Job, hidden: &[String], channel: Option<&Channel>) -> crate::native_linux::Done {
    let program = crate::native_linux::Step::parse(&job.spec().command).map(|step| step.program).unwrap_or_default();
    if let Some(channel) = channel {
        channel.event_at(Event { t_ms: now_ms(), kind: Kind::Start, value: 0, program: metrics::program_name(&program, hidden) });
    }
    let ended = crate::native_linux::supervise(store, job, hidden);
    if let Some(channel) = channel {
        channel.event(Kind::End, 0);
        channel.event(Kind::Exit, ended.exit.map_or(-1, i64::from));
    }
    ended
}

/// What ends every job: the list of the files it wrote, the last mark of its log, its final state, and the last copy of its log for
/// the storage location.
fn end_job(job: &Job, before: Option<crate::speculate::Tree>, mut state: State, stream: crate::log_keep::Streamer) -> Result<(), String> {
    // before the state says the job has ended
    if let Some(before) = before {
        let wrote = crate::speculate::changes(&before, &crate::speculate::scan(&job.work()));
        let list: String = wrote
            .iter()
            .filter(|(_, change)| **change != crate::speculate::Change::Removed)
            .map(|(path, _)| format!("{path}\0"))
            .collect();
        if let Err(why) = fs::write(job.dir.join("outputs"), list) {
            eprintln!("AzCI: noting what the job wrote: {why}");
        }
    }
    job.mark_log();
    // a server that ends with the job it was for has done its work
    if state.status == Status::Cancelled && job.is_for_another() {
        state.status = Status::Passed;
        let _ = fs::remove_dir_all(job.work());
    }
    let failed = state.status != Status::Passed;
    // a log that is shortened is shortened before the state says the job has ended; the copy goes after it
    let printed = std::mem::replace(&mut state.printed, Printed::NotKnown);
    stream.finish(job, failed, printed, |printed| {
        state.printed = printed;
        state.ended_ms = now_ms();
        job.write_state(&state).map_err(|e| e.to_string())
    })
}

/// Waits until the job has ended.
pub fn wait(job: &Job) -> State {
    loop {
        let state = job.state();
        if state.status.is_final() {
            return state;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// Asks the job to stop and waits a few seconds for it.
pub fn cancel(job: &Job) -> Result<State, String> {
    let before = job.state();
    if before.status.is_final() && before.status != Status::Lost {
        return Ok(before);
    }
    job.request_cancel().map_err(|e| e.to_string())?;
    // nobody is left to act on the request
    if before.status == Status::Lost {
        let state = State { status: Status::Cancelled, ..before };
        job.write_state(&state).map_err(|e| e.to_string())?;
        return Ok(state);
    }
    for _ in 0..50 {
        if job.state().status.is_final() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(job.state())
}

#[cfg(test)]
#[path = "runner_test.rs"]
mod tests;
