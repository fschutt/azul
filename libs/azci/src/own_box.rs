//! The box of a native job: an empty Ubuntu of its own, closed harder than Docker closes one, made by azci alone.
//!
//! A program of this machine never runs a step on the machine itself. The step runs behind walls that azci builds without a right on the machine
//! (`own_jail.rs` has their order and the reason of each): root inside is this user outside and the only user there is, it has none of the rights of
//! root, no program gets new ones, the filter of system calls is a list of what is open (`own_filter.rs`), and memory, processes, time, disk and log
//! have limits in a cgroup of the user's systemd. In it are the checkout (always at the same path, the one GitHub has, so that a fresh copy of a
//! commit takes its compiles from the cache), the compile cache, a cargo folder of the repository and the toolchains of rustup, which it may write
//! over and never into. It has no network: one address inside leads through a socket to the door of azci (`door.rs`). `sudo` inside runs
//! what follows it, so `sudo apt-get install` installs into the box and changes nothing outside.
//!
//! The image is the base system that Ubuntu signs (pinned here by its digest) with the programs that GitHub's image has too, made anew each
//! week in such a box. The packages that the steps of a job install are a layer on top of it, for a day: the step then finds them there.
//! In a box there is one user: who a file belongs to cannot be changed there. A program that asks for it hears yes and nothing happens, as in a build
//! without root.
//!
//! A machine that cannot make such a box runs no native job: [`possible`] says why.

use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use crate::{apt_index, fsio, own_jail::{self, How, Mount, Plan, Request}, own_limits::{self, Limits}, private, system};

/// The folder of the images and of the files of the boxes, below the store.
pub const FOLDER: &str = "box";
/// What the jobs of a repository may leave in the cargo folder that they share, in MB, before it is made anew.
const MOST_CARGO_MB: u64 = 6 * 1024;
/// How long another job may take to make an image that this one needs, and how long the making itself.
const IMAGE_WAIT: Duration = Duration::from_secs(2400);
const IMAGE_SECONDS: u64 = 2400;
/// How long a box may take to stand.
const START_WAIT: Duration = Duration::from_secs(120);
const MOST_BASE_BYTES: u64 = 256 << 20;
/// Connections of one box to the door at a time.
const MOST_WAYS: usize = 512;
/// The hidden words of azci inside a box: the process that holds it open, and the way to the door.
pub const HOLD: &str = "__box-hold";

const HOME: &str = "/root";
const TEMPORARY: &str = "/home/runner/work/_temp";
/// Files that azci and the steps hand each other: the log of the compile cache, the trust file and the socket of the door.
pub const SEEN: &str = "/var/lib/azci";
const CACHE: &str = "/var/cache/azci-rustc";
const PROGRAMS: &str = "/usr/local/lib/azci";
const NODE: &str = "/opt/azci-node";
const SOCKET: &str = "door.sock";

/// A release of Ubuntu that a label of GitHub means.
struct Release {
    codename: &'static str,
    folder: &'static str,
    file: &'static str,
    sha256: &'static str,
}

/// The base systems, with the digests of the list SHA256SUMS that the "Ubuntu CD Image Automatic Signing Key (2012)" has signed (checked on
/// 22 December 2026).
static RELEASES: [Release; 2] = [
    Release { codename: "noble", folder: "24.04", file: "ubuntu-base-24.04.5-base-amd64.tar.gz", sha256: "e77b6f10c2590cef872b33ee9f635a0e3fd1f57fb074c0e52b5c7f56147a0c86" },
    Release { codename: "jammy", folder: "22.04", file: "ubuntu-base-22.04.5-base-amd64.tar.gz", sha256: "242cd8898b33ea806ef5f13b1076ed7c76f9f989d18384452f7166692438ff1a" },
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
echo 'APT::Sandbox::User "root";' > /etc/apt/apt.conf.d/99azci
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
}

/// The folders of a job outside.
pub struct Outside<'a> {
    pub store: &'a Path,
    pub job: &'a Path,
    /// The files of the job: a place of the lane, or the checkout of a command.
    pub files: &'a Path,
    /// The folder below them where its steps begin.
    pub below: &'a Path,
    pub temporary: &'a Path,
    /// The files are the checkout of a person: its repository is there to be read only. What a job wrote there, the next git of the person obeys.
    pub persons: bool,
    pub limits: Limits,
    /// Whether the job was cancelled, asked while it waits for room.
    pub stop: &'a dyn Fn() -> bool,
    /// What the job fetches and compiles stays for the next ones. Else it reads what is there, and what it writes goes with the box.
    pub keeps: bool,
    /// `owner/name`
    pub repo: &'a str,
    pub cache: PathBuf,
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
}

impl Raised {
    /// Makes the box `name` out of `layers` and waits until it stands. `own`: its folder, with the programs of azci in `programs`.
    fn up(name: &str, own: &Path, layers: Vec<PathBuf>, mut mounts: Vec<Mount>, limits: Limits, door: Option<(&Path, &str)>) -> Result<Raised, String> {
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
        mounts.push(Mount { from: own.join("programs"), below: PathBuf::new(), to: PROGRAMS.to_string(), how: How::Read, upper: PathBuf::new() });
        for (number, one) in mounts.iter_mut().filter(|one| one.how == How::Over).enumerate() {
            one.upper = made(own.join(format!("over-{number}")))?;
            for part in ["up", "work"] {
                made(one.upper.join(part))?;
            }
        }
        let sockets = made(run_folder().join("azci-box"))?;
        let socket = sockets.join(format!("{name}.sock"));
        let mut first = vec![format!("{PROGRAMS}/rustc"), HOLD.to_string(), limits.text()];
        if let Some((socket, door)) = door {
            let port = door.rsplit(':').next().unwrap_or(door).to_string();
            pass_on(&socket.join(SOCKET), door)?;
            first.extend([format!("{SEEN}/{SOCKET}"), port]);
        }
        let plan = Plan { root: upper.join("root"), layers, upper, mounts, open: limits.open, shm_mb: (limits.memory / 64).max(64), cpus: limits.cpus, socket: socket.clone(), first };
        let file = own.join("plan.json");
        private::write(&file, serde_json::to_string(&plan).map_err(|e| e.to_string())?).map_err(|e| fsio::io_error(&file, &e))?;
        let mut command = Command::new("systemd-run");
        command.args(["--user", "--scope", "--quiet", "--collect"]).arg(format!("--slice={}", own_limits::SLICE)).arg(format!("--unit={name}"));
        for limit in [format!("MemoryMax={}M", limits.memory), "MemorySwapMax=0".to_string(), format!("TasksMax={}", limits.processes), format!("CPUQuota={}%", limits.cpus * 100)] {
            command.arg(format!("--property={limit}"));
        }
        command.arg("--").arg(std::env::current_exe().map_err(|e| e.to_string())?).arg(own_jail::WORD).arg(&file).env("XDG_RUNTIME_DIR", run_folder());
        let raised = Raised::up(&name, &own, image, mounts, limits, door.map(|door| (seen.as_path(), door)))?;
        // the lock is the box's: a sweep of another job leaves its files alone
        std::mem::forget(held);
        let watch = own_limits::Watch::new(limits, own_limits::Writes::default(), outside.job.join("log")).into();
        let made = Sealed { raised, seen, names: Vec::new(), begin: String::new(), node: needs.node.is_some(), limits, began: Instant::now(), watch, _room: room };
        made.rest()?;
        say(&format!("the job runs in an empty Ubuntu {} of its own, made in {} s", release_of(&needs.label).folder, began.elapsed().as_secs()));
        let names = [(outside.files, checkout.as_str()), (outside.temporary, TEMPORARY), (made.seen.as_path(), SEEN)].iter().map(|(from, to)| (from.display().to_string(), (*to).to_string())).collect();
        let own = [outside.files.to_path_buf(), outside.temporary.to_path_buf(), made.seen.clone()].into_iter().chain(made.raised.writes()).collect();
        let writes = own_limits::Writes { boxes: folder, own, shared, begun };
        Ok(made.with(writes, names, Path::new(&checkout).join(outside.below).display().to_string()))
    }

    fn with(mut self, writes: own_limits::Writes, names: Vec<(String, String)>, begin: String) -> Sealed {
        let log = self.seen.with_file_name("log");
        (self.watch, self.names, self.begin) = (own_limits::Watch::new(self.limits, writes, log).into(), names, begin);
        self
    }

    /// Looks while a step runs whether the job is over its limits: one for all steps, so that many small ones count together.
    pub fn watch(&self) -> &std::cell::RefCell<own_limits::Watch> {
        &self.watch
    }

    /// The time that the job still has.
    pub fn left(&self) -> Duration {
        Duration::from_secs(self.limits.minutes * 60).saturating_sub(self.began.elapsed())
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// The command that runs `script` in bash in the folder where the steps begin. The box has to be awake.
    pub fn step(&self, script: &str, variables: &[(String, String)]) -> Command {
        let memory = (crate::compile_room::VARIABLE.to_string(), self.limits.memory.to_string());
        let variables = translated(variables, &self.names, self.node).into_iter().chain([memory]).collect();
        self.raised.step(&Request { words: ["/bin/bash", "-c", script].map(str::to_string).to_vec(), variables, folder: self.begin.clone(), end: false })
    }

    /// Ends every program of the job, and leaves the box: called when a step was over its limit or was cancelled.
    pub fn end_all(&self) {
        let _ = own_jail::end_all(&self.raised.socket);
    }

    /// Stops everything in the box. Between two steps azci reads and writes files in the folders of the job: a program that still ran could put
    /// a link there between the look at a file and its opening.
    pub fn rest(&self) -> Result<(), String> {
        self.raised.freeze(true)
    }

    /// Lets it go on: a step begins, and what earlier ones left running runs beside it.
    pub fn wake(&self) -> Result<(), String> {
        self.raised.freeze(false)
    }

    /// Whether the box, which rests, has the program.
    pub fn has(&self, program: &str) -> bool {
        let found = self.wake().is_ok() && self.step(&format!("command -v {} > /dev/null", crate::shell::quote(program)), &[]).stdin(Stdio::null()).status().is_ok_and(|status| status.success());
        self.rest().is_ok() && found
    }

    /// The text of a file that the steps wrote for azci. A link there is none of theirs.
    pub fn told(&self, name: &str, most: u64) -> String {
        let file = self.seen.join(name);
        let own = fs::symlink_metadata(&file).is_ok_and(|meta| meta.is_file());
        own.then(|| fsio::read_text_capped(&file, most).ok()).flatten().unwrap_or_default()
    }

    /// The folder outside of the files that azci and the steps hand each other.
    pub fn seen(&self) -> &Path {
        &self.seen
    }
}

impl Drop for Sealed {
    fn drop(&mut self) {
        // the folder of a box that stays is what tells the next job to take it away
        if self.raised.end() {
            let _ = crate::own_lane::remove_tree(&self.raised.own);
            let _ = fs::remove_file(self.raised.own.with_extension("lock"));
            if let Some(job) = self.seen.parent() {
                cleared(job);
            }
        } else {
            eprintln!("AzCI: the box {} is still ending: the next job takes it away", self.raised.name);
        }
    }
}

/// What git needs besides the files of the job: the objects that a place takes from the clone, or the repository of a linked worktree.
fn repository_of(files: &Path) -> Vec<PathBuf> {
    let own = files.join(".git");
    let mut found: Vec<PathBuf> = Vec::new();
    if own.is_dir() {
        let list = fsio::read_text_capped(&own.join("objects/info/alternates"), 64 << 10).unwrap_or_default();
        found.extend(list.lines().map(PathBuf::from));
    } else if let Some(folder) = crate::own_lane::common_folder(files) {
        found.push(folder);
    }
    found.retain(|path| path.is_absolute() && path.is_dir());
    found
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

/// Starts the box and waits for the word of its first process.
fn stand(mut command: Command) -> Result<Child, String> {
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
    if told.recv_timeout(START_WAIT).unwrap_or_default().trim() == "ready" {
        return Ok(child);
    }
    let _ = child.kill();
    let mut said = String::new();
    if let Some(errors) = child.stderr.take() {
        let _ = errors.take(16 << 10).read_to_string(&mut said);
    }
    let _ = child.wait();
    Err(format!("the box of the job did not start: {}", last_lines(&said)))
}

/// Outside: every connection to the socket goes to the door.
#[cfg(unix)]
fn pass_on(socket: &Path, door: &str) -> Result<(), String> {
    let _ = fs::remove_file(socket);
    let listener = std::os::unix::net::UnixListener::bind(socket).map_err(|e| fsio::io_error(socket, &e))?;
    let door = door.to_string();
    std::thread::spawn(move || {
        let open = std::sync::Arc::new(());
        for inside in listener.incoming().flatten() {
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

/// `azci __box-hold LIMITS [SOCKET PORT]`, the first process of a box: it says `ready`, passes the port on to the socket of the door, and ends when
/// its input closes, which is when azci outside ends.
#[cfg(unix)]
pub fn hold(args: &[String]) -> Result<u8, String> {
    let limits = Limits::small().with(args.first().map_or("", String::as_str))?;
    if let [_, socket, port] = args {
        let port: u16 = port.parse().map_err(|_| "the port of the door is no number")?;
        let listener = std::net::TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("the way to the door: {e}"))?;
        let socket = socket.clone();
        std::thread::spawn(move || {
            for inside in listener.incoming().flatten() {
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
    own_jail::serve()?;
    // what ends a box that nobody ends
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(limits.minutes * 60 + 300));
        std::process::exit(1);
    });
    println!("ready");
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

#[cfg(test)]
#[path = "own_box_test.rs"]
mod tests;
