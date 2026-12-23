//! The box of a native job: an empty Ubuntu in a container without rights, closed as Docker closes one.
//!
//! A program of this machine never runs a step on the machine itself. The step runs in a container of podman that this user starts without a
//! right on the machine: root inside is this user outside and has six rights over its own files and processes, no program gets new ones, the filter
//! of system calls is narrower than Docker's ([`filter_of`]), and memory, processes, time, disk and log have limits. In it are the checkout (always at the same path, the one GitHub has, so that a fresh copy of a commit
//! takes its compiles from the cache), the compile cache, a cargo folder of the repository and the toolchains of rustup, which it may write
//! over and never into. It has no network: one address inside leads through a socket to the door of azci (`door.rs`). `sudo` inside runs
//! what follows it, so `sudo apt-get install` installs into the box and changes nothing outside.
//!
//! The image is the base system that Ubuntu signs (pinned here by its digest) with the programs that GitHub's image has too, made anew each
//! week. The packages that the steps of a job install are an image on top of it, for a day: the step then finds them there.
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

use crate::{apt_index, fsio, own_limits::{self, Limits}, private, system};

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

/// Where podman has its filter of system calls.
const FILTER: &str = "/usr/share/containers/seccomp.json";
/// What that filter lets through and Docker's does not: namespaces and mounts of its own (a program that is root of its own namespace reaches
/// parts of the kernel that no other user reaches), the keys of the kernel, its programs and its clock.
static CLOSED: [&str; 46] = [
    "unshare", "setns", "mount", "umount", "umount2", "pivot_root", "fsopen", "fsconfig", "fsmount", "fspick", "move_mount", "open_tree", "mount_setattr", "clone", "clone3", "keyctl", "add_key", "request_key",
    "bpf", "perf_event_open", "userfaultfd", "open_by_handle_at", "quotactl", "quotactl_fd", "init_module", "finit_module", "delete_module", "kexec_load", "reboot", "swapon", "settimeofday", "acct",
    "syslog", "pidfd_getfd", "kcmp", "process_madvise", "mbind", "set_mempolicy", "get_mempolicy", "name_to_handle_at", "fanotify_init", "io_uring_setup", "io_uring_enter", "io_uring_register",
    "socket", "socketcall",
];
/// The kinds of sockets that a job may open: of this machine, IPv4, IPv6. The others reach parts of the kernel that no job needs.
static SOCKETS: [u64; 3] = [1, 2, 10];
/// DAC_OVERRIDE, DAC_READ_SEARCH, NET_ADMIN, NET_RAW, SYS_MODULE, SYS_RAWIO, SYS_PTRACE, SYS_ADMIN, SYS_BOOT, SYS_TIME, MKNOD, AUDIT_WRITE,
/// AUDIT_CONTROL, MAC_OVERRIDE, MAC_ADMIN, SYSLOG, PERFMON, BPF, CHECKPOINT_RESTORE: a bit for the number of each.
const FORBIDDEN: u64 = 1 << 1 | 1 << 2 | 1 << 12 | 1 << 13 | 1 << 16 | 1 << 17 | 1 << 19 | 1 << 21 | 1 << 22 | 1 << 25 | 1 << 27 | 1 << 29 | 1 << 30 | 1 << 32 | 1 << 33 | 1 << 34 | 1 << 38 | 1 << 39 | 1 << 40;
/// The flags of `clone` that ask for a namespace.
const NAMESPACES: u64 = 0x7E02_0000;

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
    first: Child,
    name: String,
    folder: PathBuf,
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
// podman

/// podman with images and files of its own, below the folder of azci: nothing of the other containers of this user is seen or touched, and no
/// setting of the user or of the system opens a box.
fn podman(folder: &Path) -> Command {
    let mut command = Command::new("podman");
    let run = std::env::var_os("XDG_RUNTIME_DIR").filter(|text| !text.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", crate::native_linux::current_uid())));
    // podman notes the path of its folder and refuses the same folder by another one
    let folder = &fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    command.arg("--runtime").arg(runtime(folder)).arg("--root").arg(folder.join("images")).arg("--runroot").arg(run.join("azci-box"));
    command.env("XDG_RUNTIME_DIR", run).env("CONTAINERS_CONF", folder.join("containers.conf"));
    for name in ["CONTAINERS_CONF_OVERRIDE", "CONTAINERS_STORAGE_CONF", "CONTAINERS_REGISTRIES_CONF", "CONTAINER_HOST", "CONTAINER_CONNECTION"] {
        command.env_remove(name);
    }
    command
}

/// What a command of podman printed, or why it failed.
fn ask(mut command: Command) -> Result<String, String> {
    let out = command.stdin(Stdio::null()).output().map_err(|e| format!("podman: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
    }
    let said = String::from_utf8_lossy(&out.stderr);
    Err(said.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("podman failed").trim().to_string())
}

/// The crun that azci brings: `crun-1.32-linux-amd64` of the release of its project. The digest is that of the file with a good signature of
/// Kir Kolyshkin (C2428CD75720FACDCF76B6EA17DE5ECB75A1100E, a key of the keyring of runc), checked on 22 December 2026.
static CRUN: (&str, &str) = ("https://github.com/containers/crun/releases/download/1.32/crun-1.32-linux-amd64", "5774caf8c8829ddd80581b8cb43b49ead741bc07d647c80b857d66674764bae7");
/// From 1 January 2027 on, two weeks after its release: until then the crun of the machine makes the boxes.
const CRUN_FROM_S: u64 = 1_798_761_600;

/// The program that makes a box: azci's own when it is there, else the one of the machine.
fn runtime(folder: &Path) -> PathBuf {
    let own = folder.join("crun-1.32");
    if own.is_file() { own } else { PathBuf::from("crun") }
}

/// Brings azci's own crun when its day has come.
fn bring_crun(folder: &Path, now_s: u64) -> Result<(), String> {
    let own = folder.join("crun-1.32");
    if now_s < CRUN_FROM_S || own.is_file() {
        return Ok(());
    }
    let part = folder.join(format!("crun.{}", std::process::id()));
    let (url, digest) = CRUN;
    let brought = apt_index::download_with("curl", url, &part, 64 << 20, 300).and_then(|()| if crate::runtime::sha256(&part)? == digest { Ok(()) } else { Err(format!("{url} is not the file that azci expects (SHA-256 {digest})")) });
    if let Err(why) = brought {
        let _ = fs::remove_file(&part);
        return Err(why);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&part, fs::Permissions::from_mode(0o755)).map_err(|e| fsio::io_error(&part, &e))?;
    }
    fs::rename(&part, &own).map_err(|e| fsio::io_error(&own, &e))
}

/// The oldest podman and crun that azci has been tried with (Ubuntu 24.04).
static FLOOR: [(&str, [u32; 3]); 2] = [("podman", [4, 9, 3]), ("crun", [1, 14, 1])];

/// The first `1.14.1` in what a program says of itself; a part that it leaves out is 0.
fn version_in(said: &str) -> Option<[u32; 3]> {
    let word = said.split_whitespace().find(|word| word.starts_with(|c: char| c.is_ascii_digit()) && word.contains('.'))?;
    let mut parts = word.split('.').map(|part| part.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0));
    Some([parts.next()?, parts.next()?, parts.next().unwrap_or(0)])
}

fn dotted(version: [u32; 3]) -> String {
    version.map(|part| part.to_string()).join(".")
}

/// Whether this machine can make the box of a native job, else why not. Without one it runs no native job.
pub fn possible(store: &Path) -> Result<(), String> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("a native job runs in a closed box, and azci makes one on Linux on x86-64 only".to_string());
    }
    let folder = store.join(FOLDER);
    private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
    let settings = folder.join("containers.conf");
    private::write(&settings, "[engine]\nlock_type=\"file\"\n[containers]\nbase_hosts_file=\"none\"\n").map_err(|e| fsio::io_error(&settings, &e))?;
    let filter = fsio::read_text_capped(Path::new(FILTER), 4 << 20).and_then(|text| filter_of(&text)).map_err(|why| format!("a native job runs in a closed box, and the filter of podman is not here: {why}"))?;
    let file = folder.join("filter.json");
    private::write(&file, filter).map_err(|e| fsio::io_error(&file, &e))?;
    bring_crun(&folder, crate::clock::now_s()).map_err(|why| format!("a native job runs in a closed box, and the program that makes it is not here: {why}"))?;
    for (program, least) in FLOOR {
        let named = if program == "crun" { runtime(&folder) } else { PathBuf::from(program) };
        let said = Command::new(named).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
        match version_in(&said) {
            Some(version) if version >= least => {}
            found => return Err(format!("a native job runs in a closed box, and that needs {program} {} or newer: here is {}", dotted(least), found.map_or("none".to_string(), dotted))),
        }
    }
    // podman puts the folders of these files into every box, whatever its command says
    let own = crate::nodehome::home_folder().map(|home| home.join(".config/containers/mounts.conf"));
    if let Some(file) = own.into_iter().chain(["/etc/containers/mounts.conf", "/usr/share/containers/mounts.conf"].map(PathBuf::from)).find(|file| fs::read_to_string(file).is_ok_and(|text| text.lines().any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#')))) {
        return Err(format!("a native job runs in a closed box, and {} puts folders of this machine into every box", file.display()));
    }
    own_limits::slice().map_err(|why| format!("a native job runs in a closed box with hard limits: {why}"))?;
    let mut command = podman(&folder);
    command.args(["unshare", "true"]);
    ask(command).map(drop).map_err(|why| format!("a native job runs in a closed box, and this machine makes none: {why} (it needs podman, which runs without rights)"))
}

/// The filter of podman without what [`CLOSED`] names. A new process is let through when it asks for no namespace.
fn filter_of(text: &str) -> Result<String, String> {
    let mut filter: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("{FILTER}: {e}"))?;
    let closed = filter["defaultAction"].as_str().is_some_and(|action| action != "SCMP_ACT_ALLOW");
    let rules = filter["syscalls"].as_array_mut().filter(|rules| closed && !rules.is_empty()).ok_or_else(|| format!("{FILTER} lets everything through"))?;
    for rule in rules.iter_mut().filter(|rule| rule["action"] == "SCMP_ACT_ALLOW") {
        // what needs a right that the box has not stays closed by itself
        if rule["includes"]["caps"].as_array().is_none_or(Vec::is_empty) {
            if let Some(names) = rule["names"].as_array_mut() {
                names.retain(|name| !name.as_str().is_some_and(|name| CLOSED.contains(&name)));
            }
        }
    }
    rules.retain(|rule| rule["names"].as_array().is_some_and(|names| !names.is_empty()));
    rules.push(serde_json::json!({"names": ["clone"], "action": "SCMP_ACT_ALLOW", "args": [{"index": 0, "value": NAMESPACES, "valueTwo": 0, "op": "SCMP_CMP_MASKED_EQ"}], "comment": "", "includes": {}, "excludes": {}}));
    let equal = |index: u32, value: u64| serde_json::json!({"index": index, "value": value, "valueTwo": 0, "op": "SCMP_CMP_EQ"});
    // and the list of the interfaces, which a program asks the kernel for by a socket of kind 16 with protocol 0
    for args in SOCKETS.iter().map(|kind| vec![equal(0, *kind)]).chain([vec![equal(0, 16), equal(2, 0)]]) {
        rules.push(serde_json::json!({"names": ["socket"], "action": "SCMP_ACT_ALLOW", "args": args, "comment": "", "includes": {}, "excludes": {}}));
    }
    // the older ways into the kernel, for programs of 32 bits, go past these rules
    if let Some(ways) = filter["archMap"].as_array_mut() {
        ways.iter_mut().for_each(|way| way["subArchitectures"] = serde_json::json!([]));
    }
    Ok(filter.to_string())
}

// ---------------------------------------------------------------------------------------------------------------
// the images

fn release_of(label: &str) -> &'static Release {
    let codename = apt_index::image_of(label).map_or("noble", |image| image.codename);
    RELEASES.iter().find(|release| release.codename == codename).unwrap_or(&RELEASES[0])
}

fn key(parts: &[&str]) -> String {
    let bytes: Vec<&[u8]> = parts.iter().flat_map(|part| [part.as_bytes(), b"\0".as_slice()]).collect();
    let id = crate::cache::id_of(azul_crypto::hash::HashRole::Id, &bytes);
    id[id.len() - 16..].to_string()
}

/// Makes the image `name` out of the text of a Containerfile when it is not there. Two jobs that need it make it once.
fn image(folder: &Path, name: &str, context: &Path, text: &str, network: &str) -> Result<(), String> {
    let lock = folder.join(format!("{}.lock", name.replace(['/', ':'], "-")));
    let _held = fsio::lock_file_for(&lock, IMAGE_WAIT)?.ok_or_else(|| format!("the image {name} is being made by another job for too long"))?;
    let mut there = podman(folder);
    there.args(["image", "exists", name]);
    if ask(there).is_ok() {
        return Ok(());
    }
    let recipe = context.join(format!("recipe-{}", std::process::id()));
    let log = context.join(format!("made-{}.txt", std::process::id()));
    private::write(&recipe, text).map_err(|e| fsio::io_error(&recipe, &e))?;
    let made = (|| {
        let out = private::create(&log).map_err(|e| fsio::io_error(&log, &e))?;
        let errors = out.try_clone().map_err(|e| fsio::io_error(&log, &e))?;
        let mut command = podman(folder);
        command.arg("build").arg(format!("--security-opt=seccomp={}", folder.join("filter.json").display()));
        command.args(["--security-opt=no-new-privileges", "--cap-drop=NET_RAW,MKNOD,AUDIT_WRITE", "--pull=never", "--layers=false", "--http-proxy=false", &format!("--network={network}"), "--tag", name, "--file"]).arg(&recipe).arg(context);
        command.stdin(Stdio::null()).stdout(out).stderr(errors);
        match system::run_limited_how(&mut command, Duration::from_secs(IMAGE_SECONDS), Duration::from_secs(10)).map_err(|e| format!("podman: {e}"))? {
            system::Ended::Code(0) => Ok(()),
            _ => Err(last_lines(&fsio::read_text_capped(&log, 4 << 20).unwrap_or_default())),
        }
    })();
    for file in [&recipe, &log] {
        let _ = fs::remove_file(file);
    }
    made
}

/// The last lines that say something, for an error.
fn last_lines(text: &str) -> String {
    let mut lines: Vec<&str> = text.lines().map(str::trim).filter(|line| !line.is_empty()).rev().take(3).collect();
    lines.reverse();
    if lines.is_empty() { "it ended without a word".to_string() } else { lines.join(" / ") }
}

/// The recipe of the image: a script in one step, so that it is one layer.
fn recipe(from: &str, packages: &str, script: &str) -> String {
    format!("{from}\nRUN [\"/bin/bash\", \"-c\", {}]\n", serde_json::Value::from(format!("PACKAGES='{packages}'\n{script}")))
}

/// The image for `needs`, made when it is not there.
fn image_for(folder: &Path, needs: &Needs, say: &mut dyn FnMut(&str)) -> Result<String, String> {
    let release = release_of(&needs.label);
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
    let base = format!("localhost/azci-{}:{}", release.codename, key(&[release.sha256, &common, PREPARE, &(now / (7 * 86_400)).to_string()]));
    let from = format!("FROM scratch\nADD {} /", release.file);
    image(folder, &base, &context, &recipe(&from, &common, PREPARE), "slirp4netns").map_err(|why| format!("the image of the box: {why}"))?;
    let wanted: BTreeSet<&str> = needs.packages.iter().map(String::as_str).filter(|name| !common.split(' ').any(|there| there == *name)).collect();
    if wanted.is_empty() {
        return Ok(base);
    }
    let list = wanted.into_iter().collect::<Vec<_>>().join(" ");
    let name = format!("localhost/azci-{}-packages:{}", release.codename, key(&[&base, &list, &(now / 86_400).to_string()]));
    let script = "set -e\nexport DEBIAN_FRONTEND=noninteractive\napt-get update -q\napt-get install -y -q $PACKAGES\n";
    match image(folder, &name, &context, &recipe(&format!("FROM {base}"), &list, script), "slirp4netns") {
        Ok(()) => Ok(name),
        Err(why) => {
            say(&format!("the packages of the job ({list}) are left to its step: {why}"));
            Ok(base)
        }
    }
}

/// Takes a box away with everything that runs in it, and says whether it is gone. One that is not there is. On a machine whose disk is busy the
/// kernel can take a minute to end it.
fn gone(folder: &Path, name: &str) -> bool {
    (0..6).any(|again| {
        if again > 0 {
            std::thread::sleep(Duration::from_secs(5));
        }
        let mut command = podman(folder);
        command.args(["rm", "--force", "--time=0", "--ignore", name]);
        ask(command).is_ok()
    })
}

/// The name of the box of the job with this folder.
pub fn name_of(job: &Path) -> String {
    format!("azci-{}", job.file_name().map_or_else(|| std::process::id().to_string(), |name| name.to_string_lossy().into_owned()))
}

/// Whether the box `name` of an earlier job is gone from this machine; one that stands is taken away.
pub fn gone_from(store: &Path, name: &str) -> bool {
    !name.starts_with("azci-") || gone(&store.join(FOLDER), name)
}

/// The megabytes and the number of the files below `folders`, counted by the root of a box: a job can give a folder to another user inside, and
/// then this user cannot look into it. It counts no further than `most` files.
pub fn counted(boxes: &Path, folders: &[PathBuf], most: u64) -> Result<(u64, u64), String> {
    let mut command = podman(boxes);
    let script = format!(r#"find -P "$@" -mindepth 1 -printf '%b %n\n' 2> /dev/null | awk -v most={most} '{{ sum += $1 / $2; if (++files > most) exit }} END {{ printf "%d %d\n", sum / 2048, files }}'"#);
    command.args(["unshare", "timeout", "300", "sh", "-c", &script, "sh"]).args(folders);
    let said = ask(command)?;
    let mut numbers = said.split_whitespace().map(|word| word.parse::<u64>().ok());
    numbers.next().flatten().zip(numbers.next().flatten()).ok_or_else(|| "a folder of the job is closed, and podman does not count it".to_string())
}

/// Removes what a job left at `path` as the root of a box, which owns also what the job gave to another user.
pub fn removed(store: &Path, path: &Path) -> Result<(), String> {
    let mut command = podman(&store.join(FOLDER));
    command.args(["unshare", "rm", "-rf", "--one-file-system", "--"]).arg(path);
    ask(command).map(drop)
}

/// Removes what the job with the folder `job` wrote there: its files that go, and those that it and azci handed each other. Its box is gone.
fn cleared(store: &Path, job: &Path) {
    for path in ["tmp", "seen"].map(|name| job.join(name)) {
        if let Err(why) = crate::own_lane::remove_tree(&path).or_else(|_| removed(store, &path)) {
            eprintln!("AzCI: {} stays: {why}", path.display());
        }
    }
}

/// Makes a folder that the jobs of a repository share anew when they left more there than its `most` megabytes. Only while no box of another
/// job stands: one could read it. `own`: the name of the box that starts. Its folder below `run` is there already, as that of each box that stands
/// or could not be taken away, so of two that start here one sees the other.
fn in_bounds(store: &Path, own: &str, shared: &[(PathBuf, u64)], say: &mut dyn FnMut(&str)) -> Result<(), String> {
    let folder = store.join(FOLDER);
    fsio::locked(&folder.join("shared"), || {
        let alone = fs::read_dir(folder.join("run")).into_iter().flatten().flatten().all(|entry| entry.file_name() == own || !entry.path().is_dir());
        for (path, most) in shared.iter().filter(|_| alone) {
            let (megabytes, _) = own_limits::taken(&folder, std::slice::from_ref(path), u64::MAX)?;
            if megabytes > *most {
                say(&format!("{} is made anew: the jobs left {megabytes} MB there, and it may have {most}", path.display()));
                crate::own_lane::remove_tree(path).or_else(|_| removed(store, path))?;
            }
        }
        shared.iter().try_for_each(|(path, _)| private::make_folder(path).map_err(|e| fsio::io_error(path, &e)))
    })
}

/// Removes boxes whose azci is gone, and images that are older than four days and in no box.
fn sweep(folder: &Path) {
    for entry in fs::read_dir(folder.join("run")).into_iter().flatten().flatten().filter(|entry| entry.path().is_dir()) {
        let lock = entry.path().with_extension("lock");
        if fsio::lock_file(&lock).is_ok_and(|held| held.is_some()) {
            // a job can hold its first process, and then the box outlives an azci that was killed
            if gone(folder, &entry.file_name().to_string_lossy()) {
                if let (Some(store), Some(code)) = (folder.parent(), entry.file_name().to_str().and_then(|name| name.strip_prefix("azci-"))) {
                    cleared(store, &store.join("jobs").join(code));
                }
                let _ = fs::remove_dir_all(entry.path());
                let _ = fs::remove_file(lock);
            }
        }
    }
    let mut old = podman(folder);
    old.args(["image", "prune", "--all", "--force", "--filter", "until=96h"]);
    let _ = ask(old);
}

/// The bytes of the images, for the line about the disk.
pub fn bytes(store: &Path) -> u64 {
    let mut command = podman(&store.join(FOLDER));
    command.args(["unshare", "du", "-sxk"]).arg(store.join(FOLDER));
    ask(command).ok().and_then(|text| text.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0).saturating_mul(1024)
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

/// Puts this program, its libraries, the script that starts it (`rustc`: the wrapper of the compile cache), `sudo`, and in `rust` the programs
/// of rustup into `folder`, which the box only reads.
fn own_programs(folder: &Path, rustup: Option<&Path>) -> Result<(), String> {
    private::make_folder(folder).map_err(|e| fsio::io_error(folder, &e))?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let libraries = libraries_in(&fs::read_to_string("/proc/self/maps").unwrap_or_default());
    let loader = libraries.iter().filter_map(|path| path.file_name()?.to_str()).find(|name| name.starts_with("ld-linux")).map(str::to_string);
    for (from, name) in libraries.iter().filter_map(|path| Some((path.clone(), path.file_name()?.to_owned()))).chain([(exe, "azci".into())]) {
        let to = folder.join(&name);
        if fs::hard_link(&from, &to).is_err() {
            fs::copy(&from, &to).map_err(|e| fsio::io_error(&from, &e))?;
        }
    }
    // in Perl, which each Ubuntu has: cargo hands rustc variables such as `CARGO_BIN_EXE_git-remote-x`, and a shell drops a name with a hyphen
    let start = loader.map_or(format!("'{PROGRAMS}/azci'"), |loader| format!("'{PROGRAMS}/{loader}', '--library-path', '{PROGRAMS}', '{PROGRAMS}/azci'"));
    if let Some(rustup) = rustup {
        let bin = folder.join("rust");
        private::make_folder(&bin).map_err(|e| fsio::io_error(&bin, &e))?;
        if fs::hard_link(rustup, bin.join("rustup")).is_err() {
            fs::copy(rustup, bin.join("rustup")).map_err(|e| fsio::io_error(rustup, &e))?;
        }
        #[cfg(unix)]
        for name in ["cargo", "rustc", "rustdoc", "rustfmt", "cargo-fmt", "cargo-clippy", "clippy-driver"] {
            let _ = std::os::unix::fs::symlink("rustup", bin.join(name));
        }
    }
    for (name, text) in [("rustc", format!("#!/usr/bin/perl\nexec({start}, @ARGV) or die \"azci: $!\";\n")), ("sudo", SUDO.to_string())] {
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

impl Sealed {
    /// Makes the box of a job and waits until it stands. `door`: the address of the door of azci, the only way out of the box.
    pub fn start(outside: &Outside, needs: &Needs, door: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<Sealed, String> {
        possible(outside.store)?;
        let folder = outside.store.join(FOLDER);
        let runs = folder.join("run");
        private::make_folder(&runs).map_err(|e| fsio::io_error(&runs, &e))?;
        sweep(&folder);
        own_limits::disk_has_room(&folder, outside.limits, outside.files)?;
        let name = name_of(outside.job);
        let room = own_limits::room(&folder.join("room"), &name, outside.limits, outside.stop, say)?;
        let began = Instant::now();
        let image = image_for(&folder, needs, say)?;
        // the packages of the job can have taken the room
        own_limits::disk_has_room(&folder, outside.limits, outside.files)?;
        let own = runs.join(&name);
        let held = fsio::lock_file(&own.with_extension("lock"))?.ok_or("the job has a box already")?;
        let seen = outside.job.join("seen");
        private::make_folder(&seen).map_err(|e| fsio::io_error(&seen, &e))?;
        let checkout = checkout_of(outside.repo);
        let home = |name: &str, below: &str| std::env::var_os(name).filter(|home| !home.is_empty()).map(PathBuf::from).or_else(|| crate::nodehome::home_folder().map(|home| home.join(below)));
        let rustup = home("RUSTUP_HOME", ".rustup").filter(|folder| folder.is_dir());
        let proxy = home("CARGO_HOME", ".cargo").map(|folder| folder.join("bin/rustup")).filter(|file| file.is_file());
        own_programs(&own, proxy.as_deref())?;
        // what cargo of this repository fetched, from job to job: jobs write there, azci never does. Its settings and programs go with the box
        let cargo = folder.join("cargo").join(outside.repo.replace('/', "--"));
        let most_cache = crate::own_lane::most_cache_mb(outside.store).saturating_mul(2);
        in_bounds(outside.store, &name, &[(cargo.clone(), MOST_CARGO_MB), (outside.cache.clone(), most_cache)], say)?;
        for name in ["registry", "git"] {
            private::make_folder(&cargo.join(name)).map_err(|e| fsio::io_error(&cargo, &e))?;
        }
        let mut mounts: Vec<(PathBuf, String, &str)> = vec![
            (outside.files.to_path_buf(), checkout.clone(), "rw"),
            (outside.temporary.to_path_buf(), TEMPORARY.to_string(), "rw"),
            (seen.clone(), SEEN.to_string(), "rw"),
            (own.clone(), PROGRAMS.to_string(), "ro"),
            (own.join("sudo"), "/usr/bin/sudo".to_string(), "ro"),
            (own.join("sudo"), "/usr/local/bin/sudo".to_string(), "ro"),
            (cargo.join("registry"), format!("{HOME}/.cargo/registry"), if outside.keeps { "rw" } else { "O" }),
            (cargo.join("git"), format!("{HOME}/.cargo/git"), if outside.keeps { "rw" } else { "O" }),
        ];
        // a place reads the objects of the clone, and a worktree the repository it belongs to: by their full paths, and never written
        mounts.extend(repository_of(outside.files).into_iter().map(|path| (path.clone(), path.display().to_string(), "ro")));
        if outside.persons {
            let submodules = crate::own_lane::submodules(outside.files);
            // a folder that something is mounted on cannot be renamed: without this a job puts a repository of its own in the place of a submodule
            let above: BTreeSet<PathBuf> = submodules.iter().flat_map(|(path, _)| path.ancestors().filter(|at| !at.as_os_str().is_empty()).map(Path::to_path_buf)).collect();
            for at in above {
                // one that was never fetched is an empty folder, and stays one
                let (folder, absent) = (outside.files.join(&at), submodules.contains(&(at.clone(), false)));
                if fs::symlink_metadata(&folder).is_ok_and(|meta| !meta.is_dir()) {
                    return Err(format!("{}: a submodule belongs there, and it is no folder", folder.display()));
                }
                fs::create_dir_all(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
                mounts.push((folder, format!("{checkout}/{}", at.display()), if absent { "ro" } else { "rw" }));
            }
            mounts.push((outside.files.join(".git"), format!("{checkout}/.git"), "ro"));
            // the settings of the repository can hold a login: the box gets some that say how it is stored and nothing else
            for (number, at) in std::iter::once(PathBuf::new()).chain(submodules.into_iter().filter(|(_, there)| *there).map(|(path, _)| path)).enumerate() {
                let files = outside.files.join(&at);
                let config = own.join(format!("{number}.gitconfig"));
                private::write(&config, crate::own_lane::plain_settings(&files)).map_err(|e| fsio::io_error(&config, &e))?;
                let common = crate::own_lane::common_folder(&files).ok_or_else(|| format!("{}: its repository is not known", files.display()))?;
                let inside = common.strip_prefix(outside.files).map_or_else(|_| common.display().to_string(), |below| format!("{checkout}/{}", below.display()));
                if number > 0 {
                    mounts.push((files.join(".git"), format!("{checkout}/{}/.git", at.display()), "ro"));
                }
                mounts.push((config, format!("{inside}/config"), "ro"));
            }
        }
        mounts.extend(rustup.map(|folder| (folder, format!("{HOME}/.rustup"), "O")));
        mounts.extend(needs.node.clone().map(|folder| (folder, NODE.to_string(), "ro")));
        mounts.push((outside.cache.clone(), CACHE.to_string(), if outside.keeps { "rw" } else { "O" }));
        let mut command = podman(&folder);
        command.args(["run", "--rm", "--interactive", "--pull=never", "--log-driver=none", "--network=none", "--http-proxy=false", "--security-opt=no-new-privileges", "--cap-drop=ALL", "--cap-add=CHOWN,FOWNER,FSETID,KILL,SETGID,SETUID", "--hostname=runner"]);
        // what ends a box that nobody ends
        let limits = outside.limits;
        command.arg(format!("--timeout={}", limits.minutes * 60 + 300));
        command.args([format!("--cgroup-parent={}", own_limits::SLICE), format!("--cpus={}", limits.cpus), format!("--memory={}m", limits.memory), format!("--memory-swap={}m", limits.memory)]);
        command.args([format!("--pids-limit={}", limits.processes), format!("--ulimit=nofile={0}:{0}", limits.open), format!("--shm-size={}m", (limits.memory / 64).max(64))]);
        // when the memory of the machine runs out, the kernel ends a job before anything else
        command.args(["--oom-score-adj=1000", "--init", "--name", &name]);
        command.arg(format!("--security-opt=seccomp={}", folder.join("filter.json").display()));
        for (from, to, how) in &mounts {
            let from = from.to_str().filter(|path| !path.contains([':', ','])).ok_or_else(|| format!("{}: a path with a colon or a comma cannot be in a box", from.display()))?;
            // nothing in a folder of the machine gives other rights, and nothing there is a device
            command.args(["--volume", &format!("{from}:{to}:{how}{}", if *how == "O" { "" } else { ",nosuid,nodev" })]);
        }
        command.args([&image, &format!("{PROGRAMS}/rustc"), HOLD, &limits.text()]);
        command.args(door.and_then(|door| door.rsplit(':').next()).map(|port| [format!("{SEEN}/{SOCKET}"), port.to_string()]).into_iter().flatten());
        if let Some(door) = door {
            pass_on(&seen.join(SOCKET), door)?;
        }
        // what is there before the job writes
        let shared = if outside.keeps { vec![cargo, outside.cache.clone()] } else { Vec::new() };
        let begun = own_limits::taken(&folder, &shared, u64::MAX)?;
        let first = stand(command).inspect_err(|_| drop(gone(&folder, &name)))?;
        // the lock is the box's: a sweep of another job leaves its files alone
        std::mem::forget(held);
        let watch = own_limits::Watch::new(limits, own_limits::Writes::default(), outside.job.join("log")).into();
        let made = Sealed { first, name, folder, seen, names: Vec::new(), begin: String::new(), node: needs.node.is_some(), limits, began: Instant::now(), watch, _room: room };
        made.rest()?;
        say(&format!("the job runs in an empty Ubuntu {} of its own, made in {} s", release_of(&needs.label).folder, began.elapsed().as_secs()));
        let names = [(outside.files, checkout.as_str()), (outside.temporary, TEMPORARY), (made.seen.as_path(), SEEN)].iter().map(|(from, to)| (from.display().to_string(), (*to).to_string())).collect();
        let own = [outside.files.to_path_buf(), outside.temporary.to_path_buf(), made.seen.clone()].into_iter().chain(made.layers()?).collect();
        let writes = own_limits::Writes { boxes: made.folder.clone(), own, shared, begun };
        Ok(made.with(writes, names, Path::new(&checkout).join(outside.below).display().to_string()))
    }

    fn with(mut self, writes: own_limits::Writes, names: Vec<(String, String)>, begin: String) -> Sealed {
        let log = self.seen.with_file_name("log");
        (self.watch, self.names, self.begin) = (own_limits::Watch::new(self.limits, writes, log).into(), names, begin);
        self
    }

    /// The folders with what the job writes over the image, and over the folders that it only reads.
    fn layers(&self) -> Result<Vec<PathBuf>, String> {
        let mut command = podman(&self.folder);
        command.args(["inspect", "--format", "{{.GraphDriver.Data.UpperDir}}\n{{.StaticDir}}", &self.name]);
        let said = ask(command)?;
        let (upper, own) = said.split_once('\n').ok_or("podman does not say where the box writes")?;
        let over = fs::read_dir(Path::new(own).join("overlay")).into_iter().flatten().flatten().map(|entry| entry.path().join("upper"));
        Ok(std::iter::once(PathBuf::from(upper)).chain(over).collect())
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
        let mut command = podman(&self.folder);
        command.args(["exec", "--workdir", &self.begin]);
        let memory = (crate::compile_room::VARIABLE.to_string(), self.limits.memory.to_string());
        for (name, value) in translated(variables, &self.names, self.node).into_iter().chain([memory]) {
            // podman reads the value of a variable that is named alone: nothing of it stands in the list of the processes. Its own ones are said
            if matches!(name.as_str(), "PATH" | "HOME") {
                command.args(["--env", &format!("{name}={value}")]);
            } else {
                command.args(["--env", &name]).env(&name, value);
            }
        }
        command.args([&self.name, "/bin/bash", "-c", script]);
        command
    }

    /// Ends every program of the job, and leaves the box: called when a step was over its limit, was cancelled or lost its podman.
    pub fn end_all(&self) {
        let mut command = podman(&self.folder);
        // 1 is the init of podman and 2 the process that holds the box. First all are stopped, so that none starts another while they end
        command.args(["exec", &self.name, "/bin/bash", "-c", "for word in STOP STOP STOP KILL KILL; do for p in /proc/[0-9]*; do p=${p##*/}; [ \"$p\" -le 2 ] || [ \"$p\" = $$ ] || kill -$word \"$p\"; done; done 2> /dev/null"]);
        let _ = ask(command);
    }

    /// Stops everything in the box. Between two steps azci reads and writes files in the folders of the job: a program that still ran could put
    /// a link there between the look at a file and its opening.
    pub fn rest(&self) -> Result<(), String> {
        self.tell("pause")
    }

    /// Lets it go on: a step begins, and what earlier ones left running runs beside it.
    pub fn wake(&self) -> Result<(), String> {
        self.tell("unpause")
    }

    fn tell(&self, word: &str) -> Result<(), String> {
        let mut command = podman(&self.folder);
        command.args([word, &self.name]);
        ask(command).map(drop).map_err(|why| format!("the box of the job is gone or does not answer: {why}"))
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
        // it rests until it is gone: no program of the job runs once more
        let taken = gone(&self.folder, &self.name);
        let _ = self.first.kill();
        let _ = self.first.wait();
        // the folder of a box that stays is what tells the next job to take it away
        if taken {
            let own = self.folder.join("run").join(&self.name);
            let _ = fs::remove_dir_all(&own);
            let _ = fs::remove_file(own.with_extension("lock"));
            if let (Some(store), Some(job)) = (self.folder.parent(), self.seen.parent()) {
                cleared(store, job);
            }
        } else {
            eprintln!("AzCI: the box {} is still ending: the next job takes it away", self.name);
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
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("podman: {e}"))?;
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

/// Whether the box became what was asked for, seen from inside: a podman that leaves out a wall says nothing of it.
#[cfg(unix)]
fn closed(limits: Limits) -> Result<(), String> {
    let read = |file: &str| fs::read_to_string(file).unwrap_or_default();
    let status = read("/proc/self/status");
    let says = |name: &str| status.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(':')).map(|text| text.trim().to_string()).unwrap_or_default();
    let is = |file: &str, asked: u64| read(file).trim().parse::<u64>().is_ok_and(|number| number <= asked);
    // the time of the processors in a stretch of time: `200000 100000` is two of them
    let cpus = read("/sys/fs/cgroup/cpu.max");
    let cpus = cpus.split_whitespace().map(str::parse::<u64>).collect::<Result<Vec<_>, _>>().is_ok_and(|parts| matches!(parts[..], [quota, period] if quota <= limits.cpus * period));
    let rights = u64::from_str_radix(&says("CapBnd"), 16).unwrap_or(u64::MAX);
    let networks: Vec<String> = fs::read_dir("/sys/class/net").into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| name != "lo").collect();
    let walls = [
        (says("Seccomp") == "2", "the filter of system calls"),
        (says("NoNewPrivs") == "1", "the lock on new rights"),
        // what no job has: rights over the network, the disks, the clock, the modules, the processes and the log of the machine
        (rights & FORBIDDEN == 0, "the bound of its rights"),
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
