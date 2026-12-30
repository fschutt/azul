//! Checks the server itself: its kernel version, pending updates, a due restart, unneeded kernel modules (for example `sctp`)
//! and hardening settings. It reads as an ordinary account and changes the server in no way. A value that cannot be read is reported as unknown.

use std::{fs, path::Path, time::Duration};

use azlin_run_program::{Env, Program, Run, Time, SYSTEM};
use serde::{Deserialize, Serialize};

use crate::{files, proc::Proc};

/// What is looked at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", content = "name", rename_all = "kebab-case")]
pub enum Topic {
    Kernel,
    /// Updates that are not installed.
    UpdatesWait,
    /// The server has to start again before an update counts.
    RestartDue,
    /// A part of the kernel that is loaded when somebody asks for it.
    Module(String),
    /// A setting of the kernel.
    Setting(String),
    /// Whether this account sees the processes of the others.
    Processes,
    /// Whether this account sees the open ports.
    Ports,
    /// A file or folder of the watch that this account cannot reach.
    Closed(String),
    #[serde(other)]
    NotKnown,
}

/// How it stands.
#[must_use]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "kebab-case")]
pub enum Stands {
    Good,
    Bad { is: String, wanted: String },
    NotKnown { why: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub topic: Topic,
    pub stands: Stands,
}

impl Finding {
    /// Whether the watch misses something because of it.
    #[must_use]
    pub fn is_blind(&self) -> bool {
        match self.topic {
            Topic::Processes | Topic::Ports | Topic::Closed(_) => self.stands != Stands::Good,
            Topic::Kernel | Topic::UpdatesWait | Topic::RestartDue | Topic::Module(_) | Topic::Setting(_) | Topic::NotKnown => false,
        }
    }

    /// One line for a person.
    #[must_use]
    pub fn line(&self) -> String {
        let sign = match &self.stands {
            Stands::Good => "good",
            Stands::Bad { .. } => "BAD",
            Stands::NotKnown { .. } => "not known",
        };
        format!("{sign:<10} {}", self.words())
    }

    /// The same without the sign.
    #[must_use]
    pub fn words(&self) -> String {
        let topic = match &self.topic {
            Topic::Kernel => "kernel".to_string(),
            Topic::UpdatesWait => "updates".to_string(),
            Topic::RestartDue => "restart".to_string(),
            Topic::Module(name) => format!("kernel module {name}"),
            Topic::Setting(name) => format!("kernel setting {name}"),
            Topic::Processes => "processes of other accounts".to_string(),
            Topic::Ports => "open ports".to_string(),
            Topic::Closed(path) => path.clone(),
            Topic::NotKnown => "not known to this version".to_string(),
        };
        match &self.stands {
            Stands::Good => topic,
            Stands::Bad { is, wanted } => format!("{topic}: {is}; wanted: {wanted}"),
            Stands::NotKnown { why } => format!("{topic}: {why}"),
        }
    }
}

/// The oldest version of a line of kernels that has the fixes known on 28 December 2026.
struct Floor {
    distribution: &'static str,
    release: &'static str,
    /// The beginning of the versions of this line.
    line: [u64; 2],
    least: Line,
}

enum Line {
    /// This version and every later one.
    From([u64; 4]),
    /// This line of kernels gets no more fixes.
    Ended,
}

static FLOORS: [Floor; 4] = [
    Floor { distribution: "debian", release: "13", line: [6, 12], least: Line::From([6, 12, 122, 1]) },
    Floor { distribution: "ubuntu", release: "24.04", line: [6, 8], least: Line::From([6, 8, 0, 163]) },
    Floor { distribution: "ubuntu", release: "24.04", line: [7, 0], least: Line::From([7, 0, 0, 44]) },
    Floor { distribution: "ubuntu", release: "24.04", line: [6, 17], least: Line::Ended },
];

/// Parts of the kernel that a server of ours does not use.
static MODULES: [&str; 7] = ["algif_aead", "esp4", "esp6", "rxrpc", "sctp", "vsock", "ksmbd"];

/// A setting below `/proc/sys`, and the least value that is good.
static SETTINGS: [(&str, u64); 4] = [("kernel/io_uring_disabled", 2), ("kernel/unprivileged_bpf_disabled", 1), ("kernel/kptr_restrict", 1), ("kernel/dmesg_restrict", 1)];

/// How many updates wait, as the package manager says it.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Updates {
    Waiting(u64),
    /// No package manager that is known here, or it did not answer.
    NotSaid,
}

impl Updates {
    /// Asks apt in simulation mode (`-s`) and counts the answers. The result is as old as the last `apt-get update`.
    pub fn here() -> Updates {
        // it waits for the lock of another apt, for example that of the update at night
        let limit = Time::AtMost(Duration::from_secs(120));
        match Run::new(Program::file("/usr/bin/apt-get"), ["-s", "-q", "upgrade"], Env::ours(&[SYSTEM]), limit).plain_words().run() {
            Ok(ran) if ran.went_well() => Updates::Waiting(ran.out.text().lines().filter(|line| line.starts_with("Inst ")).map(|_| 1_u64).sum()),
            Ok(_) | Err(_) => Updates::NotSaid,
        }
    }
}

/// What the watch tells by itself: a kernel with known holes, a restart without which a fix does not count, and what this account does not see.
#[must_use]
pub fn weak(root: &Path, proc: &Path) -> Vec<Finding> {
    let found = [Finding { topic: Topic::Kernel, stands: kernel(root, proc) }, Finding { topic: Topic::RestartDue, stands: restart(root, proc) }];
    found.into_iter().filter(|finding| matches!(finding.stands, Stands::Bad { .. })).chain(seen(proc).into_iter().filter(Finding::is_blind)).collect()
}

/// Looks at the server whose files are below `root` and whose kernel speaks below `proc`.
#[must_use]
pub fn check(root: &Path, proc: &Path, updates: Updates) -> Vec<Finding> {
    let mut out = vec![Finding { topic: Topic::Kernel, stands: kernel(root, proc) }, Finding { topic: Topic::UpdatesWait, stands: waiting(updates) }, Finding { topic: Topic::RestartDue, stands: restart(root, proc) }];
    out.extend(seen(proc));
    out.extend(closed(root));
    out.extend(modules(root, proc));
    out.extend(SETTINGS.iter().map(|(name, least)| Finding { topic: Topic::Setting(name.replace('/', ".")), stands: setting(proc, name, *least) }));
    out
}

/// Whether the kernel shows this account what the watch asks for. Mounted with `hidepid=2`, `/proc` has only the processes of the account that reads it; with
/// `hidepid=1` it has the numbers of the others, and their names cannot be read. Process 1 is always there and belongs to root, so it is the one to ask for.
/// A service with `ProcSubset=pid` has no `/proc/net`, and so no ports.
fn seen(proc: &Path) -> [Finding; 2] {
    let of = |topic, stands: &dyn Fn() -> Stands| Finding { topic, stands: fs::read_dir(proc).map_or_else(|error| not_known(format!("{}: {error}", proc.display())), |_| stands()) };
    let processes = || match Proc(proc.to_path_buf()).process(1) {
        Some(_) => Stands::Good,
        None => Stands::Bad { is: "hidden, so the programs that they start are not told".to_string(), wanted: "/proc without hidepid, or this account in the group that its gid= names".to_string() },
    };
    let ports = || match fs::File::open(proc.join("net/tcp")) {
        Ok(_) => Stands::Good,
        Err(error) => Stands::Bad { is: format!("hidden, so a new one is not told ({error})"), wanted: "/proc/net".to_string() },
    };
    [of(Topic::Processes, &processes), of(Topic::Ports, &ports)]
}

/// The places of the watch that are in a folder which this account may not enter, for example the keys of root. Nobody is told when such a file changes.
fn closed(root: &Path) -> impl Iterator<Item = Finding> {
    let is_closed = |path: &Path| fs::metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied);
    let places = files::places(root, None, &[], &[]).into_iter().map(|place| place.path).filter(move |path| is_closed(path));
    places.map(|path| Finding { topic: Topic::Closed(path.display().to_string()), stands: not_known("closed to this account, so a change is not told") })
}

fn not_known(why: impl Into<String>) -> Stands {
    Stands::NotKnown { why: why.into() }
}

/// `NAME=value` or `NAME="value"` of os-release.
fn word_of(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix('=')).map(|value| value.trim_matches('"').to_string())
}

/// The numbers of the kernel that runs, as the distribution counts them: the package on Debian (`6.12.122-1`), the build on Ubuntu
/// (`6.8.0-155-generic`).
fn running(version: &str, distribution: &str) -> Option<[u64; 4]> {
    let mut words = version.split_whitespace();
    let word = match distribution {
        "debian" => {
            words.find(|word| *word == "Debian")?;
            words.next()?
        }
        _ => words.nth(2)?,
    };
    numbers(word)
}

/// The first four numbers of a version; a part that is no number ends it.
fn numbers(word: &str) -> Option<[u64; 4]> {
    let mut out = [0; 4];
    let mut count = 0;
    for part in word.split(['.', '-', '+', '~']) {
        let digits: &str = &part[..part.bytes().take_while(u8::is_ascii_digit).count()];
        if digits.is_empty() || count == 4 {
            break;
        }
        out[count] = digits.parse().ok()?;
        count += 1;
    }
    (count >= 3).then_some(out)
}

fn said(version: [u64; 4]) -> String {
    format!("{}.{}.{}-{}", version[0], version[1], version[2], version[3])
}

fn kernel(root: &Path, proc: &Path) -> Stands {
    let read = |path: &Path| fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()));
    let (release, version) = match (read(&root.join("etc/os-release")), read(&proc.join("version"))) {
        (Ok(release), Ok(version)) => (release, version),
        (Err(why), _) | (_, Err(why)) => return not_known(why),
    };
    let (Some(distribution), Some(number)) = (word_of(&release, "ID"), word_of(&release, "VERSION_ID")) else { return not_known("the distribution does not say its name") };
    let Some(runs) = running(&version, &distribution) else { return not_known("the version of the kernel cannot be read") };
    let mut lines = FLOORS.iter().filter(|floor| floor.distribution == distribution && floor.release == number).peekable();
    if lines.peek().is_none() {
        return not_known(format!("no lowest version is known for {} {}", crate::cut(&distribution, 40), crate::cut(&number, 20)));
    }
    match lines.find(|floor| floor.line == [runs[0], runs[1]]).map(|floor| &floor.least) {
        None => not_known(format!("no lowest version is known for the kernels {}.{}", runs[0], runs[1])),
        Some(Line::Ended) => Stands::Bad { is: said(runs), wanted: format!("another line: {}.{} gets no fixes any more", runs[0], runs[1]) },
        Some(Line::From(least)) if runs < *least => Stands::Bad { is: said(runs), wanted: format!("{} or later", said(*least)) },
        Some(Line::From(_)) => Stands::Good,
    }
}

fn waiting(updates: Updates) -> Stands {
    match updates {
        Updates::Waiting(0) => Stands::Good,
        Updates::Waiting(count) => Stands::Bad { is: format!("{count} wait"), wanted: "none".to_string() },
        Updates::NotSaid => not_known("the package manager did not say"),
    }
}

/// Whether a newer kernel is installed than the one that runs, or a package asked for a restart.
fn restart(root: &Path, proc: &Path) -> Stands {
    if root.join("run/reboot-required").exists() {
        return Stands::Bad { is: "a package asks for a restart".to_string(), wanted: "a restart".to_string() };
    }
    let Ok(runs) = fs::read_to_string(proc.join("sys/kernel/osrelease")) else { return not_known("the version of the kernel cannot be read") };
    let Ok(list) = fs::read_dir(root.join("boot")) else { return not_known("/boot cannot be read") };
    let mut newest: Option<([u64; 4], String)> = None;
    for entry in list {
        let Ok(entry) = entry else { return not_known("/boot cannot be read") };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(version) = name.strip_prefix("vmlinuz-") else { continue };
        if let Some(found) = numbers(version).filter(|found| newest.as_ref().is_none_or(|(held, _)| found > held)) {
            newest = Some((found, version.to_string()));
        }
    }
    match (newest, numbers(runs.trim())) {
        // a rented machine can get its kernel from outside
        (None, _) => not_known("no kernel lies in /boot"),
        (_, None) => not_known("the version of the kernel cannot be read"),
        (Some((newest, name)), Some(runs)) if newest > runs => Stands::Bad { is: format!("the kernel {} waits", crate::cut(&name, 80)), wanted: "a restart".to_string() },
        (Some(_), Some(_)) => Stands::Good,
    }
}

/// The modules that modprobe.d disables with `install NAME /bin/false`. `blacklist NAME` does not count: `modprobe NAME` would still load the module.
fn blocked(root: &Path) -> Vec<String> {
    let folders = ["etc/modprobe.d", "run/modprobe.d", "usr/lib/modprobe.d"].map(|folder| root.join(folder));
    let files = folders.iter().filter_map(|folder| fs::read_dir(folder).ok()).flatten().flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|end| end == "conf"));
    let texts = files.filter_map(|path| fs::read_to_string(path).ok());
    texts
        .flat_map(|text| {
            let of = |line: &str| match line.split_whitespace().collect::<Vec<_>>()[..] {
                ["install", name, "/bin/false" | "/bin/true" | "/usr/bin/false" | "/usr/bin/true", ..] => Some(name.replace('-', "_")),
                _ => None,
            };
            text.lines().filter_map(of).collect::<Vec<_>>()
        })
        .collect()
}

fn modules(root: &Path, proc: &Path) -> Vec<Finding> {
    let loaded = fs::read_to_string(proc.join("modules"));
    let blocked = blocked(root);
    MODULES
        .iter()
        .map(|name| {
            let is_loaded = loaded.as_ref().map(|text| text.lines().any(|line| line.split(' ').next() == Some(*name)));
            let stands = match is_loaded {
                Err(error) => not_known(format!("the list of the modules cannot be read: {error}")),
                Ok(true) => Stands::Bad { is: "loaded".to_string(), wanted: "blocked".to_string() },
                Ok(false) if blocked.iter().any(|one| one == name) => Stands::Good,
                Ok(false) => Stands::Bad { is: "not loaded, and not blocked".to_string(), wanted: "blocked".to_string() },
            };
            Finding { topic: Topic::Module((*name).to_string()), stands }
        })
        .collect()
}

fn setting(proc: &Path, name: &str, least: u64) -> Stands {
    match fs::read_to_string(proc.join("sys").join(name)).map_err(|error| error.to_string()).and_then(|text| text.trim().parse::<u64>().map_err(|error| error.to_string())) {
        Err(why) => not_known(why),
        Ok(is) if is >= least => Stands::Good,
        Ok(is) => Stands::Bad { is: is.to_string(), wanted: least.to_string() },
    }
}

#[cfg(test)]
#[path = "machine_test.rs"]
mod tests;
