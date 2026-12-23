//! "Package as website" and `/deploy`: a folder of this computer becomes one `.sdt` file for a proxy of azproxy,
//! and, for `/deploy`, the file goes into the place the proxy follows.
//!
//! The work is the shared packager of `azlin-sdt` ([`azlin_sdt::pack`]): the same file `azproxy package` makes
//! from the same folder, signed with the same key, with the same id of the site and the next number of the version
//! (the list of builds that the command line keeps is the one AzDrive reads and writes, [`azlin_sdt::builds`]). The
//! host of the page is the one `azproxy.json` of the folder names. What this module adds is AzDrive's side of it: which
//! proxy (the records azproxy keeps on this computer, [`azlin_sdt::proxy`]), where the file goes, the owner key (the
//! system keyring behind the app's gate, [`azlin_sdt::custody`]) and the words for the person. The words are keys of
//! the resources with their arguments ([`Phrase`]); nothing here reads a window.
//!
//! The owner key is the entry `owner-key` of the keyring service `io.azlin.azproxy`, the same one the azproxy
//! command line reads. It is asked for only when a page is packaged ([`KeyringUse::Person`](crate::jobs::KeyringUse)
//! opens the gate), never at the start of the app. AzDrive never makes a key while a key file of an earlier azproxy
//! (`owner.key`) is there: that file holds the key the earlier pages were signed with, and the command line moves it
//! into the keyring.
//!
//! A proxy follows an object of one drive, and the record says which ([`azlin_sdt::proxy::bucket_drive`],
//! [`azlin_sdt::proxy::folder_drive`]). `/deploy` puts the file only into a drive of AzDrive that has that identity: a
//! folder of this computer, or a bucket without the encryption. A drive that only has the same name, an encrypted drive
//! (a proxy reads plain files) and a record that names no drive get words and no file. Every message that says where
//! the file went names the drive by its name.
//!
//! No network call is made except the one upload of `/deploy` into a bucket the proxy follows. The proxy is reached
//! later, by its own follower, through the place.

use std::{
    any::Any,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use azlin_optimize::site::Smaller;
use azlin_sdt::{
    builds::{self, Build, LocalLedger},
    custody::{self, Custody, KeyShelf, ShelfError, Zeroizing, OWNER_ITEM},
    pack::{self, Packaged, AZPROXY_VERSION},
    proxy::{self, Target},
    Kind, Limits, OwnerKeys, SdtError,
};
use azul_appkit::l10n::{Phrase, Text};
use azlin_sdt::rng::{OsRng, Rng};
use azul_storage::{
    config::DriveLocation,
    ctl::Quiet,
    keyring::{KeyringError, KeyringStore},
    Drive, DriveError, Precondition,
};

use crate::page_templates::{self, Refused};

/// The name of the file of a legacy owner key in azproxy's folder.
const LEGACY_KEY_FILE: &str = "owner.key";
/// The note azproxy leaves beside it: the owner key is in the keyring of this computer.
const KEY_NOTE_FILE: &str = "owner.key.ref";
/// The most proxies a message names.
const NAMED_PROXIES: usize = 8;
/// The most drives a plan looks at.
pub(crate) const DRIVES_MAX: usize = 256;
/// The most characters of the name of a drive in a message.
const DRIVE_NAME_MAX: usize = 96;

/// A drive of AzDrive as far as a plan needs to know it. Nothing is opened to make one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DriveFact {
    /// Its place in the list of drives.
    pub(crate) index: usize,
    /// What the person called it.
    pub(crate) name: String,
    /// Which drive it is, as a record of a proxy spells it; `None` for a drive a proxy cannot follow.
    pub(crate) identity: Option<String>,
    /// The folder of a drive that is a folder of this computer.
    pub(crate) root: Option<PathBuf>,
    /// An Azlin drive: every file in it is encrypted, so a proxy cannot read a file that is put in it.
    pub(crate) encrypted: bool,
}

/// What a plan needs to know of drive `index`.
pub(crate) fn fact(index: usize, name: &str, location: &DriveLocation, encrypted: bool) -> DriveFact {
    let name = name.chars().take(DRIVE_NAME_MAX).collect();
    let (identity, root) = match location {
        DriveLocation::Local { root } => (Some(proxy::folder_drive(proxy::THIS_COMPUTER, root)), Some(PathBuf::from(root))),
        DriveLocation::S3 { endpoint, bucket, .. } => (Some(proxy::bucket_drive(endpoint, bucket)), None),
        DriveLocation::Opendal { .. } | DriveLocation::Database { .. } => (None, None),
    };
    DriveFact { index, name, identity, root, encrypted }
}

/// What the person asked.
#[derive(Clone, Debug)]
pub(crate) struct Ask {
    /// The folder of azproxy's records on this computer.
    pub(crate) home: PathBuf,
    /// The folder to package, on this computer.
    pub(crate) folder: PathBuf,
    /// The root folder of the drive that holds it (where the file lands when it is not put in a drive).
    pub(crate) drive_root: PathBuf,
    /// The drives of AzDrive, as far as a plan needs to know them.
    pub(crate) drives: Vec<DriveFact>,
    /// `/deploy`: the file goes where the proxy follows. Else it stays next to the folder.
    pub(crate) deploy: bool,
    /// The proxy, when the person named one. `None`: the only one.
    pub(crate) proxy: Option<String>,
}

/// Where the file goes and what to say after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Delivery {
    /// Next to the folder: the person carries it from there.
    NextToFolder,
    /// Into the drive of this computer the proxy follows: a folder, `root`, at this object. `drive` is its name.
    Place { object: String, drive: String, root: PathBuf },
    /// Into the bucket the proxy follows, at this object, by the upload of the drive with this place in the list. `drive` is
    /// its name. The file is made next to the folder first.
    Upload { object: String, drive: String, index: usize },
    /// The proxy follows a public link: the file is made next to the folder and published at the link.
    Link { link: String },
}

/// What will be made.
#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) home: PathBuf,
    pub(crate) folder: PathBuf,
    pub(crate) out: PathBuf,
    pub(crate) target: Target,
    pub(crate) delivery: Delivery,
}

/// The key of the folder a page is made of: the selected folder (when exactly one folder is selected), else the open folder. A
/// whole drive is no page.
///
/// # Errors
///
/// The key of the words that say why not: the folder is the root of its drive.
pub(crate) fn source_prefix(selected_folder: Option<&str>, open_prefix: &str) -> Result<String, &'static str> {
    let prefix = selected_folder.unwrap_or(open_prefix);
    if prefix.trim_matches('/').is_empty() {
        return Err("azdrive-why-page-root");
    }
    Ok(prefix.to_string())
}

/// The most characters of what is typed after `/deploy`.
const ARGS_MAX: usize = 512;

/// The folder of azproxy's records on this computer: `$AZPROXY_HOME`, else `$XDG_CONFIG_HOME/azproxy`, else
/// `~/.config/azproxy`, the folder the azproxy command line uses.
pub(crate) fn azproxy_home() -> Option<PathBuf> {
    let read = |name: &str| std::env::var(name).ok();
    let user = read("HOME").filter(|home| !home.is_empty()).or_else(|| read("USERPROFILE"));
    proxy::home_dir(read("AZPROXY_HOME").as_deref(), read("XDG_CONFIG_HOME").as_deref(), user.as_deref())
}

/// What is typed after `/deploy`: the proxy, when one is named. The site is the host that `azproxy.json` of the folder names.
///
/// # Errors
///
/// A phrase for text that is too long or has more than one word.
pub(crate) fn words_of(args: &str) -> Result<Option<String>, Phrase> {
    if args.len() > ARGS_MAX {
        return Err(Phrase::new("azdrive-page-args-long").arg("max", ARGS_MAX));
    }
    let mut words = args.split_whitespace();
    let proxy = words.next().map(str::to_string);
    if words.next().is_some() {
        return Err(Phrase::new("azdrive-page-args-many"));
    }
    Ok(proxy)
}

/// The names of the proxies of this computer, for a message (at most [`NAMED_PROXIES`]).
fn named(names: &[String]) -> String {
    let shown: Vec<&str> = names.iter().take(NAMED_PROXIES).map(String::as_str).collect();
    let more = names.len().saturating_sub(NAMED_PROXIES);
    if more == 0 {
        shown.join(", ")
    } else {
        format!("{}, ... (+{more})", shown.join(", "))
    }
}

/// The drive of this computer the proxy follows, for `/deploy`: the drive of AzDrive that has the identity the record names.
/// A folder of this computer comes first, then a bucket without the encryption.
///
/// # Errors
///
/// A phrase that names the proxy, the object and the drive: the record names no drive (it was written before records
/// did), AzDrive has no drive like it, or only an encrypted one.
fn place_of(target: &Target, object: String, drives: &[DriveFact]) -> Result<Delivery, Phrase> {
    let proxy = target.name.as_str();
    let Some(identity) = target.drive.as_deref() else {
        return Err(Phrase::new("azdrive-page-drive-unrecorded").arg("proxy", proxy).arg("object", object));
    };
    let found: Vec<&DriveFact> = drives.iter().filter(|fact| fact.identity.as_deref() == Some(identity)).collect();
    if let Some(fact) = found.iter().find(|fact| fact.root.is_some()) {
        let root = fact.root.clone().unwrap_or_default();
        return Ok(Delivery::Place { object, drive: fact.name.clone(), root });
    }
    if let Some(fact) = found.iter().find(|fact| !fact.encrypted) {
        return Ok(Delivery::Upload { object, drive: fact.name.clone(), index: fact.index });
    }
    if let Some(fact) = found.first() {
        return Err(Phrase::new("azdrive-page-drive-encrypted").arg("proxy", proxy).arg("object", object).arg("drive", fact.name.as_str()));
    }
    Err(Phrase::new("azdrive-page-drive-unknown").arg("proxy", proxy).arg("object", object).arg("drive", identity))
}

/// The proxy, the file and the delivery for a request, or the words that say what to do first.
///
/// # Errors
///
/// A phrase for what is missing: no proxy installed from this computer, several (say which), one that is not there,
/// a record that cannot be read, a proxy that follows nothing yet (for `/deploy`), a file that would land inside the
/// folder it packages.
pub(crate) fn plan(ask: &Ask) -> Result<Plan, Phrase> {
    let names = proxy::proxies(&ask.home);
    let name = match (&ask.proxy, names.as_slice()) {
        (_, []) => return Err(Phrase::new("azdrive-page-no-proxy")),
        (Some(name), _) if names.contains(name) => name.clone(),
        (Some(name), _) => return Err(Phrase::new("azdrive-page-unknown-proxy").arg("name", name.as_str()).arg("names", named(&names))),
        (None, [only]) => only.clone(),
        (None, _) => return Err(Phrase::new("azdrive-page-many-proxies").arg("names", named(&names))),
    };
    let target = proxy::load(&ask.home, &name).map_err(|error| Phrase::new("azdrive-page-record-bad").arg("name", name.as_str()).arg("why", error.detail))?;
    let delivery = if !ask.deploy {
        Delivery::NextToFolder
    } else {
        match target.object.clone() {
            None => return Err(Phrase::new("azdrive-page-not-connected").arg("name", name.as_str())),
            Some(link) if target.follows_a_link() => Delivery::Link { link },
            Some(object) => place_of(&target, object, &ask.drives)?,
        }
    };
    let out = match &delivery {
        Delivery::Place { object, root, .. } => root.join(object),
        Delivery::NextToFolder | Delivery::Link { .. } | Delivery::Upload { .. } => {
            let stem = ask.folder.file_name().map_or_else(|| name.clone(), |stem| stem.to_string_lossy().to_string());
            ask.folder.parent().unwrap_or(&ask.drive_root).join(format!("{stem}.sdt"))
        }
    };
    if out.starts_with(&ask.folder) {
        return Err(Phrase::new("azdrive-page-inside").arg("file", out.display().to_string()));
    }
    Ok(Plan { home: ask.home.clone(), folder: ask.folder.clone(), out, target, delivery })
}

/// What the pictures of a page may take while its owner waits at the window; the next deploy makes the rest.
const PICTURE_TIME: Duration = Duration::from_secs(60);
/// The most warnings of the packager that a message repeats.
const WARNINGS_SHOWN: usize = 3;

/// What a packaged page says to the person.
#[derive(Clone, Debug)]
pub(crate) struct Made {
    pub(crate) packaged: Packaged,
    pub(crate) plan: Plan,
    /// What went wrong after the file was made: a build that is not in the list of builds.
    pub(crate) notes: Vec<Phrase>,
}

impl Made {
    /// The line after "made it": where it is, and the next step.
    pub(crate) fn next(&self) -> Phrase {
        let file = self.plan.out.display().to_string();
        let proxy = self.plan.target.name.as_str();
        match &self.plan.delivery {
            Delivery::Place { object, drive, .. } => Phrase::new("azdrive-page-next-place").arg("proxy", proxy).arg("object", object.as_str()).arg("drive", drive.as_str()).arg("file", file).arg("address", self.plan.target.address()),
            Delivery::Upload { object, drive, .. } => Phrase::new("azdrive-page-next-upload").arg("proxy", proxy).arg("object", object.as_str()).arg("drive", drive.as_str()).arg("file", file).arg("address", self.plan.target.address()),
            Delivery::Link { link } => Phrase::new("azdrive-page-next-link").arg("file", file).arg("link", link.as_str()).arg("proxy", proxy),
            Delivery::NextToFolder => Phrase::new("azdrive-page-next-file").arg("file", file).arg("proxy", proxy),
        }
    }

    /// The first line: what was made.
    pub(crate) fn said(&self) -> Phrase {
        let name = self.plan.folder.file_name().map_or_else(String::new, |name| name.to_string_lossy().to_string());
        Phrase::new("azdrive-page-made").arg("name", name).arg("files", self.packaged.files).arg("size", crate::browse::format_size(Some(self.packaged.size))).arg("version", self.packaged.version.to_string()).arg("proxy", self.plan.target.name.as_str())
    }
}

impl Made {
    /// The sentences after the next step: what the packager noticed and went on (the first [`WARNINGS_SHOWN`], then how many more),
    /// and what could not be kept.
    pub(crate) fn notes(&self) -> Vec<Phrase> {
        let mut said: Vec<Phrase> = self.packaged.warnings.iter().take(WARNINGS_SHOWN).map(|warning| Phrase::new("azdrive-page-warning").arg("text", warning.as_str())).collect();
        let more = self.packaged.warnings.len().saturating_sub(WARNINGS_SHOWN);
        if more > 0 {
            said.push(Phrase::new("azdrive-page-warnings-more").arg("count", more));
        }
        if self.packaged.made.is_some() {
            said.push(Phrase::new("azdrive-page-file-made"));
        }
        said.extend(self.notes.iter().cloned());
        said
    }

    /// What a visitor loads: the bytes of the folder, and the ones that go out. Nothing for a page where nothing got smaller.
    fn sent(&self) -> Option<Phrase> {
        let size = |bytes| crate::browse::format_size(Some(bytes));
        let all = &self.packaged.sent.all;
        (all.after < all.before).then(|| Phrase::new("azdrive-page-sent").arg("before", size(all.before)).arg("after", size(all.after)))
    }

    /// The first line, the next step and the notes, as one text.
    pub(crate) fn text(&self) -> Text {
        let made = self.sent().into_iter().fold(Text::from(self.said()), |text, sent| text.then(" ").then(sent));
        self.notes().into_iter().fold(made.then(" ").then(self.next()), |text, note| text.then(" ").then(note))
    }
}

/// The entry of the owner's keys in a keyring, as a shelf.
struct Ring<'a>(&'a dyn KeyringStore);

fn shelf_error(error: KeyringError) -> ShelfError {
    match error {
        KeyringError::Deferred => ShelfError::Deferred,
        KeyringError::Denied | KeyringError::NotAsked | KeyringError::Closed | KeyringError::WrongPassword | KeyringError::LockedOut => ShelfError::Denied,
        KeyringError::Unavailable => ShelfError::Unavailable,
        KeyringError::Failed(why) => ShelfError::Failed(why),
    }
}

impl KeyShelf for Ring<'_> {
    fn get(&self) -> Result<Option<Zeroizing<String>>, ShelfError> {
        self.0.get(OWNER_ITEM).map(|found| found.map(Zeroizing::new)).map_err(shelf_error)
    }

    fn put(&self, text: &str) -> Result<(), ShelfError> {
        self.0.set(OWNER_ITEM, text).map_err(shelf_error)
    }

    fn hold(&self) -> Result<Box<dyn Any>, ShelfError> {
        self.0.hold(OWNER_ITEM).map(|held| Box::new(held) as Box<dyn Any>).map_err(shelf_error)
    }
}

/// The words for a problem with the owner key.
fn key_words(error: &Custody) -> Text {
    match error {
        Custody::Missing => Phrase::new("azdrive-page-key-failed").arg("why", error.to_string()).into(),
        Custody::Shelf(ShelfError::Unavailable) => Text::key("azdrive-page-no-keyring"),
        Custody::Shelf(ShelfError::Denied) => Text::key("azdrive-page-key-denied"),
        Custody::Shelf(ShelfError::Deferred) => Text::key("azdrive-page-key-closed"),
        Custody::Shelf(ShelfError::Failed(why)) => Phrase::new("azdrive-page-key-failed").arg("why", why.as_str()).into(),
        Custody::Damaged(error) => Phrase::new("azdrive-page-key-damaged").arg("why", error.detail.as_str()).into(),
        Custody::Entropy(_) | Custody::NotKept => Text::key("azdrive-page-key-not-kept"),
    }
}

/// The words for what the packager refused.
fn error_words(error: &SdtError) -> Text {
    let detail = error.detail.as_str();
    let key = match (error.kind, error.code) {
        (Kind::TooLarge, _) | (_, "sdt-too-large") => "azdrive-page-err-too-large",
        (Kind::SecretName, _) | (_, "sdt-secret-name" | "sdt-pack-secret-content") => "azdrive-page-err-secret",
        (_, "sdt-folder-link") => "azdrive-page-err-link",
        (_, "sdt-folder-name") => "azdrive-page-err-name",
        (_, "sdt-pack-folder") => "azdrive-page-err-toml",
        (_, code) if code.starts_with("sdt-toml-") => "azdrive-page-err-toml",
        (Kind::Io, _) => "azdrive-page-err-io",
        _ => "azdrive-page-err-other",
    };
    Phrase::new(key).arg("detail", detail).into()
}

/// Makes the page: the owner key from the keyring (made when there is none), the id of the host and the next number of its version
/// from the files of azproxy, the file; then the build goes into the list of builds of each host.
///
/// # Errors
///
/// The words for what could not be done: the keyring, an owner key of an earlier azproxy that is still a file, a
/// folder the packager refuses (no `azproxy.json`, a cap, a link, a name that looks like a secret), the disk.
pub(crate) fn package(plan: &Plan, owner: &dyn KeyringStore, now: u64, rng: &mut dyn Rng) -> Result<Made, Text> {
    let (packaged, notes) = package_folder(&plan.home, &plan.folder, &plan.out, owner, now, rng)?;
    Ok(Made { packaged, plan: plan.clone(), notes })
}

/// The owner keys of this computer, made when there are none.
///
/// # Errors
///
/// The words for what the keyring says, and for an owner key of an earlier azproxy that is still a file in `home`.
pub(crate) fn owner_keys(home: &Path, owner: &dyn KeyringStore, rng: &mut dyn Rng) -> Result<OwnerKeys, Text> {
    let shelf = Ring(owner);
    match shelf.get() {
        Ok(Some(_)) => {}
        Ok(None) if home.join(LEGACY_KEY_FILE).is_file() => {
            return Err(Phrase::new("azdrive-page-old-key-file").arg("file", home.join(LEGACY_KEY_FILE).display().to_string()).into());
        }
        // azproxy put the key into the keyring, and the keyring shows none: a second key would make pages that the proxies refuse
        Ok(None) if home.join(KEY_NOTE_FILE).is_file() => return Err(Phrase::new("azdrive-page-key-not-shown").into()),
        Ok(None) => {}
        Err(error) => return Err(key_words(&Custody::Shelf(error))),
    }
    custody::owner_keys(&shelf, true, rng).map_err(|error| key_words(&error))
}

/// Packages `folder` into the file `out` and notes the build; what could not be noted is said in the phrases.
///
/// # Errors
///
/// As [`package`].
pub(crate) fn package_folder(home: &Path, folder: &Path, out: &Path, owner: &dyn KeyringStore, now: u64, rng: &mut dyn Rng) -> Result<(Packaged, Vec<Phrase>), Text> {
    let keys = owner_keys(home, owner, rng)?;
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|error| Phrase::new("azdrive-page-err-io").arg("detail", format!("{}: {error}", parent.display())))?;
    }
    let generator = format!("azdrive {}", env!("CARGO_PKG_VERSION"));
    let request = pack::Request { folder, out, version: None, allow: &[], now, until: None, generator: &generator, program_version: AZPROXY_VERSION, browser: None };
    let packaged = pack::pack_smaller(&request, &[], Some(&Smaller::new(Some(home)).within(PICTURE_TIME)), &mut LocalLedger { home }, &keys, &Limits::default(), rng).map_err(|error| error_words(&error))?;
    let mut notes = Vec::new();
    for host in &packaged.hosts {
        let build = Build { version: packaged.version, root: packaged.build_id, time: now };
        if let Err(error) = builds::record(home, host, build) {
            notes.push(Phrase::new("azdrive-page-builds-not-kept").arg("host", host.clone()).arg("why", error.detail));
        }
    }
    Ok((packaged, notes))
}

/// Puts the file of an [`Delivery::Upload`] into its bucket, at its object. Any other delivery has nothing to send.
///
/// # Errors
///
/// The words for an upload that did not go through, with the name of the drive.
pub(crate) fn send(made: &Made, drive: Option<&dyn Drive>) -> Result<(), Text> {
    let Delivery::Upload { object, drive: name, .. } = &made.plan.delivery else {
        return Ok(());
    };
    let words = |detail: String| Text::from(Phrase::new("azdrive-page-err-upload").arg("drive", name.as_str()).arg("object", object.as_str()).arg("detail", detail));
    let drive = drive.ok_or_else(|| words(String::from("the drive is not open")))?;
    drive.put_file(object, &made.plan.out, &Quiet).map(|_bytes| ()).map_err(|error| words(error.to_string()))
}

/// The files a template makes: its folder (`key` ends in `/`) and each file in it, by the drive's own calls, so a
/// cloud drive gets them as well as a folder of this computer. The title and the example host in `azproxy.json` come from the name of
/// the folder. Nothing that is there is overwritten.
///
/// # Errors
///
/// A refusal for a template that is none, a drive error for the folder or a file.
pub(crate) fn make_template(drive: &dyn Drive, index: usize, key: &str) -> Result<String, DriveError> {
    let unsupported = |refused: Refused| match refused {
        Refused::Unknown(number) => DriveError::Unsupported(format!("there is no template {number}")),
        Refused::Malformed(why) => DriveError::Unsupported(format!("the template cannot be made: {why}")),
    };
    let chosen = page_templates::template(index).map_err(unsupported)?;
    let name = key.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
    let files = page_templates::files(&chosen, name).map_err(unsupported)?;
    drive.create_folder(key)?;
    let mut folders: Vec<String> = files.iter().filter_map(|(path, _)| path.rsplit_once('/').map(|(folder, _)| format!("{key}{folder}/"))).collect();
    folders.sort();
    folders.dedup();
    for folder in &folders {
        drive.create_folder(folder)?;
    }
    for (path, text) in files {
        let file_key = format!("{key}{path}");
        match drive.put_if(&file_key, text.as_bytes(), &Precondition::Absent) {
            Ok(_) => {}
            Err(DriveError::Unsupported(_)) => drive.put(&file_key, text.as_bytes())?,
            Err(error) => return Err(error),
        }
    }
    Ok(key.to_string())
}

/// What a page job answers.
#[derive(Debug)]
pub(crate) enum PageDone {
    /// The folder of a template: its key, or what failed.
    Template(Result<String, DriveError>),
    /// A page: what was made, or the words for what failed.
    Page(Box<Result<Made, Text>>),
    /// "Send to admin" ([`crate::page_send`]).
    Send(Box<crate::page_send::Done>),
}

/// The work of "New folder from template", "Package as website" and `/deploy`, for a worker thread.
pub(crate) enum PageJob {
    /// The files of template `index` in the new folder `key`.
    Template { drive: Arc<dyn Drive>, index: usize, key: String },
    /// A page by a plan, at the time `now`. `upload` is the drive of a plan that puts the file into a bucket.
    Package { plan: Box<Plan>, upload: Option<Arc<dyn Drive>>, now: u64 },
    /// A step of "Send to admin".
    Send(Box<crate::page_send::Work>),
}

impl PageJob {
    /// Whether a close that cut the job off leaves something half done: a folder with some of its files, a file that is not whole.
    pub(crate) const fn cuts_data(&self) -> bool {
        true
    }

    /// Whether the job asks the keyring: only what signs does, for the owner key.
    pub(crate) fn needs_owner_key(&self) -> bool {
        match self {
            PageJob::Package { .. } => true,
            PageJob::Send(work) => work.signs(),
            PageJob::Template { .. } => false,
        }
    }

    /// Does the work. `owner` is the keyring of the owner key.
    pub(crate) fn run(self, owner: &dyn KeyringStore) -> PageDone {
        match self {
            PageJob::Template { drive, index, key } => PageDone::Template(make_template(&*drive, index, &key)),
            PageJob::Package { plan, upload, now } => {
                let made = package(&plan, owner, now, &mut OsRng).and_then(|made| send(&made, upload.as_deref()).map(|()| made));
                PageDone::Page(Box::new(made))
            }
            PageJob::Send(work) => PageDone::Send(Box::new(crate::page_send::run(*work, owner))),
        }
    }
}

#[cfg(test)]
#[path = "page_deploy_test.rs"]
mod page_deploy_test;
