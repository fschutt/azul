//! The box of a program of the list of this node: the step `@linux PROGRAM WORDS` (`native_linux.rs`).
//!
//! The walls are those of every native job (`own_jail.rs`). What stands inside is different: the box of a job has an Ubuntu of its own, and this one has the
//! programs of this machine, because the person allowed one of them. The program gets:
//!
//! - the files of its job, to write;
//! - `/usr` with its libraries and data, and a few parts of `/etc`, to read ([`own_sources::OF_SYSTEM`]). Example: `qemu-system-x86_64` finds its firmware in
//!   `/usr/share`, and `~/.ssh`, `/etc/shadow` and the folder of azci have no name in the box;
//! - an empty home, and the limits of a small box;
//! - what the person named on the line of the list, and no more ([`Beside`]): `kvm`, `host=static.crates.io`, `memory=8192`.
//!
//! A program that lies outside of `/usr` comes alone, as one file. Two are more than a file: `cargo` of rustup, which gets the toolchains of the person to
//! read, and the pinned Node of azci, which gets its folder.
//!
//! What the program leaves running ends with the box, and what it wrote outside of the files of the job goes with it.
//!
//! Known gap: a machine that mounts a disk of its own at a place below `/usr`, for example at `/usr/local`, gets no such box. The kernel lets nobody show the
//! folder above without that disk, and the step says so.

use super::*;
use crate::native_linux::{self, Beside};

/// The image in which the locks of this machine are tried when no job has done it since it started.
const LABEL: &str = "ubuntu-24.04";
/// Where azci is in this box. The folder of the other boxes lies in `/usr`, which is the machine's here.
const OURS: &str = "/opt/azci";
/// The accounts that the box knows: the job is the first one, and what belongs to anybody outside looks as if it belonged to the second.
static ACCOUNTS: [(&str, &str); 2] = [("passwd", "root:x:0:0:root:/root:/bin/sh\nnobody:x:65534:65534:nobody:/:/bin/false\n"), ("group", "root:x:0:\nnogroup:x:65534:\n")];

/// A program of the list, and the job that starts it.
pub struct Program<'a> {
    pub store: &'a Path,
    /// The folder of the job.
    pub job: &'a Path,
    /// The files of the job, below it.
    pub work: &'a Path,
    /// `owner/name`
    pub repo: &'a str,
    /// Its name on the list, and the file.
    pub name: &'a str,
    pub path: &'a Path,
    pub beside: &'a [Beside],
    /// Whether the job was cancelled, asked while it waits for room.
    pub stop: &'a dyn Fn() -> bool,
}

/// What a program needs beside its own file.
enum With {
    /// It is one of the system, which the box shows.
    System,
    /// One file.
    Nothing,
    /// The proxies of rustup: `cargo`, `rustc`.
    Rustup(Rustup),
    /// The pinned Node, in this folder.
    Node(PathBuf),
}

impl With {
    fn of(program: &Program<'_>, guarded: &Private) -> Result<With, NoBox> {
        let above = |levels: usize| program.path.ancestors().nth(levels).map(Path::to_path_buf).unwrap_or_default();
        if let Some(rustup) = native_linux::rustup_home(program.path) {
            let found = guarded.rustup(&rustup, &above(2))?;
            return found.map(With::Rustup).ok_or_else(|| format!("{}: this rustup has no toolchains", program.path.display()).into());
        }
        if program.name == native_linux::OWN_NODE {
            return Ok(With::Node(above(2)));
        }
        Ok(if own_sources::OF_SYSTEM.iter().any(|of| program.path.starts_with(of)) { With::System } else { With::Nothing })
    }

    /// The path of the program inside.
    fn inside(&self, path: &Path) -> String {
        match self {
            With::System | With::Nothing => path.display().to_string(),
            With::Rustup(_) => format!("{OURS}/rust/rustup"),
            With::Node(_) => format!("{NODE}/bin/node"),
        }
    }

    /// The folders of the box for it: where they come from and what they are called inside.
    fn folders(&self, path: &Path) -> Vec<(Source, String, How)> {
        match self {
            With::System => Vec::new(),
            With::Nothing => vec![(Source::Program(path.to_path_buf()), path.display().to_string(), How::Read)],
            // rustup writes beside its settings and its toolchains: that goes with the box
            With::Rustup(rustup) => vec![(Source::Own("rustup"), format!("{HOME}/.rustup"), How::Over), (Source::Toolchains(rustup.toolchains.clone()), format!("{HOME}/.rustup/toolchains"), How::Over)],
            With::Node(folder) => vec![(Source::Node(folder.clone()), NODE.to_string(), How::Read)],
        }
    }

    fn variables(&self) -> Vec<(&'static str, String)> {
        const PATH: &str = "/usr/local/bin:/usr/bin:/bin";
        let mut variables = vec![("HOME", HOME.to_string()), ("TMPDIR", "/tmp".to_string()), ("LANG", "C.UTF-8".to_string()), ("TERM", "dumb".to_string())];
        match self {
            With::System | With::Nothing => variables.push(("PATH", PATH.to_string())),
            // a cargo that builds starts rustc by its name
            With::Rustup(_) => variables.extend([("PATH", format!("{OURS}/rust:{PATH}")), ("CARGO_HOME", format!("{HOME}/.cargo")), ("RUSTUP_HOME", format!("{HOME}/.rustup"))]),
            With::Node(_) => variables.push(("PATH", format!("{NODE}/bin:{PATH}"))),
        }
        variables
    }
}

/// The limits of the box: the usual ones, and what the person named instead of them, within what the machine gives.
fn limits_of(beside: &[Beside]) -> Result<Limits, String> {
    let sizes: Vec<&str> = beside
        .iter()
        .filter_map(|one| match one {
            Beside::Size(text) => Some(text.as_str()),
            Beside::Kvm | Beside::Host(_) => None,
        })
        .collect();
    Limits::here(Limits::small().with(&sizes.join(" "))?)
}

/// The lowest layer of the box: a few empty folders, the accounts, and the links that the root of this machine has (`/bin` to `/usr/bin`).
fn lowest(own: &Path, links: &[(&str, PathBuf)]) -> Result<PathBuf, NoBox> {
    let base = own.join("base");
    for folder in ["etc", "root", "tmp", "run", "var/tmp"] {
        let folder = base.join(folder);
        private::make_folder(&folder).map_err(|e| fsio::io_error(&folder, &e))?;
    }
    for (file, text) in ACCOUNTS {
        let file = base.join("etc").join(file);
        fs::write(&file, text).map_err(|e| fsio::io_error(&file, &e))?;
    }
    #[cfg(unix)]
    for (at, to) in links {
        let at = base.join(at.trim_start_matches('/'));
        at.parent().map_or(Ok(()), private::make_folder).and_then(|()| std::os::unix::fs::symlink(to, &at)).map_err(|e| fsio::io_error(&at, &e))?;
    }
    #[cfg(not(unix))]
    let _ = links;
    open_to_read(&[base.clone(), base.join("etc")])?;
    Ok(base)
}

/// The box of one program. The program and all that it started end when this is dropped.
pub struct Standing {
    sealed: Sealed,
    program: String,
    variables: Vec<(String, String)>,
    /// The only way out of the box, when the person named a host. It closes after the box is gone.
    _door: Option<crate::door::Door>,
}

impl Standing {
    /// Makes the box and waits until it stands.
    ///
    /// # Errors
    ///
    /// This machine cannot make it, or its locks were not tried or did not hold, or there is no room for it.
    pub fn up(program: &Program<'_>, say: &mut dyn FnMut(&str)) -> Result<Standing, NoBox> {
        possible(program.store)?;
        crate::lock_try::before_a_job(program.store, LABEL, program.stop, say)?;
        let guarded = Private::of(program.store);
        guarded.store(program.store)?;
        for part in [FOLDER, "jobs"].map(|name| program.store.join(name)).iter().filter(|part| fs::symlink_metadata(part).is_ok()) {
            guarded.store(part)?;
        }
        let files = canonical(program.work)?;
        let with = With::of(program, &guarded)?;
        let limits = limits_of(program.beside)?;
        let folder = program.store.join(FOLDER);
        let runs = folder.join("run");
        private::make_folder(&runs).map_err(|e| fsio::io_error(&runs, &e))?;
        sweep(&folder);
        own_limits::disk_has_room(&folder, limits, &files)?;
        let name = name_of(program.job);
        let room = own_limits::room(&folder.join("room"), &name, limits, own_limits::For::Person, program.stop, say)?;
        let began = Instant::now();
        let own = runs.join(&name);
        let held = fsio::lock_file(&own.with_extension("lock"))?.ok_or("the job has a box already")?;
        let seen = program.job.join("seen");
        for folder in [&seen, &own] {
            private::make_folder(folder).map_err(|e| fsio::io_error(folder, &e))?;
        }
        let own = canonical(&own)?;
        let rustup = match &with {
            With::Rustup(rustup) => {
                let folder = own.join("rustup");
                private::make_folder(&folder).and_then(|()| private::write(&folder.join("settings.toml"), &rustup.settings)).map_err(|e| fsio::io_error(&folder, &e))?;
                Some(&rustup.program)
            }
            With::System | With::Nothing | With::Node(_) => None,
        };
        own_programs(&own.join("programs"), rustup)?;
        let (mut mounts, mut links) = (Vec::new(), Vec::new());
        for path in own_sources::OF_SYSTEM {
            match guarded.system(path)? {
                OfSystem::Absent => {}
                OfSystem::Mount(mount) => mounts.push(mount),
                OfSystem::Link(to) => links.push((path, to)),
            }
        }
        let checkout = checkout_of(program.repo);
        // the last three are folders of cargo and of the workflow, which this box does not have: no source below names them
        let sources = Sources { private: &guarded, files: &files, whose: Whose::Azci, own: &own, seen: &seen, temporary: &own, cargo: &own, cache: &own };
        let folders = [(Source::Checkout(PathBuf::new()), checkout.clone(), How::Write), (Source::Seen, SEEN.to_string(), How::Write)];
        for (source, to, how) in folders.into_iter().chain(with.folders(program.path)) {
            mounts.push(sources.mount(&source, &to, how)?);
        }
        let hosts: Vec<&str> = program
            .beside
            .iter()
            .filter_map(|one| match one {
                Beside::Host(host) => Some(host.as_str()),
                Beside::Kvm | Beside::Size(_) => None,
            })
            .collect();
        let (door, proxies) = if hosts.is_empty() {
            (None, Vec::new())
        } else {
            let (door, proxies) = crate::door_guest::for_hosts(&format!("the program {}", program.name), &hosts, limits.minutes * 60)?;
            (Some(door), proxies)
        };
        let kvm = if program.beside.contains(&Beside::Kvm) { own_jail::Kvm::Open } else { own_jail::Kvm::Closed };
        let shape = Shape { programs: OURS, handlers: own_jail::Handlers::Empty, kvm };
        let address = door.as_ref().map(|door| door.address().to_string());
        let raised = Raised::up(&name, &own, vec![lowest(&own, &links)?], mounts, limits, shape, address.as_deref().map(|address| (seen.as_path(), address)))?;
        // the lock is the box's: a sweep of another job leaves its files alone
        std::mem::forget(held);
        let watch = own_limits::Watch::new(limits, own_limits::Writes::default(), program.job.join("log")).into();
        let sealed = Sealed { raised, seen, names: Vec::new(), begin: String::new(), node: false, limits, began: Instant::now(), made: began.elapsed(), repositories: BTreeMap::new(), watch, _room: room };
        sealed.raised.rest().map_err(NoBox::Lost)?;
        match sealed.raised.under {
            Under::Landlock { .. } => {}
            Under::Nothing(lack) => say(&format!("the box has no Landlock: {lack}")),
        }
        let own = [files, sealed.seen.clone()].into_iter().chain(sealed.raised.writes()).collect();
        let writes = own_limits::Writes { boxes: folder, own, ..own_limits::Writes::default() };
        say(&format!("the program runs in a box of its own, made in {} s. {}", sealed.made.as_secs(), native_linux::handed(program.beside)));
        let locks = crate::lock_told::Locks::native(program.store);
        say(&locks.line());
        if let Err(why) = locks.keep(program.job) {
            say(&format!("the page of this job does not show its locks: {why}"));
        }
        Ok(Standing {
            sealed: sealed.with(writes, Vec::new(), checkout),
            program: with.inside(program.path),
            variables: with.variables().into_iter().map(|(name, value)| (name.to_string(), value)).chain(proxies).collect(),
            _door: door,
        })
    }

    /// The step that starts the program under the name `name`, with these words, in the folder with the files of the job.
    pub fn step(&self, name: &str, words: &[String]) -> Step {
        let words = std::iter::once(&self.program).chain(words).cloned().collect();
        self.sealed.raised.step(own_jail::Step { words, name: Some(name.to_string()), variables: self.variables.clone(), folder: self.sealed.begin.clone(), most: most_printed(self.sealed.limits) })
    }

    /// Runs it for at most `limit`; `stop` is asked while it runs.
    pub fn run(&self, step: Step, limit: Duration, stop: &dyn Fn() -> bool) -> BoxEnd {
        self.sealed.run(step, limit, &mut |_| {}, stop)
    }
}

#[cfg(all(test, unix))]
#[path = "own_box_listed_test.rs"]
mod tests;
