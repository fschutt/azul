//! How an Azlin app and AzWorkspace talk about updates.
//!
//! The manager installs an app into `<install_dir>/<key>/current/` and keeps the version before
//! it in `prev/` (one, for Revert). What the two share lives in the app's registry folder
//! `<azlin>/apps/<key>/` (`<azlin>` is the folder of the shared config, `~/.azlin`):
//!
//! - `current.json` ([`Registration`]): which version of the app is where. The manager writes it
//!   when it installs; the app writes it when it starts ([`register`]), which is how the manager
//!   learns about a copy it did not install (a package manager's, a developer's build).
//! - `staged.json` ([`Staged`]): an update fetched and verified in the background, waiting for
//!   the user's yes. Staging is not installing.
//! - `request.json` ([`ApplyRequest`]): the app's "Update now". The app never replaces its own
//!   binary: it writes the request, starts the manager and quits; the manager installs the
//!   staged version once the app's process is gone and starts the app again.
//! - `state/`: what this computer has seen of the app's updates (azlin-app-release's `marks`): the
//!   root and the release key for every channel, the date and the version for each. `staging/`: the
//!   downloads.
//!
//! The policy is the shared config's `updates` section ([`UpdatesSection`]); the machine's
//! rollout cohort is drawn once and kept there. The engine's calls (look at the list of a channel,
//! stage, verify) go through [`UpdateEngine`]: [`engine::ListEngine`] over azul's HTTP client
//! ([`AzulEngine`], feature `azul`), a fake in the tests. [`background_round`] is one app's
//! check-and-stage, the same in the app and in the manager. [`install`] puts a version in place, and
//! [`opened`] says whether a new one has shown its window. [`seen`] keeps the newest list. [`owner`]
//! says who installed a copy, and so who updates it.
//!
//! Inside an app, `app` (feature `azul`) is the kit: the registration at the start, the periodic
//! check, the banner over the window and its "Update now".
//!
//! No azul types outside [`AzulEngine`] and `app`: tested without a window.

use std::path::{Path, PathBuf};

pub use azul_app_release::marks::Place;
use azul_app_release::{bundle::Bundle, files::sha384_of_file, list::ReleaseFile, marks::Marks, text::hex};
use azul_storage::{
    beneath::Dir,
    ctl::Quiet,
    durable::{self, Blob, Expect, Mode, Publish},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    anchors::{self, UpdatePolicy},
    azlin_config::{AzlinConfig, Channel, UpdatesSection},
};

pub mod engine;
pub mod install;
pub mod opened;
pub mod owner;
pub mod seen;
/// The update kit inside an app: registration, the periodic check, the banner, "Update now".
#[cfg(feature = "azul")]
pub mod app;

/// The folder of the registry folders, in the shared config's folder.
pub const APPS_DIR: &str = "apps";
/// The registration of an app, in its registry folder.
pub const REGISTRATION_FILE: &str = "current.json";
/// A verified update waiting for the user's yes.
pub const STAGED_FILE: &str = "staged.json";
/// The app's "Update now", for the manager.
pub const REQUEST_FILE: &str = "request.json";
/// The release an installed version came from, beside its binary (`current/`, `prev/`).
pub const RELEASE_FILE: &str = "release.json";
/// The registry key of AzWorkspace itself: an app finds the manager's program by its
/// registration to hand it an "Update now".
pub const MANAGER_KEY: &str = "installmgr";

/// The program of the app `key` on this computer, from its registration in the Azlin folder. `None`: it was never started here, or the
/// program is gone.
#[must_use]
pub fn program_of(azlin_dir: &Path, key: &str) -> Option<PathBuf> {
    let registration: Registration = read_json(&azlin_dir.join(APPS_DIR).join(key).join(REGISTRATION_FILE))?;
    let program = PathBuf::from(registration.binary);
    program.exists().then_some(program)
}

/// The folders of one app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    /// The app's key (`azwriter`).
    pub key: String,
    /// `<azlin>/apps/<key>`: the registration, the staged update, the request, the engine's state.
    pub registry: PathBuf,
    /// `<install_dir>/<key>`: `current/` and `prev/`.
    pub install: PathBuf,
}

impl AppPaths {
    /// The folders of the app `key`, under the shared config's folder `azlin_dir` and the
    /// install folder `install_dir`.
    #[must_use]
    pub fn new(azlin_dir: &Path, install_dir: &Path, key: &str) -> AppPaths {
        AppPaths {
            key: key.to_string(),
            registry: azlin_dir.join(APPS_DIR).join(key),
            install: install_dir.join(key),
        }
    }

    /// `current.json`.
    #[must_use]
    pub fn registration(&self) -> PathBuf {
        self.registry.join(REGISTRATION_FILE)
    }

    /// `staged.json`.
    #[must_use]
    pub fn staged(&self) -> PathBuf {
        self.registry.join(STAGED_FILE)
    }

    /// `request.json`.
    #[must_use]
    pub fn request(&self) -> PathBuf {
        self.registry.join(REQUEST_FILE)
    }

    /// The app's own state for `channel`: the newest version installed from it.
    #[must_use]
    pub fn state(&self, channel: Channel) -> PathBuf {
        self.registry.join("state").join(channel.name())
    }

    /// The folder of what holds for every app: `<azlin>/apps/.updates`. No uninstall takes it along.
    #[must_use]
    pub fn shared(&self) -> PathBuf {
        self.registry.with_file_name(".updates")
    }

    /// What this computer has seen on `channel` (azlin-app-release's `Marks`): the keys and the date of
    /// the list for all apps, the newest version for this one.
    #[must_use]
    pub fn marks(&self, channel: Channel) -> Place {
        Place::new(&self.shared(), &self.registry.join("state"), channel.name())
    }

    /// The lock of the app's folders: outside of them, so an uninstall keeps it to its end.
    #[must_use]
    pub fn lock_file(&self) -> PathBuf {
        self.shared().join(format!("{}.lock", self.key))
    }

    /// Where updates are downloaded to.
    #[must_use]
    pub fn staging(&self) -> PathBuf {
        self.registry.join("staging")
    }

    /// The file a staged update of `version` is kept in: `staging/<key>-<version>.bin`, BUILT here
    /// from the app and the version. `staged.json` names a file too, but nothing reads a path
    /// out of it: whoever can write that file (a process of the user, a synced folder) must not
    /// choose what is installed or deleted (REVIEW Y4). `None` when `version` is not a name a
    /// file can carry ([`safe_version`]).
    #[must_use]
    pub fn staged_file(&self, version: &str) -> Option<PathBuf> {
        safe_version(version).then(|| self.staging().join(format!("{}-{version}.bin", self.key)))
    }

    /// The installed version.
    #[must_use]
    pub fn current(&self) -> PathBuf {
        self.install.join("current")
    }

    /// The version before it, for Revert.
    #[must_use]
    pub fn prev(&self) -> PathBuf {
        self.install.join("prev")
    }
}

/// The install folder: the config's `install_dir`, else `<azlin>/apps` (the registry folders and
/// the programs side by side, writable without sudo).
#[must_use]
pub fn install_dir(azlin_dir: &Path, updates: &UpdatesSection) -> PathBuf {
    match updates.install_dir.as_deref().map(str::trim) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => azlin_dir.join(APPS_DIR),
    }
}

/// The address of the list for the app `key` on `channel`: the config's template with `{app}` and
/// `{channel}` filled in, else the build's own source ([`anchors::UPDATE_SOURCES`]). `None` only in a
/// test build whose config names none: a test never asks the live address.
#[must_use]
pub fn manifest_url_for(updates: &UpdatesSection, key: &str, channel: Channel) -> Option<String> {
    let ours = (!anchors::layers_honoured()).then_some(anchors::UPDATE_SOURCES[0].list);
    let named = updates.manifest_url.as_deref().map(str::trim);
    let template = named.filter(|url| !url.is_empty()).or(ours)?;
    Some(
        template
            .replace("{app}", key)
            .replace("{channel}", channel.name()),
    )
}

/// Which version text can be a part of a file's name (the anchors need it too, so it is in
/// azlin-appkit-config).
pub use azul_appkit_config::update::safe_version;

/// The seconds since 1970.
#[must_use]
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

// ---------------------------------------------------------------------------
// The shared files
// ---------------------------------------------------------------------------

/// One release, in a form that can be kept in a file: the staged update and the installed versions
/// keep theirs, with the whole chain that vouches for it, so a file is checked again from the root key
/// on right before it is installed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Release {
    /// The version.
    pub version: String,
    /// The channel of the list it stands in.
    pub channel: String,
    /// The word of the app in the addresses of the site and of its downloads (`docs`).
    pub folder: String,
    /// Where the file for this system is, and where else.
    pub download_url: String,
    pub mirrors: Vec<String>,
    /// `sha384:` and the hash of the file, to look at. What counts is in the proof. In a test build
    /// without signatures: the `sha256:` pin of the manifest.
    pub digest: String,
    /// What is new: the language and one sentence each.
    pub notes: Vec<(String, String)>,
    /// The program in the version's folder. Written when it is installed; what is signed says it.
    pub program: String,
    /// The signed list and the keys that lead to it. `None` in a test build without signatures.
    pub proof: Option<Bundle>,
}

impl Release {
    /// What is new in `language` (`de`, `de-AT`), one sentence each; the English sentences when there are none in it.
    #[must_use]
    pub fn notes_in(&self, language: &str) -> Vec<&str> {
        let of = |language: &str| -> Vec<&str> {
            let notes = self.notes.iter().filter(|(l, _)| l == language);
            notes.map(|(_, text)| text.as_str()).collect()
        };
        let found = of(language.split('-').next().unwrap_or(language));
        if found.is_empty() {
            of("en")
        } else {
            found
        }
    }
}

/// `current.json`: which version of an app is where.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Registration {
    /// The app's name (`AzWriter`).
    pub name: String,
    /// The app's key (`azwriter`): the registry folder, the config's override, the manifest's
    /// `{app}`.
    pub key: String,
    /// The version of `binary`.
    pub version: String,
    /// The absolute path of the program.
    pub binary: String,
    /// The channel it was installed from (`stable`, `beta`); empty when the app registered itself
    /// and nobody chose one.
    pub channel: String,
    /// The bytes of the installed version (the manager measures them; 0 from the app).
    pub size_bytes: u64,
    /// When this version was installed or first seen, seconds since 1970.
    pub updated_unix: u64,
    /// When the app last started (the app writes it).
    pub launched_unix: u64,
    /// The manager installed `binary`: it may replace, revert and remove it. `false` for a copy
    /// it found (a package manager owns it, or a developer runs a build).
    pub managed: bool,
}

/// `staged.json`: an update fetched and verified in the background.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Staged {
    /// The release it is.
    pub release: Release,
    /// The downloaded file, for people and older readers: NOTHING reads a path out of this field
    /// ([`AppPaths::staged_file`] builds it from the app and the version).
    pub file: String,
    /// The channel it came from.
    pub channel: String,
    /// When it was staged.
    pub staged_unix: u64,
}

/// `request.json`: the app's "Update now".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ApplyRequest {
    /// The version the user said yes to (the staged one).
    pub version: String,
    /// The app's process: the manager installs once it is gone (0: no process to wait for).
    pub pid: u32,
    /// Start the app again afterwards.
    pub relaunch: bool,
    /// When the user asked.
    pub asked_unix: u64,
}

/// The most a file the app and the manager tell each other by may weigh (`current.json`,
/// `staged.json`, `request.json`, `release.json`): a version, a few names and times. Any process of
/// the user can write them, and the manager polls them every few seconds - a sparse file of ten
/// gigabytes is not read into memory whole to be told it is not one of ours
/// (X-DELTA-AZDRIVE-KEYS-35).
pub const STATE_FILE_MAX: u64 = 1 << 20;

/// The text of the file `path` when it is at most `max` bytes and UTF-8; `None` for one that is
/// not there, bigger, or not text. At most `max + 1` bytes are ever read.
#[must_use]
pub fn read_small_text(path: &Path, max: u64) -> Option<String> {
    use std::io::Read as _;
    let file = std::fs::File::open(path).ok()?;
    let mut text = String::new();
    file.take(max.saturating_add(1)).read_to_string(&mut text).ok()?;
    (text.len() as u64 <= max).then_some(text)
}

/// Reads the JSON file `path` (`None`: missing, bigger than [`STATE_FILE_MAX`] or not readable as
/// a `T`).
#[must_use]
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = read_small_text(path, STATE_FILE_MAX)?;
    serde_json::from_str(&text).ok()
}

/// Writes `bytes` to `path` as they are, in the same way [`write_json`] writes a file: staged
/// beside the name, synced, renamed over it ([`azul_storage::durable`]). For a file this code
/// puts back unchanged (the rollback marks an uninstall keeps, X-DELTA-AZDRIVE-KEYS-11).
///
/// # Errors
///
/// The I/O error that stopped the write.
pub fn write_bytes(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    durable::replace(path, bytes, Mode::Private)
}

/// Writes `value` to `path` as JSON, creating the folder: staged beside the name, synced, renamed
/// over it ([`azul_storage::durable`]), so a reader never sees half a file and a power cut leaves
/// the old file or the new one - never the empty file `fs::write` left (the registration, the
/// staged update and the request are what the app and the manager tell each other by). One
/// temporary name per write: the app and the manager write beside each other.
///
/// # Errors
///
/// The I/O error that stopped the write.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(std::io::Error::other)?;
    durable::replace(path, text.as_bytes(), Mode::Private)
}

/// Whether `a` and `b` name the same program: the same path, or the same file once links are
/// followed (a temporary folder on macOS is `/var/...` to one and `/private/var/...` to
/// `current_exe`).
#[must_use]
pub fn same_program(a: &Path, b: &Path) -> bool {
    a == b
        || match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

/// What a started app writes into `current.json` ([`register`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Starting<'a> {
    /// The app's name, key and running version (its About facts).
    pub name: &'a str,
    pub key: &'a str,
    pub version: &'a str,
    /// The running program (`std::env::current_exe`).
    pub binary: &'a Path,
    /// The start's time, seconds since 1970.
    pub now_unix: u64,
}

/// Registers a started app: its name, version and program in `current.json`. A record of the
/// manager's install of ANOTHER program that still exists stays as it is (a second copy runs, a
/// developer's build: the installed one is what the manager keeps current); `false` then.
///
/// # Errors
///
/// The I/O error that stopped the write.
pub fn register(paths: &AppPaths, app: &Starting<'_>) -> std::io::Result<bool> {
    let before: Option<Registration> = read_json(&paths.registration());
    if let Some(before) = &before {
        let installed = Path::new(&before.binary);
        if before.managed && !same_program(installed, app.binary) && installed.exists() {
            return Ok(false);
        }
    }
    let before = before.unwrap_or_default();
    let same = same_program(Path::new(&before.binary), app.binary);
    // The manager's install keeps the path the manager wrote; another copy writes its own.
    let binary = if same && !before.binary.is_empty() {
        before.binary.clone()
    } else {
        app.binary.to_string_lossy().into_owned()
    };
    let same_version = same && before.version == app.version;
    let record = Registration {
        name: app.name.to_string(),
        key: app.key.to_string(),
        version: app.version.to_string(),
        binary,
        channel: before.channel.clone(),
        size_bytes: if same_version { before.size_bytes } else { 0 },
        updated_unix: if same_version && before.updated_unix > 0 {
            before.updated_unix
        } else {
            app.now_unix
        },
        launched_unix: app.now_unix,
        managed: same && before.managed,
    };
    if record != before {
        write_json(&paths.registration(), &record)?;
    }
    Ok(true)
}

/// Writes the app's "Update now" for the manager.
///
/// # Errors
///
/// The I/O error that stopped the write.
pub fn request_apply(paths: &AppPaths, request: &ApplyRequest) -> std::io::Result<()> {
    write_json(&paths.request(), request)
}

// ---------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------

/// What kind of installation a program is (azul's `InstallKind`): whether the manager may touch
/// it at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    /// dpkg / rpm, `/usr`, `/opt` (Homebrew too): the package manager updates it.
    SystemPackageManager,
    Snap,
    Flatpak,
    WindowsStore,
    /// A folder this user may write to.
    UserWritable,
    /// Not writable and not a package manager's: a system-wide manual install.
    ReadOnly,
}

impl InstallKind {
    /// Whether the manager may replace the program.
    #[must_use]
    pub fn is_writable(self) -> bool {
        self == InstallKind::UserWritable
    }
}

/// The rollout gate of a check (azul's `UpdateAudience`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    /// The manager installs it: the machine's cohort decides when a release reaches it.
    Gated,
    /// Someone else installs it (a package manager): it hears of a release once the rollout is
    /// complete.
    NotifyOnly,
    /// A beta tester: every release the moment it is published.
    Tester,
}

/// The gate for a program of kind `kind` on `channel`.
#[must_use]
pub fn audience_for(kind: InstallKind, channel: Channel) -> Audience {
    match (kind.is_writable(), channel) {
        (false, _) => Audience::NotifyOnly,
        (true, Channel::Beta) => Audience::Tester,
        (true, Channel::Stable) => Audience::Gated,
    }
}

/// What a manifest says about an app.
// `Available` holds the whole release, the strings of its signature chain among them. A `Check`
// is made once per check and moved to its reader, never kept in bulk: boxing the release would
// only put a pointer in front of every reader.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Check {
    /// Nothing newer is open to this machine (a release still gated is not shown).
    UpToDate,
    /// A newer release this machine may have.
    Available(Release),
    /// The check could not complete (offline, a bad manifest), in words.
    Failed(String),
}

/// One check's question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckRequest<'a> {
    /// The app's key.
    pub app: &'a str,
    /// Where the list is ([`manifest_url_for`]).
    pub manifest_url: &'a str,
    /// What the list has to prove.
    pub policy: &'a UpdatePolicy,
    /// The installed version (`0` before the first install).
    pub current_version: &'a str,
    /// The channel the manifest is read for.
    pub channel: Channel,
    /// What this computer has seen on the channel ([`AppPaths::marks`]).
    pub marks: &'a Place,
    /// The machine's rollout cohort.
    pub cohort: u8,
    /// The rollout gate the answer goes through.
    pub audience: Audience,
}

/// A file an engine has verified, with the hash of the bytes it looked at: the only thing
/// [`UpdateEngine::stage`] and [`UpdateEngine::verify`] hand back, and the only thing installing
/// takes. A path is not a proof; this is, as far as the engine is trusted - and [`install::place`] hashes
/// the bytes again while it unpacks them, so a file swapped after the check is not installed
/// (REVIEW Y6, X-AR5b-26).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    path: PathBuf,
    sha384: [u8; 48],
    /// The line of the signed list; `None` in a test build without signatures.
    file: Option<ReleaseFile>,
}

impl Verified {
    /// The file `path`, which was just compared with the line `file` of a signed list. Only an
    /// [`UpdateEngine`] makes one.
    #[must_use]
    pub fn listed(path: PathBuf, file: ReleaseFile) -> Verified {
        Verified {
            path,
            sha384: file.sha384,
            file: Some(file),
        }
    }

    /// The bare program `path` that no signed list names, hashed now. Only an [`UpdateEngine`] of a
    /// test build makes one, right after the check that passed.
    ///
    /// # Errors
    ///
    /// Why the file could not be read.
    pub fn of(path: PathBuf) -> Result<Verified, String> {
        let (sha384, _) = sha384_of_file(&path).map_err(|e| e.detail)?;
        Ok(Verified {
            path,
            sha384,
            file: None,
        })
    }

    /// The verified file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The SHA-384 of the bytes that passed.
    #[must_use]
    pub const fn sha384(&self) -> &[u8; 48] {
        &self.sha384
    }

    /// The same as hex.
    #[must_use]
    pub fn sha384_hex(&self) -> String {
        hex(&self.sha384)
    }

    /// The line of the signed list.
    #[must_use]
    pub const fn file(&self) -> Option<&ReleaseFile> {
        self.file.as_ref()
    }

    /// The same proof for the file now called `path` (it was renamed; its bytes are the bytes that
    /// passed).
    #[must_use]
    pub fn renamed(self, path: PathBuf) -> Verified {
        Verified { path, ..self }
    }
}

/// The update engine's calls. Blocking: the app and the manager make them on a `Thread`.
pub trait UpdateEngine: Send + Sync {
    /// Reads the manifest and answers under the cohort and the gate.
    fn check(&self, request: &CheckRequest<'_>) -> Check;
    /// Downloads `release` of the app `app` (its key) into `staging_dir` and verifies what
    /// `policy` demands (the signature chain, whose signed release statement has to be for that
    /// app; or a digest pin the policy accepts alone); the verified file. Nothing refused stays.
    ///
    /// # Errors
    ///
    /// Why the release was refused or could not be fetched.
    fn stage(
        &self,
        app: &str,
        release: &Release,
        staging_dir: &Path,
        policy: &UpdatePolicy,
        marks: &Place,
    ) -> Result<Verified, String>;
    /// Checks a staged file once more before it is installed: what `policy` demands, on the
    /// bytes that are there now.
    ///
    /// # Errors
    ///
    /// Why the file must not be installed.
    fn verify(
        &self,
        app: &str,
        file: &Path,
        release: &Release,
        policy: &UpdatePolicy,
        marks: &Place,
    ) -> Result<Verified, String>;
    /// What kind of installation `program` is.
    fn install_kind(&self, program: &Path) -> InstallKind;
    /// A new rollout cohort, 0 to 99 (drawn once per machine; the caller keeps it).
    fn draw_cohort(&self) -> u8;
    /// Whether unattended work may run at `now_unix` under the maintenance window `rule`
    /// (empty: any time).
    fn within_window(&self, rule: &str, now_unix: u64) -> bool;
}

/// The machine's rollout cohort: the config's, else drawn once now and kept in the config at
/// `config` (whoever runs first, the manager or an app, draws it; every later run reads it).
/// With why the drawn one could not be kept (it is used for this run anyway).
pub fn machine_cohort(
    engine: &dyn UpdateEngine,
    config: &Path,
    updates: &UpdatesSection,
) -> (u8, Option<String>) {
    if let Some(cohort) = updates.cohort {
        return (cohort, None);
    }
    let drawn = engine.draw_cohort().min(99);
    let kept = AzlinConfig::edit(config, |c| {
        if c.updates.cohort.is_none() {
            c.updates.cohort = Some(drawn);
        }
    });
    match kept {
        Ok(c) => (c.updates.cohort.unwrap_or(drawn), None),
        Err(e) => (drawn, Some(format!("{}: {e}", config.display()))),
    }
}

// ---------------------------------------------------------------------------
// One app's background round
// ---------------------------------------------------------------------------

/// Moves the verified file to `kept` (`staging/<key>-<version>.bin`): the name every reader
/// derives. The bytes are the bytes that passed; only the name changes.
fn keep_as(verified: &Verified, kept: &Path) -> Result<(), String> {
    if verified.path() == kept {
        return Ok(());
    }
    // A file of an earlier attempt under that name is replaced in one step ([`durable`] does what a
    // rename onto it cannot do on Windows), and the file that lands is synced first.
    let placed = (|| -> std::io::Result<()> {
        let folder = |path: &Path| {
            path.parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."))
        };
        let name = |path: &Path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::InvalidInput, "no file name")
                })
        };
        let (from_dir, to_dir) = (
            Dir::open_following(&folder(verified.path()))?,
            Dir::open_following(&folder(kept))?,
        );
        let (from_name, to_name) = (name(verified.path())?, name(kept)?);
        durable::publish_staged(
            &to_dir,
            &to_name,
            Blob {
                dir: &from_dir,
                name: &from_name,
            },
            Publish::new(Expect::Any, Mode::Shared, &Quiet),
        )
        .map(|_| ())
        .map_err(std::io::Error::from)
    })();
    placed.map_err(|e| {
        let _ = std::fs::remove_file(verified.path());
        format!("{}: {e}", kept.display())
    })
}

/// The highest level of a shared document that a signed list of the channel of `marks` named, as this computer keeps it; 0: none did. The document asks for
/// it when a manager raised it to a level that this program does not know (azlin-together's `set_released_level`).
#[must_use]
pub fn released_document_level(marks: &Place) -> u16 {
    match Marks::read(marks) {
        Ok(seen) => seen.document_level,
        Err(why) => {
            // The raise is passed over then, and the person writes on: that is the same as before the first check.
            eprintln!("[update] the level of documents is not known: {why}");
            0
        }
    }
}

/// What one background round works with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Round {
    /// The app's folders (the state, the staging, `staged.json`).
    pub paths: AppPaths,
    /// The installed version.
    pub current_version: String,
    /// The check's question: the manifest, the channel, the machine's cohort, the gate.
    pub manifest_url: String,
    pub channel: Channel,
    pub cohort: u8,
    pub audience: Audience,
    /// What staging has to prove (the build's root key; [`crate::anchors::update_policy`]).
    pub policy: UpdatePolicy,
    /// The policy's auto-update: stage what is found.
    pub autoupdate: bool,
    /// The version the user skips.
    pub skip_version: Option<String>,
    /// The maintenance window staging waits for (empty: any time).
    pub maintenance_window: String,
}

/// What a background round found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RoundOutcome {
    UpToDate,
    /// A newer release, not staged: auto-update is off, someone else installs the app, or the
    /// maintenance window is closed.
    Available(Release),
    /// A newer release, verified and waiting ([`AppPaths::staged`]).
    Staged(Staged),
    /// The newer release is the one the user skips, and it closes no hole.
    Skipped(String),
    Failed(String),
}

/// One app's round: check its manifest under the machine's cohort and, when the policy and the
/// maintenance window say so, stage what it found and keep it in `staged.json`. An update staged
/// before is not fetched again. Blocking: run it on a `Thread`.
pub fn background_round(engine: &dyn UpdateEngine, round: &Round, now_unix: u64) -> RoundOutcome {
    let marks = round.paths.marks(round.channel);
    let release = match engine.check(&CheckRequest {
        app: &round.paths.key,
        manifest_url: &round.manifest_url,
        policy: &round.policy,
        current_version: &round.current_version,
        channel: round.channel,
        marks: &marks,
        cohort: round.cohort,
        audience: round.audience,
    }) {
        Check::UpToDate => return RoundOutcome::UpToDate,
        Check::Failed(why) => return RoundOutcome::Failed(why),
        Check::Available(release) => release,
    };
    let weight = release.weight(&round.paths.key, &round.current_version);
    if weight == seen::Weight::Ordinary && round.skip_version.as_deref() == Some(release.version.as_str()) {
        return RoundOutcome::Skipped(release.version);
    }
    // Where this release is kept is BUILT from the app and the version, never read from a file.
    let Some(kept) = round.paths.staged_file(&release.version) else {
        return RoundOutcome::Failed(format!(
            "the version {:?} the update source names cannot be a file's name",
            release.version
        ));
    };
    if let Some(staged) = read_json::<Staged>(&round.paths.staged()) {
        if staged.release.version == release.version && kept.exists() {
            // The record only says "it was staged"; the release is the one just checked.
            return RoundOutcome::Staged(Staged {
                release,
                file: kept.to_string_lossy().into_owned(),
                ..staged
            });
        }
    }
    let unattended = round.autoupdate
        && round.audience != Audience::NotifyOnly
        && engine.within_window(&round.maintenance_window, now_unix);
    if !unattended {
        return RoundOutcome::Available(release);
    }
    match engine.stage(
        &round.paths.key,
        &release,
        &round.paths.staging(),
        &round.policy,
        &marks,
    ) {
        Ok(verified) => {
            if let Err(why) = keep_as(&verified, &kept) {
                return RoundOutcome::Failed(why);
            }
            let staged = Staged {
                release,
                file: kept.to_string_lossy().into_owned(),
                channel: round.channel.name().to_string(),
                staged_unix: now_unix,
            };
            match write_json(&round.paths.staged(), &staged) {
                Ok(()) => {
                    // The record names this one: the files of releases staged before are of no use
                    // and each is a whole program (X-DELTA-AZDRIVE-KEYS-35).
                    prune_staging(&round.paths, &kept);
                    RoundOutcome::Staged(staged)
                }
                Err(e) => RoundOutcome::Failed(format!("{}: {e}", round.paths.staged().display())),
            }
        }
        Err(why) => RoundOutcome::Failed(why),
    }
}

/// Removes the other releases of the app staged before: `<key>-<version>.bin` in the staging
/// folder besides `keep`, and nothing else - a name the code does not build is somebody's own.
fn prune_staging(paths: &AppPaths, keep: &Path) {
    let prefix = format!("{}-", paths.key);
    let Ok(entries) = std::fs::read_dir(paths.staging()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let ours = path.file_name().and_then(|n| n.to_str()).is_some_and(|name| {
            name.strip_prefix(prefix.as_str())
                .and_then(|rest| rest.strip_suffix(".bin"))
                .is_some_and(safe_version)
        });
        let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
        if ours && is_file && path != keep {
            if let Err(e) = std::fs::remove_file(&path) {
                eprintln!("[update] the release staged before stays: {}: {e}", path.display());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The engine of the apps
// ---------------------------------------------------------------------------

/// The engine of the apps: [`engine::ListEngine`] over azul's HTTP client, and what only libazul
/// knows (the kind of an installation, the cohort, the maintenance window).
#[cfg(feature = "azul")]
#[derive(Default)]
pub struct AzulEngine {
    kept: std::sync::Mutex<engine::KeptLists>,
}

#[cfg(feature = "azul")]
mod azul_engine;

/// A reason of an engine as a sentence of the window: a refusal in its language, anything else as it is.
/// What exactly was wrong goes to the log.
#[cfg(feature = "azul")]
#[must_use]
pub fn said(why: &str) -> String {
    match engine::refusal_key(why) {
        Some(key) => {
            eprintln!("[update] {why}");
            crate::l10n::t(key)
        }
        None => why.to_string(),
    }
}

#[cfg(test)]
mod testkit;

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use azul_storage::testing::TempDir;

    use super::*;

    /// An engine that answers from a table and records what it was asked.
    #[derive(Default)]
    struct FakeEngine {
        answer: Mutex<Option<Check>>,
        stage_error: Option<String>,
        window_open: bool,
        staged_versions: Mutex<Vec<String>>,
    }

    impl FakeEngine {
        fn answering(check: Check) -> FakeEngine {
            FakeEngine {
                answer: Mutex::new(Some(check)),
                window_open: true,
                ..FakeEngine::default()
            }
        }
    }

    impl UpdateEngine for FakeEngine {
        fn check(&self, _: &CheckRequest<'_>) -> Check {
            self.answer.lock().unwrap().clone().unwrap_or(Check::UpToDate)
        }
        fn stage(
            &self,
            _: &str,
            release: &Release,
            staging_dir: &Path,
            _: &UpdatePolicy,
            _: &Place,
        ) -> Result<Verified, String> {
            if let Some(why) = &self.stage_error {
                return Err(why.clone());
            }
            self.staged_versions.lock().unwrap().push(release.version.clone());
            std::fs::create_dir_all(staging_dir).map_err(|e| e.to_string())?;
            let file = staging_dir.join(format!("app-{}.bin", release.version));
            std::fs::write(&file, b"bytes").map_err(|e| e.to_string())?;
            Verified::of(file)
        }
        fn verify(
            &self,
            _: &str,
            file: &Path,
            _: &Release,
            _: &UpdatePolicy,
            _: &Place,
        ) -> Result<Verified, String> {
            Verified::of(file.to_path_buf())
        }
        fn install_kind(&self, _: &Path) -> InstallKind {
            InstallKind::UserWritable
        }
        fn draw_cohort(&self) -> u8 {
            42
        }
        fn within_window(&self, _: &str, _: u64) -> bool {
            self.window_open
        }
    }

    fn release(version: &str) -> Release {
        Release {
            version: version.to_string(),
            download_url: format!("http://example.org/app-{version}.bin"),
            ..Release::default()
        }
    }

    fn round(dir: &Path) -> Round {
        Round {
            paths: AppPaths::new(dir, &dir.join("apps"), "azwriter"),
            current_version: "1.0.0".to_string(),
            manifest_url: "http://example.org/azwriter/stable.json".to_string(),
            channel: Channel::Stable,
            cohort: 42,
            audience: Audience::Gated,
            policy: UpdatePolicy::DigestOnly,
            autoupdate: true,
            skip_version: None,
            maintenance_window: String::new(),
        }
    }

    #[test]
    fn an_apps_folders_are_its_registry_folder_and_its_install_folder() {
        let p = AppPaths::new(Path::new("/h/.azlin"), Path::new("/h/.azlin/apps"), "azwriter");
        assert_eq!(p.registration(), Path::new("/h/.azlin/apps/azwriter/current.json"));
        assert_eq!(p.state(Channel::Beta), Path::new("/h/.azlin/apps/azwriter/state/beta"));
        // what holds for every app is outside of the folder that an uninstall removes
        assert_eq!(p.marks(Channel::Beta).folder(), p.state(Channel::Beta));
        assert_eq!(p.marks(Channel::Beta).keys_file(), Path::new("/h/.azlin/apps/.updates/all/update-state.json"));
        assert_eq!(p.lock_file(), Path::new("/h/.azlin/apps/.updates/azwriter.lock"));
        assert_eq!(p.current(), Path::new("/h/.azlin/apps/azwriter/current"));
        assert_eq!(p.prev(), Path::new("/h/.azlin/apps/azwriter/prev"));
        let mut updates = UpdatesSection::default();
        assert_eq!(install_dir(Path::new("/h/.azlin"), &updates), Path::new("/h/.azlin/apps"));
        updates.install_dir = Some("/data/apps".to_string());
        assert_eq!(install_dir(Path::new("/h/.azlin"), &updates), Path::new("/data/apps"));
    }

    #[test]
    fn the_list_is_where_the_config_says_or_at_the_builds_own_source() {
        let mut updates = UpdatesSection::default();
        let ours = manifest_url_for(&updates, "azwriter", Channel::Beta);
        if anchors::layers_honoured() {
            assert_eq!(ours, None, "a test build never asks the live address");
        } else {
            assert_eq!(
                ours.as_deref(),
                Some("https://azlin.io/dl/updates/beta.json")
            );
        }
        updates.manifest_url = Some("  ".to_string());
        assert_eq!(manifest_url_for(&updates, "azwriter", Channel::Beta), ours);
        updates.manifest_url = Some("https://example.org/{app}/{channel}/updates.json".to_string());
        assert_eq!(
            manifest_url_for(&updates, "azwriter", Channel::Beta).as_deref(),
            Some("https://example.org/azwriter/beta/updates.json")
        );
    }

    #[test]
    fn the_news_of_a_release_come_in_the_language_of_the_window_or_in_english() {
        let note = |language: &str, text: &str| (language.to_string(), text.to_string());
        let release = Release {
            notes: vec![
                note("en", "One."),
                note("en", "Two."),
                note("de", "Eins."),
            ],
            ..Release::default()
        };
        assert_eq!(release.notes_in("de-AT"), ["Eins."]);
        assert_eq!(release.notes_in("en-US"), ["One.", "Two."]);
        assert_eq!(release.notes_in("fr"), ["One.", "Two."]);
        assert!(Release::default().notes_in("de").is_empty());
    }

    #[test]
    fn a_package_managers_copy_hears_late_a_tester_at_once_and_the_rest_by_cohort() {
        assert_eq!(audience_for(InstallKind::Flatpak, Channel::Beta), Audience::NotifyOnly);
        assert_eq!(audience_for(InstallKind::ReadOnly, Channel::Stable), Audience::NotifyOnly);
        assert_eq!(audience_for(InstallKind::UserWritable, Channel::Beta), Audience::Tester);
        assert_eq!(audience_for(InstallKind::UserWritable, Channel::Stable), Audience::Gated);
    }

    #[test]
    fn a_started_app_registers_itself_but_never_over_the_managers_install_of_another_copy() {
        let dir = TempDir::new("update-register");
        let paths = AppPaths::new(dir.path(), &dir.path().join("apps"), "azwriter");
        let dev = dir.path().join("target/AzWriter");
        let start = |binary: &Path, version: &str, now: u64| {
            register(
                &paths,
                &Starting {
                    name: "AzWriter",
                    key: "azwriter",
                    version,
                    binary,
                    now_unix: now,
                },
            )
            .unwrap()
        };
        assert!(start(&dev, "0.1.0", 10));
        let r: Registration = read_json(&paths.registration()).unwrap();
        assert_eq!((r.version.as_str(), r.updated_unix, r.managed), ("0.1.0", 10, false));

        // The manager installs; its record names its own program.
        let installed = paths.current().join("AzWriter");
        std::fs::create_dir_all(paths.current()).unwrap();
        std::fs::write(&installed, b"program").unwrap();
        let managed = Registration {
            name: "AzWriter".into(),
            key: "azwriter".into(),
            version: "2.0.0".into(),
            binary: installed.to_string_lossy().into_owned(),
            channel: "stable".into(),
            size_bytes: 7,
            updated_unix: 20,
            launched_unix: 0,
            managed: true,
        };
        write_json(&paths.registration(), &managed).unwrap();
        assert!(!start(&dev, "0.1.0", 30), "the developer's build leaves the install's record");
        assert_eq!(read_json::<Registration>(&paths.registration()).unwrap(), managed);

        // The installed program itself only notes its start.
        assert!(start(&installed, "2.0.0", 40));
        let r: Registration = read_json(&paths.registration()).unwrap();
        assert_eq!(
            (r.managed, r.size_bytes, r.updated_unix, r.launched_unix, r.channel.as_str()),
            (true, 7, 20, 40, "stable")
        );
    }

    #[test]
    fn the_program_of_an_app_is_the_registered_one_while_it_is_there() {
        let dir = TempDir::new("update-program-of");
        assert_eq!(program_of(dir.path(), MANAGER_KEY), None);
        let program = dir.path().join("AzWorkspace");
        std::fs::write(&program, b"program").unwrap();
        let paths = AppPaths::new(dir.path(), &dir.path().join("apps"), MANAGER_KEY);
        let record = Registration { binary: program.to_string_lossy().into_owned(), ..Registration::default() };
        write_json(&paths.registration(), &record).unwrap();
        assert_eq!(program_of(dir.path(), MANAGER_KEY).as_deref(), Some(program.as_path()));
        std::fs::remove_file(&program).unwrap();
        assert_eq!(program_of(dir.path(), MANAGER_KEY), None);
    }

    #[test]
    fn a_program_reached_through_a_link_is_the_same_program() {
        let dir = TempDir::new("update-same");
        let program = dir.path().join("AzWriter");
        std::fs::write(&program, b"program").unwrap();
        assert!(same_program(&program, &program));
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(dir.path(), &link).unwrap();
            assert!(same_program(&program, &link.join("AzWriter")));
        }
        assert!(!same_program(&program, &dir.path().join("other")));
    }

    #[test]
    fn a_round_stages_what_it_finds_once_and_keeps_it_for_the_banner() {
        let dir = TempDir::new("update-round");
        let engine = FakeEngine::answering(Check::Available(release("2.0.0")));
        let r = round(dir.path());
        let RoundOutcome::Staged(staged) = background_round(&engine, &r, 100) else {
            panic!("an available release is staged");
        };
        assert_eq!(staged.release.version, "2.0.0");
        assert_eq!(staged.channel, "stable");
        assert!(Path::new(&staged.file).exists());
        assert_eq!(
            Path::new(&staged.file),
            r.paths.staged_file("2.0.0").unwrap(),
            "kept under the name built from the app and the version"
        );
        assert_eq!(read_json::<Staged>(&r.paths.staged()), Some(staged.clone()));
        // The next round finds it staged: no second download.
        assert_eq!(background_round(&engine, &r, 200), RoundOutcome::Staged(staged));
        assert_eq!(*engine.staged_versions.lock().unwrap(), vec!["2.0.0".to_string()]);
    }

    /// X-DELTA-AZDRIVE-KEYS-35: a round that stages the next release left the files of the ones
    /// before it - a whole program each, for ever. Only `<key>-<version>.bin` of this app goes.
    #[test]
    fn x_delta_azdrive_keys_35_a_staged_release_takes_the_older_staged_ones_with_it() {
        let dir = TempDir::new("update-round-prune");
        let engine = FakeEngine::answering(Check::Available(release("2.0.0")));
        let r = round(dir.path());
        std::fs::create_dir_all(r.paths.staging()).unwrap();
        let old = r.paths.staged_file("1.5.0").unwrap();
        let older = r.paths.staged_file("1.0.0").unwrap();
        let other_app = r.paths.staging().join("azclock-1.0.0.bin");
        let notes = r.paths.staging().join("azwriter-notes.txt");
        let not_a_version = r.paths.staging().join("azwriter-.bin");
        for file in [&old, &older, &other_app, &notes, &not_a_version] {
            std::fs::write(file, b"x").unwrap();
        }
        let RoundOutcome::Staged(staged) = background_round(&engine, &r, 100) else {
            panic!("an available release is staged");
        };
        assert!(Path::new(&staged.file).exists(), "the release just staged stays");
        assert!(!old.exists() && !older.exists(), "the releases staged before are gone");
        assert!(other_app.exists(), "another app's staging is not ours");
        assert!(notes.exists() && not_a_version.exists(), "names the code does not build stay");
    }

    /// X-DELTA-AZDRIVE-KEYS-35: the files the app and the manager tell each other by were read whole
    /// into memory; a sparse file of any size could be put there by any process of the user.
    #[test]
    fn x_delta_azdrive_keys_35_a_state_file_over_the_limit_is_not_read() {
        let dir = TempDir::new("update-bounded-read");
        let file = dir.path().join("request.json");
        std::fs::write(&file, br#"{"pid": 7, "relaunch": true}"#).unwrap();
        let request: ApplyRequest = read_json(&file).expect("a small file reads");
        assert_eq!((request.pid, request.relaunch), (7, true));

        // exactly the limit reads, one byte more does not
        let at = dir.path().join("at.txt");
        std::fs::write(&at, vec![b'a'; 16]).unwrap();
        assert_eq!(read_small_text(&at, 16).map(|text| text.len()), Some(16));
        assert_eq!(read_small_text(&at, 15), None);
        // a file of the limit's size and more is not read into memory (a sparse one costs nothing
        // to make)
        let big = dir.path().join("big.json");
        let handle = std::fs::File::create(&big).unwrap();
        handle.set_len(STATE_FILE_MAX + 1).unwrap();
        assert_eq!(read_json::<ApplyRequest>(&big), None);
        assert_eq!(read_small_text(&big, STATE_FILE_MAX), None);
        // not text, not there
        std::fs::write(dir.path().join("bin"), [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(read_small_text(&dir.path().join("bin"), 16), None);
        assert_eq!(read_small_text(&dir.path().join("none"), 16), None);
    }

    #[test]
    fn a_round_only_reports_when_auto_update_is_off_the_copy_is_not_ours_or_the_window_is_closed() {
        let dir = TempDir::new("update-round-quiet");
        let engine = FakeEngine::answering(Check::Available(release("2.0.0")));
        let mut r = round(dir.path());
        r.autoupdate = false;
        assert_eq!(background_round(&engine, &r, 1), RoundOutcome::Available(release("2.0.0")));
        r.autoupdate = true;
        r.audience = Audience::NotifyOnly;
        assert_eq!(background_round(&engine, &r, 1), RoundOutcome::Available(release("2.0.0")));
        let closed = FakeEngine {
            window_open: false,
            ..FakeEngine::answering(Check::Available(release("2.0.0")))
        };
        r.audience = Audience::Gated;
        assert_eq!(background_round(&closed, &r, 1), RoundOutcome::Available(release("2.0.0")));
        assert!(engine.staged_versions.lock().unwrap().is_empty());
        assert!(!r.paths.staged().exists());
    }

    /// "Skip this version" and the normal Revert set the same mark.
    #[test]
    fn a_security_fix_is_not_skipped() {
        use azul_app_release::safe_from::SafeFrom;
        let dir = TempDir::new("update-round-fix");
        let web = testkit::Web::at(&dir.path().join("web"));
        let offered = |safe_from: Option<SafeFrom>| {
            let list = testkit::Publish { safe_from, ..testkit::Publish::stable("2.0.0") };
            web.publish(&list, &["AzWriter"]);
            let bundle = std::fs::read(web.folder.join("stable.json")).unwrap();
            Release { proof: Some(Bundle::from_bytes(&bundle).unwrap()), ..release("2.0.0") }
        };
        let mut r = round(dir.path());
        r.skip_version = Some("2.0.0".to_string());
        r.autoupdate = false;
        for (safe_from, is_fix) in [
            (None, false),
            (Some(SafeFrom::Version("1.0.0".into())), false),
            (Some(SafeFrom::Version("1.0.1".into())), true),
            (Some(SafeFrom::Version("2.0.0".into())), true),
            // it has the hole too
            (Some(SafeFrom::NotYet), false),
        ] {
            let what = format!("{safe_from:?}");
            let release = offered(safe_from);
            let engine = FakeEngine::answering(Check::Available(release.clone()));
            let wanted = if is_fix { RoundOutcome::Available(release) } else { RoundOutcome::Skipped("2.0.0".to_string()) };
            assert_eq!(background_round(&engine, &r, 1), wanted, "{what}");
        }
    }

    #[test]
    fn a_round_skips_the_skipped_version_and_says_why_staging_failed() {
        let dir = TempDir::new("update-round-skip");
        let engine = FakeEngine::answering(Check::Available(release("2.0.0")));
        let mut r = round(dir.path());
        r.skip_version = Some("2.0.0".to_string());
        assert_eq!(background_round(&engine, &r, 1), RoundOutcome::Skipped("2.0.0".to_string()));
        r.skip_version = Some("1.5.0".to_string());
        let refusing = FakeEngine {
            stage_error: Some("artifact signature invalid".to_string()),
            ..FakeEngine::answering(Check::Available(release("2.0.0")))
        };
        assert_eq!(
            background_round(&refusing, &r, 1),
            RoundOutcome::Failed("artifact signature invalid".to_string())
        );
        assert!(!r.paths.staged().exists(), "nothing refused is kept for the banner");
        let up_to_date = FakeEngine::answering(Check::UpToDate);
        assert_eq!(background_round(&up_to_date, &r, 1), RoundOutcome::UpToDate);
    }

    #[test]
    fn the_cohort_is_drawn_once_and_kept_in_the_config() {
        let dir = TempDir::new("update-cohort");
        let config = dir.path().join("config.json");
        let engine = FakeEngine::default();
        let (drawn, problem) = machine_cohort(&engine, &config, &UpdatesSection::default());
        assert_eq!((drawn, problem), (42, None));
        let (c, _) = AzlinConfig::load(&config);
        assert_eq!(c.updates.cohort, Some(42));
        let mut kept = c.updates.clone();
        kept.cohort = Some(7);
        assert_eq!(machine_cohort(&engine, &config, &kept).0, 7, "a kept cohort is never drawn again");
    }

    /// REVIEW Y4: staged.json is a file any process of the user (or a synced folder) can write; the
    /// file a staged update is kept in is built by the code from the app and the version.
    #[test]
    fn y4_the_staged_file_is_where_the_code_keeps_it_not_where_staged_json_says() {
        let dir = TempDir::new("update-y4");
        let engine = FakeEngine::answering(Check::Available(release("2.0.0")));
        let r = round(dir.path());
        let kept = r.paths.staged_file("2.0.0").unwrap();
        assert_eq!(kept, r.paths.staging().join("azwriter-2.0.0.bin"));
        let RoundOutcome::Staged(staged) = background_round(&engine, &r, 1) else {
            panic!("staged");
        };
        assert!(kept.exists() && !r.paths.staging().join("app-2.0.0.bin").exists());
        assert_eq!(staged.file, kept.to_string_lossy());

        // A planted record names a file elsewhere: only the file under the code's name counts.
        let elsewhere = dir.path().join("planted.bin");
        std::fs::write(&elsewhere, b"x").unwrap();
        std::fs::remove_file(&kept).unwrap();
        write_json(
            &r.paths.staged(),
            &Staged {
                release: release("2.0.0"),
                file: elsewhere.to_string_lossy().into_owned(),
                channel: "stable".into(),
                staged_unix: 1,
            },
        )
        .unwrap();
        let again = background_round(&engine, &r, 2);
        let RoundOutcome::Staged(fresh) = again else {
            panic!("a record whose file is gone stages again");
        };
        assert_eq!(fresh.file, kept.to_string_lossy(), "the planted path is not carried on");
        assert_eq!(*engine.staged_versions.lock().unwrap(), vec!["2.0.0".to_string(); 2]);
        assert!(elsewhere.exists(), "and it is not touched");
    }

    #[test]
    fn y4_a_version_that_is_no_file_name_is_never_staged_and_never_makes_a_path() {
        let dir = TempDir::new("update-y4-name");
        let paths = AppPaths::new(dir.path(), &dir.path().join("apps"), "azwriter");
        for bad in [
            "",
            ".",
            "..",
            "../../x",
            "2.0.0/../../x",
            "2.0.0\\x",
            ".hidden",
            "a b",
            "2.0.0\n",
            &"9".repeat(65),
        ] {
            assert!(!safe_version(bad), "{bad:?}");
            assert_eq!(paths.staged_file(bad), None, "{bad:?}");
        }
        for good in ["1", "2.0.0", "2.1.0-rc.1", "2.0.0+build_5", "v1.2"] {
            assert!(safe_version(good), "{good}");
            assert!(paths.staged_file(good).unwrap().starts_with(paths.staging()), "{good}");
        }
        // A manifest that names such a version stages nothing, outside the folder or in it.
        let engine = FakeEngine::answering(Check::Available(release("../../escape")));
        let r = round(dir.path());
        let outcome = background_round(&engine, &r, 1);
        assert!(matches!(outcome, RoundOutcome::Failed(_)), "{outcome:?}");
        assert!(engine.staged_versions.lock().unwrap().is_empty(), "not even downloaded");
        assert!(!dir.path().join("escape").exists());
    }

    /// X-AR5a-6: the registration, the staged update and the request are written through
    /// `durable::replace`, which stages a file of its own beside the name. The old code wrote
    /// `<name>.json.tmp` - one name for the app and the manager - so anything standing there (a
    /// folder, a file of a writer that was cut off and is read-only) stopped every later write.
    #[test]
    fn x_ar5a_6_the_updaters_state_files_use_no_fixed_temporary_name() {
        let dir = TempDir::new("update-state-durable");
        let path = dir.path().join("apps/azmail/request.json");
        // The name the old code wrote first is taken by a folder.
        std::fs::create_dir_all(path.with_extension("json.tmp")).unwrap();
        let request = ApplyRequest {
            version: "2.0.0".to_string(),
            pid: 7,
            relaunch: true,
            asked_unix: 1,
        };
        write_json(&path, &request).expect("no fixed temporary name stands in the way");
        assert_eq!(read_json::<ApplyRequest>(&path), Some(request.clone()));
        // A second write replaces the first in one step and leaves nothing of its own.
        let later = ApplyRequest { pid: 8, ..request };
        write_json(&path, &later).unwrap();
        assert_eq!(read_json::<ApplyRequest>(&path), Some(later));
        let names: Vec<String> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names
                .iter()
                .all(|n| n == "request.json" || n == "request.json.tmp"),
            "{names:?}"
        );
    }

    /// X-AR5a-6: the kept download takes the name every reader derives, replacing an earlier
    /// attempt under it in one step; the staged name is gone afterwards.
    #[test]
    fn x_ar5a_6_the_kept_download_replaces_an_earlier_attempt_under_its_name() {
        let dir = TempDir::new("update-keep-durable");
        let staged = dir.path().join("AzWriter.download");
        let kept = dir.path().join("azwriter-2.0.0.bin");
        std::fs::write(&staged, b"program 2.0.0").unwrap();
        std::fs::write(&kept, b"an earlier attempt").unwrap();
        let verified = Verified::of(staged.clone()).unwrap();
        keep_as(&verified, &kept).expect("kept");
        assert_eq!(std::fs::read(&kept).unwrap(), b"program 2.0.0");
        assert!(!staged.exists(), "the download was renamed, not copied");
        assert!(
            keep_as(&Verified::of(kept.clone()).unwrap(), &kept).is_ok(),
            "already there"
        );
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["azwriter-2.0.0.bin".to_string()], "{names:?}");
    }

    #[test]
    fn the_shared_files_round_trip_and_a_missing_one_is_none() {
        let dir = TempDir::new("update-files");
        let path = dir.path().join("apps/azmail/request.json");
        assert_eq!(read_json::<ApplyRequest>(&path), None);
        let request = ApplyRequest {
            version: "2.0.0".into(),
            pid: 4242,
            relaunch: true,
            asked_unix: 9,
        };
        request_apply(
            &AppPaths::new(dir.path(), &dir.path().join("apps"), "azmail"),
            &request,
        )
        .unwrap();
        assert_eq!(read_json::<ApplyRequest>(&path), Some(request));
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(read_json::<ApplyRequest>(&path), None);
    }
}
