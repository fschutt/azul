//! The box of a native job: an empty Ubuntu of its own, closed harder than Docker closes one, made by azci alone.
//!
//! A program of this machine never runs a step on the machine itself. The step runs behind walls that azci builds without a right on the machine
//! (`own_jail.rs` has their order and the reason of each): root inside is this user outside and the only user there is, it has none of the rights of
//! root, no program gets new ones, the filter of system calls is a list of what is open (`libs/syscalls`), and memory, processes, time, disk and log
//! have limits in a cgroup of the user's systemd. In it are the checkout (always at the same path, the one GitHub has, so that a fresh copy of a
//! commit takes its compiles from the cache), the compile cache, a cargo folder of the repository and the toolchains of rustup, which it may write
//! over and never into; `own_sources.rs` has all kinds of folders that a box shows, and what none shows. It has no network: one address inside leads through a socket to the door of azci (`door.rs`). `sudo` inside runs
//! what follows it, so `sudo apt-get install` installs into the box and changes nothing outside.
//!
//! The image is the base system that Ubuntu signs (pinned here by its digest) with the programs that GitHub's image has too, made anew each
//! week in such a box. The packages that the steps of a job install are a layer on top of it, for a day: the step then finds them there.
//! In a box there is one user: who a file belongs to cannot be changed there. A program that asks for it hears yes and nothing happens, as in a build
//! without root.
//!
//! A machine that cannot make such a box runs no native job: [`possible`] says why.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use azlin_run_program::{End, Env, Program as Starts, Ran, Run, Time, SYSTEM};

use crate::{
    apt_index, fsio,
    own_box_program::{self, Maker},
    own_end::{Answer, BoxEnd, Has, Left, Limit, Lost, NoAnswer, NoBox, NotStarted},
    own_jail::{self, Plan, Request, Under, Without},
    own_limits::{self, Limits},
    own_leave::Leave,
    own_sources::{self, ForMember, How, Mount, OfMachine, OfSystem, OwnFolder, Private, Rustup, Shared, Source, Sources, SourcesOfMember, Whose},
    private,
    system::{self, Ended},
};

/// The folder of the images and of the files of the boxes, below the store.
pub const FOLDER: &str = "box";
/// What the jobs of a repository may leave in the cargo folder that they share, in MB, before it is made anew.
const MOST_CARGO_MB: u64 = 6 * 1024;
/// How long another job may take to make an image that this one needs, and how long the making itself.
const IMAGE_WAIT: Duration = Duration::from_secs(2400);
const IMAGE_SECONDS: u64 = 2400;
/// How long the box may take to say whether it has a program.
const HAS_WAIT: Duration = Duration::from_secs(10);
/// How long a box may take to stand.
const START_WAIT: Duration = Duration::from_secs(120);
/// How long the trial of a box may take. It makes the namespaces and ends.
const TRY_WAIT: Duration = Duration::from_secs(60);
const MOST_BASE_BYTES: u64 = 256 << 20;
/// Connections of one box to the door at a time.
const MOST_WAYS: usize = 512;
/// The hidden words of azci inside a box: the process that holds it open, and the way to the door.
pub const HOLD: &str = "__box-hold";

const HOME: &str = "/root";
/// The temporary files of a job, as GitHub names their folder: beside the checkout, so no tool takes them for a part of it.
pub const TEMPORARY: &str = "/home/runner/work/_temp";
/// Files that azci and the steps hand each other: the log of the compile cache, the trust file and the socket of the door.
pub const SEEN: &str = "/var/lib/azci";
const CACHE: &str = "/var/cache/azci-rustc";
const PROGRAMS: &str = "/usr/local/lib/azci";
/// The folder of the image in which each box of a job stands.
const IN_THE_IMAGE: Shape = Shape { programs: PROGRAMS, handlers: own_jail::Handlers::Empty, kvm: own_jail::Kvm::Closed };
const NODE: &str = "/opt/azci-node";
const SOCKET: &str = "door.sock";

/// A release of Ubuntu that a label of GitHub means, for one kind of processor.
struct Release {
    machine: &'static str,
    codename: &'static str,
    folder: &'static str,
    file: &'static str,
    sha256: &'static str,
}

/// The base systems, with the digests of the list SHA256SUMS that the "Ubuntu CD Image Automatic Signing Key (2012)" has signed (checked on
/// 22 December 2026, those of ARM on 28 December 2026).
static RELEASES: [Release; 4] = [
    Release { machine: "x86_64", codename: "noble", folder: "24.04", file: "ubuntu-base-24.04.5-base-amd64.tar.gz", sha256: "e77b6f10c2590cef872b33ee9f635a0e3fd1f57fb074c0e52b5c7f56147a0c86" },
    Release { machine: "x86_64", codename: "jammy", folder: "22.04", file: "ubuntu-base-22.04.5-base-amd64.tar.gz", sha256: "242cd8898b33ea806ef5f13b1076ed7c76f9f989d18384452f7166692438ff1a" },
    Release { machine: "aarch64", codename: "noble", folder: "24.04", file: "ubuntu-base-24.04.5-base-arm64.tar.gz", sha256: "a91d5a93010193712d346d761372b7c9db6dfcf093893161c64ca107f05914f2" },
    Release { machine: "aarch64", codename: "jammy", folder: "22.04", file: "ubuntu-base-22.04.5-base-arm64.tar.gz", sha256: "075d4abd2817a5023ab0a82f5cb314c5ec0aa64a9c0b40fd3154ca3bfdae979f" },
];

/// Programs of GitHub's image (`apt` in its toolset files), without those that need a service or bring a graphics driver: a job that names one of
/// those in its steps gets it.
static COMMON: &str = "acl autoconf automake binutils bind9-dnsutils bison brotli bzip2 ca-certificates cmake curl dbus dpkg-dev fakeroot file flex \
    fonts-noto-color-emoji g++ gcc git gnupg2 iproute2 iputils-ping jq libicu-dev libnss3-tools libsqlite3-dev libssl-dev libtool libyaml-dev locales lz4 m4 \
    make net-tools netcat-openbsd openssh-client p7zip-full parallel patchelf pigz pkg-config python-is-python3 python3 python3-dev python3-pip python3-venv \
    rpm rsync shellcheck sqlite3 time tree tzdata unzip wget xz-utils zip zstd";

/// What the image is made with. Nothing starts a service in a box, apt keeps no user of its own (the box has no right to be another user's
/// folder), and `sudo` runs the command behind its options.
static PREPARE: &str = r#"set -e
export DEBIAN_FRONTEND=noninteractive
echo force-unsafe-io > /etc/dpkg/dpkg.cfg.d/azci
# the door takes one question for each connection
printf 'APT::Sandbox::User "root";\nAcquire::http::Pipeline-Depth "0";\n' > /etc/apt/apt.conf.d/99azci
printf '#!/bin/sh\nexit 101\n' > /usr/sbin/policy-rc.d
cat > /usr/local/bin/sudo <<'END'
#!/bin/bash
# the job is root of its box already
while [ $# -gt 0 ]; do
  case "$1" in
    -u|-g|-C|-D|-h|-p|-r|-t|-U|-T) shift 2;;
    --) shift; break;;
    -*) shift;;
    *=*) export "$1"; shift;;
    *) break;;
  esac
done
[ $# -eq 0 ] || exec "$@"
END
chmod 755 /usr/sbin/policy-rc.d /usr/local/bin/sudo
apt-get update -q
apt-get install -y -q $PACKAGES
chown -R 0:0 /var/lib/apt/lists /var/cache/apt/archives
"#;

/// What a job needs of its box, as far as the file says it before the steps run.
pub struct Needs {
    /// The label of `runs-on`.
    pub label: String,
    /// The packages that its steps install.
    pub packages: Vec<String>,
    /// The folder of the pinned Node, when an action of the job sets Node up.
    pub node: Option<PathBuf>,
    /// Whether its steps run programs of other processors by an emulator of the machine.
    pub emulation: crate::processor::Emulation,
    pub rust: Rust,
}

/// Whether a step calls cargo, rustc or rustup. A Mac asks for it: the box on Linux has them always.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rust {
    Asked,
    NotAsked,
}

impl Rust {
    /// Whether the text of a step names one of the three.
    pub fn in_script(script: &str) -> Rust {
        if ["cargo", "rustc", "rustup"].iter().any(|word| script.contains(word)) { Rust::Asked } else { Rust::NotAsked }
    }
}

/// What a job of the person leaves for the next jobs of its repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leaves {
    /// What it fetches and compiles stays: a job of the default branch.
    ForTheNext,
    /// It reads what is there, and what it writes goes with its box.
    Nothing,
}

/// Whose job it is.
#[derive(Clone, Copy)]
pub enum By<'a> {
    /// The person's at this machine.
    Person {
        /// The folder of the repository whose objects the job reads: the one of the checkout as azci found it when it let the job in, or the copy of its
        /// commit for a place of azci ([`crate::own_commit`]). The files of the job name none: a job could write another one there.
        repository: &'a Path,
        /// Whether the files are the checkout of the person itself. Then the repository is there to be read only: what a job wrote there, the next git of
        /// the person obeys.
        files: Whose,
        leaves: Leaves,
        /// The compile cache of the repository.
        cache: &'a Path,
    },
    /// A command that another member of the network sends.
    Member {
        /// The processors that it may emulate: those that the approved azci.json names.
        emulate: &'a BTreeSet<crate::workflow::Arch>,
        /// Whether everything that lets the command run here still holds. It is asked when its box stands, directly before it starts.
        still: &'a dyn Fn() -> Result<(), NotStarted>,
        /// The same without a look at the files, which the command changes: it is asked again and again while the command runs ([`Leave`]).
        goes_on: &'a dyn Fn() -> Result<(), crate::refusal::Refusal>,
        /// What the jobs of this member for this repository left, and all that this one may add to.
        leftovers: &'a crate::own_lane::Leftovers,
    },
}

impl By<'_> {
    /// How long a job of another member waits for memory.
    const MEMBER_WAIT: Duration = Duration::from_secs(3600);

    fn asks_for(self) -> own_limits::For {
        match self {
            By::Person { .. } => own_limits::For::Person,
            By::Member { .. } => own_limits::For::Member { wait: By::MEMBER_WAIT },
        }
    }
}

/// What makes the box of a command. A test has one of its own.
pub trait Boxes {
    /// Whether this machine can make one, else why not.
    fn possible(&self, store: &Path) -> Result<(), NoBox>;
    /// Makes it and waits until it stands ([`Sealed::start`]).
    fn start(&self, outside: &Outside, needs: &Needs, door: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<Box<dyn Stands>, NoBox>;
}

/// A box that stands, for one command.
pub trait Stands {
    fn seen(&self) -> &Path;
    fn told(&self, name: &str, most: u64) -> String;
    fn repositories(&self) -> &BTreeMap<PathBuf, crate::own_lane::Settings>;
    /// Runs the script as long as `leave` lets it; what it prints goes into the log of the job.
    fn command(&self, job: &crate::job::Job, script: &str, variables: &[(String, String)], limit: Duration, leave: &Leave) -> Result<BoxEnd, NotStarted>;
}

/// The boxes of this machine.
pub struct OfThisMachine;

impl Boxes for OfThisMachine {
    fn possible(&self, store: &Path) -> Result<(), NoBox> {
        possible(store)
    }

    fn start(&self, outside: &Outside, needs: &Needs, door: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<Box<dyn Stands>, NoBox> {
        Ok(Box::new(Sealed::start(outside, needs, door, say)?))
    }
}

impl Stands for Sealed {
    fn seen(&self) -> &Path {
        Sealed::seen(self)
    }

    fn told(&self, name: &str, most: u64) -> String {
        Sealed::told(self, name, most)
    }

    fn repositories(&self) -> &BTreeMap<PathBuf, crate::own_lane::Settings> {
        Sealed::repositories(self)
    }

    fn command(&self, job: &crate::job::Job, script: &str, variables: &[(String, String)], limit: Duration, leave: &Leave) -> Result<BoxEnd, NotStarted> {
        let open = || private::append(&job.log_path()).map_err(|e| fsio::io_error(&job.log_path(), &e));
        let mut step = self.step(script, variables);
        step.prints(open()?, open()?);
        step.like_the_user();
        Ok(crate::own_lane::run_noted(job, self, step, limit, leave))
    }
}

/// The folders of a job outside.
pub struct Outside<'a> {
    pub by: By<'a>,
    pub store: &'a Path,
    pub job: &'a Path,
    /// The files of the job: a place of the lane, or the checkout of a command.
    pub files: &'a Path,
    /// The folder below them where its steps begin.
    pub below: &'a Path,
    pub temporary: &'a Path,
    pub limits: Limits,
    /// Whether the job was cancelled, asked while it waits for room.
    pub stop: &'a dyn Fn() -> bool,
    /// `owner/name`
    pub repo: &'a str,
}

/// A box that stands. It goes when this is dropped, and also when azci is ended: its first process lives as long as the pipe to it.
pub struct Sealed {
    raised: Raised,
    seen: PathBuf,
    /// Paths outside, and what they are called inside.
    names: Vec<(String, String)>,
    /// Where the steps begin.
    begin: String,
    node: bool,
    limits: Limits,
    began: Instant,
    /// How long it took to make the box, after there was room for it.
    made: Duration,
    /// The repositories in the checkout of the person that git does not know, as they were before the job.
    repositories: BTreeMap<PathBuf, crate::own_lane::Settings>,
    watch: std::cell::RefCell<own_limits::Watch>,
    _room: own_limits::Room,
}

// ---------------------------------------------------------------------------------------------------------------
// a box that stands

/// The folder of this user for what goes with the machine.
fn run_folder() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").filter(|text| !text.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", crate::native_linux::current_uid())))
}

/// The cgroup of the box `name`, which the systemd of this user makes.
fn scope_of(name: &str) -> PathBuf {
    let uid = crate::native_linux::current_uid();
    PathBuf::from(format!("/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/{}/{name}.scope", own_limits::SLICE))
}

/// The box of [`own_jail`] from outside. It ends when this is dropped, and also when azci is ended: its first process lives as long as the pipe to it.
struct Raised {
    first: Child,
    name: String,
    /// The folder of the box: its plan, its programs, and what it writes over the image.
    own: PathBuf,
    socket: PathBuf,
    steps: std::cell::Cell<u32>,
    /// How Landlock stands round its steps.
    under: Under,
}

/// The words of a step: bash runs the script of the workflow, as on a machine of GitHub.
pub const fn in_bash(script: &str) -> [&str; 3] {
    ["/bin/bash", "-c", script]
}

/// The step that finds out whether a box has `program`. The name is a value of the environment, so bash reads no command in it.
pub fn looks_for(program: &str) -> (&'static str, [(String, String); 1]) {
    ("command -v \"$AZCI_LOOKS_FOR\" > /dev/null", [("AZCI_LOOKS_FOR".to_string(), program.to_string())])
}

/// A step that no box has heard of yet: the program that asks for it, and the file where that says how it ended.
pub struct Step {
    /// The program, or why there is none.
    command: Result<Command, String>,
    told: PathBuf,
}

impl Step {
    /// A step that is its command, in a box that needs nobody to ask.
    pub fn of(command: Result<Command, String>) -> Step {
        Step { command, told: PathBuf::new() }
    }

    pub fn asked(self) -> Result<Command, String> {
        self.command
    }

    /// Gives both outputs of the step their place.
    pub fn prints(&mut self, out: impl Into<Stdio>, errors: impl Into<Stdio>) {
        if let Ok(command) = &mut self.command {
            command.stdout(out).stderr(errors);
        }
    }

    /// The step makes its files as the programs of the user do ([`private::like_the_user`]).
    pub fn like_the_user(&mut self) {
        if let Ok(command) = &mut self.command {
            private::like_the_user(command);
        }
    }

    /// How it ended, when the program that asked for it came to its end by itself.
    fn answer(&self, asker: Ended) -> BoxEnd {
        let told = fsio::read_text_capped(&self.told, 64 << 10);
        // drop: it goes with the folder of the box, and no step has the name again
        let _ = fs::remove_file(&self.told);
        match (told, asker) {
            (Ok(text), _) => Answer::read(text.as_bytes()).into(),
            (Err(_), Ended::Signal(signal)) => BoxEnd::NoAnswer(NoAnswer::Asker(signal)),
            (Err(_), Ended::Code(_) | Ended::Limit | Ended::Unknown) => BoxEnd::NoAnswer(NoAnswer::NotKnown),
        }
    }
}

/// What sets one kind of box apart from another.
#[derive(Clone, Copy)]
struct Shape {
    /// Where azci itself is inside.
    programs: &'static str,
    handlers: own_jail::Handlers,
    kvm: own_jail::Kvm,
}

impl Raised {
    /// Makes the box `name` out of `layers` and waits until it stands. `own`: its folder, with the programs of azci in `programs`.
    fn up(name: &str, own: &Path, layers: Vec<PathBuf>, mut mounts: Vec<Mount>, limits: Limits, shape: Shape, door: Option<(&Path, &str)>) -> Result<Raised, NoBox> {
        let Shape { programs, handlers, kvm } = shape;
        let made = |path: PathBuf| private::make_folder(&path).map(|()| path.clone()).map_err(|e| fsio::io_error(&path, &e));
        let upper = made(own.join("box"))?;
        for part in ["up", "work", "root", "up/etc"] {
            made(upper.join(part))?;
        }
        // nobody else is in the folder yet
        for (file, text) in [("hosts", "127.0.0.1 localhost runner\n::1 localhost ip6-localhost ip6-loopback\n"), ("hostname", "runner\n"), ("resolv.conf", "")] {
            let path = upper.join("up/etc").join(file);
            fs::write(&path, text).map_err(|e| fsio::io_error(&path, &e))?;
        }
        open_to_read(&[upper.join("up"), upper.join("up/etc")])?;
        mounts.push(Mount::own(own, "programs", programs, How::Read)?);
        for (at, one) in mounts.iter_mut().enumerate() {
            match one.how() {
                How::Write | How::Read => {}
                How::Over => {
                    let layer = made(own.join(format!("over-{at}")))?;
                    for part in ["up", "work"] {
                        made(layer.join(part))?;
                    }
                    one.set_layer(layer);
                }
                How::Covered(number) => one.set_layer(own.join(own_sources::cover_folder(number))),
            }
        }
        let sockets = made(run_folder().join("azci-box"))?;
        let socket = sockets.join(format!("{name}.sock"));
        // with the loader and the libraries that came with it, as the script `rustc` of a box starts it
        let azci = format!("{programs}/azci");
        let mut first = match fs::symlink_metadata(own.join("programs/loader")) {
            Ok(_) => vec![format!("{programs}/loader"), "--library-path".to_string(), programs.to_string(), azci],
            // it is a whole program without libraries
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => vec![azci],
            Err(why) => return Err(fsio::io_error(&own.join("programs/loader"), &why).into()),
        };
        first.extend([HOLD.to_string(), limits.text(), Without::here()?.word().to_string()]);
        if let Some((socket, door)) = door {
            let port = door.rsplit(':').next().unwrap_or(door).to_string();
            pass_on(&socket.join(SOCKET), door)?;
            first.extend([format!("{SEEN}/{SOCKET}"), port]);
        }
        let plan = Plan { root: upper.join("root"), layers, upper, mounts, open: limits.open, shm_mb: (limits.memory / 64).max(64), cpus: limits.cpus, handlers, kvm, socket: socket.clone(), first };
        let file = own.join("plan.json");
        private::write(&file, serde_json::to_string(&plan).map_err(|e| e.to_string())?).map_err(|e| fsio::io_error(&file, &e))?;
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--scope", "--quiet", "--collect"]).arg(format!("--slice={}", own_limits::SLICE)).arg(format!("--unit={name}"));
        for limit in [format!("MemoryMax={}M", limits.memory), "MemorySwapMax=0".to_string(), format!("TasksMax={}", limits.processes), format!("CPUQuota={}%", limits.cpus * 100)] {
            command.arg(format!("--property={limit}"));
        }
        command.arg("--").arg(maker_here()?).arg(own_jail::WORD).arg(&file).env("XDG_RUNTIME_DIR", run_folder());
        let (first, under) = stand(command).inspect_err(|_| drop(gone(name)))?;
        Ok(Raised { first, name: name.to_string(), own: own.to_path_buf(), socket, steps: std::cell::Cell::new(0), under })
    }

    /// The command that asks the box for a step. What the step gets stands in a file for this user only, never in the list of the processes.
    fn step(&self, step: own_jail::Step) -> Step {
        let number = self.steps.get();
        self.steps.set(number + 1);
        let (file, told) = (self.own.join(format!("step-{number}.json")), self.own.join(format!("step-{number}.end")));
        // the folder of a layer has one name for ever: an answer that an ended azci left there is not the one of this step
        let asked = crate::own_lane::remove_tree(&told).and_then(|()| serde_json::to_string(&Request::Step(step)).map_err(|e| e.to_string())).and_then(|text| private::write(&file, text).map_err(|e| fsio::io_error(&file, &e)));
        let mut command = Command::new(std::env::current_exe().unwrap_or_else(|_| PathBuf::from("azci")));
        command.arg(own_jail::STEP).arg(&self.socket).arg(file).arg(&told).stdin(Stdio::null());
        // a step that cannot be asked for has no answer, whatever lies there. This says why
        let told = asked.map_or_else(|why| { eprintln!("AzCI: {why}"); PathBuf::new() }, |()| told);
        Step { command: Ok(command), told }
    }

    /// Runs a step in the box, which is awake, and says how it ended. `time`: how long it may take, and the limit that this is. `started` gets the process
    /// group of the program that asks for it, `cancelled` is asked while it runs. What azci had to end is gone with every program of the job. The box
    /// rests after it, or it is ended: azci reads the files of the job next.
    fn run(&self, mut step: Step, time: (Duration, Limit), watch: &std::cell::RefCell<own_limits::Watch>, started: &mut dyn FnMut(u32), cancelled: &dyn Fn() -> bool) -> BoxEnd {
        let killed = self.killed_for_memory();
        let ended = match &mut step.command {
            Ok(command) => system::run_watched(command, time.0, crate::own_lane::GRACE, started, &|| cancelled() || watch.borrow_mut().over().is_some()),
            Err(why) => Err(std::io::Error::other(why.clone())),
        };
        let end = match ended {
            Err(e) => BoxEnd::NotStarted(NotStarted::NotAsked(e.to_string())),
            Ok(Ended::Limit) if cancelled() => BoxEnd::Cancelled,
            Ok(Ended::Limit) => BoxEnd::Limit(watch.borrow_mut().over().unwrap_or(time.1)),
            Ok(ended) => step.answer(ended),
        };
        let end = match end {
            // a shell passes on the end of its program as a code of its own
            BoxEnd::Code(_) | BoxEnd::Signal(_) if killed.zip(self.killed_for_memory()).is_some_and(|(before, now)| now > before) => BoxEnd::Limit(Limit::Memory { megabytes: watch.borrow().limits.memory }),
            end => end,
        };
        match &end {
            // only the program that asked for it has ended: those of the step are still there
            BoxEnd::Limit(_) | BoxEnd::Cancelled | BoxEnd::TakenBack(_) | BoxEnd::NoAnswer(_) => self.end_all(),
            BoxEnd::Passed | BoxEnd::Code(_) | BoxEnd::Signal(_) | BoxEnd::NotStarted(_) => {}
        }
        match (end, self.rest()) {
            // a step whose box did not last to its end has not passed, whatever its code says
            (BoxEnd::Passed, Err(lost)) => BoxEnd::NoAnswer(NoAnswer::Box(lost)),
            (end, _) => end,
        }
    }

    /// Ends every program of the job, and leaves the box.
    fn end_all(&self) {
        match own_jail::end_all(&self.socket) {
            Ok(Left::Nothing) => {}
            Ok(Left::Programs) => eprintln!("AzCI: the programs of the step go on until the box ends"),
            Err(why) => eprintln!("AzCI: the programs of the step go on until the box ends: {why}"),
        }
    }

    /// Stops everything in the box. One that does not come to rest is ended: between two steps azci reads and writes files in the folders of the job, and a
    /// program that still ran could put a link there between the look at a file and its opening.
    fn rest(&self) -> Result<(), Lost> {
        self.freeze(true).inspect_err(|_| {
            if gone(&self.name) == Left::Programs {
                eprintln!("AzCI: the box {} does not end", self.name);
            }
        })
    }

    /// How many programs of the box the kernel has ended because it had all of its memory, where the kernel says it. Without that number such a step ends with
    /// the signal or the code that its shell gave it.
    fn killed_for_memory(&self) -> Option<u64> {
        let events = fs::read_to_string(scope_of(&self.name).join("memory.events")).ok()?;
        events.lines().find_map(|line| line.strip_prefix("oom_kill "))?.trim().parse().ok()
    }

    /// Stops everything in the box, or lets it go on.
    fn freeze(&self, rests: bool) -> Result<(), Lost> {
        let scope = scope_of(&self.name);
        let said = |e: std::io::Error| if is_gone(&e) { Lost::Gone } else { Lost::NoAnswer(e.to_string()) };
        fs::write(scope.join("cgroup.freeze"), if rests { "1" } else { "0" }).map_err(said)?;
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            let events = fs::read_to_string(scope.join("cgroup.events")).map_err(said)?;
            if !events.contains("populated 1") {
                return Err(Lost::Gone);
            }
            if events.contains(if rests { "frozen 1" } else { "frozen 0" }) {
                return Ok(());
            }
            if Instant::now() > until {
                return Err(Lost::GoesOn);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The folders where it writes, but for its mounts.
    fn writes(&self) -> Vec<PathBuf> {
        let over = fs::read_dir(&self.own).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_string_lossy().starts_with("over-")).map(|entry| entry.path().join("up"));
        std::iter::once(self.own.join("box/up")).chain(over).collect()
    }

    /// Ends it. It rests until it is gone: no program of the job runs once more.
    fn end(&mut self) -> Left {
        let left = gone(&self.name);
        let _ = self.first.kill();
        let _ = self.first.wait();
        // drop: the folder of the sockets is this user's own, and a box of this name takes the file away before it listens
        let _ = fs::remove_file(&self.socket);
        left
    }
}

/// Folders that every program of the box may look into.
fn open_to_read(folders: &[PathBuf]) -> Result<(), String> {
    #[cfg(unix)]
    for folder in folders {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).map_err(|e| fsio::io_error(folder, &e))?;
    }
    let _ = folders;
    Ok(())
}

/// `azci __box-try`: see [`try_here`].
pub const TRY: &str = "__box-try";

/// Whether this machine can make the box of a native job, else why not. Without one it runs no native job.
pub fn possible(store: &Path) -> Result<(), NoBox> {
    if !cfg!(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))) {
        return Err(NoBox::System);
    }
    if cfg!(test) {
        return Err(NoBox::Test);
    }
    let folder = store.join(FOLDER);
    private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
    if !Path::new("/sys/fs/cgroup/cgroup.controllers").is_file() {
        return Err(NoBox::Cgroups);
    }
    own_limits::slice().map_err(NoBox::Limits)?;
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let ran = tried_by(&maker_here()?, TRY_WAIT)?;
    if ran.went_well() {
        return Ok(());
    }
    let why = why_not(&ran);
    Err(match own_box_program::maker(&own, Path::new(own_box_program::PROGRAM))? {
        Maker::Itself | Maker::TheCopy => NoBox::Closed { why, program: own },
        Maker::ItselfBesideAnother => NoBox::OtherCopy { why, program: own },
        Maker::ItselfBesideAClosed => NoBox::NotNamed { why },
    })
}

/// The program that makes the boxes here: this one, or the copy of it that root made for that.
fn maker_here() -> Result<PathBuf, String> {
    let (own, copy) = (std::env::current_exe().map_err(|e| e.to_string())?, Path::new(own_box_program::PROGRAM));
    Ok(match own_box_program::maker(&own, copy)? {
        Maker::TheCopy => copy.to_path_buf(),
        Maker::Itself | Maker::ItselfBesideAnother | Maker::ItselfBesideAClosed => own,
    })
}

/// `azci __box-try`: whether this machine lets azci make a box, by itself or by the copy that root made.
pub fn try_here() -> Result<u8, String> {
    let maker = maker_here()?;
    if maker == std::env::current_exe().map_err(|e| e.to_string())? {
        return own_jail::try_it();
    }
    let ran = tried_by(&maker, TRY_WAIT)?;
    if ran.went_well() { Ok(0) } else { Err(why_not(&ran)) }
}

/// Lets the azci at `program` try whether it can make a box. One that hangs is ended after `time`.
fn tried_by(program: &Path, time: Duration) -> Result<Ran, String> {
    Run::new(Starts::file(program), [TRY], Env::ours(&[SYSTEM]), Time::AtMost(time)).run().map_err(|why| why.to_string())
}

/// Why a trial made no box: its own words, or how it ended when it did not come to them.
fn why_not(ran: &Ran) -> String {
    match ran.end {
        End::Code(_) => last_lines(&ran.err.text()),
        End::Signal(_) | End::OverTime(_) | End::Quiet(_) | End::TooMuch | End::Stopped | End::NotKnown(_) => format!("the trial of a box {}", ran.end),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the images

/// The base system of a label for the processor `machine`: a box runs the programs of the machine it is on.
fn release_of(label: &str, machine: &str) -> Result<&'static Release, String> {
    let codename = apt_index::image_of(label).map_or("noble", |image| image.codename);
    RELEASES.iter().find(|release| release.codename == codename && release.machine == machine).ok_or_else(|| format!("azci has no base system of Ubuntu {codename} for {machine}"))
}

fn key(parts: &[&str]) -> String {
    let bytes: Vec<&[u8]> = parts.iter().flat_map(|part| [part.as_bytes(), b"\0".as_slice()]).collect();
    let id = crate::cache::id_of(azul_crypto::hash::HashRole::Id, &bytes);
    id[id.len() - 16..].to_string()
}

/// `24.04`: the release of Ubuntu that a label means.
fn folder_of(label: &str) -> &'static str {
    release_of(label, std::env::consts::ARCH).map_or("", |release| release.folder)
}

/// The folder of the layers of the images, below that of the boxes.
const LAYERS: &str = "layers";
/// The end of the note with the bytes of a layer that holds packages of jobs.
const PACKAGES_END: &str = "packages";
/// How long a layer stays that no job used, in seconds.
const LAYER_S: u64 = 8 * 86_400;
/// What a box may take that installs packages.
const IMAGE_LIMITS: Limits = Limits { cpus: 2, memory: 2048, disk: 10 * 1024, files: 1_000_000, processes: 512, open: 4096, log: 50, minutes: IMAGE_SECONDS / 60 };
/// Where Ubuntu has its packages: the only hosts that such a box reaches. The packages of ARM are on a host of their own.
/// apt checks what comes by the keys of the base system.
static ARCHIVES: [&str; 3] = ["archive.ubuntu.com", "security.ubuntu.com", "ports.ubuntu.com"];

/// The layer `key`, made by `make` in a folder of its own when it is not there. Two jobs that need it make it once.
fn layer(folder: &Path, key: &str, make: impl FnOnce(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
    let all = folder.join(LAYERS);
    private::make_folder(&all).map_err(|e| fsio::io_error(&all, &e))?;
    let (there, used) = (all.join(key), all.join(format!("{key}.used")));
    let _held = fsio::lock_file_for(&all.join(format!("{key}.lock")), IMAGE_WAIT)?.ok_or_else(|| format!("the layer {key} is being made by another job for too long"))?;
    if !there.is_dir() {
        let part = all.join(format!("{key}.part"));
        crate::own_lane::remove_tree(&part)?;
        private::make_folder(&part).map_err(|e| fsio::io_error(&part, &e))?;
        make(&part).inspect_err(|_| drop(crate::own_lane::remove_tree(&part)))?;
        open_to_read(std::slice::from_ref(&part))?;
        fs::rename(&part, &there).map_err(|e| fsio::io_error(&there, &e))?;
    }
    private::write(&used, "").map_err(|e| fsio::io_error(&used, &e))?;
    Ok(there)
}

/// A layer that a script makes over `below` in a box of its own, whose door leads to the packages of Ubuntu. The script is a constant and reads the
/// names of the packages in `$PACKAGES`: they are words of a job, and the script runs as the root of the box.
fn scripted(folder: &Path, key: &str, below: &[PathBuf], script: &'static str, packages: &str) -> Result<PathBuf, String> {
    layer(folder, key, |part| {
        let name = format!("azci-image-{key}");
        let own = folder.join("run").join(&name);
        let _held = fsio::lock_file(&own.with_extension("lock"))?.ok_or("the layer is being made")?;
        let made = (|| {
            private::make_folder(&own).map_err(|e| fsio::io_error(&own, &e))?;
            own_programs(&own.join("programs"), None).map_err(|why| why.to_string())?;
            let seen = own.join("seen");
            private::make_folder(&seen).map_err(|e| fsio::io_error(&seen, &e))?;
            let (door, variables) = crate::door_guest::for_hosts("the image of the boxes", &ARCHIVES, IMAGE_SECONDS)?;
            let own = canonical(&own)?;
            let mounts = vec![Mount::own(&own, "seen", SEEN, How::Write).map_err(|why| why.to_string())?];
            let mut raised = Raised::up(&name, &own, below.to_vec(), mounts, IMAGE_LIMITS, IN_THE_IMAGE, Some((&seen, &door.address().to_string()))).map_err(|why| why.to_string())?;
            let log = own.join("made.txt");
            let ended = (|| {
                let out = private::create(&log).map_err(|e| fsio::io_error(&log, &e))?;
                let errors = out.try_clone().map_err(|e| fsio::io_error(&log, &e))?;
                let request = own_jail::Step { words: in_bash(script).map(str::to_string).to_vec(), name: None, variables: variables.into_iter().chain([("PACKAGES".to_string(), packages.to_string()), ("HOME".to_string(), HOME.to_string()), ("PATH".to_string(), "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".to_string())]).collect(), folder: "/".to_string(), most: most_printed(IMAGE_LIMITS) };
                let mut step = raised.step(request);
                step.prints(out, errors);
                // the packages are the words of a job: what they put into the box counts as what a job writes
                let writes = own_limits::Writes { boxes: folder.to_path_buf(), own: raised.writes(), ..own_limits::Writes::default() };
                let watch = std::cell::RefCell::new(own_limits::Watch::new(IMAGE_LIMITS, writes, log.clone()));
                let end = raised.run(step, (Duration::from_secs(IMAGE_SECONDS), Limit::StepTime { seconds: IMAGE_SECONDS }), &watch, &mut |_| {}, &|| false);
                match (end.stopped(), &end) {
                    (Some(why), _) => Err(why),
                    (None, BoxEnd::Passed) => watch.into_inner().over().map_or(Ok(()), |limit| Err(limit.to_string())),
                    (None, _) => Err(last_lines(&fsio::read_text_capped(&log, 4 << 20).unwrap_or_default())),
                }
            })();
            let left = raised.end();
            ended.map_err(|why: String| {
                let kept = folder.join("failed-image.txt");
                if fs::rename(&log, &kept).is_ok() { format!("{why} (all of it: {})", kept.display()) } else { why }
            })?;
            if left == Left::Programs {
                return Err("the box of the layer does not end".to_string());
            }
            fs::remove_dir(part).and_then(|()| fs::rename(own.join("box/up"), part)).map_err(|e| fsio::io_error(part, &e))
        })();
        crate::own_lane::remove_tree(&own)?;
        let _ = fs::remove_file(own.with_extension("lock"));
        made
    })
}

/// The rustup of a machine that has none, for each kind of processor: the installer of the Rust project, which is rustup itself when it has that
/// name. The digests are those that the project publishes beside the files of version 1.29.3.
static RUSTUP: [(&str, &str, &str); 3] = [
    ("linux", "x86_64-unknown-linux-gnu", "b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55"),
    ("linux", "aarch64-unknown-linux-gnu", "9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282"),
    ("macos", "aarch64-apple-darwin", "63752a1919a3a4793173ec70f8f212621a7ce38ba6a246095984482f4de20f9f"),
];

/// Fetches it once, and looks at its digest before every box that gets it. It runs in boxes only, and its folders are in the one that azci keeps for
/// the cargo of the repository: nothing of the person's is written.
pub fn bring_rustup(folder: &Path) -> Result<PathBuf, String> {
    let here = |system: &str, machine: &str| system == std::env::consts::OS && machine.starts_with(std::env::consts::ARCH);
    let (_, machine, sha256) = RUSTUP.iter().find(|(system, machine, _)| here(system, machine)).ok_or("azci knows no rustup for this kind of processor")?;
    let url = format!("https://static.rust-lang.org/rustup/archive/1.29.3/{machine}/rustup-init");
    let file = folder.join("rustup-1.29.3");
    if crate::runtime::sha256(&file).is_ok_and(|digest| digest == *sha256) {
        return Ok(file);
    }
    let part = folder.join(format!("rustup.{}", std::process::id()));
    apt_index::download_with("curl", &url, &part, 64 << 20, 300)?;
    if !crate::runtime::sha256(&part).is_ok_and(|digest| digest == *sha256) {
        let _ = fs::remove_file(&part);
        return Err(format!("{url} is not the file that azci expects (SHA-256 {sha256})"));
    }
    open_to_read(std::slice::from_ref(&part))?;
    fs::rename(&part, &file).map_err(|e| fsio::io_error(&file, &e))?;
    Ok(file)
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    fs::canonicalize(path).map_err(|e| fsio::io_error(path, &e))
}

/// The last lines that say something, for an error.
fn last_lines(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).rev().take(3).collect();
    lines.reverse();
    if lines.is_empty() { "it ended without a word".to_string() } else { lines.join(" / ") }
}

/// Adds the packages that a job asks for.
static MORE_PACKAGES: &str = "set -e\nexport DEBIAN_FRONTEND=noninteractive\napt-get update -q\napt-get install -y -q $PACKAGES\n";

/// The layers of the image for `needs`, the top one first, made when they are not there.
fn image_for(folder: &Path, needs: &Needs, say: &mut dyn FnMut(&str)) -> Result<Vec<PathBuf>, String> {
    let release = release_of(&needs.label, std::env::consts::ARCH)?;
    let context = folder.join("context");
    private::make_folder(&context).map_err(|e| fsio::io_error(&context, &e))?;
    let archive = context.join(release.file);
    let whole = |archive: &Path| crate::runtime::sha256(archive).is_ok_and(|digest| digest == release.sha256);
    if !whole(&archive) {
        say(&format!("the base system of Ubuntu {} is fetched", release.folder));
        let url = format!("https://cdimage.ubuntu.com/ubuntu-base/releases/{}/release/{}", release.folder, release.file);
        let part = context.join(format!("{}.{}", release.file, std::process::id()));
        apt_index::download_with("curl", &url, &part, MOST_BASE_BYTES, 600)?;
        if !whole(&part) {
            let _ = fs::remove_file(&part);
            return Err(format!("{url} is not the file that azci expects (SHA-256 {})", release.sha256));
        }
        fs::rename(&part, &archive).map_err(|e| fsio::io_error(&archive, &e))?;
    }
    let common = COMMON.split_whitespace().collect::<Vec<_>>().join(" ");
    let now = crate::clock::now_s();
    let base = layer(folder, &key(&["base", release.sha256]), |part| {
        let file = fs::File::open(&archive).map_err(|e| fsio::io_error(&archive, &e))?;
        crate::safe_tar::unpack_system(flate2::read::GzDecoder::new(file), part).map(drop).map_err(|why| format!("{}: {why}", release.file))
    })?;
    let week = (now / (7 * 86_400)).to_string();
    let common_key = key(&[release.sha256, &common, PREPARE, &week]);
    if !folder.join(LAYERS).join(&common_key).is_dir() {
        say("the image of the boxes is made: once a week, some minutes");
    }
    let programs = scripted(folder, &common_key, std::slice::from_ref(&base), PREPARE, &common).map_err(|why| format!("the image of the box: {why}"))?;
    let below = vec![programs, base];
    let wanted: BTreeSet<&str> = needs.packages.iter().map(String::as_str).filter(|name| !common.split(' ').any(|there| there == *name)).collect();
    if wanted.is_empty() {
        return Ok(below);
    }
    let list = wanted.into_iter().collect::<Vec<_>>().join(" ");
    let own_key = key(&[&common_key, &list, &(now / 86_400).to_string()]);
    match scripted(folder, &own_key, &below, MORE_PACKAGES, &list) {
        Ok(top) => {
            // what it takes, for the sweep: it counts the layers of packages without a walk through each of them
            let size = folder.join(LAYERS).join(format!("{own_key}.{PACKAGES_END}"));
            if !size.is_file() {
                private::write(&size, crate::own_lane::bytes_of(&top).to_string()).map_err(|e| fsio::io_error(&size, &e))?;
            }
            Ok(std::iter::once(top).chain(below).collect())
        }
        Err(why) => {
            say(&format!("the packages of the job ({list}) are left to its step: {why}"));
            Ok(below)
        }
    }
}

/// Whether the kernel says that a control group is not there any more.
fn is_gone(e: &std::io::Error) -> bool {
    const NO_DEVICE: i32 = 19;
    e.kind() == std::io::ErrorKind::NotFound || e.raw_os_error() == Some(NO_DEVICE)
}

/// Takes a box away with everything that runs in it, and says what is left of it. On a machine whose disk is busy the kernel can take a minute to
/// end it.
fn gone(name: &str) -> Left {
    let scope = scope_of(name);
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        // the kernel ends all of them in one go, also those that rest
        // drop: whether they are gone is what the next lines ask, again and again
        let _ = fs::write(scope.join("cgroup.kill"), "1");
        match fs::read_to_string(scope.join("cgroup.events")) {
            Err(e) => return if is_gone(&e) { Left::Nothing } else { Left::Programs },
            Ok(events) if events.contains("populated 0") => return Left::Nothing,
            Ok(_) if Instant::now() > until => return Left::Programs,
            Ok(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

/// The name of the box of the job with this folder.
pub fn name_of(job: &Path) -> String {
    format!("azci-{}", job.file_name().map_or_else(|| std::process::id().to_string(), |name| name.to_string_lossy().into_owned()))
}

/// Takes the box `name` of an earlier job away when it still stands, and says what is left of it.
pub fn gone_from(name: &str) -> Left {
    // a job on a Mac writes in a copy, never in the place that it came from, and the next job there ends what an earlier one left
    if cfg!(target_os = "macos") {
        return Left::Nothing;
    }
    // no box has another name
    let plain = name.strip_prefix("azci-").is_some_and(|code| code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    if plain { gone(name) } else { Left::Nothing }
}

/// Removes what the job with the folder `job` wrote there: its files that go, and those that it and azci handed each other. Its box is gone.
fn cleared(job: &Path) {
    for path in ["tmp", "seen"].map(|name| job.join(name)) {
        if let Err(why) = crate::own_lane::remove_tree(&path) {
            eprintln!("AzCI: {} stays: {why}", path.display());
        }
    }
}

/// Who can read the folders that jobs leave for the next ones, while a box starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Users {
    AllBoxes,
    /// The job that starts and no other: it has the place beside them, and each job of its member waits for that.
    ThisJob,
}

/// Makes a folder that the jobs of a repository share anew when they left more there than its `most` megabytes. Only while no box of another
/// job stands: one could read it. `own`: the name of the box that starts. Its folder below `run` is there already, as that of each box that stands
/// or could not be taken away, so of two that start here one sees the other.
fn in_bounds(store: &Path, own: &str, shared: &[(PathBuf, u64)], users: Users, say: &mut dyn FnMut(&str)) -> Result<(), String> {
    let folder = store.join(FOLDER);
    fsio::locked(&folder.join("shared"), || {
        let alone = match users {
            Users::ThisJob => true,
            Users::AllBoxes => fs::read_dir(folder.join("run")).into_iter().flatten().flatten().all(|entry| entry.file_name() == own || !entry.path().is_dir()),
        };
        for (path, most) in shared.iter().filter(|_| alone) {
            let why = match own_limits::taken(std::slice::from_ref(path), u64::MAX) {
                Ok((megabytes, _)) if megabytes <= *most => continue,
                Ok((megabytes, _)) => format!("the jobs left {megabytes} MB there, and it may have {most}"),
                // names so deep that nobody can open them: no job after this one could be counted
                Err(why) => why,
            };
            say(&format!("{} is made anew: {why}", path.display()));
            crate::own_lane::remove_tree(path)?;
        }
        shared.iter().try_for_each(|(path, _)| private::make_folder(path).map_err(|e| fsio::io_error(path, &e)))
    })
}

/// Takes the folder of a box away that has ended, and its lock. One that stays is what tells the next job to try it again.
fn away(own: &Path) {
    let gone = crate::own_lane::remove_tree(own).and_then(|()| match fs::remove_file(own.with_extension("lock")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    });
    if let Err(why) = gone {
        eprintln!("AzCI: the folder of an earlier box stays until the next job: {why}");
    }
}

/// Removes boxes whose azci is gone, and layers that nobody uses any more.
fn sweep(folder: &Path) {
    for entry in fs::read_dir(folder.join("run")).into_iter().flatten().flatten().filter(|entry| entry.path().is_dir()) {
        let lock = entry.path().with_extension("lock");
        if let Ok(Some(_held)) = fsio::lock_file(&lock) {
            // a job can hold its first process, and then the box outlives an azci that was killed
            if gone(&entry.file_name().to_string_lossy()) == Left::Nothing {
                if let (Some(store), Some(code)) = (folder.parent(), entry.file_name().to_str().and_then(|name| name.strip_prefix("azci-"))) {
                    cleared(&store.join("jobs").join(code));
                }
                away(&entry.path());
            }
        }
    }
    // a layer that no job took for some days, while no box stands that could lie on it
    let stands = fs::read_dir(folder.join("run")).into_iter().flatten().flatten().any(|entry| entry.path().is_dir());
    for used in fs::read_dir(folder.join(LAYERS)).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| !stands && path.extension().is_some_and(|end| end == "used")) {
        drop_free_layer(&used.with_extension(""), Duration::from_secs(LAYER_S), drop_layer);
    }
    let most = folder.parent().map_or(u64::MAX, |store| crate::own_lane::Room::here(store).layers);
    for layer in over_share(package_layers(folder), most).iter().filter(|_| !stands) {
        drop_free_layer(layer, IMAGE_WAIT, drop_layer);
    }
}

/// Gives a layer to `drop_it` that no job holds and none took for `free` long: one that took it a moment ago has no box yet. The lock is held until that
/// is done: a job that wants the layer waits, and makes it anew.
fn drop_free_layer(layer: &Path, free: Duration, drop_it: impl FnOnce(&Path)) {
    if let Ok(Some(_held)) = fsio::lock_file(&layer.with_extension("lock")) {
        // looked at under the lock: a job writes this file when it takes the layer
        let taken = fs::metadata(layer.with_extension("used")).and_then(|meta| meta.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
        if taken.elapsed().is_ok_and(|age| age > free) {
            drop_it(layer);
        }
    }
}

/// Removes a layer with its notes. Its lock stays: another job can wait for it.
fn drop_layer(layer: &Path) {
    if crate::own_lane::remove_tree(layer).is_ok() {
        // drop: a note without its layer names nothing, and the next sweep finds it again
        let _ = fs::remove_file(layer.with_extension("used"));
        // drop: the list of the packages of a layer that is gone; a new layer of the same name writes its own over it
        let _ = fs::remove_file(layer.with_extension(PACKAGES_END));
    }
}

/// The layers that hold the packages of jobs: when a job took each one last, and its bytes.
fn package_layers(folder: &Path) -> Vec<(std::time::SystemTime, PathBuf, u64)> {
    let notes = fs::read_dir(folder.join(LAYERS)).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|end| end == PACKAGES_END));
    notes
        .map(|note| {
            let layer = note.with_extension("");
            let used = fs::metadata(layer.with_extension("used")).and_then(|meta| meta.modified()).unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            let bytes = fsio::read_text_capped(&note, 64).ok().and_then(|text| text.trim().parse().ok()).unwrap_or(u64::MAX);
            (used, layer, bytes)
        })
        .collect()
}

/// The layers that go so that the rest is within `most` bytes: those that no job took for the longest time.
fn over_share(mut layers: Vec<(std::time::SystemTime, PathBuf, u64)>, most: u64) -> Vec<PathBuf> {
    layers.sort();
    let mut sum = layers.iter().fold(0u64, |sum, (_, _, bytes)| sum.saturating_add(*bytes));
    let mut go = Vec::new();
    for (_, layer, bytes) in layers {
        if sum <= most {
            break;
        }
        sum = sum.saturating_sub(bytes);
        go.push(layer);
    }
    go
}

/// What the layers of packages take on the disk.
pub fn package_bytes(store: &Path) -> u64 {
    package_layers(&store.join(FOLDER)).iter().fold(0, |sum, (_, _, bytes)| sum.saturating_add(*bytes))
}

// ---------------------------------------------------------------------------------------------------------------
// the box

/// The checkout inside: the same for each job of a repository, and the one GitHub has.
pub fn checkout_of(repo: &str) -> String {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    format!("/home/runner/work/{name}/{name}")
}

/// The libraries that this program has loaded, with its loader: a box can have an older C library.
fn libraries_in(maps: &str) -> Vec<PathBuf> {
    let paths: BTreeSet<PathBuf> = maps.lines().filter_map(|line| line.split_whitespace().nth(5)).filter(|path| path.contains(".so")).map(PathBuf::from).collect();
    paths.into_iter().collect()
}

/// `sudo` of a box: the job is root of it already, so the command behind the options runs as it is. A shell that it is asked for is one.
static SUDO: &str = r#"#!/bin/bash
shell=
while [ $# -gt 0 ]; do
  case "$1" in
    -s|--shell|-i|--login) shell=yes; shift;;
    -v|--validate|-k|-K|-l|--list) exit 0;;
    -u|-g|-C|-D|-h|-p|-R|-r|-t|-U|-T) shift 2;;
    --) shift; break;;
    -*) shift;;
    [A-Za-z_]*=*) export "$1"; shift;;
    *) break;;
  esac
done
if [ -n "$shell" ]; then
  if [ $# -eq 0 ]; then exec /bin/bash; else exec /bin/bash -c "$*"; fi
fi
[ $# -gt 0 ] || { echo "sudo: a command is needed" >&2; exit 1; }
exec "$@"
"#;

/// `rustc` of a box: azci with the loader and the libraries that came with it, all in [`PROGRAMS`]. It is Perl, which each Ubuntu has: cargo hands rustc
/// variables such as `CARGO_BIN_EXE_git-remote-x`, and a shell drops a name with a hyphen.
static RUSTC: &str = r#"#!/usr/bin/perl
my $own = '/usr/local/lib/azci';
my @loader = -e "$own/loader" ? ("$own/loader", '--library-path', $own) : ();
exec(@loader, "$own/azci", @ARGV) or die "azci: $!";
"#;

/// Makes `to` a copy of the open file.
fn copied(mut from: &fs::File, to: &Path) -> Result<(), String> {
    let mut file = private::create_new(to).map_err(|e| fsio::io_error(to, &e))?;
    std::io::copy(&mut from, &mut file).and_then(|_| file.set_permissions(from.metadata()?.permissions())).map_err(|e| fsio::io_error(to, &e))
}

/// Puts this program, its libraries, the script that starts it (`rustc`: the wrapper of the compile cache), `sudo`, and in `rust` the programs
/// of rustup into `folder`, which the box only reads. Each file is opened once, without following a link, and what was opened is what the box gets.
fn own_programs(folder: &Path, rustup: Option<&fs::File>) -> Result<(), NoBox> {
    // a second name of the running program can be left there: a copy over it would empty the program itself
    crate::own_lane::remove_tree(folder)?;
    private::make_folder(folder).map_err(|e| fsio::io_error(folder, &e))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let libraries = libraries_in(&fs::read_to_string("/proc/self/maps").unwrap_or_default());
    for (from, name) in libraries.iter().filter_map(|path| Some((path.clone(), path.file_name()?.to_owned()))).chain([(exe, "azci".into())]) {
        let (to, from) = (folder.join(&name), own_sources::program_of(&from)?);
        if fs::symlink_metadata(&to).is_err() && own_jail::second_name(&from, &to).is_err() {
            copied(&from, &to)?;
        }
        #[cfg(unix)]
        if name.to_string_lossy().starts_with("ld-linux") && fs::symlink_metadata(folder.join("loader")).is_err() {
            let loader = folder.join("loader");
            std::os::unix::fs::symlink(&name, &loader).map_err(|e| fsio::io_error(&loader, &e))?;
        }
    }
    if let Some(rustup) = rustup {
        let bin = folder.join("rust");
        private::make_folder(&bin).map_err(|e| fsio::io_error(&bin, &e))?;
        copied(rustup, &bin.join("rustup"))?;
        #[cfg(unix)]
        for name in ["cargo", "rustc", "rustdoc", "rustfmt", "cargo-fmt", "cargo-clippy", "clippy-driver"] {
            let _ = std::os::unix::fs::symlink("rustup", bin.join(name));
        }
    }
    for (name, text) in [("rustc", RUSTC), ("sudo", SUDO)] {
        let script = folder.join(name);
        fs::write(&script, text).map_err(|e| fsio::io_error(&script, &e))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).map_err(|e| fsio::io_error(&script, &e))?;
        }
    }
    Ok(())
}

/// How a box has the folders that the jobs of a repository share: the jobs of the default branch leave there what the next ones begin with. All others
/// read it, and what they write over it goes with their box.
fn shared_with_the_next(leaves: Leaves) -> How {
    match leaves {
        Leaves::ForTheNext => How::Write,
        Leaves::Nothing => How::Over,
    }
}

/// The folders of cargo and the compile cache, which every box of the person has.
fn shared_folders(leaves: Leaves) -> [(Source, String, How); 3] {
    let how = shared_with_the_next(leaves);
    [
        (Source::Cargo(Shared::Registry), format!("{HOME}/.cargo/registry"), how),
        (Source::Cargo(Shared::Git), format!("{HOME}/.cargo/git"), how),
        (Source::Cache, CACHE.to_string(), how),
    ]
}

/// The folders in the box of a job of the person, and the repositories in the checkout that git does not know, as they are before the job.
#[allow(clippy::too_many_arguments)]
fn folders_for_person(outside: &Outside, repository: &Path, whose: Whose, leaves: Leaves, own: &Path, toolchains: Option<&Path>, needs: &Needs, say: &mut dyn FnMut(&str)) -> Result<(Vec<(Source, String, How)>, BTreeMap<PathBuf, crate::own_lane::Settings>), NoBox> {
    let checkout = checkout_of(outside.repo);
    let mut mounts: Vec<(Source, String, How)> = vec![
        (Source::Checkout(PathBuf::new()), checkout.clone(), How::Write),
        (Source::Temporary, TEMPORARY.to_string(), How::Write),
        (Source::Seen, SEEN.to_string(), How::Write),
        (Source::Own("programs/sudo"), "/usr/bin/sudo".to_string(), How::Read),
        (Source::Own("programs/sudo"), "/usr/local/bin/sudo".to_string(), How::Read),
    ];
    mounts.extend(shared_folders(leaves));
    // by their full path, and never written
    mounts.extend(objects_of(repository, whose).into_iter().map(|path| {
        let to = path.display().to_string();
        let source = match whose {
            Whose::Persons => Source::Objects(path),
            Whose::Azci => Source::Copied(path),
        };
        (source, to, How::Read)
    }));
    let mut repositories = BTreeMap::new();
    if whose == Whose::Persons {
        let submodules = crate::own_lane::submodules(outside.files).map_err(|why| NoBox::Made(format!("{}: its submodules are not known: {why}", outside.files.display())))?;
        let worktrees = crate::own_lane::worktrees(repository, outside.files);
        // looked at now, after the job has waited: the settings of a repository can hold a login, and in the box they say how it is stored and nothing else
        repositories = crate::own_lane::strangers(outside.files).map_err(String::from)?;
        let shown = crate::own_lane::shown(outside.files, repository, &submodules, &repositories, say)?;
        // a folder that something is mounted on cannot be renamed: without this a job puts a repository of its own in the place of a submodule, of
        // another worktree, or of the one that a `.git` file names
        let known = shown.iter().filter(|one| one.known).filter_map(|one| one.folder.strip_prefix(outside.files).ok()?.parent());
        let above: BTreeSet<PathBuf> = submodules.iter().map(|(path, _)| path.as_path()).chain(worktrees.iter().map(PathBuf::as_path)).chain(known).flat_map(|path| path.ancestors().filter(|at| !at.as_os_str().is_empty()).map(Path::to_path_buf)).collect();
        for at in above {
            // one that was never fetched is an empty folder, and stays one
            let (folder, absent) = (outside.files.join(&at), submodules.contains(&(at.clone(), false)));
            if fs::symlink_metadata(&folder).is_ok_and(|meta| !meta.is_dir()) {
                return Err(NoBox::Made(format!("{}: a submodule or a repository belongs there, and it is no folder", folder.display())));
            }
            own_jail::folder_below(outside.files, &at)?;
            mounts.push((Source::Checkout(at.clone()), format!("{checkout}/{}", at.display()), if absent { How::Read } else { How::Write }));
        }
        let mut there = BTreeSet::new();
        for (number, one) in shown.into_iter().enumerate() {
            let cover = own.join(own_sources::cover_folder(number));
            private::make_folder(&cover).map_err(|e| fsio::io_error(&cover, &e))?;
            for (path, text) in &one.covers {
                let file = cover.join(path);
                file.parent().map_or(Ok(()), private::make_folder).and_then(|()| private::write(&file, text)).map_err(|e| fsio::io_error(&file, &e))?;
            }
            if let Ok(below) = one.folder.strip_prefix(outside.files) {
                mounts.push((Source::Checkout(below.to_path_buf()), format!("{checkout}/{}", below.display()), How::Covered(number)));
                there.insert(below.to_path_buf());
            }
            // a worktree, or files whose repository lies elsewhere: git looks for it by its full path
            if one.folder == *repository && !outside.files.join(".git").is_dir() {
                mounts.push((Source::Repository(repository.to_path_buf()), repository.display().to_string(), How::Covered(number)));
            }
        }
        // the `.git` of each checkout stays what it is: a file that says where the repository lies, or a folder that is not among those above
        let checkouts = std::iter::once(PathBuf::new()).chain(submodules.into_iter().filter(|(_, there)| *there).map(|(at, _)| at)).chain(worktrees);
        mounts.extend(checkouts.map(|at| at.join(".git")).filter(|at| !there.contains(at)).map(|at| (Source::Checkout(at.clone()), format!("{checkout}/{}", at.display()), How::Read)));
    }
    match toolchains {
        Some(toolchains) => mounts.extend([(Source::Own("rustup"), format!("{HOME}/.rustup"), How::Over), (Source::Toolchains(toolchains.to_path_buf()), format!("{HOME}/.rustup/toolchains"), How::Over)]),
        None => mounts.push((Source::Cargo(Shared::Rustup), format!("{HOME}/.rustup"), shared_with_the_next(leaves))),
    }
    mounts.extend(needs.node.clone().map(|folder| (Source::Node(folder), NODE.to_string(), How::Read)));
    Ok((mounts, repositories))
}

/// The folders in the box of a job that another member sent. `toolchains`: those of the person's rustup, when the machine has one; else the jobs of the
/// member fetch their own.
fn folders_for_member(checkout: &str, toolchains: Option<&Path>) -> Vec<(ForMember, String)> {
    use {ForMember::{Over, Own, Read}, OfMachine::{Made, Toolchains}};
    let mut folders = vec![
        (Own(OwnFolder::Files), checkout.to_string()),
        (Own(OwnFolder::Temporary), TEMPORARY.to_string()),
        (Own(OwnFolder::Seen), SEEN.to_string()),
        (Read(Made("programs/sudo")), "/usr/bin/sudo".to_string()),
        (Read(Made("programs/sudo")), "/usr/local/bin/sudo".to_string()),
        (Own(OwnFolder::Cargo(Shared::Registry)), format!("{HOME}/.cargo/registry")),
        (Own(OwnFolder::Cargo(Shared::Git)), format!("{HOME}/.cargo/git")),
        (Own(OwnFolder::Cache), CACHE.to_string()),
    ];
    match toolchains {
        Some(toolchains) => folders.extend([(Over(Made("rustup")), format!("{HOME}/.rustup")), (Over(Toolchains(toolchains.to_path_buf())), format!("{HOME}/.rustup/toolchains"))]),
        None => folders.push((Own(OwnFolder::Cargo(Shared::Rustup)), format!("{HOME}/.rustup"))),
    }
    folders
}

impl Sealed {
    /// Makes the box of a job and waits until it stands. `door`: the address of the door of azci, the only way out of the box.
    ///
    /// # Errors
    ///
    /// The box cannot be made, or this machine could not test it, or the test found a way out of it.
    pub fn start(outside: &Outside, needs: &Needs, door: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<Sealed, NoBox> {
        possible(outside.store)?;
        crate::lock_try::before_a_job(outside.store, &needs.label, outside.stop, say)?;
        let made = Sealed::start_to_try(outside, needs, door, say)?;
        match made.raised.under {
            Under::Landlock { .. } => {}
            Under::Nothing(lack) => say(&format!("the box has no Landlock: {lack}")),
        }
        say(&format!("the job runs in an empty Ubuntu {} of its own, made in {} s", folder_of(&needs.label), made.made.as_secs()));
        let locks = crate::lock_told::Locks::native(outside.store);
        say(&locks.line());
        if let Err(why) = locks.keep(outside.job) {
            say(&format!("the page of this job does not show its locks: {why}"));
        }
        Ok(made)
    }

    /// Makes the box without a look at the last test of its locks. Only the test itself uses this, since a box with a fault has to be tested
    /// again after it is fixed. The caller asks [`possible`] first.
    pub fn start_to_try(outside: &Outside, needs: &Needs, door: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<Sealed, NoBox> {
        // what the job may not see is said before anything is made for it
        let guarded = Private::of(outside.store);
        guarded.store(outside.store)?;
        for part in [FOLDER, "jobs", crate::own_lane::PLACES, crate::own_commit::COMMITS].map(|name| outside.store.join(name)).iter().filter(|part| fs::symlink_metadata(part).is_ok()) {
            guarded.store(part)?;
        }
        let (files, whose) = match outside.by {
            By::Person { files: Whose::Persons, .. } => (outside.files.to_path_buf(), Whose::Persons),
            By::Person { files: Whose::Azci, .. } | By::Member { .. } => (canonical(outside.files)?, Whose::Azci),
        };
        guarded.checkout(&files, whose)?;
        let home = |name: &str, below: &str| std::env::var_os(name).filter(|home| !home.is_empty()).map(PathBuf::from).or_else(|| crate::nodehome::home_folder().map(|home| home.join(below)));
        let theirs = match (home("RUSTUP_HOME", ".rustup"), home("CARGO_HOME", ".cargo")) {
            (Some(rustup), Some(cargo)) => guarded.rustup(&rustup, &cargo)?,
            _ => None,
        };
        let folder = outside.store.join(FOLDER);
        let runs = folder.join("run");
        private::make_folder(&runs).map_err(|e| fsio::io_error(&runs, &e))?;
        sweep(&folder);
        own_limits::disk_has_room(&folder, outside.limits, outside.files)?;
        let name = name_of(outside.job);
        let room = own_limits::room(&folder.join("room"), &name, outside.limits, outside.by.asks_for(), outside.stop, say)?;
        let began = Instant::now();
        let image = image_for(&folder, needs, say)?;
        // the packages of the job can have taken the room
        own_limits::disk_has_room(&folder, outside.limits, outside.files)?;
        let own = runs.join(&name);
        let held = fsio::lock_file(&own.with_extension("lock"))?.ok_or("the job has a box already")?;
        let seen = outside.job.join("seen");
        private::make_folder(&seen).map_err(|e| fsio::io_error(&seen, &e))?;
        let checkout = checkout_of(outside.repo);
        private::make_folder(&own).map_err(|e| fsio::io_error(&own, &e))?;
        let own = canonical(&own)?;
        // a machine without Rust: the box gets a rustup, and what it fetches stays with the cargo folder of the repository
        let brought = if theirs.is_none() { Some(own_sources::program_of(&canonical(&bring_rustup(&folder)?)?)?) } else { None };
        own_programs(&own.join("programs"), theirs.as_ref().map(|theirs| &theirs.program).or(brought.as_ref()))?;
        // what cargo of this repository fetched and what was compiled, from job to job: jobs write there, azci never does. The settings and programs of cargo
        // go with the box. The jobs of another member have folders of their own for both
        let (cargo, cache, users) = match outside.by {
            By::Person { cache, .. } => (folder.join("cargo").join(outside.repo.replace('/', "--")), cache.to_path_buf(), Users::AllBoxes),
            By::Member { leftovers, .. } => (leftovers.cargo(), leftovers.cache(), Users::ThisJob),
        };
        let most_cache = crate::own_lane::most_cache_mb(outside.store).saturating_mul(2);
        in_bounds(outside.store, &name, &[(cargo.clone(), MOST_CARGO_MB), (cache.clone(), most_cache)], users, say)?;
        // git: a folder of cargo
        for shared in [Shared::Registry, Shared::Git] {
            private::make_folder(&cargo.join(shared.folder())).map_err(|e| fsio::io_error(&cargo, &e))?;
        }
        match &theirs {
            Some(Rustup { settings, .. }) => {
                let rustup = own.join("rustup");
                private::make_folder(&rustup).and_then(|()| private::write(&rustup.join("settings.toml"), settings)).map_err(|e| fsio::io_error(&rustup, &e))?;
            }
            None => {
                let toolchains = cargo.join(Shared::Rustup.folder());
                private::make_folder(&toolchains).map_err(|e| fsio::io_error(&toolchains, &e))?;
                // jobs write in this folder: a name that is taken stays as it is, also when a job put a link there that leads out of the folder
                let settings = toolchains.join("settings.toml");
                match private::create_new(&settings).and_then(|mut file| file.write_all(b"version = \"12\"\ndefault_toolchain = \"stable\"\nprofile = \"minimal\"\n")) {
                    Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(fsio::io_error(&settings, &e).into()),
                    _ => {}
                }
            }
        }
        let toolchains = theirs.as_ref().map(|theirs| theirs.toolchains.as_path());
        let (mounts, repositories) = match outside.by {
            By::Person { repository, leaves, .. } => {
                let (folders, repositories) = folders_for_person(outside, repository, whose, leaves, &own, toolchains, needs, say)?;
                let sources = Sources { private: &guarded, files: &files, whose, own: &own, seen: &seen, temporary: outside.temporary, cargo: &cargo, cache: &cache };
                (folders.iter().map(|(source, to, how)| sources.mount(source, to, *how)).collect::<Result<Vec<Mount>, NoBox>>()?, repositories)
            }
            By::Member { leftovers, .. } => {
                let sources = SourcesOfMember { private: &guarded, place: &files, own: &own, seen: &seen, temporary: outside.temporary, leftovers };
                (folders_for_member(&checkout, toolchains).iter().map(|(folder, to)| sources.mount(folder, to)).collect::<Result<Vec<Mount>, NoBox>>()?, BTreeMap::new())
            }
        };
        let limits = outside.limits;
        // what is there before the job writes
        let shared = match outside.by {
            By::Person { leaves: Leaves::Nothing, .. } => Vec::new(),
            By::Person { leaves: Leaves::ForTheNext, .. } | By::Member { .. } => vec![cargo, cache],
        };
        let begun = own_limits::taken(&shared, u64::MAX)?;
        let writes = own_limits::Writes { boxes: folder.clone(), own: Vec::new(), shared, begun };
        if !writes.shared.is_empty() {
            let file = own.join(own_limits::WRITER);
            private::write(&file, writes.name()).map_err(|e| fsio::io_error(&file, &e))?;
        }
        let handlers = if needs.emulation.box_is_closed() { own_jail::Handlers::Empty } else { own_jail::Handlers::OfTheMachine };
        let raised = Raised::up(&name, &own, image, mounts, limits, Shape { handlers, ..IN_THE_IMAGE }, door.map(|door| (seen.as_path(), door)))?;
        // the lock is the box's: a sweep of another job leaves its files alone
        std::mem::forget(held);
        let watch = own_limits::Watch::new(limits, own_limits::Writes::default(), outside.job.join("log")).into();
        let made = Sealed { raised, seen, names: Vec::new(), begin: String::new(), node: needs.node.is_some(), limits, began: Instant::now(), made: began.elapsed(), repositories, watch, _room: room };
        made.raised.rest().map_err(NoBox::Lost)?;
        let names = [(outside.files, checkout.as_str()), (outside.temporary, TEMPORARY), (made.seen.as_path(), SEEN)].iter().map(|(from, to)| (from.display().to_string(), (*to).to_string())).collect();
        let own = [outside.files.to_path_buf(), outside.temporary.to_path_buf(), made.seen.clone()].into_iter().chain(made.raised.writes()).collect();
        let writes = own_limits::Writes { own, ..writes };
        Ok(made.with(writes, names, Path::new(&checkout).join(outside.below).display().to_string()))
    }

    /// The repositories in the checkout of the person that git does not know, as they were before the job.
    pub fn repositories(&self) -> &BTreeMap<PathBuf, crate::own_lane::Settings> {
        &self.repositories
    }

    fn with(mut self, writes: own_limits::Writes, names: Vec<(String, String)>, begin: String) -> Sealed {
        let log = self.seen.with_file_name("log");
        (self.watch, self.names, self.begin) = (own_limits::Watch::new(self.limits, writes, log).into(), names, begin);
        self
    }

    /// Runs a step that [`Sealed::step`] made for at most `limit`, less when the job has less time left, and says how it ended. The box rests before
    /// and after it; what earlier steps left running runs beside it. `started` gets a process group that ends the step when it is ended, and `cancelled` is
    /// asked while it runs.
    pub fn run(&self, step: Step, limit: Duration, started: &mut dyn FnMut(u32), cancelled: &dyn Fn() -> bool) -> BoxEnd {
        if let Err(lost) = self.raised.freeze(false) {
            return NotStarted::NoBox(NoBox::Lost(lost)).into();
        }
        let left = Duration::from_secs(self.limits.minutes * 60).saturating_sub(self.began.elapsed());
        let time = if left < limit { (left, Limit::JobTime { minutes: self.limits.minutes }) } else { (limit, Limit::StepTime { seconds: limit.as_secs() }) };
        self.raised.run(step, time, &self.watch, started, cancelled)
    }

    /// What a folder of this machine is called inside; `None` for one that the box does not have.
    pub fn name_inside(&self, folder: &Path) -> Option<PathBuf> {
        self.names.iter().find_map(|(from, to)| folder.strip_prefix(from).ok().map(|below| Path::new(to).join(below)))
    }

    /// The step that runs `script` in bash in the folder where the steps begin.
    pub fn step(&self, script: &str, variables: &[(String, String)]) -> Step {
        let memory = (crate::compile_room::VARIABLE.to_string(), self.limits.memory.to_string());
        let variables = in_guest_zone(translated(variables, &self.names, self.node)).into_iter().chain([memory]).collect();
        self.raised.step(own_jail::Step { words: in_bash(script).map(str::to_string).to_vec(), name: None, variables, folder: self.begin.clone(), most: most_printed(self.limits) })
    }

    /// Whether the box has the program.
    pub fn has(&self, program: &str) -> Has {
        // bash is a file of the job by now, and what it does counts as what a step does
        let (script, variables) = looks_for(program);
        let mut step = self.step(script, &variables);
        step.prints(Stdio::null(), Stdio::null());
        match self.run(step, HAS_WAIT, &mut |_| {}, &|| false) {
            BoxEnd::Passed => Has::Yes,
            // what bash says of a program that it does not find
            BoxEnd::Code(code) if code == std::num::NonZeroU8::MIN => Has::No,
            end => Has::NotKnown(end),
        }
    }

    /// The text of a file that the steps wrote for azci. A link there is none of theirs.
    pub fn told(&self, name: &str, most: u64) -> String {
        // a program of the job can still run and put a link there: what is looked at is held open, and that is what is read
        // drop: whoever asks takes a text that is not there and one that cannot be read for the same: the steps told azci nothing
        crate::step_read::file(&self.seen, name).and_then(|open| open.text(most)).unwrap_or_default()
    }

    /// The folder outside of the files that azci and the steps hand each other.
    pub fn seen(&self) -> &Path {
        &self.seen
    }
}

/// The variables of a step with the zone of every guest instead of the one of this machine. A `TZ` of the workflow comes later: the script of the step
/// sets it.
fn in_guest_zone(variables: Vec<(String, String)>) -> Vec<(String, String)> {
    let (name, zone) = azlin_service_parent::GUEST_ZONE;
    variables.into_iter().filter(|(there, _)| there != name).chain([(name.to_string(), zone.to_string())]).collect()
}

/// What one step may print before the rest is left out. The watch ends the job a little earlier, but it looks only now and then.
fn most_printed(limits: Limits) -> u64 {
    (limits.log + 1) << 20
}

impl Drop for Sealed {
    fn drop(&mut self) {
        // the folder of a box that stays is what tells the next job to take it away
        if self.raised.end() == Left::Nothing {
            away(&self.raised.own);
            if let Some(job) = self.seen.parent() {
                cleared(job);
            }
        } else {
            eprintln!("AzCI: the box {} is still ending: the next job takes it away", self.raised.name);
        }
    }
}

/// The folders with git objects that a job of the person reads beside its checkout. `repository` is the one that azci found when it let the job in, or
/// the copy of the commit for a place. What the `.git` of a place says is not asked, because a job can have written it.
pub fn objects_of(repository: &Path, whose: Whose) -> Vec<PathBuf> {
    let named = match whose {
        // the repository is in the box itself, and can take some of its objects from others
        Whose::Persons => {
            let list = fsio::read_text_capped(&repository.join("objects/info/alternates"), 64 << 10).unwrap_or_default();
            list.lines().map(PathBuf::from).collect()
        }
        // the copy has all of its objects itself: one that takes some from the clone would show the job all of it
        Whose::Azci => vec![repository.join("objects")],
    };
    // a folder of objects and no other: the list is a file, and what it names is there to be read in the box
    named.into_iter().filter(|path| path.is_absolute() && path.ends_with("objects") && path.join("pack").is_dir() && path.with_file_name("HEAD").is_file()).collect()
}

/// The variables of this machine that say nothing in a box.
static OF_THE_MACHINE: [&str; 22] = [
    "PATH", "HOME", "USER", "LOGNAME", "SHELL", "PWD", "TMPDIR", "TEMP", "TMP", "CARGO_HOME", "RUSTUP_HOME", "SSL_CERT_FILE", "SSL_CERT_DIR", "SDKROOT", "DEVELOPER_DIR", "AZCI_HOME", "AZCI_NODE_HOME",
    "AZCI_RUSTC_THROUGH", "AZCI_CACHE_DIR", "CARGO_MAKEFLAGS", "MAKEFLAGS", "CONTAINERS_CONF_OVERRIDE",
];

/// The variables of a step with the names of the box. One of the machine stays when it names a folder that both have.
fn translated(variables: &[(String, String)], names: &[(String, String)], node: bool) -> Vec<(String, String)> {
    let shared = |value: &str| names.iter().any(|(from, _)| value.starts_with(from.as_str()));
    let mut out: Vec<(String, String)> = variables
        .iter()
        .filter(|(name, value)| !name.starts_with("XDG_") && (!OF_THE_MACHINE.contains(&name.as_str()) || (shared(value) && name != "TMPDIR")))
        .map(|(name, value)| (name.clone(), names.iter().fold(value.clone(), |text, (from, to)| text.replace(from.as_str(), to))))
        .collect();
    let wrapped = out.iter().any(|(name, _)| name == crate::job_run::WRAPPER_VARIABLE);
    let node = if node { format!("{NODE}/bin:") } else { String::new() };
    let own = [
        ("HOME", HOME.to_string()),
        ("USER", "root".to_string()),
        ("LOGNAME", "root".to_string()),
        ("SHELL", "/bin/bash".to_string()),
        ("LANG", "C.UTF-8".to_string()),
        ("PATH", format!("{node}{PROGRAMS}/rust:{HOME}/.local/bin:{HOME}/.cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")),
        ("CARGO_HOME", format!("{HOME}/.cargo")),
        ("RUSTUP_HOME", format!("{HOME}/.rustup")),
        // its toolchains are a mount of their own, and rustup moves what it has fetched there
        ("RUSTUP_PERMIT_COPY_RENAME", "1".to_string()),
        ("AZCI_HOME", format!("{SEEN}/home")),
        ("AZCI_CACHE_DIR", CACHE.to_string()),
    ];
    let own = own.into_iter().chain(wrapped.then(|| (crate::job_run::WRAPPER_VARIABLE, format!("{PROGRAMS}/rustc"))));
    for (name, value) in own {
        out.retain(|(there, _)| there != name);
        out.push((name.to_string(), value));
    }
    out
}

/// The word of the first process of a box that stands. How Landlock stands follows it.
const READY: &str = "ready ";

/// Starts the box and waits for the word of its first process.
fn stand(mut command: Command) -> Result<(Child, Under), String> {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{}: {e}", command.get_program().to_string_lossy()))?;
    let out = child.stdout.take().ok_or("the output of the box is missing")?;
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let mut out = BufReader::new(out);
        let _ = out.read_line(&mut line);
        let _ = tell.send(line);
        let _ = std::io::copy(&mut out, &mut std::io::sink());
    });
    let said = told.recv_timeout(START_WAIT).unwrap_or_default();
    if let Some(under) = said.strip_prefix(READY).and_then(|text| serde_json::from_str(text).ok()) {
        return Ok((child, under));
    }
    let _ = child.kill();
    let mut said = String::new();
    if let Some(errors) = child.stderr.take() {
        let _ = errors.take(16 << 10).read_to_string(&mut said);
    }
    let _ = child.wait();
    Err(format!("the box of the job did not start: {}", last_lines(&said)))
}

/// Makes the socket. The kernel takes no name of a socket over 107 bytes, and the folder of azci can lie deeper than that: the folder of the socket is
/// named by its handle.
#[cfg(target_os = "linux")]
fn bound(socket: &Path) -> std::io::Result<std::os::unix::net::UnixListener> {
    use std::os::fd::AsRawFd;
    let (Some(folder), Some(name)) = (socket.parent(), socket.file_name()) else { return Err(std::io::ErrorKind::InvalidInput.into()) };
    let folder = system::place_of(folder, libc::O_DIRECTORY)?;
    std::os::unix::net::UnixListener::bind(Path::new("/proc/self/fd").join(folder.as_raw_fd().to_string()).join(name))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn bound(socket: &Path) -> std::io::Result<std::os::unix::net::UnixListener> {
    std::os::unix::net::UnixListener::bind(socket)
}

/// Outside: every connection to the socket goes to the door.
#[cfg(unix)]
fn pass_on(socket: &Path, door: &str) -> Result<(), String> {
    let _ = fs::remove_file(socket);
    let listener = bound(socket).map_err(|e| fsio::io_error(socket, &e))?;
    let door = door.to_string();
    std::thread::spawn(move || {
        let open = std::sync::Arc::new(());
        for inside in listener.incoming() {
            let Ok(inside) = inside else {
                // no handle is free now: asked again and again it would take a processor
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if std::sync::Arc::strong_count(&open) > MOST_WAYS {
                continue;
            }
            let (door, own) = (door.clone(), open.clone());
            std::thread::spawn(move || {
                let _own = own;
                if let (Ok(outside), Ok(back)) = (std::net::TcpStream::connect(&door), inside.try_clone()) {
                    if let Ok(answer) = outside.try_clone() {
                        both(inside, outside, answer, back, |inside| drop(inside.shutdown(std::net::Shutdown::Write)), |outside| drop(outside.shutdown(std::net::Shutdown::Write)));
                    }
                }
            });
        }
    });
    Ok(())
}

#[cfg(not(unix))]
fn pass_on(_socket: &Path, _door: &str) -> Result<(), String> {
    Err("a box needs Linux".to_string())
}

/// Copies `from` to `to` and `answer` to `back` until both have ended; each end is handed on.
#[cfg(unix)]
fn both<A: Read + Send + 'static, B: Write + Send + 'static, C: Read, D: Write>(mut from: A, mut to: B, mut answer: C, mut back: D, end_back: impl Fn(&D), end_to: impl Fn(&B) + Send + 'static) {
    let there = std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        end_to(&to);
    });
    let _ = std::io::copy(&mut answer, &mut back);
    end_back(&back);
    let _ = there.join();
}

/// Whether the box became what was asked for, seen from inside: a wall that the kernel left out is told by nothing else.
#[cfg(unix)]
fn closed(limits: Limits) -> Result<(), String> {
    let read = |file: &str| fs::read_to_string(file).unwrap_or_default();
    let status = read("/proc/self/status");
    let says = |name: &str| status.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')).map(|text| text.trim().to_string()).unwrap_or_default();
    let is = |file: &str, asked: u64| read(file).trim().parse::<u64>().is_ok_and(|number| number <= asked);
    // the time of the processors in a stretch of time: `200000 100000` is two of them
    let cpus = read("/sys/fs/cgroup/cpu.max");
    let cpus = if cpus.is_empty() || cpus.starts_with("max") { own_jail::is_bound(limits.cpus) } else { cpus.split_whitespace().map(str::parse::<u64>).collect::<Result<Vec<_>, _>>().is_ok_and(|parts| matches!(parts[..], [quota, period] if quota <= limits.cpus * period)) };
    let rights = u64::from_str_radix(&says("CapBnd"), 16).unwrap_or(u64::MAX);
    let networks: Vec<String> = fs::read_dir("/sys/class/net").into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| name != "lo").collect();
    let walls = [
        (says("Seccomp") == "2", "the filter of system calls"),
        (says("NoNewPrivs") == "1", "the lock on new rights"),
        (rights == 0, "the bound of its rights"),
        (own_jail::has_no_namespaces(), "the lock on namespaces"),
        (is("/sys/fs/cgroup/memory.max", limits.memory << 20), "the limit of memory"),
        (is("/sys/fs/cgroup/memory.swap.max", 0), "the limit of swap"),
        (is("/sys/fs/cgroup/pids.max", limits.processes), "the limit of processes"),
        (cpus, "the limit of processors"),
        (networks.is_empty(), "the closed network"),
        (fs::OpenOptions::new().write(true).open("/proc/sys/kernel/domainname").is_err(), "the lock on /proc/sys"),
    ];
    match walls.iter().find(|(stands, _)| !stands) {
        Some((_, wall)) => Err(format!("the box has not got {wall}")),
        None => Ok(()),
    }
}

/// `azci __box-hold LIMITS WITHOUT [SOCKET PORT]`, the first process of a box: it says that it is ready ([`READY`]), passes the port on to the socket of the door, and ends when
/// its input closes, which is when azci outside ends.
#[cfg(unix)]
pub fn hold(args: &[String]) -> Result<u8, String> {
    let [limits, without, door @ ..] = args else { return Err("the limits of the box are missing".to_string()) };
    let (limits, without) = (Limits::small().with(limits)?, Without::of(without)?);
    if let [socket, port] = door {
        let port: u16 = port.parse().map_err(|_| "the port of the door is no number")?;
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("the way to the door: {e}"))?;
        let socket = socket.clone();
        std::thread::spawn(move || {
            for inside in listener.incoming() {
            let Ok(inside) = inside else {
                // no handle is free now: asked again and again it would take a processor
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
                let socket = socket.clone();
                std::thread::spawn(move || {
                    if let (Ok(outside), Ok(back)) = (std::os::unix::net::UnixStream::connect(&socket), inside.try_clone()) {
                        if let Ok(answer) = outside.try_clone() {
                            both(inside, outside, answer, back, |inside| drop(inside.shutdown(std::net::Shutdown::Write)), |outside| drop(outside.shutdown(std::net::Shutdown::Write)));
                        }
                    }
                });
            }
        });
    }
    closed(limits)?;
    let under = own_jail::serve(without)?;
    // what ends a box that nobody ends
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(limits.minutes * 60 + 300));
        std::process::exit(1);
    });
    println!("{READY}{}", serde_json::to_string(&under).map_err(|e| e.to_string())?);
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
    Ok(0)
}

#[cfg(not(unix))]
pub fn hold(_args: &[String]) -> Result<u8, String> {
    Err("a box needs Linux".to_string())
}

/// The packages that the scripts of a job install, as far as they say them by name.
pub fn packages_in<'a>(scripts: impl Iterator<Item = &'a str>) -> Vec<String> {
    let found: BTreeSet<String> = scripts
        .flat_map(|script| crate::shell::commands(script, crate::shell::Shell::of(None, false)))
        .filter(|command| matches!(crate::shell::program_base(&command.program), "apt-get" | "apt"))
        .filter_map(|command| crate::apt::packages_of(&command.args))
        .flat_map(|(known, _)| known)
        .collect();
    found.into_iter().collect()
}

#[path = "own_box_listed.rs"]
pub mod listed;

#[cfg(test)]
#[path = "own_box_test.rs"]
mod tests;
