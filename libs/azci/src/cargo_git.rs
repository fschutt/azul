//! Rust packages that come from a git repository, against the cargo of the WASM lane.
//!
//! A `Cargo.toml` can take a package from git: `pptx-model = { git = "https://github.com/...", rev = "..." }`. `Cargo.lock` then has
//! `source = "git+https://github.com/...?rev=...#COMMIT"`. cargo reads the packages of the whole workspace before it builds the first one, so
//! `cargo check -p a` needs the repository too when only `b` uses it. The cargo of the store refuses to fetch from git, so every such command
//! ends with an error in a WASM job, and `azci check` sends the job to a native node.

use std::{
    collections::{BTreeMap, HashMap},
    fmt,
    path::{Component, Path, PathBuf},
    rc::Rc,
};

use crate::shell::Command;

/// The most bytes of a `Cargo.lock` that is read.
const MOST_LOCK: u64 = 16 << 20;
/// In so many folders of a checkout a `Cargo.lock` is looked for.
const MOST_FOLDERS: usize = 5_000;
/// No system opens a longer path.
const LONGEST_PATH: usize = 4_096;
/// The most repositories that are named for one command.
const MOST_REPOSITORIES: usize = 8;

/// The subcommands that read every package of the workspace. `cargo fmt` and `cargo new` do not.
static READS_PACKAGES: [&str; 24] = [
    "build", "b", "check", "c", "clippy", "doc", "d", "run", "r", "test", "t", "bench", "fix", "rustc", "rustdoc", "fetch", "metadata", "tree",
    "vendor", "package", "publish", "update", "generate-lockfile", "pkgid",
];

/// A commit of a git repository that a `Cargo.lock` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// The address as it stands in the file, without `?rev=...` and the commit. A login in it is still there: a caller that shows it takes it out.
    pub address: String,
    /// The whole id of the commit, in small letters.
    pub commit: String,
    /// The first of the packages that need it, by name.
    pub package: String,
}

/// Why the git repositories of a `Cargo.lock` are not known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoLock {
    /// The file is there and gives no text, with the reason: a link, a folder, too large, not allowed.
    NotRead(String),
    /// The file is not TOML, with the reason of the reader.
    NotToml(String),
    /// A package from git without the whole id of its commit.
    NoCommit { package: String },
}

impl fmt::Display for NoLock {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoLock::NotRead(why) | NoLock::NotToml(why) => write!(to, "it cannot be read: {why}"),
            NoLock::NoCommit { package } => write!(to, "the package {package} comes from git, and the whole id of its commit is missing"),
        }
    }
}

/// A git repository that packages of a `Cargo.lock` come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repository {
    /// The address, without a login and without the commit.
    pub address: String,
    /// The first of its packages, by name.
    pub package: String,
    /// How many packages come from it.
    pub packages: usize,
}

/// Where a step stands when it starts cargo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Folder {
    /// Below the checkout; empty for the checkout itself.
    At(PathBuf),
    /// Made up while the step runs, or outside of the checkout.
    NotKnown,
}

impl Default for Folder {
    fn default() -> Folder {
        Folder::At(PathBuf::new())
    }
}

impl Folder {
    /// The folder after `cd to`, or the one of a `working-directory`.
    pub fn enter(&self, to: &str) -> Folder {
        let Folder::At(here) = self else { return Folder::NotKnown };
        if to.is_empty() || to.starts_with(['-', '~']) || to.contains(['$', '`', '*', '\\']) {
            return Folder::NotKnown;
        }
        let mut folder = here.clone();
        for part in Path::new(to).components() {
            match part {
                Component::CurDir => {}
                Component::Normal(name) => folder.push(name),
                Component::ParentDir if folder.pop() => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Folder::NotKnown,
            }
        }
        if folder.as_os_str().len() > LONGEST_PATH { Folder::NotKnown } else { Folder::At(folder) }
    }
}

/// The repositories that the packages of a folder come from, or the name of the `Cargo.lock` that says nothing.
type Found = Rc<Result<Vec<Repository>, String>>;

/// What the `Cargo.lock` files of a checkout say, by the folder of the package. A script can start cargo in each of its lines: a file is read once.
#[derive(Default)]
pub struct Locks {
    known: HashMap<PathBuf, Found>,
}

impl Locks {
    /// The repositories that `command` needs, by the `Cargo.lock` next to its package or in a folder above it. The error names the file that says
    /// nothing.
    pub fn needed(&mut self, root: &Path, folder: &Folder, command: &Command, sub: &str) -> Result<Vec<Repository>, String> {
        if !READS_PACKAGES.contains(&sub) {
            return Ok(Vec::new());
        }
        let folder = match manifest_path(command) {
            Some(file) => folder.enter(file.strip_suffix("Cargo.toml").map_or(file, |folder| if folder.is_empty() { "." } else { folder })),
            None => folder.clone(),
        };
        let Folder::At(folder) = folder else { return Ok(Vec::new()) };
        self.above(root, &folder).as_ref().clone()
    }

    /// As [`lock_above`], with what is known of the folders on the way.
    fn above(&mut self, root: &Path, folder: &Path) -> Found {
        let named = |file: &Path, why: &NoLock| format!("{}: {why}", file.display());
        let mut passed = Vec::new();
        let mut found = None;
        for at in folder.ancestors() {
            if let Some(known) = self.known.get(at) {
                found = Some(known.clone());
                break;
            }
            if self.known.len() + passed.len() >= MOST_FOLDERS {
                return Rc::new(Err(format!("the commands of cargo stand in more than {MOST_FOLDERS} folders")));
            }
            passed.push(at.to_path_buf());
            found = match lock_in(root, at) {
                Ok(None) => continue,
                Ok(Some((file, text))) => Some(Rc::new(of_lock(&text).map_err(|why| named(&file, &why)))),
                Err((file, why)) => Some(Rc::new(Err(named(&file, &why)))),
            };
            break;
        }
        let found = found.unwrap_or_else(|| Rc::new(Ok(Vec::new())));
        self.known.extend(passed.into_iter().map(|at| (at, found.clone())));
        found
    }
}

/// The `Cargo.lock` of this one folder.
fn lock_in(root: &Path, folder: &Path) -> Result<Option<(PathBuf, String)>, (PathBuf, NoLock)> {
    let file = folder.join("Cargo.lock");
    match crate::fsio::read_inside(root, &file.to_string_lossy(), MOST_LOCK) {
        Ok(text) => Ok(text.map(|text| (file, text))),
        Err(why) => Err((file, NoLock::NotRead(why))),
    }
}

/// The `Cargo.lock` that counts for a package in `folder` of the checkout `root`, and its text: the one in this folder, else the next one above it.
/// `None`: there is none. One that cannot be read is an error with its name, and the next one above does not take its place.
pub fn lock_above(root: &Path, folder: &Path) -> Result<Option<(PathBuf, String)>, (PathBuf, NoLock)> {
    folder.ancestors().map(|at| lock_in(root, at)).find(|found| !matches!(found, Ok(None))).unwrap_or(Ok(None))
}

fn manifest_path(command: &Command) -> Option<&str> {
    let mut words = command.args.iter().map(String::as_str).take_while(|word| *word != "--");
    while let Some(word) = words.next() {
        if word == "--manifest-path" {
            return words.next();
        }
        if let Some(value) = word.strip_prefix("--manifest-path=") {
            return Some(value);
        }
    }
    None
}

/// Every git commit that a `Cargo.lock` names, once for each address and commit, in their order.
pub fn sources(text: &str) -> Result<Vec<Source>, NoLock> {
    let table = table_of(text)?;
    let mut found: BTreeMap<(&str, String), &str> = BTreeMap::new();
    for (package, address, commit) in from_git(&table) {
        let whole = |id: &&str| matches!(id.len(), 40 | 64) && id.bytes().all(|sign| sign.is_ascii_hexdigit());
        let commit = commit.filter(whole).ok_or_else(|| NoLock::NoCommit { package: package.to_string() })?;
        let first = found.entry((address, commit.to_ascii_lowercase())).or_insert(package);
        *first = package.min(*first);
    }
    Ok(found.into_iter().map(|((address, commit), package)| Source { address: address.to_string(), commit, package: package.to_string() }).collect())
}

/// The git repositories of a `Cargo.lock`, in the order of their addresses, for a sentence: without logins, and not more than fit into one.
pub fn of_lock(text: &str) -> Result<Vec<Repository>, NoLock> {
    let table = table_of(text)?;
    let mut found: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (package, address, _) in from_git(&table) {
        found.entry(crate::ci_watch::without_login(address)).or_default().push(package);
    }
    let of = |(address, mut names): (String, Vec<&str>)| {
        names.sort_unstable();
        names.first().map(|first| Repository { address, package: (*first).to_string(), packages: names.len() })
    };
    Ok(found.into_iter().filter_map(of).take(MOST_REPOSITORIES).collect())
}

fn table_of(text: &str) -> Result<toml::Table, NoLock> {
    text.parse().map_err(|why: toml::de::Error| NoLock::NotToml(why.message().to_string()))
}

/// The packages from git: the name, the address and what stands as the commit.
fn from_git(table: &toml::Table) -> impl Iterator<Item = (&str, &str, Option<&str>)> {
    table.get("package").and_then(toml::Value::as_array).into_iter().flatten().filter_map(|package| {
        let word = |key: &str| package.get(key).and_then(toml::Value::as_str);
        let source = word("source")?.strip_prefix("git+")?;
        let (source, commit) = source.split_once('#').map_or((source, None), |(source, commit)| (source, Some(commit)));
        Some((word("name")?, source.split('?').next().unwrap_or(source), commit))
    })
}

#[cfg(test)]
#[path = "cargo_git_test.rs"]
mod tests;
