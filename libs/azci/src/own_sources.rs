//! What a native box shows of this machine.
//!
//! A [`Mount`] is made here and nowhere else, out of a [`Source`]: one of the few kinds of folders that a job may see. A variable of the person
//! (`RUSTUP_HOME`, `CARGO_HOME`, `HOME`, the folder of azci) can say where such a folder is, and never adds a kind. Each source is followed to its real
//! path and looked at once more before the box is made ([`Private::look`]): the home of the person, keys, the folder of azci and the folders of the system
//! are shown to nobody, whatever a variable says. The box opens the real path without following a link (`own_jail_linux.rs`), so what is put there
//! after the look leads nowhere.
//!
//! A link is followed where only the person writes. In a checkout and in the folders of azci jobs write: a link there can be the work of an earlier one,
//! and there is no box then. For the same reason there is none when the folder of azci lies in a checkout ([`Private::store`]).

use std::{
    collections::VecDeque,
    ffi::OsString,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{
    fsio,
    git_config::{Setting, Settings},
    own_end::{Hidden, NoBox},
    own_jail,
    own_lane::Leftovers,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    Write,
    Read,
    /// It is read, and what is written over it goes with the box.
    Over,
    /// A folder that is read, with the files of [`cover_folder`] of this number in the place of its own ones.
    Covered(usize),
}

/// One mount of the box. Its fields are closed: [`Sources::mount`] and [`Mount::own`] make it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mount {
    /// A real path: a link that is found on the way when the box opens it has come since, and is an error.
    from: PathBuf,
    to: String,
    how: How,
    /// What lies over it. For [`How::Over`]: a folder with `up` and `work`; for [`How::Covered`]: the folder with the files.
    layer: PathBuf,
}

impl Mount {
    /// `name` in `own`, the folder that azci made for this box alone.
    pub fn own(own: &Path, name: &str, to: &str, how: How) -> Result<Mount, NoBox> {
        Ok(Mount { from: canonical(&below(own, Path::new(name))?)?, to: to.to_string(), how, layer: PathBuf::new() })
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn from(&self) -> &Path {
        &self.from
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn to(&self) -> &str {
        &self.to
    }

    pub fn how(&self) -> How {
        self.how
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn layer(&self) -> &Path {
        &self.layer
    }

    pub fn set_layer(&mut self, layer: PathBuf) {
        self.layer = layer;
    }
}

/// All kinds of folders that a box shows. A new one needs a new word here, and says in [`Sources::path`] where it is and what is looked at. The box of
/// another member's job has only those of [`ForMember`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// The checkout of the job, or what lies at this path below it.
    Checkout(PathBuf),
    /// What azci made for this box, by its name in the folder of the box.
    Own(&'static str),
    /// What the box and azci hand each other.
    Seen,
    Temporary,
    /// A folder of cargo that the jobs of this repository share.
    Cargo(Shared),
    /// The compile cache of this repository.
    Cache,
    /// The objects that git reads in the clone.
    Objects(PathBuf),
    /// The objects of the one commit that azci copied out of the clone (`own_commit.rs`).
    Copied(PathBuf),
    /// The repository of a checkout whose files lie elsewhere. Its settings are covered.
    Repository(PathBuf),
    /// The pinned Node.
    Node(PathBuf),
    /// The folder `toolchains` of the person's rustup, and nothing beside it.
    Toolchains(PathBuf),
    /// One program that the person put on the list of this node, outside of the folders of the system.
    Program(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shared {
    Registry,
    Git,
    /// A rustup of azci, on a machine without one.
    Rustup,
}

/// Whose files a job gets as its checkout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    /// A person's: azci has not made that folder.
    Persons,
    /// A place of azci.
    Azci,
}

/// The folders of one box. All of them but the checkout are azci's own.
pub struct Sources<'a> {
    pub private: &'a Private,
    pub files: &'a Path,
    pub whose: Whose,
    pub own: &'a Path,
    pub seen: &'a Path,
    pub temporary: &'a Path,
    pub cargo: &'a Path,
    pub cache: &'a Path,
}

impl Sources<'_> {
    pub fn mount(&self, source: &Source, to: &str, how: How) -> Result<Mount, NoBox> {
        Ok(Mount { from: self.path(source)?, to: to.to_string(), how, layer: PathBuf::new() })
    }

    /// The real path of a source, when a job may see it.
    fn path(&self, source: &Source) -> Result<PathBuf, NoBox> {
        let azcis = |path: PathBuf| self.private.look_at_own(&canonical(&path)?);
        match source {
            // an earlier job can have put links there: none is followed here, and none when the box opens it
            Source::Checkout(path) => below(&self.private.checkout(self.files, self.whose)?, path),
            Source::Own(name) => azcis(below(self.own, Path::new(name))?),
            Source::Seen => azcis(self.seen.to_path_buf()),
            Source::Temporary => azcis(self.temporary.to_path_buf()),
            Source::Cargo(shared) => azcis(self.cargo.join(shared.folder())),
            Source::Cache => azcis(self.cache.to_path_buf()),
            Source::Node(path) => azcis(path.clone()),
            Source::Objects(path) | Source::Copied(path) if path.file_name().is_none_or(|name| name != "objects") => Err(format!("{}: no folder of objects", path.display()).into()),
            Source::Copied(path) => azcis(path.clone()),
            Source::Objects(path) | Source::Repository(path) => self.private.look(&self.private.real(path)?),
            Source::Toolchains(path) if path.file_name().is_none_or(|name| name != TOOLCHAINS) => Err(format!("{}: no folder of toolchains", path.display()).into()),
            Source::Toolchains(path) => self.private.toolchains(path),
            Source::Program(path) => {
                let real = self.private.look(&self.private.real(path)?)?;
                // it is looked at once more: this one file, and no folder
                program_of(&real)?;
                Ok(real)
            }
        }
    }
}

/// A folder in the box of a job that another member of the network sent.
///
/// The job writes into the member's own folders and nowhere else, and this type has no word for anything else: [`OwnFolder`] names no folder of this
/// machine, and what [`OfMachine`] names is read. Example: the compile cache of the person holds what was compiled for private repositories. It is not
/// among these names, so no change of one word shows it to a member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForMember {
    /// The member's own: the job writes there.
    Own(OwnFolder),
    /// Of this machine, and only read.
    Read(OfMachine),
    /// Of this machine and read. What the job writes over it goes with the box.
    Over(OfMachine),
}

/// The folders that belong to one member and one repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnFolder {
    /// The files that he sent.
    Files,
    Temporary,
    /// What the box and azci hand each other.
    Seen,
    /// What his jobs fetched with cargo.
    Cargo(Shared),
    /// What his jobs compiled.
    Cache,
}

/// What such a job reads of this machine: programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OfMachine {
    /// What azci made for this box, by its name in the folder of the box.
    Made(&'static str),
    /// The toolchains of the person's rustup.
    Toolchains(PathBuf),
}

/// The folders of the box of such a job.
pub struct SourcesOfMember<'a> {
    pub private: &'a Private,
    pub place: &'a Path,
    pub own: &'a Path,
    pub seen: &'a Path,
    pub temporary: &'a Path,
    pub leftovers: &'a Leftovers,
}

impl SourcesOfMember<'_> {
    pub fn mount(&self, folder: &ForMember, to: &str) -> Result<Mount, NoBox> {
        let (cargo, cache) = (self.leftovers.cargo(), self.leftovers.cache());
        let sources = Sources { private: self.private, files: self.place, whose: Whose::Azci, own: self.own, seen: self.seen, temporary: self.temporary, cargo: &cargo, cache: &cache };
        let of_machine = |what: &OfMachine| match what {
            OfMachine::Made(name) => Source::Own(*name),
            OfMachine::Toolchains(path) => Source::Toolchains(path.clone()),
        };
        let (source, how) = match folder {
            ForMember::Own(OwnFolder::Files) => (Source::Checkout(PathBuf::new()), How::Write),
            ForMember::Own(OwnFolder::Temporary) => (Source::Temporary, How::Write),
            ForMember::Own(OwnFolder::Seen) => (Source::Seen, How::Write),
            ForMember::Own(OwnFolder::Cargo(shared)) => (Source::Cargo(*shared), How::Write),
            ForMember::Own(OwnFolder::Cache) => (Source::Cache, How::Write),
            ForMember::Read(what) => (of_machine(what), How::Read),
            ForMember::Over(what) => (of_machine(what), How::Over),
        };
        sources.mount(&source, to, how)
    }
}

impl Shared {
    pub fn folder(self) -> &'static str {
        match self {
            Shared::Registry => "registry",
            // git: a folder of cargo, which holds clones
            Shared::Git => "git",
            Shared::Rustup => "rustup",
        }
    }
}

/// The name of the files of [`How::Covered`] in the folder of the box.
pub fn cover_folder(number: usize) -> String {
    format!("cover-{number}")
}

fn canonical(path: &Path) -> Result<PathBuf, NoBox> {
    fs::canonicalize(path).map_err(|e| fsio::io_error(path, &e).into())
}

/// `path` below `folder`, which it does not leave.
fn below(folder: &Path, path: &Path) -> Result<PathBuf, NoBox> {
    if !path.components().all(|part| matches!(part, Component::Normal(_))) {
        return Err(format!("{}: no place below {}", path.display(), folder.display()).into());
    }
    // to join nothing would leave a slash at the end
    Ok(if path.as_os_str().is_empty() { folder.to_path_buf() } else { folder.join(path) })
}

// ---------------------------------------------------------------------------------------------------------------
// what is the person's alone

/// Keys and logins by their usual places in a home.
static KEYS: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".azure", ".kube", ".docker", ".netrc", ".git-credentials", ".npmrc", ".pypirc", ".password-store", ".vault-token", ".terraform.d", ".claude", ".claude.json", ".codex", ".mozilla",
    // git: a folder of settings in a home, which a job never sees
    ".wrangler", ".cargo/credentials", ".cargo/credentials.toml", ".config/gh", ".config/glab-cli", ".config/git", ".config/gcloud", ".config/op", ".config/sops", ".config/rclone", ".config/containers",
    ".config/chromium", ".config/google-chrome", ".config/.wrangler", ".local/share/keyrings", ".local/share/containers",
];
/// Variables that name a folder with keys elsewhere, or a file with one.
static KEY_VARIABLES: &[&str] = &["AZCI_MESH_HOME", "AZCI_CACHE_SIGN_HOME", "AZCI_CACHE_SIGN_KEY", "CREDENTIALS_DIRECTORY", "GNUPGHOME", "GH_CONFIG_DIR", "DOCKER_CONFIG", "CLAUDE_CONFIG_DIR"];
/// Of these nothing is shown, whatever lies in them. A disk that was put in is found in `/run/media`.
const SYSTEM: [&str; 6] = ["/etc", "/proc", "/sys", "/dev", "/boot", "/run"];
const DISKS: &str = "/run/media";
/// These are not shown as a whole.
const TOPS: [&str; 12] = ["/", "/home", "/root", "/usr", "/usr/local", "/var", "/var/lib", "/tmp", "/opt", "/mnt", "/media", "/srv"];
/// How many links a path may lead over, as in the kernel.
const MOST_LINKS: usize = 40;
const TOOLCHAINS: &str = "toolchains";
const MOST_SETTINGS_BYTES: u64 = 64 << 10;

/// The folders of the person that no job sees, by their real paths.
pub struct Private {
    /// The home that the system has for this user. No variable changes it.
    system: Option<PathBuf>,
    homes: Vec<PathBuf>,
    keys: Vec<PathBuf>,
    /// The folder of the jobs, and the one of the keys of this machine.
    azci: Vec<PathBuf>,
}

impl Private {
    /// `store`: the folder of azci. The home is the one that the variables name and the one that the system has for this user.
    pub fn of(store: &Path) -> Private {
        let folder = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
        let system = own_jail::home_of_the_system();
        let homes: Vec<PathBuf> = crate::nodehome::home_folder().into_iter().chain(system.clone()).collect();
        let keys: Vec<PathBuf> = KEY_VARIABLES.iter().filter_map(|name| folder(name)).collect();
        let azci: Vec<PathBuf> = std::iter::once(store.to_path_buf()).chain(crate::nodehome::node_dir().ok()).chain(homes.iter().map(|home| home.join(".azlin"))).collect();
        Private::with(system.as_deref(), &homes, &keys, &azci)
    }

    fn with(system: Option<&Path>, homes: &[PathBuf], keys: &[PathBuf], azci: &[PathBuf]) -> Private {
        // by the name that it has and by where that leads: a folder of keys can be a link into the checkout of somebody's settings
        let both = |paths: Vec<PathBuf>| -> Vec<PathBuf> { paths.iter().filter_map(|path| std::path::absolute(path).ok()).flat_map(|path| [fs::canonicalize(&path).ok(), Some(path)]).flatten().collect() };
        let homes = both(homes.to_vec());
        let of_homes = homes.iter().flat_map(|home| KEYS.iter().map(|name| home.join(name)));
        let system = system.map(|home| fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf()));
        Private { system, keys: both(of_homes.chain(keys.iter().cloned()).collect()), azci: both(azci.to_vec()), homes }
    }

    /// `path`, which is real, when a job may see it and all that lies in it.
    fn look(&self, path: &Path) -> Result<PathBuf, NoBox> {
        let path = self.look_at_own(path)?;
        match self.azci.iter().find(|azci| azci.starts_with(&path) || path.starts_with(azci)) {
            Some(azci) => Err(hidden(&path, Hidden::Azci(azci.clone()))),
            None => Ok(path),
        }
    }

    /// Whether no home and no keys of the person lie there.
    fn nobodys(&self, path: &Path) -> Result<(), NoBox> {
        if self.homes.iter().any(|home| home.starts_with(path)) {
            return Err(hidden(path, Hidden::Home));
        }
        if let Some(keys) = self.keys.iter().find(|keys| keys.starts_with(path) || path.starts_with(keys)) {
            return Err(hidden(path, Hidden::Keys(keys.clone())));
        }
        Ok(())
    }

    /// The same as [`Private::look`] for a folder that azci made, in its own.
    fn look_at_own(&self, path: &Path) -> Result<PathBuf, NoBox> {
        self.nobodys(path)?;
        if TOPS.iter().any(|top| path == Path::new(top)) || (SYSTEM.iter().any(|of| path.starts_with(of)) && !path.starts_with(DISKS)) {
            return Err(hidden(path, Hidden::System));
        }
        Ok(path.to_path_buf())
    }

    /// Looks at the checkout of a job, a real path.
    pub fn checkout(&self, files: &Path, whose: Whose) -> Result<PathBuf, NoBox> {
        match whose {
            Whose::Persons => self.look(files),
            Whose::Azci => self.look_at_own(files),
        }
    }

    /// The checkout that the folder lies in. No job has the home of the person as its checkout: that one can be a repository itself. A home that a
    /// variable names proves nothing, it can be a folder that a job made.
    fn checkout_around(&self, folder: &Path) -> Option<PathBuf> {
        folder.ancestors().find(|at| !self.system.as_ref().is_some_and(|home| home.starts_with(at)) && fs::symlink_metadata(at.join(".git")).is_ok()).map(Path::to_path_buf)
    }

    /// Whether a job can have written in the folder: it lies in a checkout or in the folder of azci.
    fn jobs_write(&self, folder: &Path) -> bool {
        self.azci.iter().any(|azci| folder.starts_with(azci)) || self.checkout_around(folder).is_some()
    }

    /// Looks at the folder of azci, or a part of it. Each box of azci shows only the inside of a few folders there, so no job puts a link beside them;
    /// but in a checkout a job writes everywhere.
    pub fn store(&self, store: &Path) -> Result<(), NoBox> {
        let store = self.walk(store, &|at| self.checkout_around(at).is_some())?;
        match self.checkout_around(&store) {
            Some(top) => Err(NoBox::StoreInCheckout { store, top }),
            None => Ok(()),
        }
    }

    /// The path without a link that `path` leads to. A link in a folder where jobs write is an error.
    fn real(&self, path: &Path) -> Result<PathBuf, NoBox> {
        self.walk(path, &|at| self.jobs_write(at))
    }

    /// The folder `toolchains` of a rustup.
    fn toolchains(&self, path: &Path) -> Result<PathBuf, NoBox> {
        let real = self.look(&self.real(path)?)?;
        if fs::symlink_metadata(real.join(".git")).is_ok() { Err(hidden(&real, Hidden::Repository)) } else { Ok(real) }
    }

    /// The path without a link that `path` leads to. A link in a folder that is `closed` is an error.
    fn walk(&self, path: &Path, closed: &dyn Fn(&Path) -> bool) -> Result<PathBuf, NoBox> {
        let whole = std::path::absolute(path).map_err(|e| fsio::io_error(path, &e))?;
        let parts = |path: &Path| path.components().map(|part| part.as_os_str().to_owned()).collect::<Vec<OsString>>();
        let mut todo = VecDeque::from(parts(&whole));
        let (mut at, mut links) = (PathBuf::new(), 0);
        while let Some(part) = todo.pop_front() {
            match Path::new(&part).components().next() {
                Some(Component::Prefix(_) | Component::RootDir) => at.push(&part),
                Some(Component::ParentDir) => {
                    at.pop();
                }
                Some(Component::CurDir) | None => {}
                Some(Component::Normal(_)) => {
                    let next = at.join(&part);
                    if !fs::symlink_metadata(&next).map_err(|e| fsio::io_error(&next, &e))?.is_symlink() {
                        at = next;
                        continue;
                    }
                    if closed(&at) {
                        return Err(hidden(path, Hidden::Link(next)));
                    }
                    links += 1;
                    if links > MOST_LINKS {
                        return Err(format!("{}: too many links on the way", path.display()).into());
                    }
                    let to = fs::read_link(&next).map_err(|e| fsio::io_error(&next, &e))?;
                    parts(&to).into_iter().rev().for_each(|part| todo.push_front(part));
                }
            }
        }
        Ok(at)
    }

    /// The rustup of the person when there is one: with toolchains in `home`, and its program in `cargo`, the folder of cargo.
    pub fn rustup(&self, home: &Path, cargo: &Path) -> Result<Option<Rustup>, NoBox> {
        let (toolchains, program, settings) = (home.join(TOOLCHAINS), cargo.join("bin/rustup"), home.join("settings.toml"));
        if !toolchains.is_dir() || !program.is_file() {
            return Ok(None);
        }
        let read = |path: &Path| self.real(path).and_then(|path| program_of(&self.look(&path)?));
        let mut text = String::new();
        if settings.is_file() {
            read(&settings)?.take(MOST_SETTINGS_BYTES).read_to_string(&mut text).map_err(|e| fsio::io_error(&settings, &e))?;
        }
        Ok(Some(Rustup { toolchains: self.toolchains(&toolchains)?, settings: plain_settings(&text).map_err(|why| format!("{}: {why}", settings.display()))?, program: read(&program)? }))
    }
}

/// What the box of a program of the list reads of the system (`own_box_listed.rs`): the programs with their libraries, and of `/etc` what is the same for
/// every account: the places of the libraries, the second names of programs, and the certificates.
pub static OF_SYSTEM: [&str; 13] = [
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/etc/ld.so.cache",
    "/etc/alternatives",
    "/etc/ssl/certs",
    "/etc/ssl/openssl.cnf",
    "/etc/pki/tls/certs",
    "/etc/pki/ca-trust/extracted",
];

/// How a box has one of [`OF_SYSTEM`].
#[derive(Debug)]
pub enum OfSystem {
    /// This machine does not have it.
    Absent,
    /// It is read.
    Mount(Mount),
    /// It is a link into `/usr`, as `/bin` is on most systems today: the same link stands in the box.
    Link(PathBuf),
}

impl Private {
    /// How a box has `path`, one of [`OF_SYSTEM`]. There is no box when a folder of the person or of azci lies in it, or when it leads out of the system.
    pub fn system(&self, path: &'static str) -> Result<OfSystem, NoBox> {
        self.system_at(Path::new(path), path)
    }

    /// The same for the place `at` that is called `to` inside.
    fn system_at(&self, at: &Path, to: &str) -> Result<OfSystem, NoBox> {
        let is_link = match fs::symlink_metadata(at) {
            Ok(meta) => meta.is_symlink(),
            Err(why) if matches!(why.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return Ok(OfSystem::Absent),
            Err(why) => return Err(fsio::io_error(at, &why).into()),
        };
        let real = match fs::canonicalize(at) {
            Ok(real) => real,
            // a link to a package that is gone
            Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(OfSystem::Absent),
            Err(why) => return Err(fsio::io_error(at, &why).into()),
        };
        if is_link && !OF_SYSTEM.iter().any(|of| real.starts_with(of)) {
            return Err(format!("{}: it leads to {}, and a box does not have that", at.display(), real.display()).into());
        }
        self.nobodys(&real)?;
        if let Some(azci) = self.azci.iter().find(|azci| azci.starts_with(&real)) {
            return Err(hidden(&real, Hidden::Azci(azci.clone())));
        }
        if is_link && real.starts_with("/usr") {
            return Ok(OfSystem::Link(fs::read_link(at).map_err(|e| fsio::io_error(at, &e))?));
        }
        Ok(OfSystem::Mount(Mount { from: real, to: to.to_string(), how: How::Read, layer: PathBuf::new() }))
    }
}

/// What a box gets of the person's rustup.
pub struct Rustup {
    pub toolchains: PathBuf,
    /// Its settings without the folders of the person.
    pub settings: String,
    /// Its program, open: what the name says a moment later does not count.
    pub program: fs::File,
}

fn hidden(path: &Path, why: Hidden) -> NoBox {
    NoBox::NotShown { path: path.to_path_buf(), why }
}

/// A file that a box gets a copy of, open. No link leads to it, and it belongs to this user or to root.
pub fn program_of(path: &Path) -> Result<fs::File, NoBox> {
    let file = own_jail::opened(path)?;
    let meta = file.metadata().map_err(|e| fsio::io_error(path, &e))?;
    #[cfg(unix)]
    let ours = [0, crate::native_linux::current_uid()].contains(&std::os::unix::fs::MetadataExt::uid(&meta));
    #[cfg(not(unix))]
    let ours = true;
    if meta.is_file() && ours { Ok(file) } else { Err(hidden(path, Hidden::Strange)) }
}

/// The settings of rustup that say which toolchain counts. The others name folders of the person.
fn plain_settings(text: &str) -> Result<String, String> {
    let table: toml::Table = text.parse().map_err(|e: toml::de::Error| e.message().to_string())?;
    let mut out = String::from("version = \"12\"\n");
    for name in ["default_host_triple", "default_toolchain", "profile"] {
        let value = table.get(name).and_then(toml::Value::as_str).filter(|value| value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)));
        out.extend(value.map(|value| format!("{name} = \"{value}\"\n")));
    }
    Ok(out)
}

/// Whether the settings of a repository can hold a login: a token in a header or in an address, or a program that is asked for one. Words in an address
/// say nothing, and settings that cannot be read can hold anything.
pub fn holds_a_login(settings: &str) -> bool {
    let secret = |one: &Setting| one.section == "credential" || ["extraheader", "password", "token", "secret"].iter().any(|word| one.name.contains(word));
    names_a_login(settings) || Settings::read(settings).map_or(true, |all| all.0.iter().any(secret))
}

/// The files that the settings of a repository read besides themselves, as they are written there. git reads none for settings that it does not understand.
pub fn included(settings: &str) -> Vec<String> {
    let Ok(all) = Settings::read(settings) else { return Vec::new() };
    all.0.into_iter().filter(|one| one.section.starts_with("include") && one.name == "path").filter_map(|one| one.value).collect()
}

/// Whether an address in the text has a login in front of its host: a password, or for the web also a name alone, which can be a token.
pub fn names_a_login(text: &str) -> bool {
    let text = text.to_ascii_lowercase();
    text.match_indices("://").any(|(at, mark)| {
        let host = text[at + mark.len()..].split(['/', '"', ' ']).next().unwrap_or_default();
        host.split_once('@').is_some_and(|(who, _)| who.contains(':') || text[..at].ends_with("http") || text[..at].ends_with("https"))
    })
}

#[cfg(test)]
#[path = "own_sources_test.rs"]
mod tests;
