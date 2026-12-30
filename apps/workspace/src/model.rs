//! AzWorkspace's model without azul types: the apps it offers, the steps of the first-run
//! wizard, what installing, updating, reverting and uninstalling do on disk, the shortcuts each
//! platform gets and the package managers it points to. The update engine's calls go through
//! azlin-appkit's `UpdateEngine` (a fake in the tests). Tested without a window.
//!
//! On disk an app is `<install_dir>/<key>/current/<program>` with its `release.json` beside it,
//! the version before in `prev/` (one is kept), and its registry folder
//! `<azlin>/apps/<key>/` (azlin-appkit's `update` module). Nothing here asks for administrator
//! rights: a folder the user cannot write to is an error that names the package manager instead.

use azlin_app_identity::AppIdentity;
use std::path::{Path, PathBuf};

use azul_appkit::{
    anchors::{self, NoRootKey, UpdatePolicy},
    azlin_config::{AzlinConfig, Channel, UpdatesSection},
    update::{
        audience_for, background_round, install, manifest_url_for, read_json,
        trial::{self, DidNotStart, Trial},
        write_bytes,
        AppPaths, ApplyRequest, Audience, Check, CheckRequest, InstallKind, Registration, Release, Round,
        RoundOutcome, Staged, UpdateEngine, Verified, APPS_DIR, REQUEST_FILE, STATE_FILE_MAX,
    },
};

use crate::wish::Wish;

/// One megabyte.
pub const MB: u64 = 1024 * 1024;

/// The rollback marks the engine keeps for an app: `<registry>/state/<channel>/update-state.json`
/// (azul-layout's `UpdateState`). They outlive the program: see [`uninstall`].
const UPDATE_STATE_FILE: &str = "update-state.json";

// ---------------------------------------------------------------------------
// The apps
// ---------------------------------------------------------------------------

/// One thing the manager installs: an app, or the runtime the apps share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppEntry {
    /// The key: the registry folder, the manifest's `{app}`, the config's override (`azwriter`).
    pub key: &'static str,
    /// The name, and the program's file name without `.exe` (`AzWriter`).
    pub name: &'static str,
    /// The icon the lists show (azul's icon names).
    pub icon: &'static str,
    /// What it is: a message of the manager's resources.
    pub summary_key: &'static str,
    /// About how many MB it takes installed: the wizard's estimate before anything is fetched.
    pub size_mb: u64,
    /// The XDG menu category of its `.desktop` file.
    pub category: &'static str,
    /// The wizard's group (an index into [`GROUPS`]).
    pub group: usize,
}

/// The key of the runtime the apps share (libazul): installed with every app, never alone.
pub const RUNTIME_KEY: &str = "runtime";

/// The runtime: the shared library every app links against. Required, no shortcut, no banner.
pub static RUNTIME: AppEntry = AppEntry {
    key: RUNTIME_KEY,
    name: "Azlin runtime",
    icon: "memory",
    summary_key: "azworkspace-app-runtime",
    size_mb: 70,
    category: "",
    group: 0,
};

/// The wizard's groups of apps, as message keys, in order.
pub const GROUPS: [&str; 4] = [
    "azworkspace-group-office",
    "azworkspace-group-communication",
    "azworkspace-group-media",
    "azworkspace-group-tools",
];

const fn app(
    key: &'static str,
    name: &'static str,
    icon: &'static str,
    summary_key: &'static str,
    size_mb: u64,
    category: &'static str,
    group: usize,
) -> AppEntry {
    AppEntry {
        key,
        name,
        icon,
        summary_key,
        size_mb,
        category,
        group,
    }
}

/// The `app.toml` and `icon.png` of an app of this repository.
macro_rules! identity {
    ($dir:literal) => {
        AppIdentity::new(
            include_str!(concat!("../../", $dir, "/app.toml")),
            include_bytes!(concat!("../../", $dir, "/icon.png")),
        )
    };
}

/// Who the apps this manager knows ([`entry`]) are to the system: the id, the names and the icon, from the files of each app.
static IDENTITIES: [AppIdentity; 31] = [
    identity!("writer"),
    identity!("sheets"),
    identity!("show"),
    identity!("notes"),
    identity!("pdf"),
    identity!("reader"),
    identity!("review"),
    identity!("companion"),
    identity!("builder"),
    identity!("mail"),
    identity!("calendar"),
    identity!("contacts"),
    identity!("tasks"),
    identity!("meet"),
    identity!("chat"),
    identity!("news"),
    identity!("photo"),
    identity!("paint"),
    identity!("music"),
    identity!("player"),
    identity!("videocut"),
    identity!("drive"),
    identity!("maps"),
    identity!("clock"),
    identity!("calculator"),
    identity!("term"),
    identity!("monitor"),
    identity!("dashboard"),
    identity!("erp"),
    identity!("password-manager"),
    identity!("code"),
];

/// Every app the manager offers (the Azlin apps in production), in the wizard's order.
pub static APPS: [AppEntry; 13] = [
    app("azwriter", "AzWriter", "description", "azworkspace-app-azwriter", 15, "Office;WordProcessor;", 0),
    app("azsheets", "AzSheets", "table_chart", "azworkspace-app-azsheets", 22, "Office;Spreadsheet;", 0),
    app("azshow", "AzShow", "slideshow", "azworkspace-app-azshow", 14, "Office;Presentation;", 0),
    app("aznotes", "AzNotes", "sticky_note_2", "azworkspace-app-aznotes", 10, "Office;", 0),
    app("azreview", "AzReview", "rate_review", "azworkspace-app-azreview", 12, "Development;", 0),
    app("azbuilder", "AzBuilder", "design_services", "azworkspace-app-azbuilder", 53, "Development;GUIDesigner;", 0),
    app("azmail", "AzMail", "mail", "azworkspace-app-azmail", 16, "Network;Email;", 1),
    app("azcalendar", "AzCalendar", "calendar_month", "azworkspace-app-azcalendar", 9, "Office;Calendar;", 1),
    app("azcontacts", "AzContacts", "contacts", "azworkspace-app-azcontacts", 8, "Office;ContactManagement;", 1),
    app("aztasks", "AzTasks", "task_alt", "azworkspace-app-aztasks", 8, "Office;ProjectManagement;", 1),
    app("azmeet", "AzMeet", "video_call", "azworkspace-app-azmeet", 20, "Network;VideoConference;", 1),
    app("azchat", "AzChat", "forum", "azworkspace-app-azchat", 14, "Network;InstantMessaging;", 1),
    app("azdrive", "AzDrive", "folder", "azworkspace-app-azdrive", 14, "System;FileManager;", 3),
];

/// The apps that were offered for a computer once and are not any more: the one that is for phones only (Companion), the two that are
/// cut from the release (Code, Passwords), and the ones that the website does not name. Their code stays and compiles.
/// `scripts/test_demo_apps.py` holds this list and [`APPS`] to `apps/offered.toml`, the website and the downloads. Nothing installs or
/// updates them, and a copy that is on the computer stays in the list of installed apps, so that it can be uninstalled there.
pub static RETIRED_APPS: [AppEntry; 18] = [
    app("azcompanion", "AzCompanion", "touch_app", "azworkspace-app-azcompanion", 12, "Development;", 0),
    app("azpdf", "AzPdf", "picture_as_pdf", "azworkspace-app-azpdf", 14, "Office;Viewer;", 0),
    app("azreader", "AzReader", "menu_book", "azworkspace-app-azreader", 12, "Office;Viewer;", 0),
    app("azphoto", "AzPhoto", "photo", "azworkspace-app-azphoto", 15, "Graphics;Photography;", 2),
    app("azpaint", "AzPaint", "brush", "azworkspace-app-azpaint", 12, "Graphics;RasterGraphics;", 2),
    app("azmusic", "AzMusic", "library_music", "azworkspace-app-azmusic", 11, "AudioVideo;Audio;Player;", 2),
    app("azvideocut", "AzVideoCut", "movie_edit", "azworkspace-app-azvideocut", 24, "AudioVideo;Video;AudioVideoEditing;", 2),
    app("azclock", "AzClock", "schedule", "azworkspace-app-azclock", 7, "Utility;Clock;", 3),
    app("azcalculator", "AzCalculator", "calculate", "azworkspace-app-azcalculator", 7, "Utility;Calculator;", 3),
    app("azmonitor", "AzMonitor", "monitor_heart", "azworkspace-app-azmonitor", 10, "System;Monitor;", 3),
    app("azdashboard", "AzDashboard", "dashboard", "azworkspace-app-azdashboard", 11, "Office;Finance;", 3),
    app("aznews", "AzNews", "rss_feed", "azworkspace-app-aznews", 10, "Network;Feed;", 1),
    app("azplayer", "AzPlayer", "smart_display", "azworkspace-app-azplayer", 12, "AudioVideo;Video;Player;", 2),
    app("azmaps", "AzMaps", "map", "azworkspace-app-azmaps", 16, "Utility;Maps;", 3),
    app("azterm", "AzTerm", "terminal", "azworkspace-app-azterm", 12, "System;TerminalEmulator;", 3),
    app("azerp", "AzERP", "inventory_2", "azworkspace-app-azerp", 13, "Office;Finance;", 3),
    app("azpasswordmanager", "AzPasswordManager", "key", "azworkspace-app-azpasswordmanager", 11, "Utility;Security;", 3),
    app("azcode", "AzCode", "code", "azworkspace-app-azcode", 18, "Development;TextEditor;", 3),
];

/// The programs as they were called before they were renamed (`azlin_config::RENAMED_APPS`): a copy that was installed under
/// such a name has its folders, its program and its shortcuts under it, and is uninstalled under it.
pub static FORMER_APPS: [AppEntry; 1] = [app("azkeys", "AzKeys", "key", "azworkspace-app-azpasswordmanager", 11, "Utility;Security;", 3)];

/// The entry of `key` (the runtime and the retired apps too); a renamed app's former key is the app under its new
/// name (an "Update now" of the old program, its registration folder).
#[must_use]
pub fn entry(key: &str) -> Option<&'static AppEntry> {
    if key == RUNTIME_KEY {
        return Some(&RUNTIME);
    }
    let key = azul_appkit::azlin_config::current_app_key(key);
    APPS.iter().chain(RETIRED_APPS.iter()).find(|a| a.key == key)
}

impl AppEntry {
    /// Whether this is the runtime rather than an app.
    #[must_use]
    pub fn is_runtime(&self) -> bool {
        self.key == RUNTIME_KEY
    }

    /// Whether the app is no longer offered ([`RETIRED_APPS`]): it is not installed or updated from here any more.
    #[must_use]
    pub fn is_retired(&self) -> bool {
        RETIRED_APPS.iter().any(|a| a.key == self.key)
    }

    /// The installed file's name on `os`: the program (`AzWriter`, `AzWriter.exe`), or for the
    /// runtime the shared library the apps load.
    #[must_use]
    pub fn file_name(&self, os: Os) -> String {
        match (self.is_runtime(), os) {
            (true, Os::MacOs) => "libazul.dylib".to_string(),
            (true, Os::Windows) => "azul.dll".to_string(),
            (true, Os::Linux) => "libazul.so".to_string(),
            (false, Os::Windows) => format!("{}.exe", self.name),
            (false, _) => self.name.to_string(),
        }
    }

    /// The name without "Az" (`Writer`): the package names are made of it.
    #[must_use]
    pub fn short_name(&self) -> &'static str {
        self.name.strip_prefix("Az").unwrap_or(self.name)
    }

    /// The package a Homebrew cask or an apt package is called (`azlin-writer`).
    #[must_use]
    pub fn package(&self) -> String {
        format!("azlin-{}", self.short_name().to_ascii_lowercase())
    }

    /// The id, the names and the icon of the app; `None` for the runtime.
    #[must_use]
    pub fn identity(&self) -> Option<&'static AppIdentity> {
        IDENTITIES.iter().find(|i| i.package() == self.name)
    }

    /// The Flatpak application id: the one id of the app on every system (`io.azlin.docs`).
    #[must_use]
    pub fn flatpak_id(&self) -> String {
        self.identity().map(|i| i.id().to_string()).unwrap_or_default()
    }

    /// The winget package id, `Azlin.<Slug>` (`Azlin.Docs`): `[ids] windows_identity` of apps/app_common.toml.
    #[must_use]
    pub fn winget_id(&self) -> String {
        let id = self.flatpak_id();
        let slug = id.rsplit('.').next().unwrap_or_default();
        let (first, rest) = slug.split_at(slug.len().min(1));
        format!("Azlin.{}{rest}", first.to_ascii_uppercase())
    }
}

/// The operating system, for the file names and the shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
    Windows,
}

impl Os {
    /// The system this build runs on.
    #[must_use]
    pub fn current() -> Os {
        if cfg!(target_os = "macos") {
            Os::MacOs
        } else if cfg!(target_os = "windows") {
            Os::Windows
        } else {
            Os::Linux
        }
    }
}

/// The bytes the `selected` apps take.
#[must_use]
pub fn needed_bytes(selected: &[&AppEntry]) -> u64 {
    selected.iter().filter(|a| !a.is_runtime()).map(|a| a.size_mb * MB).sum()
}

/// One row of the wizard's component list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComponentRow {
    /// The label: an app's name, or a message key (the runtime, a group).
    pub label: &'static str,
    /// The message key of the row's description (empty: none).
    pub description_key: &'static str,
    /// The estimate the total adds up (0 for a group).
    pub bytes: u64,
    /// 0 for the runtime and the groups, 1 for an app under its group.
    pub depth: u32,
    /// The tick cannot be cleared (the runtime).
    pub required: bool,
    /// The app the row installs; `None` for a group.
    pub entry: Option<&'static AppEntry>,
}

/// The wizard's component list: each group with its apps under it. Every app brings the library it needs in its own
/// program, so there is no runtime to pick ([`RUNTIME`] is only for a copy that an earlier version installed).
#[must_use]
pub fn component_rows() -> Vec<ComponentRow> {
    let mut rows = Vec::new();
    // a group whose apps are all retired has no row
    for (group, label) in GROUPS.into_iter().enumerate().filter(|(group, _)| APPS.iter().any(|a| a.group == *group)) {
        rows.push(ComponentRow {
            label,
            description_key: "",
            bytes: 0,
            depth: 0,
            required: false,
            entry: None,
        });
        for a in APPS.iter().filter(|a| a.group == group) {
            rows.push(ComponentRow {
                label: a.name,
                description_key: a.summary_key,
                bytes: a.size_mb * MB,
                depth: 1,
                required: false,
                entry: Some(a),
            });
        }
    }
    rows
}

// ---------------------------------------------------------------------------
// The first-run wizard
// ---------------------------------------------------------------------------

/// The wizard's steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    Welcome,
    /// "Install through your package manager": only when one is found.
    PackageManager,
    Destination,
    Components,
    Channel,
    Ready,
    Installing,
    Finish,
}

impl Step {
    /// The step's label on the side panel (a message key).
    #[must_use]
    pub const fn label_key(self) -> &'static str {
        match self {
            Step::Welcome => "azworkspace-step-welcome",
            Step::PackageManager => "azworkspace-step-package-manager",
            Step::Destination => "azworkspace-step-destination",
            Step::Components => "azworkspace-step-components",
            Step::Channel => "azworkspace-step-channel",
            Step::Ready => "azworkspace-step-ready",
            Step::Installing => "azworkspace-step-installing",
            Step::Finish => "azworkspace-step-finish",
        }
    }

    /// The name scripts and `--screen` know the step by.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Step::Welcome => "welcome",
            Step::PackageManager => "package-manager",
            Step::Destination => "destination",
            Step::Components => "components",
            Step::Channel => "channel",
            Step::Ready => "ready",
            Step::Installing => "installing",
            Step::Finish => "finish",
        }
    }

    /// Whether the side panel frames the step (welcome, finish), Wizard97's way.
    #[must_use]
    pub const fn is_outer(self) -> bool {
        matches!(self, Step::Welcome | Step::Finish)
    }
}

/// The steps of a first run: the package-manager page only when one is found; `through_manager`
/// says the apps are installed through it.
#[must_use]
pub fn steps(package_manager: Option<PackageManager>, through_manager: bool) -> Vec<Step> {
    let mut steps = vec![Step::Welcome];
    if package_manager.is_some() {
        steps.push(Step::PackageManager);
    }
    if package_manager.is_some() && through_manager {
        // The package manager decides where the apps go and how they are updated.
        steps.extend([Step::Components, Step::Ready, Step::Installing, Step::Finish]);
    } else {
        steps.extend([
            Step::Destination,
            Step::Components,
            Step::Channel,
            Step::Ready,
            Step::Installing,
            Step::Finish,
        ]);
    }
    steps
}

/// The step after `step` in `steps` (the last stays).
#[must_use]
pub fn next_step(steps: &[Step], step: Step) -> Step {
    let at = steps.iter().position(|s| *s == step).unwrap_or(0);
    steps[(at + 1).min(steps.len() - 1)]
}

/// The step before `step` (the first stays; nothing goes back from the installing or the end).
#[must_use]
pub fn previous_step(steps: &[Step], step: Step) -> Step {
    if matches!(step, Step::Installing | Step::Finish) {
        return step;
    }
    let at = steps.iter().position(|s| *s == step).unwrap_or(0);
    steps[at.saturating_sub(1)]
}

// ---------------------------------------------------------------------------
// Package managers
// ---------------------------------------------------------------------------

/// A package manager the Azlin apps are offered through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageManager {
    Homebrew,
    Apt,
    Dnf,
    Pacman,
    Flatpak,
    Winget,
}

impl PackageManager {
    /// Its name, as people call it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            PackageManager::Homebrew => "Homebrew",
            PackageManager::Apt => "apt",
            PackageManager::Dnf => "dnf",
            PackageManager::Pacman => "pacman",
            PackageManager::Flatpak => "Flatpak",
            PackageManager::Winget => "winget",
        }
    }

    /// The program that shows it is installed.
    #[must_use]
    pub fn program(self) -> &'static str {
        match self {
            PackageManager::Homebrew => "brew",
            PackageManager::Apt => "apt",
            PackageManager::Dnf => "dnf",
            PackageManager::Pacman => "pacman",
            PackageManager::Flatpak => "flatpak",
            PackageManager::Winget => "winget",
        }
    }

    /// Whether installing through it asks for administrator rights (`pkexec`). Such a manager is
    /// never run by Setup: the packages `azlin-<name>` of the system's repositories are names
    /// nobody has proved to be Azlin's (a squatted one would install as root), so Setup shows the
    /// command and the user runs it (X-DELTA-AZDRIVE-KEYS-36, AZ-Y14).
    #[must_use]
    pub const fn runs_as_root(self) -> bool {
        matches!(
            self,
            PackageManager::Apt | PackageManager::Dnf | PackageManager::Pacman
        )
    }

    /// The commands (program and arguments) that install `apps` through it, run one after the
    /// other.
    #[must_use]
    pub fn install_runs(self, apps: &[&AppEntry]) -> Vec<Vec<String>> {
        let apps: Vec<&&AppEntry> = apps.iter().filter(|a| !a.is_runtime()).collect();
        if apps.is_empty() {
            return Vec::new();
        }
        let packages: Vec<String> = apps.iter().map(|a| a.package()).collect();
        let run = |head: &[&str], tail: Vec<String>| -> Vec<String> {
            head.iter().map(|w| (*w).to_string()).chain(tail).collect()
        };
        match self {
            PackageManager::Homebrew => vec![run(&["brew", "install", "--cask"], packages)],
            PackageManager::Apt => vec![
                run(&["pkexec", "apt", "update"], Vec::new()),
                run(&["pkexec", "apt", "install", "-y"], packages),
            ],
            PackageManager::Dnf => vec![run(&["pkexec", "dnf", "install", "-y"], packages)],
            PackageManager::Pacman => vec![run(&["pkexec", "pacman", "-S", "--noconfirm"], packages)],
            PackageManager::Flatpak => vec![run(
                &["flatpak", "install", "--user", "-y", "azlin"],
                apps.iter().map(|a| a.flatpak_id()).collect(),
            )],
            PackageManager::Winget => apps
                .iter()
                .map(|a| {
                    run(
                        &["winget", "install", "--id"],
                        vec![
                            a.winget_id(),
                            String::from("-e"),
                            String::from("--accept-package-agreements"),
                            String::from("--accept-source-agreements"),
                        ],
                    )
                })
                .collect(),
        }
    }

    /// The file that shows it is installed, on `os`'s search path.
    #[must_use]
    pub fn program_file(self, os: Os) -> String {
        if os == Os::Windows {
            format!("{}.exe", self.program())
        } else {
            self.program().to_string()
        }
    }

    /// The commands that install `apps` through it, as the page shows them (the manager runs
    /// the same, [`PackageManager::install_runs`]); joined by `&&`.
    #[must_use]
    pub fn install_command(self, apps: &[&AppEntry]) -> String {
        self.install_runs(apps)
            .iter()
            .map(|run| shell_words(run))
            .collect::<Vec<_>>()
            .join(" && ")
    }
}

/// A command as a shell line: a word with a space in double quotes.
#[must_use]
pub fn shell_words(run: &[String]) -> String {
    run.iter()
        .map(|word| {
            if word.contains(' ') {
                format!("\"{word}\"")
            } else {
                word.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Runs one of [`PackageManager::install_runs`]' commands and waits for it (on a worker
/// thread): its output's lines, or why it failed (its exit and its last line). The package
/// manager asks for its own rights (pkexec's dialog).
pub fn run_command(run: &[String]) -> Result<Vec<String>, String> {
    let Some((program, args)) = run.split_first() else {
        return Ok(Vec::new());
    };
    let out = azlin_start_mode::no_console_window(&mut std::process::Command::new(program))
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    let mut lines: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .chain(String::from_utf8_lossy(&out.stderr).lines())
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    if lines.len() > 200 {
        lines.drain(..lines.len() - 200);
    }
    if out.status.success() {
        Ok(lines)
    } else {
        let last = lines.last().cloned().unwrap_or_default();
        Err(match out.status.code() {
            Some(code) => format!("{program} ended with {code}: {last}"),
            None => format!("{program} was stopped: {last}"),
        })
    }
}

/// The first package manager the search path `path_var` (`PATH`) has, in the order the
/// platform's users expect: Homebrew on macOS; apt, dnf, pacman, then Flatpak on Linux;
/// winget on Windows.
#[must_use]
pub fn detect_package_manager(path_var: &str, os: Os) -> Option<PackageManager> {
    let order: &[PackageManager] = match os {
        Os::MacOs => &[PackageManager::Homebrew],
        Os::Linux => &[
            PackageManager::Apt,
            PackageManager::Dnf,
            PackageManager::Pacman,
            PackageManager::Flatpak,
        ],
        Os::Windows => &[PackageManager::Winget],
    };
    let separator = if os == Os::Windows { ';' } else { ':' };
    order.iter().copied().find(|pm| {
        path_var
            .split(separator)
            .filter(|dir| !dir.is_empty())
            .any(|dir| Path::new(dir).join(pm.program_file(os)).is_file())
    })
}

/// Who owns an installed copy of an app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
    /// The manager installed it: Update, Revert and Uninstall are its.
    Manager,
    /// Homebrew (`/opt/homebrew`, a `Cellar` or a `Caskroom`).
    Homebrew,
    /// The system's package manager (dpkg / rpm, `/usr`, `/opt`).
    System,
    Flatpak,
    Snap,
    WindowsStore,
    /// A copy the user can write to that the manager did not install (a developer's build).
    Elsewhere,
    /// A copy nobody here can write to.
    ReadOnly,
}

impl Owner {
    /// The owner of the program at `program` that `kind` describes; `managed`: the manager's
    /// registration says it installed it.
    #[must_use]
    pub fn of(kind: InstallKind, program: &Path, managed: bool) -> Owner {
        let text = program.to_string_lossy();
        match kind {
            InstallKind::SystemPackageManager
                if text.contains("/homebrew/")
                    || text.contains("/Cellar/")
                    || text.contains("/Caskroom/") =>
            {
                Owner::Homebrew
            }
            InstallKind::SystemPackageManager => Owner::System,
            InstallKind::Snap => Owner::Snap,
            InstallKind::Flatpak => Owner::Flatpak,
            InstallKind::WindowsStore => Owner::WindowsStore,
            InstallKind::UserWritable if managed => Owner::Manager,
            InstallKind::UserWritable => Owner::Elsewhere,
            InstallKind::ReadOnly => Owner::ReadOnly,
        }
    }

    /// The command that updates `app` through its owner (empty: none to show).
    #[must_use]
    pub fn update_command(&self, app: &AppEntry) -> String {
        match self {
            Owner::Homebrew => format!("brew upgrade --cask {}", app.package()),
            Owner::System => format!(
                "sudo apt update && sudo apt install --only-upgrade {}",
                app.package()
            ),
            Owner::Flatpak => format!("flatpak update {}", app.flatpak_id()),
            Owner::Snap => format!("sudo snap refresh {}", app.package()),
            Owner::Manager | Owner::WindowsStore | Owner::Elsewhere | Owner::ReadOnly => {
                String::new()
            }
        }
    }

    /// The owner's name for "Update through ..." (empty for the manager's own copies).
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Owner::Manager | Owner::Elsewhere | Owner::ReadOnly => "",
            Owner::Homebrew => "Homebrew",
            Owner::System => "apt",
            Owner::Flatpak => "Flatpak",
            Owner::Snap => "Snap",
            Owner::WindowsStore => "Microsoft Store",
        }
    }
}

// ---------------------------------------------------------------------------
// The places
// ---------------------------------------------------------------------------

/// Where the manager reads and writes: the shared config's folder (`~/.azlin`), the install
/// folder, and the folders the platform's shortcuts go into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Places {
    /// The folder of `config.json` and of the registry folders.
    pub azlin_dir: PathBuf,
    /// The config file.
    pub config: PathBuf,
    /// Where the apps are installed.
    pub install_dir: PathBuf,
    /// The user's home folder (the shell's rc files).
    pub home: PathBuf,
    /// Linux: `$XDG_DATA_HOME` or `~/.local/share` (`applications/` takes the `.desktop` files).
    pub data_home: PathBuf,
    /// Windows: the Start Menu's `Programs` folder of this user.
    pub start_menu: PathBuf,
    /// The system: the file names and the kind of shortcut.
    pub os: Os,
}

impl Places {
    /// The folders of the app `key`.
    #[must_use]
    pub fn app(&self, key: &str) -> AppPaths {
        AppPaths::new(&self.azlin_dir, &self.install_dir, key)
    }

    /// `~/.azlin/bin`: the links to the programs (macOS).
    #[must_use]
    pub fn bin_dir(&self) -> PathBuf {
        self.azlin_dir.join("bin")
    }
}

// ---------------------------------------------------------------------------
// Installing, updating, reverting, uninstalling
// ---------------------------------------------------------------------------

pub use azul_appkit::update::install::{folder_bytes, previous_release, settle};

/// Puts the verified file in place as the app's current version and keeps the one before it for Revert
/// (azlin-appkit's [`install::place`]: laid out beside, hashed again while it is unpacked, swapped, and wherever
/// that stops, a whole version is in place or comes back). A staged update of this version is used up.
///
/// # Errors
///
/// What failed (`update::said` has its sentence); the installed version is still there.
pub fn place(
    places: &Places,
    entry: &AppEntry,
    verified: &Verified,
    release: &Release,
    channel: Channel,
    now_unix: u64,
) -> Result<Registration, String> {
    let paths = places.app(entry.key);
    let program = entry.file_name(places.os);
    let installing = install::Installing { paths: &paths, name: entry.name, program: &program, channel, now_unix };
    let registration = install::place(&installing, verified, release)?;
    forget_staged(&paths, &release.version);
    Ok(registration)
}

/// Throws away the staged update of `version`: its file (the one the code names, never the one
/// `staged.json` does: REVIEW Y4) and the record, when the record is of that version.
fn forget_staged(paths: &AppPaths, version: &str) {
    if let Some(file) = paths.staged_file(version) {
        let _ = std::fs::remove_file(file);
    }
    if read_json::<Staged>(&paths.staged()).is_some_and(|s| s.release.version == version) {
        let _ = std::fs::remove_file(paths.staged());
    }
}

/// Rolls the app back to the version before: `prev/` becomes `current/` and the newer version
/// is removed (one previous version is kept; after a revert there is none). The version rolled
/// back from is skipped from now on (`config`), or auto-update would bring it straight back; a
/// newer one is offered again. The version reverted from, and the new registration.
///
/// # Errors
///
/// What failed: no previous version, or the folder is in use.
pub fn revert(
    places: &Places,
    entry: &AppEntry,
    now_unix: u64,
) -> Result<(String, Registration), String> {
    let paths = places.app(entry.key);
    let (from, registration) = install::revert(&paths, entry.name, now_unix)?;
    if !from.is_empty() {
        let skipped = from.clone();
        AzlinConfig::edit(&places.config, |c| {
            c.updates.set_skip_version(entry.key, Some(skipped.as_str()));
        })
        .map_err(|e| format!("{}: {e}", places.config.display()))?;
    }
    // A staged copy of the version just left would be offered again.
    forget_staged(&paths, &from);
    Ok((from, registration))
}

/// Puts the version before back in place of the one on `trial`, which did not start here ([`trial::go_back`]). Unlike [`revert`] this is
/// no choice of the person, so nothing is skipped in the config: the version is left out because it failed.
///
/// # Errors
///
/// What failed; the version on trial is still there.
pub fn go_back(places: &Places, entry: &AppEntry, trial: &Trial, now_unix: u64) -> Result<(DidNotStart, Registration), String> {
    let paths = places.app(entry.key);
    let back = trial::go_back(&paths, entry.name, trial, now_unix)?;
    forget_staged(&paths, &trial.version);
    Ok(back)
}

/// The bytes of `path`, at most `max` of them: a file past that is an error (`InvalidData`) and is
/// not read into memory whole. The marks are no file to drop when they are too big - the uninstall
/// stops before it removes anything (X-DELTA-AZDRIVE-KEYS-35).
fn read_bounded(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("it is bigger than {max} bytes"),
        ));
    }
    Ok(bytes)
}

/// The rollback marks the engine keeps for the app (`state/<channel>/update-state.json`): the
/// files and their bytes. A folder with no state is no marks; a state folder or a file that cannot
/// be read is an error and not "no marks": the uninstall that does not know them would take
/// them with the registry.
fn rollback_marks(paths: &AppPaths) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let state = paths.registry.join("state");
    let channels = match std::fs::read_dir(&state) {
        Ok(channels) => channels,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", state.display())),
    };
    let mut marks = Vec::new();
    for channel in channels {
        let channel = channel.map_err(|e| format!("{}: {e}", state.display()))?;
        let file = channel.path().join(UPDATE_STATE_FILE);
        match read_bounded(&file, STATE_FILE_MAX) {
            Ok(bytes) => marks.push((file, bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("{}: {e}", file.display())),
        }
    }
    Ok(marks)
}

/// Removes the app: its shortcuts, its install folder and its registry folder (its data in the
/// data folder stays: that is the user's). Its rollback marks stay: the newest version it had on each
/// channel (REVIEW Y7). They are no user data and no program. What was seen of the keys and the lists
/// holds for every app and lies outside its folder ([`AppPaths::shared`]).
///
/// The marks are read BEFORE anything is removed: in the default layout the install folder
/// (`<azlin>/apps/<key>`) and the registry folder are ONE folder, and the first removal takes the
/// marks with it (X-DELTA-AZDRIVE-KEYS-11); a folder that holds them and cannot be read stops the
/// uninstall before it removes a file.
///
/// # Errors
///
/// What could not be removed, or the marks that could not be read.
pub fn uninstall(places: &Places, entry: &AppEntry) -> Result<(), String> {
    // the list shows a copy under the app's former name as the app: it goes too, or it would be back in the list
    let former = azul_appkit::azlin_config::former_app_key(entry.key)
        .and_then(|key| FORMER_APPS.iter().find(|a| a.key == key))
        .filter(|former| places.app(former.key).registration().exists());
    if let Some(former) = former {
        uninstall_one(places, former)?;
    }
    uninstall_one(places, entry)
}

/// [`uninstall`] for the copy under exactly this name.
fn uninstall_one(places: &Places, entry: &AppEntry) -> Result<(), String> {
    let paths = places.app(entry.key);
    let marks = rollback_marks(&paths)?;
    let removed = remove_app(places, entry, &paths);
    // The marks go back whether or not every removal succeeded: a `remove_dir_all` of the shared
    // install and registry folder that failed half way took them with it, and a retry would find
    // none (X-DELTA-AZDRIVE-KEYS-11).
    let restored = put_back_marks(marks);
    match (removed, restored) {
        (Ok(()), restored) => restored,
        (Err(removed), Ok(())) => Err(removed),
        (Err(removed), Err(restored)) => Err(format!(
            "{removed}; and the rollback marks could not be put back: {restored}"
        )),
    }
}

/// The removals of [`uninstall`]: the shortcuts, the folders the manager made, the install folder
/// and the registry folder.
fn remove_app(places: &Places, entry: &AppEntry, paths: &AppPaths) -> Result<(), String> {
    // not while the app is being installed, and nobody installs it until it is gone
    let lock = install::lock(paths)?;
    // The versions first: while the app is open they stay, and with them the way to start it.
    install::remove_versions(paths, &lock)?;
    let program = paths.current().join(entry.file_name(places.os));
    for shortcut in shortcuts(places, entry, &program) {
        shortcut.remove();
    }
    // The records go, and the folders with them when nothing else is in them. The install folder can be
    // one the user already had (`~/Documents/aznotes`), and files that they put beside a program are in
    // `kept/`: what is not the manager's stays (X-DELTA-AZDRIVE-KEYS-35).
    let gone = |path: &Path, removed: std::io::Result<()>| match removed {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", path.display())),
        _ => Ok(()),
    };
    let records = [paths.registration(), paths.staged(), paths.request()];
    for file in records.into_iter().chain(trial::files(paths)) {
        gone(&file, std::fs::remove_file(&file))?;
    }
    for folder in [paths.staging(), paths.registry.join("state")] {
        gone(&folder, std::fs::remove_dir_all(&folder))?;
    }
    for folder in [&paths.install, &paths.registry] {
        match std::fs::remove_dir(folder) {
            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => {}
            removed => gone(folder, removed)?,
        }
    }
    Ok(())
}

/// The rollback marks written back where [`rollback_marks`] read them.
fn put_back_marks(marks: Vec<(PathBuf, Vec<u8>)>) -> Result<(), String> {
    for (file, bytes) in marks {
        if let Some(dir) = file.parent() {
            azul_storage::durable::create_private_dirs(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        write_bytes(&file, &bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Shortcuts
// ---------------------------------------------------------------------------

/// The marker of the line the manager adds to a shell's rc file.
// Older versions wrote this text into the shell file; an uninstall still has to find it.
pub const RC_MARKER: &str = "# Azlin apps (AzInstallManager)";

/// The line for the shell's rc file. The folder is the last one in the PATH: as the first one it would come before the commands of the system.
static PATH_LINE: &str = "export PATH=\"$PATH:$HOME/.azlin/bin\"";

/// `text` as one quoted argument of the `Exec` key of a `.desktop` file (Desktop Entry
/// Specification, "The Exec key"): in double quotes, with `"`, `` ` ``, `$` and `\` escaped by a
/// backslash; that backslash is itself doubled by the file's string escaping (so a literal
/// backslash is written with four), and a literal `%` is `%%` (a field code otherwise).
#[must_use]
pub fn desktop_exec_quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '`' | '$' => {
                out.push_str("\\\\");
                out.push(c);
            }
            '\\' => out.push_str("\\\\\\\\"),
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `text` as the inside of a PowerShell single-quoted string: every character PowerShell takes
/// for a single quote is doubled - the ASCII `'` and also U+2018, U+2019, U+201A and U+201B,
/// which its parser treats the same way (doubling only the ASCII one let a path end the string).
#[must_use]
pub fn ps_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        out.push(c);
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
    }
    out
}

/// Whether `text` holds a control character (a new line, a NUL): no quoting carries one into a
/// line of an rc file or a key of a `.desktop` file.
fn has_control_character(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// One thing that makes an installed app easy to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shortcut {
    /// What an earlier version made under another name (Linux: `azlin-<key>.desktop`): making the shortcuts takes it away, so the
    /// menu shows the app once, and so does removing them.
    Gone { path: PathBuf },
    /// A file with `text` (Linux: the `.desktop` file).
    File { path: PathBuf, text: String },
    /// The icon the `.desktop` file names (Linux: `icons/hicolor/256x256/apps/<id>.png`).
    Icon { path: PathBuf, png: &'static [u8] },
    /// A symbolic link `link` to `target` (macOS: `~/.azlin/bin/<key>`).
    Link { link: PathBuf, target: PathBuf },
    /// `line` once at the end of the shell's rc file `path`, after [`RC_MARKER`] (macOS: the PATH entry of `~/.azlin/bin`). A shell runs it at
    /// every start, so it is a constant and holds no value. Never removed: other apps use it too.
    RcLine { path: PathBuf, line: &'static str },
    /// A Start Menu link (`.lnk`) at `path` to `target`, made by PowerShell's `WScript.Shell`
    /// (Windows has no other way without COM).
    StartMenu { path: PathBuf, target: PathBuf },
}

/// The shortcuts of the app `entry` whose program is `program`: on Linux `<id>.desktop` in
/// `~/.local/share/applications` (a shell finds the icon and the name of a window by the id) and its icon, on macOS a link in `~/.azlin/bin` and that folder in the PATH
/// of zsh (and bash when it has a profile), on Windows a Start Menu entry. None for the runtime.
#[must_use]
pub fn shortcuts(places: &Places, entry: &AppEntry, program: &Path) -> Vec<Shortcut> {
    if entry.is_runtime() || has_control_character(&program.to_string_lossy()) {
        return Vec::new();
    }
    match places.os {
        Os::Linux => entry.identity().map_or_else(Vec::new, |identity| {
            vec![
                Shortcut::Gone {
                    path: places
                        .data_home
                        .join("applications")
                        .join(format!("azlin-{}.desktop", entry.key)),
                },
                Shortcut::File {
                    path: places
                        .data_home
                        .join("applications")
                        .join(format!("{}.desktop", identity.id())),
                    text: desktop_file(entry, identity, program),
                },
                Shortcut::Icon {
                    path: places
                        .data_home
                        .join("icons/hicolor/256x256/apps")
                        .join(format!("{}.png", identity.id())),
                    png: identity.icon_png(),
                },
            ]
        }),
        Os::MacOs => {
            let mut out = vec![Shortcut::Link {
                link: places.bin_dir().join(entry.key),
                target: program.to_path_buf(),
            }];
            // An environment variable can move the folder (AZLIN_CONFIG=/tmp/x/config.json). Whoever does that sets the PATH too: a line for
            // every shell of the person names no folder that another program chose.
            if places.bin_dir() == places.home.join(".azlin/bin") {
                out.push(Shortcut::RcLine { path: places.home.join(".zshrc"), line: PATH_LINE });
                let bash = places.home.join(".bash_profile");
                if bash.exists() {
                    out.push(Shortcut::RcLine { path: bash, line: PATH_LINE });
                }
            }
            out
        }
        Os::Windows => vec![Shortcut::StartMenu {
            path: places
                .start_menu
                .join("Azlin")
                .join(format!("{}.lnk", entry.name)),
            target: program.to_path_buf(),
        }],
    }
}

/// The XDG `.desktop` file of an app: its names in both languages, its icon and the class of its windows by its id.
#[must_use]
pub fn desktop_file(entry: &AppEntry, identity: &AppIdentity, program: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nName[de]={}\nExec={} %F\nIcon={id}\nTerminal=false\n\
         StartupWMClass={id}\nCategories={}\nX-Azlin-Key={}\n",
        identity.name("en"),
        identity.name("de"),
        desktop_exec_quote(&program.to_string_lossy()),
        entry.category,
        entry.key,
        id = identity.id()
    )
}

impl Shortcut {
    /// Makes the shortcut. What failed, in words (a shortcut is a convenience: the app is
    /// installed either way).
    ///
    /// # Errors
    ///
    /// Why the shortcut could not be made.
    pub fn make(&self) -> Result<(), String> {
        let mkdir = |path: &Path| {
            path.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(|e| format!("{}: {e}", path.display()))
        };
        match self {
            Shortcut::Gone { path } => match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", path.display())),
                _ => Ok(()),
            },
            Shortcut::File { path, text } => {
                mkdir(path)?;
                std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
            }
            Shortcut::Icon { path, png } => {
                mkdir(path)?;
                std::fs::write(path, png).map_err(|e| format!("{}: {e}", path.display()))
            }
            Shortcut::Link { link, target } => {
                mkdir(link)?;
                let _ = std::fs::remove_file(link);
                #[cfg(unix)]
                {
                    std::os::unix::fs::symlink(target, link)
                        .map_err(|e| format!("{}: {e}", link.display()))
                }
                #[cfg(not(unix))]
                {
                    let _ = target;
                    Ok(())
                }
            }
            Shortcut::RcLine { path, line } => {
                // The user's own file: its bytes are read as bytes (a Latin-1 comment, a pasted
                // escape is no reason to take it for empty), a file that is there and cannot be
                // read stops this with the file untouched, and the two lines are APPENDED - never a
                // write of the file anew, which is how an rc file became two lines
                // (X-DELTA-AZDRIVE-KEYS-12).
                let existing = match std::fs::read(path) {
                    Ok(bytes) => bytes,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
                    Err(e) => return Err(format!("{}: {e}", path.display())),
                };
                if existing
                    .split(|b| *b == b'\n')
                    .any(|l| l.trim_ascii() == line.as_bytes())
                {
                    return Ok(());
                }
                let mut add = Vec::new();
                if !existing.is_empty() && !existing.ends_with(b"\n") {
                    add.push(b'\n');
                }
                add.extend_from_slice(format!("{RC_MARKER}\n{line}\n").as_bytes());
                std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(path)
                    .and_then(|mut file| std::io::Write::write_all(&mut file, &add))
                    .map_err(|e| format!("{}: {e}", path.display()))
            }
            Shortcut::StartMenu { path, target } => {
                mkdir(path)?;
                let quote = |p: &Path| ps_quote(&p.display().to_string());
                let script = format!(
                    "$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); \
                     $s.TargetPath = '{}'; $s.Save()",
                    quote(path),
                    quote(target)
                );
                let status = azlin_start_mode::no_console_window(&mut std::process::Command::new("powershell"))
                    .args(["-NoProfile", "-NonInteractive", "-Command", &script])
                    .status()
                    .map_err(|e| format!("powershell: {e}"))?;
                if status.success() {
                    Ok(())
                } else {
                    Err(format!("powershell could not make {}", path.display()))
                }
            }
        }
    }

    /// Removes the shortcut (an rc line stays: other apps use it).
    pub fn remove(&self) {
        match self {
            Shortcut::Gone { path }
            | Shortcut::File { path, .. }
            | Shortcut::Icon { path, .. }
            | Shortcut::StartMenu { path, .. } => {
                let _ = std::fs::remove_file(path);
            }
            Shortcut::Link { link, .. } => {
                let _ = std::fs::remove_file(link);
            }
            Shortcut::RcLine { .. } => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Fetching: the first install and an update
// ---------------------------------------------------------------------------

/// What every fetch works with.
#[derive(Clone, Debug, PartialEq)]
pub struct Fetching {
    /// Where the apps and their records are.
    pub places: Places,
    /// The config's `updates` section as it was read when the work started.
    pub updates: UpdatesSection,
    /// The update root key(s) this build was made with ([`anchors::UPDATE_ROOT_KEYS`]): what an
    /// update has to prove against. A test builds an unarmed manager (`&[]`) and an armed one
    /// (a key) whatever the constant says.
    pub keys: &'static [&'static str],
    /// What the vendor has retired, per app ([`anchors::RELEASE_FLOORS`]): a first install takes a
    /// release newer than its app's entry. A test puts its own.
    pub floors: &'static [(&'static str, &'static str)],
    /// The machine's rollout cohort.
    pub cohort: u8,
}

impl Fetching {
    /// The manifest URL of `entry` on `channel`.
    ///
    /// # Errors
    ///
    /// That no update source is configured.
    pub fn manifest(&self, entry: &AppEntry, channel: Channel) -> Result<String, String> {
        manifest_url_for(&self.updates, entry.key, channel).ok_or_else(|| {
            format!(
                "no update source is configured: set updates.manifest_url in {}",
                self.places.config.display()
            )
        })
    }

    /// What an update has to prove here: this build's root key ([`anchors::update_policy_with`]).
    ///
    /// # Errors
    ///
    /// [`NoRootKey`]: this build cannot prove an update, so it installs and stages none.
    pub fn policy(&self) -> Result<UpdatePolicy, NoRootKey> {
        anchors::update_policy_with(self.keys, &self.updates)
    }
}

/// Installs `entry` for the first time from `channel`: its newest release (a first install is
/// not held back by a rollout: the rollout protects installed copies from a bad update), staged
/// and verified, then put in place with its shortcuts. Blocking: run it on a `Thread`. The
/// registration, and the shortcuts that could not be made.
///
/// # Errors
///
/// Why the app could not be installed.
pub fn install_new(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    entry: &AppEntry,
    channel: Channel,
    now_unix: u64,
) -> Result<(Registration, Vec<String>), String> {
    // A build that cannot prove an update installs none: asked before any network (REVIEW Y1).
    let policy = fetching.policy().map_err(|e| e.to_string())?;
    let url = fetching.manifest(entry, channel)?;
    let paths = fetching.places.app(entry.key);
    let marks = paths.marks(channel);
    // A fresh install has no marks to refuse an older release with: it asks for one newer than
    // what the vendor has retired (X-DELTA-AZDRIVE-KEYS-33), "0" while nothing is.
    let floor = anchors::release_floor(fetching.floors, entry.key);
    let ask = |audience| {
        engine.check(&CheckRequest {
            app: entry.key,
            manifest_url: &url,
            policy: &policy,
            current_version: floor,
            channel,
            marks: &marks,
            cohort: fetching.cohort,
            audience,
        })
    };
    let release = match ask(audience_for(InstallKind::UserWritable, channel)) {
        Check::Available(release) => release,
        Check::UpToDate => match ask(Audience::Tester) {
            Check::Available(release) => release,
            Check::UpToDate => return Err(format!("{} has no release on the {} channel", entry.name, channel.name())),
            Check::Failed(why) => return Err(why),
        },
        Check::Failed(why) => return Err(why),
    };
    let verified = engine.stage(entry.key, &release, &paths.staging(), &policy, &marks)?;
    let placed = place(
        &fetching.places,
        entry,
        &verified,
        &release,
        channel,
        now_unix,
    );
    let _ = std::fs::remove_file(verified.path());
    let registration = placed?;
    let problems = shortcuts(&fetching.places, entry, Path::new(&registration.binary))
        .iter()
        .filter_map(|s| s.make().err())
        .collect();
    Ok((registration, problems))
}

/// Updates the installed `entry` to `release`: the staged file when one of this version is
/// there (checked once more first: a file on disk is not trusted across runs), else a fresh
/// download. Blocking: run it on a `Thread`.
///
/// # Errors
///
/// Why the update was not installed; the installed version is still there.
pub fn update_to(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    entry: &AppEntry,
    release: &Release,
    channel: Channel,
    now_unix: u64,
) -> Result<Registration, String> {
    let policy = fetching.policy().map_err(|e| e.to_string())?;
    let paths = fetching.places.app(entry.key);
    let marks = paths.marks(channel);
    // The staged file of this release is where the code keeps it; what staged.json says is not
    // read. It is checked again against the release in hand (a file on disk is not trusted
    // across runs); a file that fails is thrown away.
    let kept = paths.staged_file(&release.version).filter(|f| f.exists());
    let verified = match kept {
        Some(file) => match engine.verify(entry.key, &file, release, &policy, &marks) {
            Ok(verified) => verified,
            Err(why) => {
                forget_staged(&paths, &release.version);
                return Err(why);
            }
        },
        None => engine.stage(entry.key, release, &paths.staging(), &policy, &marks)?,
    };
    let placed = place(
        &fetching.places,
        entry,
        &verified,
        release,
        channel,
        now_unix,
    );
    let _ = std::fs::remove_file(verified.path());
    let registration = placed?;
    // Choosing an update by hand ends a skip.
    if fetching.updates.policy_for(entry.key).skip_version.is_some() {
        let _ = AzlinConfig::edit(&fetching.places.config, |c| {
            c.updates.set_skip_version(entry.key, None);
        });
    }
    let program = Path::new(&registration.binary).to_path_buf();
    for shortcut in shortcuts(&fetching.places, entry, &program) {
        let _ = shortcut.make();
    }
    Ok(registration)
}

// ---------------------------------------------------------------------------
// The installed apps
// ---------------------------------------------------------------------------

/// Where an app's row stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not checked since the manager started.
    Unchecked,
    Checking,
    UpToDate,
    /// A newer release this machine may have (the rollout reached its cohort, or it is a beta).
    Available(Release),
    /// A newer release, verified and waiting.
    Staged(Release),
    /// The newer release is one the user skips.
    Skipped(String),
    /// The newer release was installed here and did not start: a higher one is offered.
    DidNotStart(String),
    /// Being updated, reverted or removed.
    Working,
    Failed(String),
}

/// One installed app, as the table shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// The app.
    pub entry: &'static AppEntry,
    /// Its `current.json`: the version, the program, the size, the last update.
    pub registration: Registration,
    /// Who may update it.
    pub owner: Owner,
    /// Its policy (the config's override, else the shared choice).
    pub channel: Channel,
    pub autoupdate: bool,
    /// The version Revert goes back to.
    pub previous: Option<String>,
    /// What the last check or work came to.
    pub status: Status,
}

impl Installed {
    /// The version the Available column shows (empty: nothing newer).
    #[must_use]
    pub fn available(&self) -> &str {
        match &self.status {
            Status::Available(r) | Status::Staged(r) => &r.version,
            Status::Skipped(v) => v,
            _ => "",
        }
    }

    /// Whether the manager may replace this copy.
    #[must_use]
    pub fn is_managed(&self) -> bool {
        self.owner == Owner::Manager
    }
}

/// The invented rows of the table for the pictures of the website (`--sample` with `--screen apps`):
/// the key of the app, its installed version, the newer version if there is one, its size in MB
/// and the days since its last update. The versions and sizes are made up.
const SAMPLE_ROWS: [(&str, &str, &str, u64, u64); 8] = [
    ("azwriter", "0.2.1", "", 31, 3),
    ("azsheets", "0.2.0", "0.2.2", 38, 19),
    ("azshow", "0.2.1", "", 29, 3),
    ("azmail", "0.2.0", "0.2.1", 36, 11),
    ("azcalendar", "0.2.1", "", 22, 3),
    ("azmeet", "0.1.9", "0.2.1", 44, 41),
    ("aznotes", "0.2.1", "", 18, 3),
    ("azdrive", "0.2.0", "0.2.1", 33, 11),
];

/// A table of invented installed apps, some of them with a newer version. It is what a person who
/// installed a few apps sees, and it keeps the screenshots of the website free of the machine
/// they were taken on. `now_unix` is the day of the picture.
#[must_use]
pub fn sample_installed(now_unix: u64) -> Vec<Installed> {
    SAMPLE_ROWS
        .iter()
        .filter_map(|(key, version, newer, mb, days)| {
            let entry = APPS.iter().find(|e| e.key == *key)?;
            let updated = now_unix.saturating_sub(days * 86_400);
            Some(Installed {
                entry,
                registration: Registration {
                    name: entry.name.to_string(),
                    key: entry.key.to_string(),
                    version: (*version).to_string(),
                    binary: format!("/home/sample/.local/share/azlin/{}/{}", entry.key, entry.name),
                    channel: "stable".to_string(),
                    size_bytes: mb * MB,
                    updated_unix: updated,
                    launched_unix: updated,
                    managed: true,
                },
                owner: Owner::Manager,
                channel: Channel::Stable,
                autoupdate: true,
                previous: None,
                status: if newer.is_empty() {
                    Status::UpToDate
                } else {
                    Status::Available(Release { version: (*newer).to_string(), ..Release::default() })
                },
            })
        })
        .collect()
}

/// Every app with a registration (the runtime and the retired apps too), in the catalog's order, with its owner
/// (`engine`'s install kind of its program) and its policy.
#[must_use]
pub fn installed(engine: &dyn UpdateEngine, places: &Places, updates: &UpdatesSection) -> Vec<Installed> {
    std::iter::once(&RUNTIME)
        .chain(APPS.iter())
        .chain(RETIRED_APPS.iter())
        .filter_map(|entry| {
            let paths = places.app(entry.key);
            settle(&paths);
            // A copy installed under the app's former name is the app until it is updated.
            let registration: Registration = read_json(&paths.registration()).or_else(|| {
                let former = azul_appkit::azlin_config::former_app_key(entry.key)?;
                read_json(&places.app(former).registration())
            })?;
            let program = Path::new(&registration.binary);
            let owner = Owner::of(engine.install_kind(program), program, registration.managed);
            let policy = updates.policy_for(entry.key);
            Some(Installed {
                entry,
                previous: previous_release(&paths).map(|r| r.version),
                owner,
                channel: policy.channel,
                autoupdate: policy.autoupdate,
                status: Status::Unchecked,
                registration,
            })
        })
        .collect()
}

/// The background round of an installed app (azlin-appkit's [`background_round`]), under the
/// app's choices and the machine's cohort.
///
/// # Errors
///
/// In words: the app is no longer updated, this build cannot prove an update, or no update source is configured.
pub fn round_for(fetching: &Fetching, app: &Installed) -> Result<Round, String> {
    if app.entry.is_retired() {
        return Err(format!("{} is no longer updated", app.entry.name));
    }
    let proof = fetching.policy().map_err(|e| e.to_string())?;
    let choices = fetching.updates.policy_for(app.entry.key);
    let manifest_url = fetching.manifest(app.entry, choices.channel)?;
    let kind = if app.is_managed() {
        InstallKind::UserWritable
    } else {
        InstallKind::ReadOnly
    };
    Ok(Round {
        paths: fetching.places.app(app.entry.key),
        current_version: app.registration.version.clone(),
        manifest_url,
        channel: choices.channel,
        cohort: fetching.cohort,
        audience: audience_for(kind, choices.channel),
        policy: proof,
        autoupdate: choices.autoupdate && app.is_managed(),
        skip_version: choices.skip_version,
        maintenance_window: fetching.updates.maintenance_window.clone().unwrap_or_default(),
    })
}

/// The status a background round's outcome gives the app's row.
#[must_use]
pub fn status_of(outcome: RoundOutcome) -> Status {
    match outcome {
        RoundOutcome::UpToDate => Status::UpToDate,
        RoundOutcome::Available(r) => Status::Available(r),
        RoundOutcome::Staged(s) => Status::Staged(s.release),
        RoundOutcome::Skipped(v) => Status::Skipped(v),
        RoundOutcome::DidNotStart(v) => Status::DidNotStart(v),
        RoundOutcome::Failed(why) => Status::Failed(why),
    }
}

/// Checks (and, by the policy, stages) one installed app. A retired app is not asked for: it stays unchecked. Blocking.
#[must_use]
pub fn check_installed(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    app: &Installed,
    now_unix: u64,
) -> Status {
    if app.entry.is_retired() {
        return Status::Unchecked;
    }
    match round_for(fetching, app) {
        Ok(round) => status_of(background_round(engine, &round, now_unix)),
        Err(why) => Status::Failed(why),
    }
}

/// The newer release of an installed app right now, for an update the user asked for: a skip
/// does not apply and nothing is staged on the way. Blocking.
///
/// # Errors
///
/// That the app is up to date, or why the check failed.
pub fn release_now(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    app: &Installed,
    now_unix: u64,
) -> Result<Release, String> {
    let mut round = round_for(fetching, app)?;
    round.skip_version = None;
    round.autoupdate = false;
    match background_round(engine, &round, now_unix) {
        RoundOutcome::Available(release) => Ok(release),
        RoundOutcome::Staged(staged) => Ok(staged.release),
        RoundOutcome::UpToDate | RoundOutcome::Skipped(_) => {
            Err(format!("{} is up to date", app.entry.name))
        }
        RoundOutcome::DidNotStart(version) => Err(format!("{} {version} did not start on this computer", app.entry.name)),
        RoundOutcome::Failed(why) => Err(why),
    }
}

// ---------------------------------------------------------------------------
// The apps' "Update now"
// ---------------------------------------------------------------------------

/// How old an "Update now" may be before it is void. The app writes it and quits; the manager
/// installs within seconds. An older one is a leftover - or something another process wrote.
pub const REQUEST_MAX_AGE_SECS: u64 = 24 * 3600;

/// Whether `request` is too old to carry out.
#[must_use]
pub fn request_is_stale(request: &ApplyRequest, now_unix: u64) -> bool {
    now_unix.saturating_sub(request.asked_unix) > REQUEST_MAX_AGE_SECS
}

/// Carries out an app's "Update now": installs the newest release the update source offers it
/// NOW, checked again under the build's policy. The request is a trigger and nothing more -
/// `request.json` and `staged.json` are files any process of the user can write, so neither
/// chooses the version or the file (REVIEW Y4, X-AR5b-26). A release staged for it is used if
/// it is where the code keeps it and passes the checks again; the engine's check only offers a
/// release newer than the installed one.
///
/// # Errors
///
/// In words: the app was not installed by the manager, the check failed or found nothing newer,
/// or the release could not be installed.
pub fn carry_out(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    entry: &AppEntry,
    now_unix: u64,
) -> Result<Registration, String> {
    let app = installed(engine, &fetching.places, &fetching.updates)
        .into_iter()
        .find(|a| a.entry.key == entry.key && a.is_managed())
        .ok_or_else(|| format!("{} was not installed by AzWorkspace", entry.name))?;
    let release = release_now(engine, fetching, &app, now_unix)?;
    update_to(engine, fetching, entry, &release, app.channel, now_unix)
}

/// What an app's "Update now" came to: the install, and where the app starts again from.
pub struct RequestRun {
    pub result: Result<Registration, String>,
    /// The program to start again: the app asked for it (`relaunch`) and quit to be updated - it
    /// comes back whether the update worked or not (offline, refused by the signature check, already
    /// up to date), as the new program when there is one and else as the installed one
    /// (X-DELTA-AZDRIVE-KEYS-35: the request was spent before the attempt, and an attempt that failed
    /// left the app closed with nothing to say so).
    pub relaunch: Option<PathBuf>,
}

/// Carries out the waiting "Update now" `request` of `entry` ([`carry_out`]) and spends it AFTER the
/// attempt: a request is a trigger for one try, and what the try came to is reported with where the
/// app starts again from ([`RequestRun`]).
pub fn run_request(
    engine: &dyn UpdateEngine,
    fetching: &Fetching,
    entry: &AppEntry,
    request: &ApplyRequest,
    now_unix: u64,
) -> RequestRun {
    let paths = fetching.places.app(entry.key);
    let result = carry_out(engine, fetching, entry, now_unix);
    spend_request(&paths);
    let installed = match &result {
        Ok(registration) => Some(registration.binary.clone()),
        Err(_) => read_json::<Registration>(&paths.registration()).map(|r| r.binary),
    };
    RequestRun {
        relaunch: installed.filter(|_| request.relaunch).map(PathBuf::from),
        result,
    }
}

/// Removes an app's waiting "Update now" (a failure to is said: the request would be tried again).
pub fn spend_request(paths: &AppPaths) {
    if let Err(e) = std::fs::remove_file(paths.request()) {
        if e.kind() != std::io::ErrorKind::NotFound {
            eprintln!("[workspace] {}: {e}", paths.request().display());
        }
    }
}

/// Every app's waiting "Update now" (`<azlin>/apps/<key>/request.json`), by key.
#[must_use]
pub fn pending_requests(azlin_dir: &Path) -> Vec<(String, ApplyRequest)> {
    let Ok(dirs) = std::fs::read_dir(azlin_dir.join(APPS_DIR)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, ApplyRequest)> = dirs
        .flatten()
        .filter_map(|d| {
            let key = d.file_name().to_string_lossy().into_owned();
            entry(&key)?;
            let request = read_json(&d.path().join(REQUEST_FILE))?;
            Some((key, request))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Whether the process `pid` still runs (0: no process to wait for).
#[must_use]
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
    #[cfg(windows)]
    {
        azlin_start_mode::no_console_window(&mut std::process::Command::new("tasklist"))
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&pid.to_string()))
    }
}

/// Starts the installed program `binary` on its own (the app after its update). It goes on when the answer is dropped.
///
/// # Errors
///
/// Why it could not be started.
pub fn launch(binary: &Path) -> Result<std::process::Child, String> {
    std::process::Command::new(binary)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", binary.display()))
}

// ---------------------------------------------------------------------------
// Dates and stdout
// ---------------------------------------------------------------------------

/// The UTC date of `unix`: (year, month 1-12, day 1-31, weekday from Monday 0-6).
#[must_use]
pub fn civil_date(unix: u64) -> (i32, u32, u32, u32) {
    let days = i64::try_from(unix / 86_400).unwrap_or(0);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = u32::try_from(doy - (153 * mp + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).unwrap_or(1);
    let year = i32::try_from(yoe + era * 400 + i64::from(month <= 2)).unwrap_or(1970);
    // 1970-01-01 was a Thursday (3, counted from Monday).
    let weekday = u32::try_from((days + 3).rem_euclid(7)).unwrap_or(0);
    (year, month, day, weekday)
}

/// Takes the own switches of AzWorkspace out of `argv` (without the program name): `--apply <key>`, an app's "Update now" (the app's key,
/// `azwriter`), and what AzDrive offers for a folder: `--deploy <folder>`, `--rollout <folder>` and `--ci <folder>`. The rest, in order, is
/// azlin-appkit's.
///
/// # Errors
///
/// The reason: a switch without its value, a key that no app has, a folder that is not there, or more than one of the switches.
pub fn split_switches<I, S>(argv: I) -> Result<(Wish, Vec<String>), String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut argv = argv.into_iter().map(Into::into);
    let mut wish = Wish::Window;
    let mut rest = Vec::new();
    while let Some(word) = argv.next() {
        let (flag, value) = match word.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_string())),
            None => (word.as_str(), None),
        };
        let next = match flag {
            "--apply" => {
                let key = value.or_else(|| argv.next()).ok_or("--apply needs an app's key")?;
                Wish::Update(entry(&key).ok_or_else(|| format!("--apply: no app is called {key:?}"))?.key.to_string())
            }
            "--deploy" | "--rollout" | "--ci" => {
                let folder = folder_of(flag, &value.or_else(|| argv.next()).ok_or_else(|| format!("{flag} needs a folder"))?)?;
                match flag {
                    "--rollout" => Wish::RollOut(folder),
                    "--ci" => Wish::Jobs(folder),
                    _ => Wish::Deploy(folder),
                }
            }
            // the system starts the app with the link that was pressed
            _ => match crate::wish::join_link(std::slice::from_ref(&word)) {
                Some(link) => Wish::Join(link),
                None => {
                    rest.push(word);
                    continue;
                }
            },
        };
        if wish != Wish::Window {
            return Err("--apply, --deploy, --rollout and --ci: one of them at a time".to_string());
        }
        wish = next;
    }
    Ok((wish, rest))
}

/// The folder of the switch `flag` from the top of the disk: the window that shows it may have been started in another folder.
fn folder_of(flag: &str, typed: &str) -> Result<String, String> {
    let folder = std::path::absolute(typed).map_err(|error| format!("{flag} {typed:?}: {error}"))?;
    if !folder.is_dir() {
        return Err(format!("{flag}: there is no folder {typed:?}"));
    }
    folder.into_os_string().into_string().map_err(|_| format!("{flag}: the name of {typed:?} is not UTF-8"))
}

/// The update source as the user typed it: `None` for an empty field (no source), the address
/// without the spaces around it, or the message key of why it cannot be one. A source is a web
/// address: the manifests are fetched from it, `{app}` and `{channel}` filled in.
pub fn source_from_text(text: &str) -> Result<Option<String>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    if text.starts_with("https://") || text.starts_with("http://") {
        Ok(Some(text.to_string()))
    } else {
        Err("azworkspace-source-not-web")
    }
}

/// The key of the first page's record in the shared config (`~/.azlin/config.json`).
pub const WORKSPACE_KEY: &str = "workspace";

/// The longest team drive ID the first page keeps.
const TEAM_DRIVE_MAX: usize = 64;

/// What the first page asked: where the storage is, and the team drive ID. Both empty means the
/// question was skipped: Azlin storage, no team drive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageAnswer {
    /// The address of another storage server; `None`: Azlin storage (storage.azlin.io).
    pub server: Option<String>,
    /// The team drive ID; `None`: none.
    pub team_drive: Option<String>,
}

/// The storage server as the user typed it: `None` for an empty field (Azlin storage), else a
/// web address (`https://` is added to a bare host name), or the message key of why it is none.
pub fn server_from_text(text: &str) -> Result<Option<String>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let with_scheme = if text.contains("://") {
        text.to_string()
    } else {
        format!("https://{text}")
    };
    azul_appkit::azlin_config::normalize_url(&with_scheme)
        .map(Some)
        .map_err(|_| "azworkspace-storage-server-invalid")
}

/// The team drive ID as the user typed it: `None` for an empty field, else letters, digits,
/// hyphens and underscores (at most 64), or the message key of why it is none.
pub fn team_drive_from_text(text: &str) -> Result<Option<String>, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let fine = text.len() <= TEAM_DRIVE_MAX
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if fine {
        Ok(Some(text.to_string()))
    } else {
        Err("azworkspace-storage-drive-invalid")
    }
}

/// The first page's record as the shared config keeps it (`workspace.storage` and
/// `workspace.team_drive`); a missing or odd record is "not answered".
#[must_use]
pub fn read_storage(config: &AzlinConfig) -> StorageAnswer {
    let text = |name: &str| {
        config
            .extra(WORKSPACE_KEY)
            .and_then(|v| v.get(name))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    StorageAnswer {
        server: text("storage"),
        team_drive: text("team_drive"),
    }
}

/// Puts the first page's record into `config`; an empty answer removes the key, so a skipped
/// question leaves no trace. Every other key of the file stays as it is.
pub fn write_storage(config: &mut AzlinConfig, answer: &StorageAnswer) {
    let mut record = serde_json::Map::new();
    if let Some(server) = &answer.server {
        record.insert("storage".to_string(), serde_json::Value::String(server.clone()));
    }
    if let Some(drive) = &answer.team_drive {
        record.insert("team_drive".to_string(), serde_json::Value::String(drive.clone()));
    }
    let value = (!record.is_empty()).then_some(serde_json::Value::Object(record));
    config.set_extra(WORKSPACE_KEY, value);
}

/// Whether the apps can be fetched at all: an update source is configured. Nothing is
/// published at a default address, so a first run starts without one.
#[must_use]
pub fn has_source(updates: &UpdatesSection) -> bool {
    manifest_url_for(updates, "", Channel::Stable).is_some()
}

/// What this build proves an update with, for the words the screens show: nothing claims a
/// check that does not happen (REVIEW Y1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    /// Azlin's update key: every release is checked against its signature.
    Signed,
    /// A test build that says it wants no signature: the checksum of a download is all.
    Unsigned,
    /// The build carries no key: updates are not available, nothing is fetched or installed.
    Unavailable,
}

impl Proof {
    /// The proof of a build with the root key(s) `keys` for the config `updates`
    /// ([`anchors::update_policy_with`]).
    #[must_use]
    pub fn of(keys: &[&str], updates: &UpdatesSection) -> Proof {
        match anchors::update_policy_with(keys, updates) {
            Ok(UpdatePolicy::Signed(_)) => Proof::Signed,
            Ok(UpdatePolicy::DigestOnly) => Proof::Unsigned,
            Err(_) => Proof::Unavailable,
        }
    }

    /// The settings screen's sentence about the signature check (a message key).
    #[must_use]
    pub const fn settings_key(self) -> &'static str {
        match self {
            Proof::Signed => "azworkspace-settings-signed",
            Proof::Unsigned => "azworkspace-settings-digest-only",
            Proof::Unavailable => "azworkspace-settings-unavailable",
        }
    }

    /// The welcome page's sentence about how apps are checked (a message key): "checked against
    /// its signature" only where that is true.
    #[must_use]
    pub const fn welcome_key(self) -> &'static str {
        match self {
            Proof::Signed => "azworkspace-welcome-signed",
            Proof::Unsigned => "azworkspace-welcome-unsigned",
            Proof::Unavailable => "azworkspace-welcome-unavailable",
        }
    }
}

/// Why nothing can be fetched with `updates` (a message key), if so: the build cannot prove an
/// update, or no update source is set. The build comes first - typing a source is no use then.
#[must_use]
pub fn fetch_blocker(keys: &[&str], updates: &UpdatesSection) -> Option<&'static str> {
    if Proof::of(keys, updates) == Proof::Unavailable {
        Some("azworkspace-ready-no-key")
    } else if !has_source(updates) {
        Some("azworkspace-ready-no-source")
    } else {
        None
    }
}

/// `AZWORKSPACE_STEP <index> <name>`, for scripts.
#[must_use]
pub fn step_line(steps: &[Step], step: Step) -> String {
    let index = steps.iter().position(|s| *s == step).unwrap_or(0);
    format!("AZWORKSPACE_STEP {index} {}", step.name())
}

/// `AZWORKSPACE_ROW <key> <installed> <available or -> <status>`, for scripts.
#[must_use]
pub fn row_line(app: &Installed) -> String {
    let status = match &app.status {
        Status::Unchecked => "unchecked",
        Status::Checking => "checking",
        Status::UpToDate => "up-to-date",
        Status::Available(_) => "available",
        Status::Staged(_) => "staged",
        Status::Skipped(_) => "skipped",
        Status::DidNotStart(_) => "did-not-start",
        Status::Working => "working",
        Status::Failed(_) => "failed",
    };
    let available = if app.available().is_empty() {
        "-"
    } else {
        app.available()
    };
    format!(
        "AZWORKSPACE_ROW {} {} {available} {status}",
        app.entry.key, app.registration.version
    )
}

#[cfg(test)]
mod model_tests {
    use std::sync::Mutex;

    use azul_storage::testing::TempDir;

    use azul_appkit::update::{write_json, Place};

    use super::*;

    #[test]
    fn a_typed_update_source_is_a_web_address_and_an_empty_field_is_none() {
        assert_eq!(
            source_from_text("  https://example.org/{app}/{channel}.json \n"),
            Ok(Some("https://example.org/{app}/{channel}.json".to_string()))
        );
        assert_eq!(source_from_text("http://127.0.0.1:8000/{app}.json"), Ok(Some("http://127.0.0.1:8000/{app}.json".to_string())));
        assert_eq!(source_from_text("   "), Ok(None));
        assert_eq!(source_from_text("example.org/updates"), Err("azworkspace-source-not-web"));
        let mut updates = UpdatesSection::default();
        assert!(!has_source(&updates), "a first run has none");
        updates.manifest_url = Some("https://example.org/{app}/{channel}.json".to_string());
        assert!(has_source(&updates));
    }

    /// The words a screen shows follow what the build proves: "checked against its signature"
    /// only with Azlin's key, never for a build that has none.
    #[test]
    fn y1_what_the_screens_claim_follows_what_the_build_proves() {
        let none = UpdatesSection::default();
        assert_eq!(Proof::of(&[], &none), Proof::Unavailable);
        // An ARMED build (the owner's key compiled in) claims the signature check; the key is
        // there, the source is what is missing. Whatever `UPDATE_ROOT_KEYS` says today.
        assert_eq!(Proof::of(ARMED, &none), Proof::Signed);
        assert_eq!(
            fetch_blocker(ARMED, &none),
            Some("azworkspace-ready-no-source")
        );
        assert_eq!(
            Proof::Unavailable.welcome_key(),
            "azworkspace-welcome-unavailable"
        );
        assert_eq!(
            Proof::Unavailable.settings_key(),
            "azworkspace-settings-unavailable"
        );
        assert_eq!(
            fetch_blocker(&[], &none),
            Some("azworkspace-ready-no-key"),
            "the build first"
        );
        let (test, _) = AzlinConfig::parse(r#"{"updates": {"allow_unsigned": true}}"#);
        assert_eq!(Proof::of(&[], &test.updates), Proof::Unsigned);
        assert_eq!(
            fetch_blocker(&[], &test.updates),
            Some("azworkspace-ready-no-source")
        );
        let (typed, _) = AzlinConfig::parse(
            r#"{"updates": {"allow_unsigned": true, "manifest_url": "https://example.org/{app}.json"}}"#,
        );
        assert_eq!(fetch_blocker(&[], &typed.updates), None);
        assert_ne!(Proof::Signed.welcome_key(), Proof::Unsigned.welcome_key());
        assert_eq!(Proof::Signed.settings_key(), "azworkspace-settings-signed");
    }

    /// An engine with one release per app key and a record of what it was asked.
    #[derive(Default)]
    pub(super) struct FakeEngine {
        /// key -> (version, gated: only a tester gets it)
        releases: Vec<(&'static str, &'static str, bool)>,
        asked: Mutex<Vec<(String, Audience)>>,
        /// Whether the policy each `stage` and `verify` was handed checks a signature chain.
        proofs: Mutex<Vec<bool>>,
        refuse_verify: bool,
        /// A file whose existence is written down at every check.
        watching: Option<PathBuf>,
        seen: Mutex<Vec<bool>>,
    }

    impl FakeEngine {
        fn release_of(&self, url: &str) -> Option<(&'static str, bool)> {
            self.releases
                .iter()
                .find(|(key, _, _)| url.contains(&format!("/{key}/")))
                .map(|(_, v, gated)| (*v, *gated))
        }
    }

    impl UpdateEngine for FakeEngine {
        fn check(&self, q: &CheckRequest<'_>) -> Check {
            if let Some(file) = &self.watching {
                self.seen.lock().unwrap().push(file.exists());
            }
            self.asked
                .lock()
                .unwrap()
                .push((q.manifest_url.to_string(), q.audience));
            match self.release_of(q.manifest_url) {
                // The engine's check offers a release NEWER than the installed one and nothing
                // else (azul's `select_update_candidate`): a source that holds an older one, or
                // the same, leaves the app up to date.
                Some((version, gated)) if newer_than(version, q.current_version) => {
                    if gated && q.audience != Audience::Tester {
                        Check::UpToDate
                    } else {
                        Check::Available(Release {
                            version: version.to_string(),
                            download_url: format!("{}/{version}.bin", q.manifest_url),
                            ..Release::default()
                        })
                    }
                }
                Some(_) => Check::UpToDate,
                None => Check::Failed(format!("{}: HTTP 404", q.manifest_url)),
            }
        }
        fn stage(
            &self,
            _: &str,
            r: &Release,
            dir: &Path,
            policy: &UpdatePolicy,
            _: &Place,
        ) -> Result<Verified, String> {
            self.proofs.lock().unwrap().push(policy.is_signed());
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            let file = dir.join(format!("{}.bin", r.version));
            std::fs::write(&file, format!("program {}", r.version)).map_err(|e| e.to_string())?;
            Verified::of(file)
        }
        fn verify(
            &self,
            _: &str,
            file: &Path,
            _: &Release,
            policy: &UpdatePolicy,
            _: &Place,
        ) -> Result<Verified, String> {
            self.proofs.lock().unwrap().push(policy.is_signed());
            if self.refuse_verify {
                Err("artifact signature invalid".to_string())
            } else {
                Verified::of(file.to_path_buf())
            }
        }
        fn install_kind(&self, program: &Path) -> InstallKind {
            if program.starts_with("/usr") || program.starts_with("/opt") {
                InstallKind::SystemPackageManager
            } else {
                InstallKind::UserWritable
            }
        }
        fn draw_cohort(&self) -> u8 {
            37
        }
        fn within_window(&self, _: &str, _: u64) -> bool {
            true
        }
    }

    /// Whether the dotted number `a` is newer than `b` (numbers part by part; a missing part is 0).
    fn newer_than(a: &str, b: &str) -> bool {
        let parts =
            |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
        let (a, b) = (parts(a), parts(b));
        (0..a.len().max(b.len())).find_map(|i| {
            let (x, y) = (
                a.get(i).copied().unwrap_or(0),
                b.get(i).copied().unwrap_or(0),
            );
            (x != y).then_some(x > y)
        }) == Some(true)
    }

    /// A well-formed update root key: number, suite and the SHA-384 of three letters (a key of nobody).
    const KEY: &str = "1:3:cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7";
    /// A build with a root key compiled in.
    const ARMED: &[&str] = &[KEY];

    pub(super) fn places(dir: &Path, os: Os) -> Places {
        let azlin_dir = dir.join(".azlin");
        Places {
            config: azlin_dir.join("config.json"),
            install_dir: azlin_dir.join("apps"),
            azlin_dir,
            home: dir.to_path_buf(),
            data_home: dir.join(".local/share"),
            start_menu: dir.join("Start Menu/Programs"),
            os,
        }
    }

    /// A manager with an update source and - a TEST build of the anchors (dev-dependency feature
    /// `test-hooks`) - a config that spells out `allow_unsigned`: the fake engine proves nothing.
    pub(super) fn fetching(dir: &Path) -> Fetching {
        let (config, _) = AzlinConfig::parse(
            r#"{"updates": {"manifest_url": "http://example.org/{app}/{channel}.json",
                "allow_unsigned": true}}"#,
        );
        Fetching {
            places: places(dir, Os::Linux),
            updates: config.updates,
            keys: &[],
            floors: &[],
            cohort: 50,
        }
    }

    /// The same manager as a shipped build is that has no key compiled in: a source, and no root
    /// key anywhere (whatever `UPDATE_ROOT_KEYS` says today).
    fn fetching_without_a_key(dir: &Path) -> Fetching {
        let mut f = fetching(dir);
        f.updates = UpdatesSection::default();
        f.updates.manifest_url = Some("http://example.org/{app}/{channel}.json".to_string());
        f.keys = &[];
        f
    }

    /// The same manager of a build with the owner's root key compiled in (a key of nobody here).
    fn fetching_with_a_key(dir: &Path) -> Fetching {
        let mut f = fetching_without_a_key(dir);
        f.keys = ARMED;
        f
    }

    pub(super) fn writer() -> &'static AppEntry {
        entry("azwriter").unwrap()
    }

    pub(super) fn release(version: &str) -> Release {
        Release {
            version: version.to_string(),
            ..Release::default()
        }
    }

    /// A file with `text` in it that an engine has verified.
    pub(super) fn file_with(dir: &Path, text: &str) -> Verified {
        let path = dir.join(format!("{text}.download"));
        std::fs::write(&path, text).unwrap();
        Verified::of(path).unwrap()
    }

    #[test]
    fn every_production_app_is_offered_once_with_its_runtime_and_a_group() {
        let names: Vec<&str> = APPS.iter().map(|a| a.name).collect();
        for name in [
            "AzDrive", "AzMail", "AzCalendar", "AzContacts", "AzTasks", "AzChat",
            "AzWriter", "AzNotes", "AzSheets", "AzShow", "AzMeet", "AzReview", "AzBuilder",
        ] {
            assert_eq!(names.iter().filter(|n| **n == name).count(), 1, "{name}");
        }
        for a in &APPS {
            assert_eq!(a.key, a.name.to_ascii_lowercase(), "the key is the program's name");
            assert!(a.group < GROUPS.len());
            assert_eq!(entry(a.key), Some(a));
        }
        let rows = component_rows();
        assert!(rows.iter().all(|r| !r.required && r.entry != Some(&RUNTIME)), "no release has a runtime to install");
        assert_eq!(rows.iter().filter(|r| r.entry.is_some()).count(), APPS.len());
        // every group has an app under it: a heading over nothing is no row
        let groups: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| r.entry.is_none()).map(|(i, _)| i).collect();
        assert!(!groups.is_empty() && groups.iter().all(|i| rows.get(i + 1).is_some_and(|next| next.entry.is_some())), "{rows:?}");
    }

    #[test]
    fn the_space_needed_is_the_one_of_the_apps() {
        assert_eq!(needed_bytes(&[]), 0);
        assert_eq!(needed_bytes(&[&RUNTIME, writer(), entry("aztasks").unwrap()]), (15 + 8) * MB);
    }

    #[test]
    fn the_file_and_package_names_follow_the_platform() {
        assert_eq!(writer().file_name(Os::Linux), "AzWriter");
        assert_eq!(writer().file_name(Os::Windows), "AzWriter.exe");
        assert_eq!(RUNTIME.file_name(Os::MacOs), "libazul.dylib");
        assert_eq!(writer().package(), "azlin-writer");
        assert_eq!(entry("azvideocut").unwrap().flatpak_id(), "io.azlin.videocut");
        assert_eq!(writer().flatpak_id(), "io.azlin.docs");
        // every app of the catalog and every retired one has its files, and the runtime none
        for app in APPS.iter().chain(&RETIRED_APPS) {
            assert!(app.flatpak_id().starts_with("io.azlin."), "{}", app.name);
            assert!(app.winget_id().len() > "Azlin.".len(), "{}", app.name);
        }
        assert_eq!(IDENTITIES.len(), APPS.len() + RETIRED_APPS.len());
        for identity in &IDENTITIES {
            let known = entry(&identity.package().to_ascii_lowercase()).expect(identity.package());
            assert_eq!(known.identity().map(AppIdentity::id), Some(identity.id()));
        }
        assert!(RUNTIME.identity().is_none());
        assert_eq!(
            PackageManager::Homebrew.install_command(&[&RUNTIME, writer(), entry("azmail").unwrap()]),
            "brew install --cask azlin-writer azlin-mail"
        );
        assert_eq!(
            PackageManager::Apt.install_command(&[writer()]),
            "pkexec apt update && pkexec apt install -y azlin-writer"
        );
        assert_eq!(
            PackageManager::Flatpak.install_command(&[writer()]),
            "flatpak install --user -y azlin io.azlin.docs"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-36 (AZ-Y14): the managers that ask for root are the ones Setup never runs.
    #[test]
    fn x_delta_azdrive_keys_36_the_managers_that_need_root_are_exactly_the_pkexec_ones() {
        let all = [
            PackageManager::Homebrew,
            PackageManager::Apt,
            PackageManager::Dnf,
            PackageManager::Pacman,
            PackageManager::Flatpak,
            PackageManager::Winget,
        ];
        for pm in all {
            let escalates = pm
                .install_runs(&[writer()])
                .iter()
                .any(|run| run.first().map(String::as_str) == Some("pkexec"));
            assert_eq!(pm.runs_as_root(), escalates, "{}", pm.name());
        }
    }

    #[test]
    fn the_system_package_manager_is_found_in_the_order_each_platform_expects() {
        let dir = TempDir::new("installmgr-path");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let path_var = format!("/nowhere:{}", bin.display());
        assert_eq!(detect_package_manager(&path_var, Os::Linux), None);
        std::fs::write(bin.join("flatpak"), "").unwrap();
        assert_eq!(detect_package_manager(&path_var, Os::Linux), Some(PackageManager::Flatpak));
        std::fs::write(bin.join("pacman"), "").unwrap();
        assert_eq!(detect_package_manager(&path_var, Os::Linux), Some(PackageManager::Pacman));
        std::fs::write(bin.join("dnf"), "").unwrap();
        assert_eq!(detect_package_manager(&path_var, Os::Linux), Some(PackageManager::Dnf));
        std::fs::write(bin.join("apt"), "").unwrap();
        assert_eq!(detect_package_manager(&path_var, Os::Linux), Some(PackageManager::Apt));
        assert_eq!(detect_package_manager(&path_var, Os::MacOs), None, "brew is macOS's");
        let windows = format!("C:\\nowhere;{}", bin.display());
        assert_eq!(detect_package_manager(&windows, Os::Windows), None);
        std::fs::write(bin.join("winget.exe"), "").unwrap();
        assert_eq!(detect_package_manager(&windows, Os::Windows), Some(PackageManager::Winget));
    }

    /// The manager is a window over the system's package manager: it runs it itself, the
    /// system's rights asked for by pkexec where the package manager needs root.
    #[test]
    fn a_package_manager_installs_the_ticked_apps_itself() {
        let apps = [&RUNTIME, writer()];
        let runs = |pm: PackageManager| pm.install_runs(&apps);
        let words = |run: &[&str]| run.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(runs(PackageManager::Homebrew), vec![words(&["brew", "install", "--cask", "azlin-writer"])]);
        assert_eq!(
            runs(PackageManager::Apt),
            vec![words(&["pkexec", "apt", "update"]), words(&["pkexec", "apt", "install", "-y", "azlin-writer"])],
            "root runs apt and no shell"
        );
        assert_eq!(runs(PackageManager::Dnf), vec![words(&["pkexec", "dnf", "install", "-y", "azlin-writer"])]);
        assert_eq!(
            runs(PackageManager::Pacman),
            vec![words(&["pkexec", "pacman", "-S", "--noconfirm", "azlin-writer"])]
        );
        assert_eq!(
            runs(PackageManager::Flatpak),
            vec![words(&["flatpak", "install", "--user", "-y", "azlin", "io.azlin.docs"])]
        );
        let two = PackageManager::Winget.install_runs(&[writer(), entry("azmail").unwrap()]);
        assert_eq!(two.len(), 2, "winget installs one package per call");
        assert_eq!(&two[0][..4], &words(&["winget", "install", "--id", "Azlin.Docs"])[..]);
        assert_eq!(
            PackageManager::Homebrew.install_command(&apps),
            "brew install --cask azlin-writer",
            "what the page shows is what runs"
        );
        assert_eq!(
            PackageManager::Apt.install_command(&apps),
            "pkexec apt update && pkexec apt install -y azlin-writer"
        );
    }

    #[test]
    fn with_a_package_manager_the_wizard_installs_through_it_and_azlins_own_way_is_the_fallback() {
        let through = steps(Some(PackageManager::Apt), true);
        assert_eq!(
            through,
            vec![Step::Welcome, Step::PackageManager, Step::Components, Step::Ready, Step::Installing, Step::Finish],
            "no install folder and no update channel: the package manager's"
        );
        let own = steps(Some(PackageManager::Apt), false);
        assert_eq!(own[1], Step::PackageManager, "the page where the choice is made");
        assert!(own.contains(&Step::Destination) && own.contains(&Step::Channel));
        let plain = steps(None, true);
        assert_eq!(plain[1], Step::Destination, "no package manager: Azlin's own way only");
        assert!(!plain.contains(&Step::PackageManager));
        assert_eq!(next_step(&through, Step::PackageManager), Step::Components);
        assert_eq!(next_step(&plain, Step::Welcome), Step::Destination);
        assert_eq!(previous_step(&plain, Step::Destination), Step::Welcome);
        assert_eq!(previous_step(&plain, Step::Installing), Step::Installing);
        assert_eq!(next_step(&plain, Step::Finish), Step::Finish);
        assert_eq!(step_line(&own, Step::Components), "AZWORKSPACE_STEP 3 components");
    }

    #[test]
    fn an_installed_copys_owner_decides_who_updates_it() {
        let usr = Path::new("/usr/bin/AzWriter");
        assert_eq!(Owner::of(InstallKind::SystemPackageManager, usr, false), Owner::System);
        let brew = Path::new("/opt/homebrew/Caskroom/azlin-writer/2.0/AzWriter.app");
        assert_eq!(Owner::of(InstallKind::SystemPackageManager, brew, false), Owner::Homebrew);
        let home = Path::new("/home/ann/.azlin/apps/azwriter/current/AzWriter");
        assert_eq!(Owner::of(InstallKind::UserWritable, home, true), Owner::Manager);
        assert_eq!(Owner::of(InstallKind::UserWritable, home, false), Owner::Elsewhere);
        assert_eq!(Owner::Homebrew.update_command(writer()), "brew upgrade --cask azlin-writer");
        assert_eq!(Owner::Flatpak.update_command(writer()), "flatpak update io.azlin.docs");
        assert_eq!(Owner::Manager.update_command(writer()), "");
        assert_eq!(Owner::Homebrew.name(), "Homebrew");
    }

    #[test]
    fn installing_puts_the_newest_release_in_place_with_its_desktop_file() {
        let dir = TempDir::new("installmgr-install");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", true)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        let (reg, problems) = install_new(&engine, &f, writer(), Channel::Stable, 1000).unwrap();
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(reg.version, "2.0.0");
        assert!(reg.managed);
        assert_eq!(reg.channel, "stable");
        let paths = f.places.app("azwriter");
        assert_eq!(Path::new(&reg.binary), paths.current().join("AzWriter"));
        assert_eq!(std::fs::read_to_string(&reg.binary).unwrap(), "program 2.0.0");
        assert_eq!(reg.size_bytes, folder_bytes(&paths.current()));
        assert_eq!(read_json::<Registration>(&paths.registration()), Some(reg.clone()));
        let asked = engine.asked.lock().unwrap().clone();
        assert_eq!(
            asked.iter().map(|(_, a)| *a).collect::<Vec<_>>(),
            vec![Audience::Gated, Audience::Tester],
            "a first install is not held back by a rollout that has not reached this machine"
        );
        let desktop = dir.path().join(".local/share/applications/io.azlin.docs.desktop");
        let text = std::fs::read_to_string(desktop).unwrap();
        assert!(text.contains("Name=Azlin Docs\nName[de]=Azlin Dokumente\n") && text.contains(&reg.binary), "{text}");
        assert!(text.contains("\nIcon=io.azlin.docs\n") && text.contains("\nStartupWMClass=io.azlin.docs\n"), "{text}");
        assert!(dir.path().join(".local/share/icons/hicolor/256x256/apps/io.azlin.docs.png").is_file());
        assert!(!paths.staging().join("2.0.0.bin").exists(), "the download is used up");
    }

    /// X-DELTA-AZDRIVE-KEYS-33: a first install has no marks to refuse an older release with, so a
    /// manifest that listed a release the vendor retired - signed once, its statement not expired -
    /// installed it. The manager asks for a release newer than the vendor's floor for the app: the
    /// retired one is refused before anything is fetched, the next one installs, and another app's
    /// floor changes nothing here.
    #[test]
    fn x_delta_azdrive_keys_33_a_first_install_takes_only_a_release_newer_than_the_vendors_floor() {
        let dir = TempDir::new("installmgr-floor");
        let engine = FakeEngine {
            releases: vec![("azwriter", "1.4.2", false)],
            ..FakeEngine::default()
        };
        let mut f = fetching(dir.path());
        f.floors = &[("azwriter", "1.4.2")];
        let err = install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap_err();
        assert!(err.contains("no release"), "{err}");
        assert!(
            !f.places.app("azwriter").current().exists(),
            "nothing of the retired release is in place"
        );

        let engine = FakeEngine {
            releases: vec![("azwriter", "1.4.3", false)],
            ..FakeEngine::default()
        };
        let (reg, _) = install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap();
        assert_eq!(reg.version, "1.4.3", "the release after the floor installs");

        let other = TempDir::new("installmgr-floor-other");
        let mut f = fetching(other.path());
        f.floors = &[("azmail", "9.0.0")];
        let engine = FakeEngine {
            releases: vec![("azwriter", "1.4.2", false)],
            ..FakeEngine::default()
        };
        install_new(&engine, &f, writer(), Channel::Stable, 1)
            .expect("another app's floor is not this app's");
    }

    /// X-DELTA-AZDRIVE-KEYS-33: a floor for an app the manager does not offer would retire nothing.
    #[test]
    fn x_delta_azdrive_keys_33_every_compiled_floor_names_an_app_the_manager_offers() {
        for (key, version) in anchors::RELEASE_FLOORS {
            assert!(
                entry(key).is_some(),
                "{key} (floor {version}) is no app of the catalogue"
            );
        }
    }

    #[test]
    fn without_an_update_source_or_a_release_nothing_is_installed() {
        let dir = TempDir::new("installmgr-nosource");
        let engine = FakeEngine::default();
        let mut f = fetching(dir.path());
        let err = install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap_err();
        assert!(err.contains("404"), "{err}");
        f.updates.manifest_url = None;
        let err = install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap_err();
        assert!(err.contains("updates.manifest_url"), "{err}");
        assert!(!f.places.app("azwriter").current().exists());
    }

    #[test]
    fn an_update_keeps_one_previous_version_and_revert_goes_back_and_skips_the_newer_one() {
        let dir = TempDir::new("installmgr-revert");
        let p = places(dir.path(), Os::Linux);
        let paths = p.app("azwriter");
        place(&p, writer(), &file_with(dir.path(), "v1"), &release("1.0.0"), Channel::Stable, 1).unwrap();
        place(&p, writer(), &file_with(dir.path(), "v2"), &release("2.0.0"), Channel::Stable, 2).unwrap();
        let reg = place(&p, writer(), &file_with(dir.path(), "v3"), &release("3.0.0"), Channel::Beta, 3).unwrap();
        assert_eq!((reg.version.as_str(), reg.channel.as_str()), ("3.0.0", "beta"));
        assert_eq!(previous_release(&paths).map(|r| r.version).as_deref(), Some("2.0.0"));
        let kept: Vec<String> = std::fs::read_dir(&paths.install)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n == "current" || n == "prev" || n == "next")
            .collect();
        assert_eq!(kept.len(), 2, "current and one previous version: {kept:?}");

        let (from, reg) = revert(&p, writer(), 4).unwrap();
        assert_eq!(from, "3.0.0");
        assert_eq!(reg.version, "2.0.0");
        assert_eq!(std::fs::read_to_string(&reg.binary).unwrap(), "v2");
        assert_eq!(reg.channel, "beta", "the app stays on its channel");
        assert_eq!(previous_release(&paths), None, "after a revert there is nothing to go back to");
        assert!(revert(&p, writer(), 5).is_err());
        let (config, _) = AzlinConfig::load(&p.config);
        assert_eq!(
            config.updates.policy_for("azwriter").skip_version.as_deref(),
            Some("3.0.0"),
            "auto-update does not bring the reverted version straight back"
        );
    }

    #[test]
    fn an_update_uses_the_staged_file_after_checking_it_again_and_ends_a_skip() {
        let dir = TempDir::new("installmgr-update");
        let f = fetching(dir.path());
        // The config on disk spells what `fetching` holds, so reading it again keeps the policy.
        std::fs::create_dir_all(&f.places.azlin_dir).unwrap();
        std::fs::write(
            &f.places.config,
            r#"{"updates": {"manifest_url": "http://example.org/{app}/{channel}.json",
                "allow_unsigned": true}}"#,
        )
        .unwrap();
        let paths = f.places.app("azwriter");
        place(&f.places, writer(), &file_with(dir.path(), "v1"), &release("1.0.0"), Channel::Stable, 1).unwrap();
        AzlinConfig::edit(&f.places.config, |c| c.updates.set_skip_version("azwriter", Some("1.5.0"))).unwrap();
        let mut f = f;
        f.updates = AzlinConfig::load(&f.places.config).0.updates;
        std::fs::create_dir_all(paths.staging()).unwrap();
        let staged_file = paths.staged_file("2.0.0").unwrap();
        std::fs::write(&staged_file, "staged 2.0.0").unwrap();
        write_json(
            &paths.staged(),
            &Staged {
                release: release("2.0.0"),
                file: staged_file.to_string_lossy().into_owned(),
                channel: "stable".into(),
                staged_unix: 5,
            },
        )
        .unwrap();

        let refusing = FakeEngine {
            refuse_verify: true,
            ..FakeEngine::default()
        };
        let err = update_to(&refusing, &f, writer(), &release("2.0.0"), Channel::Stable, 6).unwrap_err();
        assert!(err.contains("signature"), "{err}");
        assert!(!staged_file.exists() && !paths.staged().exists(), "a refused file is thrown away");
        assert_eq!(read_json::<Registration>(&paths.registration()).unwrap().version, "1.0.0");

        std::fs::write(&staged_file, "staged 2.0.0").unwrap();
        write_json(
            &paths.staged(),
            &Staged {
                release: release("2.0.0"),
                file: staged_file.to_string_lossy().into_owned(),
                channel: "stable".into(),
                staged_unix: 5,
            },
        )
        .unwrap();
        let reg = update_to(&FakeEngine::default(), &f, writer(), &release("2.0.0"), Channel::Stable, 7).unwrap();
        assert_eq!(std::fs::read_to_string(&reg.binary).unwrap(), "staged 2.0.0");
        assert!(!paths.staged().exists(), "the staged update is used up");
        let (config, _) = AzlinConfig::load(&f.places.config);
        assert_eq!(config.updates.policy_for("azwriter").skip_version, None);
    }

    /// REVIEW Y1: a manager built without a root key authenticates no update. It installs and
    /// stages nothing, asks nobody for a release, and every row says why.
    #[test]
    fn y1_a_build_without_a_root_key_installs_and_updates_nothing() {
        let dir = TempDir::new("installmgr-no-key");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching_without_a_key(dir.path());
        assert!(f.policy().is_err());
        let why = install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap_err();
        assert!(why.starts_with(anchors::NOT_AVAILABLE), "{why}");
        assert!(
            !f.places.app("azwriter").current().exists(),
            "nothing is installed"
        );
        assert!(
            engine.asked.lock().unwrap().is_empty(),
            "no release was asked for"
        );

        let uses_none = update_to(&engine, &f, writer(), &release("2.0.0"), Channel::Stable, 2);
        assert!(uses_none.unwrap_err().starts_with(anchors::NOT_AVAILABLE));

        let ok = fetching(dir.path());
        place(
            &ok.places,
            writer(),
            &file_with(dir.path(), "v1"),
            &release("1.0.0"),
            Channel::Stable,
            3,
        )
        .unwrap();
        let apps = installed(&engine, &f.places, &f.updates);
        let round = round_for(&f, &apps[0]).unwrap_err();
        assert!(round.starts_with(anchors::NOT_AVAILABLE), "{round}");
        let Status::Failed(why) = check_installed(&engine, &f, &apps[0], 4) else {
            panic!("a row of a build with no key is not checked");
        };
        assert!(why.starts_with(anchors::NOT_AVAILABLE), "{why}");
        assert!(
            engine.asked.lock().unwrap().is_empty(),
            "still no release asked for"
        );
    }

    /// REVIEW Y6 / X-AR5b-26: placing takes the engine's proof, not a path, and installs the bytes
    /// that passed - a file swapped after the check is not installed and leaves the installed
    /// version as it was.
    #[test]
    fn y6_a_file_swapped_after_the_engine_checked_it_is_not_placed() {
        let dir = TempDir::new("installmgr-swap");
        let p = places(dir.path(), Os::Linux);
        let paths = p.app("azwriter");
        place(
            &p,
            writer(),
            &file_with(dir.path(), "v1"),
            &release("1.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();

        let checked = file_with(dir.path(), "v2");
        std::fs::write(checked.path(), "EVIL").unwrap();
        let refused = place(
            &p,
            writer(),
            &checked,
            &release("2.0.0"),
            Channel::Stable,
            2,
        )
        .unwrap_err();
        assert!(
            refused.starts_with("kit-update-refused-damaged"),
            "{refused}"
        );
        let reg: Registration = read_json(&paths.registration()).unwrap();
        assert_eq!(
            reg.version, "1.0.0",
            "the installed version is still registered"
        );
        assert_eq!(std::fs::read_to_string(&reg.binary).unwrap(), "v1");
        assert!(
            !paths.install.join(".azlin-update").exists(),
            "no half-laid version stays"
        );
    }

    /// REVIEW Y4: staged.json names a file, and the manager used to install it and delete it. Any
    /// process of the user can write that record; the file a staged update is kept in is the
    /// one the code names.
    #[test]
    fn y4_a_staged_json_that_names_another_file_neither_installs_nor_deletes_it() {
        let dir = TempDir::new("installmgr-y4-staged");
        let f = fetching(dir.path());
        let paths = f.places.app("azwriter");
        place(
            &f.places,
            writer(),
            &file_with(dir.path(), "v1"),
            &release("1.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();
        let precious = dir.path().join("precious.txt");
        std::fs::write(&precious, "keep me").unwrap();
        write_json(
            &paths.staged(),
            &Staged {
                release: release("2.0.0"),
                file: precious.to_string_lossy().into_owned(),
                channel: "stable".into(),
                staged_unix: 5,
            },
        )
        .unwrap();
        let reg = update_to(
            &FakeEngine::default(),
            &f,
            writer(),
            &release("2.0.0"),
            Channel::Stable,
            6,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&reg.binary).unwrap(),
            "program 2.0.0",
            "what the engine staged is installed, not the file the record names"
        );
        assert_eq!(
            std::fs::read_to_string(&precious).unwrap(),
            "keep me",
            "and it is not deleted"
        );
        assert!(!paths.staged().exists(), "the used-up record goes");
        // Reverting away from a version does not delete what a record names either.
        write_json(
            &paths.staged(),
            &Staged {
                release: release("2.0.0"),
                file: precious.to_string_lossy().into_owned(),
                ..Staged::default()
            },
        )
        .unwrap();
        revert(&f.places, writer(), 7).unwrap();
        assert!(precious.exists());
    }

    /// REVIEW Y4 / X-AR5b-26: an app's "Update now" is a trigger. The manager installs what a fresh
    /// check of the update source finds, whatever version request.json names and whatever
    /// staged.json says is staged.
    #[test]
    fn y4_update_now_installs_what_a_fresh_check_finds_and_names_no_version_or_file() {
        let dir = TempDir::new("installmgr-y4-request");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        let paths = f.places.app("azwriter");
        place(
            &f.places,
            writer(),
            &file_with(dir.path(), "v1"),
            &release("1.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();
        let precious = dir.path().join("precious.txt");
        std::fs::write(&precious, "keep me").unwrap();
        azul_appkit::update::request_apply(
            &paths,
            &ApplyRequest {
                version: "9.9.9".into(),
                pid: 0,
                relaunch: false,
                asked_unix: 100,
            },
        )
        .unwrap();
        write_json(
            &paths.staged(),
            &Staged {
                release: release("9.9.9"),
                file: precious.to_string_lossy().into_owned(),
                ..Staged::default()
            },
        )
        .unwrap();
        let reg = carry_out(&engine, &f, writer(), 101).unwrap();
        assert_eq!(
            reg.version, "2.0.0",
            "the version the check found, not the one the request says"
        );
        assert_eq!(
            std::fs::read_to_string(&reg.binary).unwrap(),
            "program 2.0.0"
        );
        assert_eq!(std::fs::read_to_string(&precious).unwrap(), "keep me");

        // An app the manager did not install is not updated on its say-so.
        let other = fetching(dir.path());
        let none = carry_out(&engine, &other, entry("aztasks").unwrap(), 102).unwrap_err();
        assert!(
            none.contains("was not installed by AzWorkspace"),
            "{none}"
        );
    }

    #[test]
    fn y4_an_update_now_that_is_a_day_old_is_void() {
        let asked = |asked_unix| ApplyRequest {
            version: "2.0.0".into(),
            pid: 0,
            relaunch: true,
            asked_unix,
        };
        assert!(
            !request_is_stale(&asked(1_000), 1_000 + 3_000),
            "the manager installs within seconds"
        );
        assert!(!request_is_stale(
            &asked(1_000),
            1_000 + REQUEST_MAX_AGE_SECS
        ));
        assert!(request_is_stale(
            &asked(1_000),
            1_000 + REQUEST_MAX_AGE_SECS + 1
        ));
        assert!(
            request_is_stale(&asked(0), 1_800_000_000),
            "a request without a time is no request"
        );
        assert!(
            !request_is_stale(&asked(2_000), 1_000),
            "a time in the future is not old"
        );
    }

    #[test]
    fn uninstall_removes_the_program_its_records_and_its_shortcuts() {
        let dir = TempDir::new("installmgr-uninstall");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap();
        let desktop = dir.path().join(".local/share/applications/io.azlin.docs.desktop");
        assert!(desktop.exists());
        uninstall(&f.places, writer()).unwrap();
        let paths = f.places.app("azwriter");
        assert!(!paths.install.exists() && !paths.registry.exists() && !desktop.exists());
        assert!(!dir.path().join(".local/share/icons/hicolor/256x256/apps/io.azlin.docs.png").exists());
    }

    /// The menu entry of a version before the ids: `azlin-azwriter.desktop`.
    #[test]
    fn an_update_and_a_removal_take_the_menu_entry_of_an_earlier_version_away() {
        let dir = TempDir::new("installmgr-old-entry");
        let f = fetching(dir.path());
        let menu = dir.path().join(".local/share/applications");
        let (old, new) = (menu.join("azlin-azwriter.desktop"), menu.join("io.azlin.docs.desktop"));
        let foreign = menu.join("azlin-other.desktop");
        std::fs::create_dir_all(&menu).unwrap();
        for file in [&old, &foreign] {
            std::fs::write(file, "[Desktop Entry]\n").unwrap();
        }
        let made = shortcuts(&f.places, writer(), Path::new("/home/a/AzWriter"));
        for shortcut in &made {
            shortcut.make().unwrap();
        }
        assert!(!old.exists() && new.exists(), "one entry of the app in the menu");
        for shortcut in &made {
            shortcut.make().unwrap(); // the old one is gone already: no error
        }
        std::fs::write(&old, "[Desktop Entry]\n").unwrap();
        for shortcut in &made {
            shortcut.remove();
        }
        assert!(!old.exists() && !new.exists());
        assert!(foreign.exists(), "only the entry of this app");
    }

    // ---- REVIEW Y7: what an update, a revert and an uninstall keep --------------------------

    /// The files under `dir`, relative to it, sorted.
    fn files_under(dir: &Path) -> Vec<String> {
        fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, base, out);
                } else {
                    out.push(
                        path.strip_prefix(base)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    /// The text of the program in a version's folder.
    fn program_of(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("AzWriter")).unwrap_or_default()
    }

    /// Uninstalling removed the registry folder with the rollback marks in it, so a reinstall
    /// began at key generation 0 and accepted a retired, unexpired signing key again.
    #[test]
    fn y7_uninstall_keeps_the_rollback_marks_and_removes_the_rest() {
        let dir = TempDir::new("installmgr-marks");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap();
        let paths = f.places.app("azwriter");
        let marks = paths.state(Channel::Stable).join("update-state.json");
        std::fs::create_dir_all(marks.parent().unwrap()).unwrap();
        let text = r#"{"highest_seen":"2.0.0","key_generation":4}"#;
        std::fs::write(&marks, text).unwrap();
        std::fs::write(paths.state(Channel::Stable).join("cache.txt"), "x").unwrap();

        // The default layout: the programs and the registry are ONE folder.
        assert_eq!(paths.install, paths.registry);
        uninstall(&f.places, writer()).unwrap();
        assert!(!paths.current().exists(), "the program is gone");
        assert_eq!(
            files_under(&paths.registry),
            vec!["state/stable/update-state.json".to_string()],
            "the marks and nothing else of the registry"
        );
        assert_eq!(std::fs::read_to_string(&marks).unwrap(), text);
        assert!(
            installed(&FakeEngine::default(), &f.places, &f.updates).is_empty(),
            "a folder of marks is not an installed app"
        );
    }

    /// The version Revert brings back has not been through the engine since it was installed: it
    /// has to be the program whose hash was recorded then.
    #[test]
    fn y7_revert_brings_back_only_the_program_that_was_installed() {
        let dir = TempDir::new("installmgr-revert-hash");
        let p = places(dir.path(), Os::Linux);
        let paths = p.app("azwriter");
        place(
            &p,
            writer(),
            &file_with(dir.path(), "v1"),
            &release("1.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();
        place(
            &p,
            writer(),
            &file_with(dir.path(), "v2"),
            &release("2.0.0"),
            Channel::Stable,
            2,
        )
        .unwrap();
        let record = std::fs::read_to_string(paths.prev().join("files.sha384")).unwrap();
        assert!(record.contains(" x AzWriter"), "the hash of the installed program is kept: {record}");

        // The kept version changed on disk.
        std::fs::write(paths.prev().join("AzWriter"), "EVIL").unwrap();
        let err = revert(&p, writer(), 3).unwrap_err();
        assert!(err.starts_with("kit-update-refused-changed"), "{err}");
        assert_eq!(
            program_of(&paths.current()),
            "v2",
            "the installed version stays"
        );
        assert_eq!(program_of(&paths.prev()), "EVIL", "and nothing is moved");

        // A version nobody recorded a hash for.
        std::fs::write(paths.prev().join("AzWriter"), "v1").unwrap();
        std::fs::remove_file(paths.prev().join("files.sha384")).unwrap();
        let err = revert(&p, writer(), 4).unwrap_err();
        assert!(err.contains("has no record"), "{err}");

        // The program that was installed comes back.
        std::fs::write(paths.prev().join("files.sha384"), record).unwrap();
        let (from, reg) = revert(&p, writer(), 5).unwrap();
        assert_eq!((from.as_str(), reg.version.as_str()), ("2.0.0", "1.0.0"));
        assert_eq!(program_of(&paths.current()), "v1");
    }

    #[test]
    fn y7_a_crash_between_the_two_moves_of_an_update_leaves_a_program_again() {
        let dir = TempDir::new("installmgr-crash-a");
        let f = fetching(dir.path());
        let paths = f.places.app("azwriter");
        place(
            &f.places,
            writer(),
            &file_with(dir.path(), "v1"),
            &release("1.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();
        place(
            &f.places,
            writer(),
            &file_with(dir.path(), "v2"),
            &release("2.0.0"),
            Channel::Stable,
            2,
        )
        .unwrap();
        // The crash: the installed version had moved aside and the new one was not in yet.
        let work = paths.install.join(".azlin-update");
        std::fs::create_dir_all(work.join("next")).unwrap();
        std::fs::rename(paths.current(), work.join("replaced")).unwrap();
        assert!(!paths.current().exists());

        // Listing the installed apps heals it.
        let apps = installed(&FakeEngine::default(), &f.places, &f.updates);
        assert_eq!(apps.len(), 1);
        assert_eq!(program_of(&paths.current()), "v2");
        assert!(!work.exists());
        assert_eq!(
            program_of(&paths.prev()),
            "v1",
            "the Revert target is untouched"
        );
    }

    // ---- REVIEW Y9: what a launcher line carries --------------------------------------------

    /// The PATH line was `export PATH="<folder>:$PATH"`: a `$(...)` in the folder's name ran when the shell started, and the folder was the
    /// FIRST in the PATH. The line is run by `sh` here, with a home folder of that name.
    #[cfg(unix)]
    #[test]
    fn y9_the_path_line_runs_nothing_from_the_folder_name_and_puts_it_last() {
        let dir = TempDir::new("installmgr-pathline");
        let marker = dir.path().join("ran");
        let mut p = places(dir.path(), Os::MacOs);
        p.home = dir.path().join(format!("a b\"c$(touch {})'d", marker.display()));
        p.azlin_dir = p.home.join(".azlin");
        let line_of = |p: &Places| {
            shortcuts(p, writer(), Path::new("/x/AzWriter")).into_iter().find_map(|s| match s {
                Shortcut::RcLine { line, .. } => Some(line),
                _ => None,
            })
        };
        let line = line_of(&p).expect("an rc line");
        assert_eq!(line, PATH_LINE);
        let out = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("PATH=/usr/bin:/bin; {line}; printf '%s' \"$PATH\""))
            .env("HOME", &p.home)
            .output()
            .expect("sh runs");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("/usr/bin:/bin:{}", p.bin_dir().display()),
            "the folder is one word, appended last"
        );
        assert!(!marker.exists(), "the command in the folder's name did not run");
        p.azlin_dir = dir.path().join("another");
        assert_eq!(line_of(&p), None, "a folder that a variable moved is in no line for the shell");
    }

    #[test]
    fn y9_a_name_with_a_new_line_gets_no_line_in_an_rc_file_and_no_desktop_file() {
        let dir = TempDir::new("installmgr-newline");
        let mut p = places(dir.path(), Os::MacOs);
        p.azlin_dir = dir.path().join("a\nb");
        let made = shortcuts(&p, writer(), Path::new("/x/AzWriter"));
        assert!(
            made.iter().all(|s| !matches!(s, Shortcut::RcLine { .. })),
            "{made:?}"
        );
        assert!(made.iter().any(|s| matches!(s, Shortcut::Link { .. })));
        let linux = places(dir.path(), Os::Linux);
        assert!(shortcuts(&linux, writer(), Path::new("/x/Az\nWriter")).is_empty());
    }

    /// The `Exec` value as the Desktop Entry Specification reads it back: the file's own string
    /// escapes first, then one double-quoted argument.
    fn exec_argument(file_text: &str) -> String {
        let mut unescaped = String::new();
        let mut chars = file_text.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                unescaped.push(c);
                continue;
            }
            match chars.next() {
                Some('\\') => unescaped.push('\\'),
                Some(other) => {
                    unescaped.push('\\');
                    unescaped.push(other);
                }
                None => unescaped.push('\\'),
            }
        }
        let inner = unescaped
            .strip_prefix('"')
            .and_then(|t| t.strip_suffix('"'))
            .expect("one double-quoted argument");
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => out.push(chars.next().expect("a character after the backslash")),
                '%' => {
                    assert_eq!(chars.next(), Some('%'), "a lone % is a field code");
                    out.push('%');
                }
                '"' | '`' | '$' => panic!("{c} unescaped inside the quotes"),
                c => out.push(c),
            }
        }
        out
    }

    #[test]
    fn y9_the_desktop_exec_reads_back_as_the_path() {
        for path in [
            "/home/ann/.azlin/apps/azwriter/current/AzWriter",
            "/home/a b/Az\"W$x`y\\z%f",
            "/tmp/$(rm -rf ~)/x",
            "/p/100%/q",
            "/p/\\\\/q",
            "/p/'single'/q",
        ] {
            assert_eq!(exec_argument(&desktop_exec_quote(path)), path, "{path}");
        }
        // The specification's own rule: a literal backslash takes four.
        assert_eq!(desktop_exec_quote("a\\b"), "\"a\\\\\\\\b\"");
        assert_eq!(desktop_exec_quote("a$b"), "\"a\\\\$b\"");
        let text = desktop_file(writer(), writer().identity().unwrap(), Path::new("/home/a b/AzWriter"));
        assert!(
            text.contains("\nExec=\"/home/a b/AzWriter\" %F\n"),
            "{text}"
        );
    }

    #[test]
    fn y9_powershell_quotes_double_every_quote_it_knows() {
        assert_eq!(ps_quote("C:\\a b\\x"), "C:\\a b\\x");
        assert_eq!(ps_quote("it's"), "it''s");
        assert_eq!(
            ps_quote("a\u{2018}b\u{2019}c\u{201A}d\u{201B}e"),
            "a\u{2018}\u{2018}b\u{2019}\u{2019}c\u{201A}\u{201A}d\u{201B}\u{201B}e"
        );
    }

    #[test]
    fn macos_links_the_program_into_the_azlin_bin_folder_on_the_path_once() {
        let dir = TempDir::new("installmgr-macos");
        let p = places(dir.path(), Os::MacOs);
        let program = Path::new("/x/AzWriter");
        let made = shortcuts(&p, writer(), program);
        assert_eq!(
            made[0],
            Shortcut::Link {
                link: p.azlin_dir.join("bin/azwriter"),
                target: program.to_path_buf()
            }
        );
        for s in &made {
            s.make().unwrap();
        }
        for s in &made {
            s.make().unwrap();
        }
        let rc = std::fs::read_to_string(dir.path().join(".zshrc")).unwrap();
        assert_eq!(rc.matches(RC_MARKER).count(), 1, "the PATH line is added once: {rc}");
        assert!(rc.contains(PATH_LINE));
        assert!(shortcuts(&p, &RUNTIME, program).is_empty());
        let windows = places(dir.path(), Os::Windows);
        assert!(matches!(
            &shortcuts(&windows, writer(), program)[0],
            Shortcut::StartMenu { path, .. } if path.ends_with("Azlin/AzWriter.lnk")
        ));
    }

    #[test]
    fn the_installed_apps_carry_their_owner_policy_and_previous_version() {
        let dir = TempDir::new("installmgr-installed");
        let f = fetching(dir.path());
        place(&f.places, writer(), &file_with(dir.path(), "a"), &release("1.0.0"), Channel::Stable, 1).unwrap();
        place(&f.places, writer(), &file_with(dir.path(), "b"), &release("1.1.0"), Channel::Stable, 2).unwrap();
        let mail = f.places.app("azmail");
        write_json(
            &mail.registration(),
            &Registration {
                name: "AzMail".into(),
                key: "azmail".into(),
                version: "3.0.0".into(),
                binary: "/usr/bin/AzMail".into(),
                ..Registration::default()
            },
        )
        .unwrap();
        let mut updates = f.updates.clone();
        updates.set_channel(Some("azmail"), Channel::Beta);
        let apps = installed(&FakeEngine::default(), &f.places, &updates);
        assert_eq!(apps.iter().map(|a| a.entry.key).collect::<Vec<_>>(), vec!["azwriter", "azmail"]);
        assert_eq!(apps[0].owner, Owner::Manager);
        assert_eq!(apps[0].previous.as_deref(), Some("1.0.0"));
        assert_eq!(apps[1].owner, Owner::System);
        assert_eq!(apps[1].channel, Channel::Beta);
        let round = round_for(&f, &apps[1]).unwrap();
        assert_eq!(round.audience, Audience::NotifyOnly, "a package manager's copy waits for the full rollout");
        assert!(!round.autoupdate, "the manager never stages for someone else's copy");
        let round = round_for(&f, &apps[0]).unwrap();
        assert_eq!((round.audience, round.cohort), (Audience::Gated, 50));
        assert_eq!(round.manifest_url, "http://example.org/azwriter/stable.json");
        assert_eq!(row_line(&apps[0]), "AZWORKSPACE_ROW azwriter 1.1.0 - unchecked");
    }

    #[test]
    fn the_apps_requests_are_found_by_key_and_a_finished_process_is_not_waited_for() {
        let dir = TempDir::new("installmgr-requests");
        let p = places(dir.path(), Os::Linux);
        azul_appkit::update::request_apply(
            &p.app("azwriter"),
            &ApplyRequest {
                version: "2.0.0".into(),
                pid: 0,
                relaunch: true,
                asked_unix: 1,
            },
        )
        .unwrap();
        std::fs::create_dir_all(p.azlin_dir.join("apps/not-an-app")).unwrap();
        std::fs::write(p.azlin_dir.join("apps/not-an-app/request.json"), "{}").unwrap();
        let pending = pending_requests(&p.azlin_dir);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].0, "azwriter");
        assert!(!process_alive(0));
        assert!(!process_alive(std::process::id()), "the manager never waits for itself");
    }

    /// AzKeys became AzPasswordManager: its former key, its registration folder and an "Update
    /// now" of the old program all find the app under its new name.
    #[test]
    fn an_app_installed_under_its_former_name_is_the_app_under_its_new_one() {
        assert_eq!(entry("azkeys").map(|e| e.key), Some("azpasswordmanager"));
        let (wish, _) = split_switches(["--apply", "azkeys"]).unwrap();
        assert_eq!(wish, Wish::Update("azpasswordmanager".to_string()));
        let dir = TempDir::new("installmgr-renamed");
        let f = fetching(dir.path());
        write_json(
            &f.places.app("azkeys").registration(),
            &Registration {
                name: "AzKeys".into(),
                key: "azkeys".into(),
                version: "1.0.0".into(),
                binary: "/opt/azlin/AzKeys".into(),
                ..Registration::default()
            },
        )
        .unwrap();
        let apps = installed(&FakeEngine::default(), &f.places, &f.updates);
        assert_eq!(apps.iter().map(|a| a.entry.key).collect::<Vec<_>>(), vec!["azpasswordmanager"]);
        assert_eq!(apps[0].registration.version, "1.0.0");
    }

    #[test]
    fn the_apply_switch_names_an_app_and_the_rest_is_the_kits() {
        let (wish, rest) = split_switches(["--apply", "azwriter", "--theme=flora"]).unwrap();
        assert_eq!(wish, Wish::Update("azwriter".to_string()));
        assert_eq!(rest, vec!["--theme=flora"]);
        let (wish, rest) = split_switches(["--apply=azmail"]).unwrap();
        assert_eq!((wish, rest.len()), (Wish::Update("azmail".to_string()), 0));
        assert!(split_switches(["--apply"]).is_err());
        assert!(split_switches(["--apply", "notepad"]).is_err());
        assert_eq!(split_switches(Vec::<String>::new()).unwrap(), (Wish::Window, Vec::new()));
    }

    #[test]
    fn the_deploy_switch_names_a_folder_that_is_there() {
        let dir = TempDir::new("installmgr-deploy-switch");
        let folder = dir.path().join("My = site");
        std::fs::create_dir_all(&folder).unwrap();
        let text = folder.to_str().unwrap().to_string();
        let (wish, rest) = split_switches(["--size", "800x600", "--deploy", &text]).unwrap();
        assert_eq!((wish, rest), (Wish::Deploy(text.clone()), vec!["--size".to_string(), "800x600".to_string()]));
        // an equals sign in the name stays
        assert_eq!(split_switches([format!("--deploy={text}")]).unwrap().0, Wish::Deploy(text.clone()));
        assert!(split_switches(["--deploy"]).is_err());
        assert!(split_switches(["--deploy", &format!("{text}-gone")]).is_err());
        assert!(split_switches(["--deploy", &text, "--apply", "azwriter"]).is_err());
        // a folder that is named from here is said from the top of the disk
        let (wish, _) = split_switches(["--deploy", "."]).unwrap();
        assert!(matches!(wish, Wish::Deploy(folder) if std::path::Path::new(&folder).is_absolute()));
        // what AzDrive offers beside it
        assert_eq!(split_switches(["--rollout", &text]).unwrap().0, Wish::RollOut(text.clone()));
        assert_eq!(split_switches([format!("--ci={text}")]).unwrap().0, Wish::Jobs(text.clone()));
        assert!(split_switches(["--ci", &text, "--rollout", &text]).is_err());
    }

    #[test]
    fn a_date_is_read_in_utc() {
        assert_eq!(civil_date(0), (1970, 1, 1, 3));
        // 2026-10-12T10:00:00Z, a Monday.
        assert_eq!(civil_date(1_791_799_200), (2026, 10, 12, 0));
        assert_eq!(civil_date(951_782_400), (2000, 2, 29, 1));
    }

    /// X-DELTA-AZDRIVE-KEYS-11: the marks stayed only for a CUSTOM install folder. In the default
    /// layout the install folder is the registry folder, `remove_dir_all(install)` took the marks
    /// with it and `registry.exists()` was false afterwards, so a reinstall began at generation 0
    /// and accepted a retired, unexpired signing key again. The marks are read before the first
    /// removal; the other layout keeps them too.
    #[test]
    fn x_delta_azdrive_keys_11_the_marks_survive_an_uninstall_in_the_default_layout_and_in_a_custom_one(
    ) {
        for custom in [false, true] {
            let dir = TempDir::new("installmgr-marks-layouts");
            let engine = FakeEngine {
                releases: vec![("azwriter", "2.0.0", false)],
                ..FakeEngine::default()
            };
            let mut f = fetching(dir.path());
            if custom {
                f.places.install_dir = dir.path().join("programs");
            }
            install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap();
            let paths = f.places.app("azwriter");
            assert_eq!(paths.install == paths.registry, !custom, "custom: {custom}");
            let marks = paths.state(Channel::Stable).join("update-state.json");
            std::fs::create_dir_all(marks.parent().unwrap()).unwrap();
            let text = r#"{"highest_seen":"2.0.0","key_generation":4}"#;
            std::fs::write(&marks, text).unwrap();

            uninstall(&f.places, writer()).unwrap();
            assert_eq!(
                std::fs::read_to_string(&marks).unwrap(),
                text,
                "custom: {custom}: the marks are what the engine wrote"
            );
            assert!(
                !paths.current().exists() && !paths.prev().exists(),
                "custom: {custom}"
            );
            assert!(!paths.registration().exists(), "custom: {custom}");
            if custom {
                assert!(
                    !paths.install.exists(),
                    "the custom install folder is removed"
                );
            }
            assert_eq!(
                files_under(&paths.registry),
                vec!["state/stable/update-state.json".to_string()],
                "custom: {custom}"
            );
        }
    }

    /// X-DELTA-AZDRIVE-KEYS-11 (the part the second review found open): the marks were put back only
    /// after EVERY removal succeeded. A `remove_dir_all` of the shared install and registry folder that
    /// fails half way - here its last step, the folder itself, in a parent that cannot be written - had
    /// taken the marks with it and returned before the put-back; a retry found no marks. They go back
    /// whether or not a removal failed, and the failure is still the answer.
    #[cfg(unix)]
    #[test]
    fn x_delta_azdrive_keys_11_the_marks_come_back_when_a_removal_fails_half_way() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("installmgr-marks-half-way");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap();
        let paths = f.places.app("azwriter");
        assert_eq!(
            paths.install, paths.registry,
            "the default layout: one folder"
        );
        let marks = paths.state(Channel::Stable).join("update-state.json");
        std::fs::create_dir_all(marks.parent().unwrap()).unwrap();
        let text = r#"{"highest_seen":"2.0.0","key_generation":4}"#;
        std::fs::write(&marks, text).unwrap();

        // The folder that holds the app's folder cannot be written: every file in the app's folder
        // can be removed, the app's folder itself cannot.
        let parent = paths.registry.parent().unwrap().to_path_buf();
        let open = std::fs::metadata(&parent).unwrap().permissions();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o555)).unwrap();
        let writable_anyway = std::fs::File::create(parent.join("probe")).is_ok();
        let result = if writable_anyway {
            None
        } else {
            Some(uninstall(&f.places, writer()))
        };
        std::fs::set_permissions(&parent, open).unwrap();
        let Some(result) = result else {
            drop(std::fs::remove_file(parent.join("probe")));
            return; // a user who ignores permissions (root): nothing to refuse with
        };

        assert!(
            result.is_err(),
            "the removal that failed is the answer: {result:?}"
        );
        assert_eq!(
            std::fs::read_to_string(&marks).unwrap(),
            text,
            "the marks are back for the retry: a reinstall must not begin at generation 0"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-35 (cebf4282d): "Update now" was spent before it was tried, and needed the
    /// network; the app had quit, and a try that failed left it closed with no request to try again.
    /// The request is spent AFTER the try, and the app that asked to start again starts again - as
    /// the new program when the update worked, as the installed one when it did not.
    #[test]
    fn x_delta_azdrive_keys_35_an_update_now_is_spent_after_the_try_and_the_app_comes_back_either_way(
    ) {
        let dir = TempDir::new("installmgr-update-now");
        let f = fetching(dir.path());
        let paths = f.places.app("azwriter");
        place(
            &f.places,
            writer(),
            &file_with(dir.path(), "v2"),
            &release("2.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();
        let asked = ApplyRequest {
            version: String::from("3.0.0"),
            pid: 0,
            relaunch: true,
            asked_unix: 5,
        };

        // Offline: the update source answers nothing. The try fails, the request is still there
        // while it runs and gone after it, and the installed program is started again.
        write_json(&paths.request(), &asked).unwrap();
        let offline = FakeEngine {
            watching: Some(paths.request()),
            ..FakeEngine::default()
        };
        let run = run_request(&offline, &f, writer(), &asked, 10);
        assert!(run.result.is_err(), "{:?}", run.result);
        assert_eq!(
            run.relaunch.as_deref(),
            Some(paths.current().join("AzWriter").as_path()),
            "the app that quit for the update comes back as it was installed"
        );
        assert!(!paths.request().exists(), "spent after the try");
        assert_eq!(
            *offline.seen.lock().unwrap(),
            vec![true],
            "and not before it"
        );

        // An app that did not ask to start again is not started.
        write_json(
            &paths.request(),
            &ApplyRequest {
                relaunch: false,
                ..asked.clone()
            },
        )
        .unwrap();
        let quiet = ApplyRequest {
            relaunch: false,
            ..asked.clone()
        };
        assert_eq!(
            run_request(&offline, &f, writer(), &quiet, 11).relaunch,
            None
        );
        assert!(!paths.request().exists());

        // The update works: the new program starts.
        write_json(&paths.request(), &asked).unwrap();
        let online = FakeEngine {
            releases: vec![("azwriter", "3.0.0", false)],
            ..FakeEngine::default()
        };
        let run = run_request(&online, &f, writer(), &asked, 12);
        let registration = run.result.expect("the update went through");
        assert_eq!(registration.version, "3.0.0");
        assert_eq!(
            run.relaunch.as_deref(),
            Some(Path::new(&registration.binary))
        );
        assert!(!paths.request().exists());
    }

    /// X-DELTA-AZDRIVE-KEYS-35 (uninstall): `<install_dir>/<key>` was removed whole, and the folder
    /// can be one the user had (the install folder chosen as `~/Documents`, with their `aznotes`
    /// in it). The manager removes the folders it made; its own folder goes when nothing else is
    /// in it.
    #[test]
    fn x_delta_azdrive_keys_35_an_uninstall_leaves_a_users_own_files_in_the_install_folder() {
        let dir = TempDir::new("installmgr-uninstall-own");
        let mut p = places(dir.path(), Os::Linux);
        p.install_dir = dir.path().join("Documents");
        let paths = p.app("azwriter");
        std::fs::create_dir_all(&paths.install).unwrap();
        std::fs::write(paths.install.join("my-notes.txt"), "mine").unwrap();
        place(
            &p,
            writer(),
            &file_with(dir.path(), "v1"),
            &release("1.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();
        place(
            &p,
            writer(),
            &file_with(dir.path(), "v2"),
            &release("2.0.0"),
            Channel::Stable,
            2,
        )
        .unwrap();
        assert!(paths.prev().exists());

        uninstall(&p, writer()).unwrap();
        assert!(
            !paths.current().exists() && !paths.prev().exists(),
            "what the manager made goes"
        );
        assert_eq!(
            std::fs::read_to_string(paths.install.join("my-notes.txt")).unwrap(),
            "mine",
            "the user's own file stays, and so does its folder"
        );

        // With nothing of the user's in it the folder goes too.
        let again = places(dir.path(), Os::Linux);
        let own = again.app("azclock");
        place(
            &again,
            entry("azclock").unwrap(),
            &file_with(dir.path(), "c1"),
            &release("1.0.0"),
            Channel::Stable,
            1,
        )
        .unwrap();
        uninstall(&again, entry("azclock").unwrap()).unwrap();
        assert!(!own.install.join("current").exists());
    }

    /// X-DELTA-AZDRIVE-KEYS-11: marks that cannot be read are not "no marks": the uninstall stops
    /// before it removes a file (the old code skipped what it could not read and removed the
    /// registry).
    #[cfg(unix)]
    #[test]
    fn x_delta_azdrive_keys_11_marks_that_cannot_be_read_stop_the_uninstall_before_it_removes_anything(
    ) {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("installmgr-marks-unreadable");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap();
        let paths = f.places.app("azwriter");
        let marks = paths.state(Channel::Stable).join("update-state.json");
        std::fs::create_dir_all(marks.parent().unwrap()).unwrap();
        std::fs::write(&marks, r#"{"key_generation":4}"#).unwrap();
        std::fs::set_permissions(&marks, std::fs::Permissions::from_mode(0o000)).unwrap();
        let readable = std::fs::read(&marks).is_ok();
        let outcome = uninstall(&f.places, writer());
        std::fs::set_permissions(&marks, std::fs::Permissions::from_mode(0o600)).unwrap();
        if readable {
            return; // a user the permission bits do not bind (root): nothing to show
        }
        assert!(outcome.is_err(), "{outcome:?}");
        assert!(paths.current().exists(), "nothing was removed");
        assert!(paths.registration().exists());
    }

    /// X-DELTA-AZDRIVE-KEYS-35: the marks were read whole into memory; a sparse file of any size in
    /// their place ran the uninstall out of it. Marks bigger than a state file may be are an error
    /// that stops the uninstall before it removes anything - they are not dropped.
    #[test]
    fn x_delta_azdrive_keys_35_marks_over_the_limit_stop_the_uninstall_before_it_removes_anything()
    {
        let dir = TempDir::new("installmgr-marks-huge");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        install_new(&engine, &f, writer(), Channel::Stable, 1).unwrap();
        let paths = f.places.app("azwriter");
        let marks = paths.state(Channel::Stable).join("update-state.json");
        std::fs::create_dir_all(marks.parent().unwrap()).unwrap();
        std::fs::File::create(&marks)
            .unwrap()
            .set_len(STATE_FILE_MAX + 1)
            .unwrap();
        let outcome = uninstall(&f.places, writer());
        let why = outcome.expect_err("marks that big are not read");
        assert!(why.contains("bigger than"), "{why}");
        assert!(
            paths.current().exists() && paths.registration().exists(),
            "nothing was removed"
        );
        // marks of the limit's size read as they are
        std::fs::write(&marks, vec![b' '; 64]).unwrap();
        assert_eq!(read_bounded(&marks, 64).unwrap().len(), 64);
        assert!(read_bounded(&marks, 63).is_err());
    }

    /// X-DELTA-AZDRIVE-KEYS-12: a shell rc file with one byte that is not UTF-8 (a Latin-1
    /// comment, a pasted escape) was read as EMPTY and written back as the marker and the PATH
    /// line: the user's `.zshrc` replaced by two lines. The bytes stay as they were and the two
    /// lines are appended, once.
    #[test]
    fn x_delta_azdrive_keys_12_an_rc_file_that_is_not_utf8_keeps_every_byte_and_gets_the_line_once()
    {
        let dir = TempDir::new("installmgr-rc-latin1");
        let rc = dir.path().join(".zshrc");
        let original: &[u8] = b"# caf\xe9 au lait\nexport EDITOR=vim\nalias ll='ls -l'";
        std::fs::write(&rc, original).unwrap();
        let line = Shortcut::RcLine {
            path: rc.clone(),
            line: PATH_LINE,
        };
        line.make().unwrap();
        let after = std::fs::read(&rc).unwrap();
        assert!(
            after.starts_with(original),
            "every byte of the user's file stays: {after:?}"
        );
        let added = &after[original.len()..];
        let added = std::str::from_utf8(added).unwrap();
        assert!(
            added.starts_with('\n'),
            "the last line had no end: {added:?}"
        );
        assert_eq!(added.matches(RC_MARKER).count(), 1);
        assert!(added.contains("export PATH="));
        // Again: nothing more.
        line.make().unwrap();
        assert_eq!(std::fs::read(&rc).unwrap(), after);
        // A file that is not there is made.
        let fresh = dir.path().join(".bash_profile");
        Shortcut::RcLine {
            path: fresh.clone(),
            line: "export A=1",
        }
        .make()
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(&fresh).unwrap(),
            format!("{RC_MARKER}\nexport A=1\n")
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-12: a file that is there and cannot be read is not an empty one: the
    /// shortcut fails and the file is as it was (write-only, the old code wrote over it).
    #[cfg(unix)]
    #[test]
    fn x_delta_azdrive_keys_12_an_rc_file_that_cannot_be_read_is_left_alone() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("installmgr-rc-unreadable");
        let rc = dir.path().join(".zshrc");
        std::fs::write(&rc, "export KEEP=1\n").unwrap();
        std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o200)).unwrap();
        let readable = std::fs::read(&rc).is_ok();
        let outcome = Shortcut::RcLine {
            path: rc.clone(),
            line: "export A=1",
        }
        .make();
        std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o600)).unwrap();
        if readable {
            return; // root
        }
        assert!(outcome.is_err(), "{outcome:?}");
        assert_eq!(std::fs::read_to_string(&rc).unwrap(), "export KEEP=1\n");
    }

    /// X-DELTA-AZDRIVE-KEYS-37: a manager with the owner's root key compiled in hands the engine the
    /// SIGNED chain to prove an update with, and one built for a test that spells `allow_unsigned`
    /// hands it the digest pin; a manager with no key proves nothing. The keys are the manager's
    /// own: these tests held only while `UPDATE_ROOT_KEYS` was empty - the day the owner fills it
    /// four of them went red and nothing tested the armed manager.
    #[test]
    fn x_delta_azdrive_keys_37_an_armed_manager_hands_the_engine_the_signed_chain() {
        let dir = TempDir::new("installmgr-armed");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let armed = fetching_with_a_key(dir.path());
        assert!(armed.policy().expect("a key is compiled in").is_signed());
        install_new(&engine, &armed, writer(), Channel::Stable, 1).unwrap();
        assert_eq!(*engine.proofs.lock().unwrap(), [true], "the signed chain");

        let dir = TempDir::new("installmgr-digest");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let pinned = fetching(dir.path());
        install_new(&engine, &pinned, writer(), Channel::Stable, 1).unwrap();
        assert_eq!(
            *engine.proofs.lock().unwrap(),
            [false],
            "a test build that says it wants no signature: the digest pin"
        );

        let dir = TempDir::new("installmgr-unarmed");
        let engine = FakeEngine {
            releases: vec![("azwriter", "2.0.0", false)],
            ..FakeEngine::default()
        };
        let unarmed = fetching_without_a_key(dir.path());
        assert!(install_new(&engine, &unarmed, writer(), Channel::Stable, 1).is_err());
        assert!(
            engine.proofs.lock().unwrap().is_empty(),
            "nothing was proven or staged"
        );
    }

    /// X-DELTA-AZDRIVE-KEYS-37: a source that holds a release OLDER than the installed one (a
    /// genuine, signed, old build) leaves the app up to date: the engine offers newer releases
    /// only, and the fake of this module now does as the real one does (it offered any version
    /// that was not the installed one, so no test could see an old release offered).
    #[test]
    fn x_delta_azdrive_keys_37_a_release_older_than_the_installed_one_is_not_an_update() {
        let dir = TempDir::new("installmgr-older");
        let engine = FakeEngine {
            releases: vec![("azwriter", "1.0.0", false)],
            ..FakeEngine::default()
        };
        let f = fetching(dir.path());
        place(
            &f.places,
            writer(),
            &file_with(dir.path(), "v2"),
            &release("2.0.0"),
            Channel::Stable,
            3,
        )
        .unwrap();
        let apps = installed(&engine, &f.places, &f.updates);
        assert_eq!(check_installed(&engine, &f, &apps[0], 4), Status::UpToDate);
        assert_eq!(
            engine.asked.lock().unwrap().len(),
            1,
            "the source was asked"
        );
        assert!(
            newer_than("2.0.1", "2.0.0") && newer_than("2.1", "2.0.9") && newer_than("10.0", "9.9")
        );
        assert!(!newer_than("2.0", "2.0.0") && !newer_than("1.9.9", "2.0.0"));
    }
}

#[cfg(all(test, unix))]
#[path = "model_test.rs"]
mod model_test;
