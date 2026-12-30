//! The packages that cargo takes from git repositories, fetched by azci before the step, so that the step itself needs no network and no `git` for them.
//!
//! `Cargo.lock` names them: `git+https://github.com/fschutt/wasmer?rev=09723a51...#09723a51...`. cargo fetches the submodules of such a repository too, each from
//! its own address, so azci does the same, by the commit that the parent names. Each address has one repository in the store, with the asked commits and
//! without their history. For a step [`Packages::lay`] makes a folder with those that this `Cargo.lock` names, and a file `gitconfig` in which each address
//! leads to its copy:
//!
//! ```text
//! [url "file:///azci-git/wasmer-5d2c....git"]
//!     insteadOf = "https://github.com/fschutt/wasmer"
//! ```
//!
//! [`Shelf::sweep`] keeps all of them together under 4 GiB: the ones that were used longest ago go first. `retention.rs` runs it.

use std::{
    collections::BTreeMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use crate::{
    azci_json::JobRules,
    git_config::Settings,
    git_tree::{self, Module, Objects, Refused, Tree},
    git_wire::{self, plain_text, shallow_of, Address, Ask, Depth, Door, Fault, Files, Id, Judge, Login, Server, Web},
};

/// The most repositories of one `Cargo.lock`, with their submodules, and how deep a submodule lies in others.
const MOST_REPOSITORIES: usize = 200;
const DEEPEST: usize = 8;
/// The most bytes of a `Cargo.lock`.
pub const LARGEST_LOCK: u64 = 64 << 20;
/// How long azci waits for another one that fetches into the same repository.
const TURN: Duration = Duration::from_secs(900);
/// The size that the shelf stays under.
pub const MOST_KEPT: u64 = 4 << 30;
/// A repository that was used in this time stays: a run fetches all its packages first and lays them out for its step after that.
const IN_USE: Duration = Duration::from_secs(2 * 3600);

/// What one run may take for its packages.
#[derive(Clone, Debug)]
pub struct Limits {
    pub fetch: git_wire::Limits,
    pub tree: git_tree::Limits,
    /// All fetches together.
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { fetch: git_wire::Limits::default(), tree: git_tree::Limits::default(), time: Duration::from_secs(1800) }
    }
}

/// Why the packages are not there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoPackages {
    /// A line of `Cargo.lock` that names a git repository is not as cargo writes it.
    Lock(String),
    Fetch { address: String, fault: Fault },
    Refused { address: String, commit: Id, why: Refused },
    TooMany(usize),
    TooDeep { address: String, most: usize },
    TooLate(Duration),
    /// azci has no way to the internet.
    Way(String),
    /// Another azci holds the repository for too long.
    Busy(String),
    Disk { at: PathBuf, why: String },
}

impl fmt::Display for NoPackages {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoPackages::Lock(why) => write!(to, "Cargo.lock: {why}"),
            NoPackages::Fetch { address, fault } => write!(to, "{address}: {fault}"),
            NoPackages::Refused { address, commit, why } => write!(to, "{address} at {commit}: {why}"),
            NoPackages::TooMany(most) => write!(to, "Cargo.lock needs more than {most} git repositories with their submodules"),
            NoPackages::TooDeep { address, most } => write!(to, "{address} is a submodule more than {most} repositories deep"),
            NoPackages::TooLate(time) => write!(to, "the git repositories of Cargo.lock were not fetched in {} s", time.as_secs()),
            NoPackages::Way(why) => write!(to, "{why}"),
            NoPackages::Busy(address) => write!(to, "{address}: another azci is fetching it"),
            NoPackages::Disk { at, why } => write!(to, "{}: {why}", at.display()),
        }
    }
}

fn disk(at: &Path) -> impl Fn(io::Error) -> NoPackages + '_ {
    move |e| NoPackages::Disk { at: at.to_path_buf(), why: e.to_string() }
}

/// One repository at one commit.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    pub address: Address,
    pub commit: Id,
}

/// A repository that a `Cargo.lock` names, with the first crate that comes from it: `wasmer`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub krate: String,
    pub package: Package,
}

/// The git repositories that a `Cargo.lock` names, each once.
pub fn named_in(lock: &str) -> Result<Vec<Wanted>, NoPackages> {
    let mut found: Vec<Wanted> = Vec::new();
    let mut krate = "";
    for line in lock.lines() {
        // cargo writes each value on a line of its own, the name before the source, and neither has a `\`
        let value = |start: &str| line.trim().strip_prefix(start).and_then(|rest| rest.strip_suffix('"'));
        if let Some(name) = value("name = \"") {
            krate = name;
        }
        let Some(source) = value("source = \"git+") else { continue };
        let bad = |why: String| NoPackages::Lock(why);
        let (address, commit) = source.split_once('#').ok_or_else(|| bad("a git source has no commit".to_string()))?;
        let address = Address::read(address.split('?').next().unwrap_or("")).map_err(|why| bad(why.to_string()))?;
        let commit = Id::read(commit).map_err(|why| bad(why.to_string()))?;
        let package = Package { address, commit };
        if !found.iter().any(|one| one.package == package) {
            found.push(Wanted { krate: plain_text(krate.as_bytes(), 100), package });
        }
    }
    found.sort_by(|one, other| one.package.cmp(&other.package));
    Ok(found)
}

/// The repositories in the store.
#[derive(Clone, Debug)]
pub struct Shelf(PathBuf);

/// The packages of one `Cargo.lock` with their submodules, all on the shelf.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Packages {
    /// The address, its commits, and its repository on the shelf.
    pub found: BTreeMap<Address, (Vec<Id>, PathBuf)>,
    /// The submodules among them, each with the crate that needs it. `Cargo.lock` does not name them: the commit of the crate does.
    pub modules: Vec<Wanted>,
}

/// What a clean-up of the shelf did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Cleared {
    pub count: usize,
    pub bytes: u64,
    /// What should have gone and is still there, with the reason.
    pub failed: Vec<String>,
}

/// The branch that keeps a commit: cargo fetches branches, and a commit that no branch has is not among them.
fn branch(commit: Id) -> String {
    format!("refs/heads/azci-{commit}")
}

impl Shelf {
    pub fn of(store: &Path) -> Shelf {
        Shelf(store.join("git-packages"))
    }

    fn place(&self, address: &Address) -> PathBuf {
        // the whole address counts, and its last part is for the reader
        let hash = crate::dircache::hex_of(address.as_str().as_bytes());
        let name: String = address.name().chars().filter(|sign| sign.is_ascii_alphanumeric() || "-_".contains(*sign)).take(40).collect();
        self.0.join(format!("{name}-{}.git", &hash[..16]))
    }

    /// Takes the repositories that were used longest ago away until the shelf holds not more than `most` bytes. The next run that needs one fetches it
    /// again. One that was used in the last two hours stays, and one that another azci has locked too.
    pub fn sweep(&self, most: u64, now: SystemTime) -> Cleared {
        let mut cleared = Cleared::default();
        let entries = match fs::read_dir(&self.0) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return cleared,
            Err(e) => {
                cleared.failed.push(crate::fsio::io_error(&self.0, &e));
                return cleared;
            }
        };
        let mut kept: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        for entry in entries {
            let looked = entry.and_then(|entry| Ok((entry.file_type()?.is_dir(), entry.path())));
            match looked {
                Ok((true, at)) => kept.push((last_use(&at), crate::own_lane::bytes_of(&at), at)),
                // the lock files, which are empty
                Ok((false, _)) => {}
                Err(e) => cleared.failed.push(crate::fsio::io_error(&self.0, &e)),
            }
        }
        kept.sort();
        let mut total: u64 = kept.iter().map(|(_, bytes, _)| bytes).sum();
        for (_, bytes, at) in kept {
            // what an interrupted clean-up left goes at any size
            if total <= most && !is_going(&at) {
                continue;
            }
            match take_away(&at, now) {
                Ok(Taken::Gone) => {
                    total = total.saturating_sub(bytes);
                    cleared.count += 1;
                    cleared.bytes += bytes;
                }
                Ok(Taken::InUse) => {}
                Err(why) => cleared.failed.push(why),
            }
        }
        cleared
    }

    /// Fetches what is missing of these packages and of their submodules. Whatever is here already needs no server.
    pub fn bring(&self, web: &dyn Web, login: &dyn Fn(&Address) -> Login, hosts: Judge, wanted: &[Wanted], limits: &Limits, say: &dyn Fn(&str)) -> Result<Packages, NoPackages> {
        crate::private::make_folder(&self.0).map_err(disk(&self.0))?;
        let until = Instant::now() + limits.time;
        let mut packages = Packages::default();
        let mut open: Vec<(Wanted, usize)> = wanted.iter().cloned().map(|one| (one, 0)).collect();
        let mut count = 0;
        while let Some((Wanted { krate, package }, depth)) = open.pop() {
            let entry = packages.found.entry(package.address.clone()).or_insert_with(|| (Vec::new(), self.place(&package.address)));
            if entry.0.contains(&package.commit) {
                continue;
            }
            entry.0.push(package.commit);
            count += 1;
            if count > MOST_REPOSITORIES {
                return Err(NoPackages::TooMany(MOST_REPOSITORIES));
            }
            if depth > DEEPEST {
                return Err(NoPackages::TooDeep { address: package.address.to_string(), most: DEEPEST });
            }
            let left = until.checked_duration_since(Instant::now()).ok_or(NoPackages::TooLate(limits.time))?;
            let fetch = git_wire::Limits { time: limits.fetch.time.min(left), ..limits.fetch.clone() };
            let tree = git_tree::Limits { time: limits.tree.time.min(left), ..limits.tree.clone() };
            for module in self.one(web, login, hosts, &package, &Limits { fetch, tree, time: left }, say)? {
                let module = Wanted { krate: krate.clone(), package: Package { address: module.address, commit: module.commit } };
                if !packages.modules.contains(&module) {
                    packages.modules.push(module.clone());
                }
                open.push((module, depth + 1));
            }
        }
        packages.found.values_mut().for_each(|(commits, _)| commits.sort());
        packages.modules.sort_by(|one, other| (&one.krate, &one.package).cmp(&(&other.krate, &other.package)));
        Ok(packages)
    }

    /// One package: its submodules.
    fn one(&self, web: &dyn Web, login: &dyn Fn(&Address) -> Login, hosts: Judge, package: &Package, limits: &Limits, say: &dyn Fn(&str)) -> Result<Vec<Module>, NoPackages> {
        let Package { address, commit } = package;
        let place = self.place(address);
        let lock = place.with_extension("lock");
        let turn = crate::fsio::lock_file_for(&lock, TURN).map_err(|why| NoPackages::Disk { at: lock.clone(), why })?;
        let _turn = turn.ok_or_else(|| NoPackages::Busy(address.to_string()))?;
        let failed = |fault| NoPackages::Fetch { address: address.to_string(), fault };
        made(&place)?;
        used_now(&place)?;
        let kept = place.join(branch(*commit));
        // a branch stands only for a commit that was judged with all its files
        if !kept.is_file() {
            say(&format!("fetching {address} at {commit}"));
            let login = login(address);
            let server = Server::meet(web, address, &login, hosts, &limits.fetch).map_err(failed)?;
            let ask = Ask { wants: vec![*commit], haves: held(&place)?, shallow: shallow_of(&place).map_err(failed)?, depth: Depth::One, files: Files::All };
            let got = server.fetch(&ask, &place).map_err(failed)?;
            say(&format!("fetched {address}: {} objects", got.objects));
        }
        let refused = |why| NoPackages::Refused { address: address.to_string(), commit: *commit, why };
        let objects = Objects::at(&place.join("objects"), limits.fetch.object).map_err(disk(&place))?;
        let tree = Tree::of(&objects, *commit, &limits.tree).map_err(refused)?;
        let modules = git_tree::modules(&objects, &tree, address).map_err(refused)?;
        if !kept.is_file() {
            crate::fsio::write_whole(&kept, format!("{commit}\n")).map_err(|why| NoPackages::Disk { at: kept.clone(), why })?;
        }
        Ok(modules)
    }
}

/// Whether a repository of the shelf went.
enum Taken {
    Gone,
    InUse,
}

/// The ending of a repository that is being removed. It has this name first, so one that is only half there is never taken for a whole one.
static GOING: &str = "going";

fn is_going(at: &Path) -> bool {
    at.extension().is_some_and(|ending| ending == GOING)
}

/// Whether an interrupted clean-up left something at this name.
fn is_going_there(going: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(going) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(crate::fsio::io_error(going, &e)),
    }
}

/// Removes a repository of the shelf, if nobody uses it.
fn take_away(at: &Path, now: SystemTime) -> Result<Taken, String> {
    // held to the end: whoever wants to fetch into this repository waits until it is gone
    let Some(_turn) = crate::fsio::lock_file(&at.with_extension("lock"))? else { return Ok(Taken::InUse) };
    let failed = |at: &Path, e: io::Error| crate::fsio::io_error(at, &e);
    if is_going(at) {
        return fs::remove_dir_all(at).map(|()| Taken::Gone).map_err(|e| failed(at, e));
    }
    // looked at again with the lock: a run may have used it since the list was made. A time that is still to come counts as now
    if now.duration_since(last_use(at)).map_or(true, |unused| unused < IN_USE) {
        return Ok(Taken::InUse);
    }
    let going = at.with_extension(GOING);
    if is_going_there(&going)? {
        fs::remove_dir_all(&going).map_err(|e| failed(&going, e))?;
    }
    fs::rename(at, &going).map_err(|e| failed(at, e))?;
    fs::remove_dir_all(&going).map(|()| Taken::Gone).map_err(|e| failed(&going, e))
}

/// Notes the use of a repository: the time of its file `HEAD`.
fn used_now(place: &Path) -> Result<(), NoPackages> {
    let head = place.join("HEAD");
    fs::OpenOptions::new().append(true).open(&head).and_then(|file| file.set_modified(SystemTime::now())).map_err(disk(&head))
}

/// When a repository was used last. One without `HEAD` is one whose making was interrupted: it goes first.
fn last_use(place: &Path) -> SystemTime {
    fs::symlink_metadata(place.join("HEAD")).and_then(|meta| meta.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The commits that a repository of the shelf keeps.
fn held(place: &Path) -> Result<Vec<Id>, NoPackages> {
    let heads = place.join("refs/heads");
    let mut found = Vec::new();
    for entry in fs::read_dir(&heads).map_err(disk(&heads))? {
        let name = entry.map_err(disk(&heads))?.file_name();
        found.extend(name.to_str().and_then(|name| name.strip_prefix("azci-")).and_then(|id| Id::read(id).ok()));
    }
    found.sort();
    Ok(found)
}

/// Makes an empty repository, where there is none. The file `HEAD` comes last: a folder without it is one whose making was interrupted.
fn made(place: &Path) -> Result<(), NoPackages> {
    if place.join("HEAD").is_file() {
        return Ok(());
    }
    for folder in ["objects/info", "objects/pack", "refs/heads", "refs/tags"] {
        let folder = place.join(folder);
        fs::create_dir_all(&folder).map_err(disk(&folder))?;
    }
    let write = |name: &str, text: &str| {
        let file = place.join(name);
        crate::fsio::write_whole(&file, text).map_err(|why| NoPackages::Disk { at: file.clone(), why })
    };
    write("config", "[core]\n\trepositoryformatversion = 0\n\tbare = true\n")?;
    write("HEAD", "ref: refs/heads/main\n")
}

/// The name of the settings in the folder of a step.
pub static SETTINGS: &str = "gitconfig";

impl Packages {
    /// Makes the folder `to` for one step. `shown` is where the step sees it: `/azci-git`. The packs are second names of the files on the shelf, so the step
    /// gets the folder read-only.
    pub fn lay(&self, to: &Path, shown: &str) -> Result<(), NoPackages> {
        crate::private::make_folder(to).map_err(disk(to))?;
        let mut settings = Settings::default();
        for (address, (commits, from)) in &self.found {
            let name = from.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let own = to.join(&name);
            made(&own)?;
            let packs = from.join("objects/pack");
            for entry in fs::read_dir(&packs).map_err(disk(&packs))? {
                let file = entry.map_err(disk(&packs))?.path();
                if !file.extension().is_some_and(|ending| ending == "pack" || ending == "idx") {
                    continue;
                }
                let second = own.join("objects/pack").join(file.file_name().unwrap_or_default());
                if !second.is_file() && fs::hard_link(&file, &second).is_err() {
                    // another disk, or one without second names
                    fs::copy(&file, &second).map_err(disk(&second))?;
                }
            }
            let cut = from.join("shallow");
            if cut.is_file() {
                fs::copy(&cut, own.join("shallow")).map_err(disk(&cut))?;
            }
            for commit in commits {
                let file = own.join(branch(*commit));
                fs::write(&file, format!("{commit}\n")).map_err(disk(&file))?;
            }
            if let Some(commit) = commits.first() {
                let head = own.join("HEAD");
                fs::write(&head, format!("ref: {}\n", branch(*commit))).map_err(disk(&head))?;
            }
            settings.put("url", Some(&format!("file://{}/{name}", shown.trim_end_matches('/'))), "insteadOf", address.as_str());
        }
        let file = to.join(SETTINGS);
        fs::write(&file, settings.written()).map_err(disk(&file))
    }
}

/// The variable by which the cargo of the store finds the copies, and only it: a `git clone` of the same address in the same step goes to the server.
static VARIABLE: &str = "CARGO_GIT_COPIES";
/// The folder of the copies in the folder of a run.
static FOLDER: &str = "git"; // git: the name of a folder and not of a program

/// The way of one job to the packages of its `Cargo.lock`, by the rules that count for the job.
#[derive(Debug)]
pub struct Way {
    /// The folder of the store.
    pub store: PathBuf,
    pub rules: JobRules,
    /// The hosts that the owner has approved an older key exchange for.
    pub classical: Vec<String>,
}

impl Way {
    fn brought(&self, work: &Path) -> Result<Packages, NoPackages> {
        // a step can have made the file: a link in it is not followed
        let lock = crate::fsio::read_inside(work, "Cargo.lock", LARGEST_LOCK).map_err(|why| NoPackages::Lock(plain_text(why.as_bytes(), 300)))?;
        let wanted = named_in(lock.as_deref().unwrap_or(""))?;
        if wanted.is_empty() {
            return Ok(Packages::default());
        }
        let web = crate::door_out::Web::new(&self.classical).map_err(NoPackages::Way)?;
        let hosts = |host: &str| if self.rules.opens(host) { Door::Open } else { Door::Closed };
        Shelf::of(&self.store).bring(&web, &|_| Login::Nobody, &hosts, &wanted, &Limits::default(), &|line| crate::say(line))
    }

    /// The packages that the `Cargo.lock` of `work` names, laid below `folder`, the folder of this run: the variables that lead cargo there, and what there
    /// is to say. Without them the step runs too, and cargo says what it lacks.
    pub fn before_step(&self, work: &Path, folder: &Path) -> (Vec<(String, String)>, Vec<String>) {
        let to = folder.join(FOLDER);
        let laid = self.brought(work).and_then(|packages| {
            if packages.found.is_empty() {
                return Ok((Vec::new(), Vec::new()));
            }
            packages.lay(&to, &format!("{}/{FOLDER}", crate::cache_seed::GUEST_SEED))?;
            let modules = packages.modules.iter().map(|Wanted { krate, package }| format!("{krate} has the submodule {} at {}", package.address, package.commit));
            Ok((vec![(VARIABLE.to_string(), to.display().to_string())], modules.collect()))
        });
        let left_out = other_locks(work).into_iter().map(|name| format!("{name} names git packages too: azci brings only those of the Cargo.lock at the top"));
        match laid {
            Ok((variables, modules)) => (variables, modules.into_iter().chain(left_out).collect()),
            Err(why) => (Vec::new(), std::iter::once(format!("the git packages of Cargo.lock are not here: {why}")).chain(left_out).collect()),
        }
    }
}

/// How far the search for other `Cargo.lock` files goes: entries of folders, and folders in each other.
const MOST_SEEN: usize = 200_000;
const DEEPEST_LOCK: usize = 8;

/// The `Cargo.lock` files below the top of `work` that name a git repository, for a sentence about them. No link is followed.
fn other_locks(work: &Path) -> Vec<String> {
    let (mut found, mut seen) = (Vec::new(), 0);
    let mut open = vec![(String::new(), 0)];
    while let Some((folder, depth)) = open.pop() {
        // a folder that cannot be read has no lock file that a step could use
        for entry in fs::read_dir(work.join(&folder)).into_iter().flatten().flatten() {
            seen += 1;
            if seen > MOST_SEEN {
                return found;
            }
            let (Ok(kind), Ok(name)) = (entry.file_type(), entry.file_name().into_string()) else { continue };
            let path = if folder.is_empty() { name.clone() } else { format!("{folder}/{name}") };
            if kind.is_dir() && depth < DEEPEST_LOCK && !name.starts_with('.') && !["target", "node_modules"].contains(&name.as_str()) {
                open.push((path, depth + 1));
            } else if kind.is_file() && name == "Cargo.lock" && depth > 0 {
                let text = crate::fsio::read_inside(work, &path, LARGEST_LOCK).ok().flatten().unwrap_or_default();
                if text.lines().any(|line| line.trim().starts_with("source = \"git+")) {
                    found.push(path);
                }
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
#[path = "git_packages_test.rs"]
mod tests;
