//! The UI the Azlin apps share (feature `azul`): one [`Kit`] per app.
//!
//! The app keeps the kit's `RefAny` in its own state and asks it for:
//! - the window ([`window_options`]: `NoTitle`, a compact minimum size,
//!   in the middle of the screen on the first start and then where and as big as
//!   the user left it - [`crate::window_place`] - or `--size`) and the app config ([`app_config`]: the app theme and mode the
//!   user chose in any Azlin app - `~/.azlin/config.json`, over the app's
//!   `settings.json` - unless the app pins its theme ([`pin_theme`]), a
//!   `--theme` / `--mode` switch winning for one run);
//! - the title row ([`title_row`]: azul's `Titlebar`, drawn by the app as
//!   every azul app does) - or, while a ribbon app shows its ribbon, none: the
//!   ribbon's tabs ARE the title bar ([`tabs_in_titlebar`]);
//! - the settings page ([`settings_page`]) in the shape of Outlook 2010's
//!   Options dialog ([`crate::options`]): the categories on the left - the
//!   app's own first, then General (theme and mode, saved to `settings.json`
//!   and applied at once), Data (the data folder), Shortcuts (the app's
//!   table) and About - and on the right the chosen category's header line
//!   over its sections, each a band with its rows; OK keeps the changes,
//!   Cancel puts back the settings the page found. Mod+, opens it, F1 opens
//!   it at the shortcuts, Escape is Cancel ([`handle_key`]). The page shows
//!   in the app's window, or - as Outlook 2010 opens its Options dialog - in
//!   a window of its own ([`open_settings_window`]), which OK, Cancel and
//!   Escape close;
//! - file jobs on an azul `Thread` ([`spawn_file_jobs`]), so no callback ever
//!   waits on the disk (or, later, the network);
//! - the `--shot` screenshot ([`on_window_created`]).
//!
//! - the About box: azul's standard `AboutDialog` in a `Modal`, opened from
//!   the settings page's About section (its rows are
//!   [`crate::about::about_rows`]); Escape closes it first.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType, CallbackType, LayoutCallbackType, SegmentedOnChangeCallbackType,
        TimerCallbackInfo, TimerCallbackReturn, WriteBackCallbackType,
    },
    css::{PhysicalPositionI32, SystemStyle, SystemStyleDependency, WindowPosition},
    dom::{DomId, DomNodeId, NodeId, VirtualKeyCode},
    file::FilePath,
    http::TrustRoots,
    option::OptionLogicalSize,
    prelude::*,
    str::String as AzString,
    task::{
        Thread, ThreadId, ThreadReceiveMsg, ThreadReceiver, ThreadSender, ThreadWriteBackMsg,
        Timer, TimerId,
    },
    time::{Duration, SystemTimeDiff},
    widgets::{
        AboutDialog, Button, CloseGuard, Modal, ModalState, Segmented, SegmentedState,
        StandardDialogEvent, TabsInTitlebar, Titlebar,
    },
    window::{WindowCreateOptions, WindowDecorations, WindowFrame},
};
use azul_storage::LocalDrive;

use crate::{
    about::{about_rows_with_fonts, look_changed_by, AboutInfo},
    at_login::{self, AtLogin, Starts, Wanted},
    args::{AppArgs, AppSpec, Choice, LanguagePref, LookChange, ModePref, TextSize, Theme},
    azlin_config::{self, AzlinConfig, ConfigState},
    data::{self, app_key},
    files::{run_jobs, FileJob, FileOutcome},
    l10n::{self, label, phrase_dom, t_args, t_label, text_dom, Phrase, Text},
    look::{self, CategoryItem},
    migrate,
    options::{categories, category_id, category_index, notice_after_save, Category, Notices, Snapshot},
    qr::QrCode,
    settings::{self, AppSettings, Found, Gate, Outbox, SETTINGS_FILE},
    shared_look::{self, mode_option, Look, SharedLook, Tries},
    shortcuts::{display_keys_with, groups, spoken_keys_with, Shortcut, KIT_SHORTCUTS},
    window_place::{self, Seen, WindowPlace},
};

/// The kit's categories, after the app's own ([`crate::options::KIT_CATEGORIES`]).
pub use crate::options::KIT_CATEGORIES;

/// The write-back tag of a settings save (the kit's own jobs).
const SETTINGS_TAG: u64 = u64::MAX;

/// One app's kit: its settings, its data root and the settings page's state.
pub struct Kit {
    pub spec: AppSpec,
    pub about: AboutInfo,
    /// The app's shortcuts, then the kit's.
    pub shortcuts: Vec<Shortcut>,
    pub args: AppArgs,
    pub settings: AppSettings,
    /// The data root (the bucket's root, later).
    pub data_root: PathBuf,
    /// The settings page is showing.
    pub settings_open: bool,
    /// The id of the window the settings page has to itself, from [`open_settings_window`]
    /// until that window closes ([`settings_window_closed`]); `None`: the page shows in the
    /// app's window.
    settings_window: Option<String>,
    /// The settings page's category (an index into [`Kit::categories`]).
    pub category: usize,
    /// The app's own settings categories (first on the page).
    pub app_categories: Vec<String>,
    /// The problems of saving or reading the settings.
    pub(crate) notices: Notices,
    /// Cmd (macOS) or Ctrl.
    pub mac: bool,
    /// The About box (azul's standard `AboutDialog`) is open.
    pub about_open: bool,
    /// The settings as the page found them when it opened: what Cancel puts back.
    pub(crate) snapshot: Option<Snapshot>,
    /// What was chosen of the look since then: what Cancel takes back in the shared config.
    pub(crate) tries: Option<Tries>,
    /// The mode the app shows while nobody has chosen one ([`mode_until_chosen`]).
    pub(crate) mode_by_itself: ModePref,
    /// While the page shows: how the app re-reads its own copies of its values after Cancel
    /// ([`settings_page_with_reload`]); dropped when the page closes.
    reload: Option<Reload>,
    /// The app's key handler calls [`handle_key`]: Escape is handled there, so the page's own
    /// key handler (for the apps that do not route their keys through the kit) stays out.
    keys_routed: bool,
    /// The prefixes of the values Cancel leaves as they are ([`keep_on_cancel`]).
    kept_on_cancel: Vec<String>,
    /// The theme this app always shows ([`pin_theme`]: AzWriter's flora,
    /// AzSheets' flora:green, AzShow's flora:red), whatever the user chose
    /// for the others; `None` = the shared choice.
    pub pinned_theme: Option<Theme>,
    /// The shared config every Azlin app reads at its start and writes when
    /// the look changes ([`crate::azlin_config`]); `None` = none
    /// (`AZLIN_CONFIG=off`, no home directory).
    pub config_path: Option<PathBuf>,
    /// The look in that file: what is chosen here goes there, and what another app chose comes from there ([`crate::shared_look`]).
    pub(crate) shared: Option<Arc<SharedLook>>,
    /// The settings file on its way to the disk ([`save_settings`]).
    outbox: Arc<Outbox>,
    /// "Start with the computer", when the app offers it ([`crate::at_login::offer`]).
    pub(crate) at_login: Option<AtLogin>,
    /// What that switch was when the settings page opened: what Cancel puts back.
    at_login_found: Option<Starts>,
    /// The update kit, from `update::app::start` on (`None`: the app has none): the periodic
    /// check [`on_window_created`] arms and the banner's offer.
    pub updates: Option<crate::update::app::AppUpdates>,
    /// The typefaces the app ships, each as (what, its license): the About's Fonts row
    /// ([`add_font_credit`]); none, no row.
    pub font_credits: Vec<(String, String)>,
    /// The lists of others the app brings, each as (what, its license): the About's Data row ([`add_data_credit`]); none, no row.
    pub data_credits: Vec<(String, String)>,
    /// Whose style files change how the app looks ([`look_changed_by`]); empty: nobody's.
    pub look: String,
    /// The spelling of the app ([`crate::spelling::create`] puts it here): the About names the licences of the installed dictionaries.
    pub spelling: Option<RefAny>,
    /// What the system can do for the app while it is not on the screen, once the app has offered to look for news then
    /// ([`crate::background::offer`]).
    pub(crate) background: azul::app::ServiceSupport,
    /// The size the main window opened at (a maximized one's restored size), from
    /// [`window_options`]: what the kept place falls back to while no normal size was seen.
    window_size: (f32, f32),
    /// The roots every TLS connection of the app trusts, from the shared config's `trust`
    /// section ([`crate::azlin_config::TrustSection`]); the error when a root it names could
    /// not be read. [`app_config`] makes it the app's `trust_roots`.
    trust: Result<azlin_config::TrustPems, String>,
}

/// What an app does after Cancel put its settings back: re-read its own copies of its values
/// from `settings` (the restored ones). `app` is the data the app handed to
/// [`settings_page_with_reload`]; the kit is not borrowed while this runs.
pub type ReloadSettings = fn(app: &mut RefAny, info: &mut CallbackInfo, settings: &AppSettings);

/// An app's [`ReloadSettings`] with its data.
#[derive(Clone)]
struct Reload {
    app: RefAny,
    reload: ReloadSettings,
}

impl Kit {
    /// Every category of the settings page: the app's, then the kit's.
    #[must_use]
    pub fn categories(&self) -> Vec<String> {
        categories(&self.app_categories)
    }

    /// The file of the main window's place on this computer ([`window_place`]).
    #[must_use]
    pub fn window_place_path(&self) -> PathBuf {
        window_place::place_path(&self.data_root, self.about.app_folder)
    }

    /// The key of the settings file.
    #[must_use]
    pub fn settings_key(&self) -> String {
        app_key(self.about.app_folder, SETTINGS_FILE)
    }

    /// An app key in this app's folder.
    #[must_use]
    pub fn key(&self, name: &str) -> String {
        app_key(self.about.app_folder, name)
    }

    /// The language of the app's words this run: a `--language` switch, else the settings'.
    #[must_use]
    pub fn language(&self) -> LanguagePref {
        self.args
            .language
            .unwrap_or_else(|| self.settings.language())
    }

    /// The theme and mode this run shows: a `--theme` / `--mode` switch,
    /// else the app's pinned theme, else the user's choice.
    #[must_use]
    pub fn effective(&self) -> (Theme, ModePref) {
        let (theme, mode) = self.settings.effective(&self.args);
        let theme = match (self.args.theme, self.pinned_theme) {
            (None, Some(pinned)) => pinned,
            _ => theme,
        };
        (theme, mode)
    }
}

/// Makes the data root of every Azlin app when it is missing, for this user alone: `rwx------`
/// whatever the umask is, with the folders above it that are missing. A root that is there is
/// left as it is.
///
/// # Errors
///
/// The I/O error that stopped it.
pub(crate) fn make_data_root(root: &Path) -> std::io::Result<()> {
    azul_storage::durable::create_private_dirs(root)
}

/// The folders of the Azlin apps that an earlier version made with the default mode, so that other users of the
/// computer could read them: the default data root and `~/.azlin`. A root that the user named may be shared on
/// purpose and is left as it is.
pub(crate) fn own_folders(root: &Path, world: &KitWorld) -> Vec<PathBuf> {
    let default_root = world.os_data_dir.as_deref().is_some_and(|os| root == os.join(data::ROOT_DIR));
    let config = world.home.as_deref().map(|home| home.join(azlin_config::CONFIG_DIR));
    default_root.then(|| root.to_path_buf()).into_iter().chain(config).collect()
}

/// The user's data folder from the OS.
fn os_data_dir() -> Option<PathBuf> {
    FilePath::get_data_dir()
        .into_option()
        .map(|dir| PathBuf::from(dir.inner.as_str()))
        .filter(|p| !p.as_os_str().is_empty())
}

/// Makes the kit of an app: resolves the data root and reads the settings
/// file. Called from `start()` before the window exists (not from a
/// callback): the theme has to be known before the first frame.
#[must_use]
pub fn create_kit(
    spec: AppSpec,
    about: AboutInfo,
    app_shortcuts: &[Shortcut],
    app_categories: &[&str],
    args: AppArgs,
) -> RefAny {
    create_kit_in(
        spec,
        about,
        app_shortcuts,
        app_categories,
        args,
        &KitWorld::this_computer(),
    )
}

/// What [`create_kit`] reads of the computer around it: the OS's data folder (where an older build kept its
/// data), the data root's variable, the user's home folder and the shared config's variable. The start reads them
/// once ([`KitWorld::this_computer`]) and hands them in; a state made for a test or a picture hands in
/// [`KitWorld::sandbox`], and the kit reads nothing of the user's computer.
#[derive(Clone, Debug, Default)]
pub struct KitWorld {
    /// The OS's data folder; `None`: no data of an older build is moved in.
    pub os_data_dir: Option<PathBuf>,
    /// The value of the data root's variable ([`data::DATA_VAR`]).
    pub data_var: Option<String>,
    /// The user's home folder, where the shared config is looked for; `None`: no shared config.
    pub home: Option<PathBuf>,
    /// The value of the shared config's variable ([`azlin_config::CONFIG_VAR`]).
    pub config_var: Option<String>,
}

impl KitWorld {
    /// This computer: the OS's data folder, the home folder and the two variables.
    #[must_use]
    pub fn this_computer() -> Self {
        Self {
            os_data_dir: os_data_dir(),
            data_var: std::env::var(data::DATA_VAR).ok(),
            home: FilePath::get_home_dir()
                .into_option()
                .map(|dir| PathBuf::from(dir.inner.as_str())),
            config_var: std::env::var(azlin_config::CONFIG_VAR).ok(),
        }
    }

    /// No computer: the kit has the data root it is given (`AppArgs::data_dir`), no data of an older build and no shared
    /// config.
    #[must_use]
    pub fn sandbox() -> Self {
        Self::default()
    }
}

/// [`create_kit`] over `world` instead of this computer.
#[must_use]
pub fn create_kit_in(
    spec: AppSpec,
    about: AboutInfo,
    app_shortcuts: &[Shortcut],
    app_categories: &[&str],
    args: AppArgs,
    world: &KitWorld,
) -> RefAny {
    let os_dir = world.os_data_dir.clone();
    let data_root = data::data_root(
        args.data_dir.as_deref(),
        world.data_var.as_deref(),
        os_dir.clone(),
    );
    // The root is made before anything moves into it: it is for this user alone.
    if let Err(e) = make_data_root(&data_root) {
        eprintln!("[{}] {}: {e}", spec.binary, data_root.display());
    }
    for folder in own_folders(&data_root, world) {
        if let Err(e) = azul_storage::durable::close_own_dir(&folder) {
            eprintln!("[{}] {}: {e}", spec.binary, folder.display());
        }
    }
    // One data root for every app: this app's folder from the data folder an
    // older build used (`azul/`, `Azul/`, `AzNotes/`) moves in, once.
    if let Some(os_dir) = os_dir.as_deref() {
        let migration = migrate::migrate_app_data(os_dir, &data_root, about.app_folder);
        if !migration.moved.is_empty() || !migration.failed.is_empty() {
            eprintln!("[{}] {}", spec.binary, migration.summary(&data_root));
        }
    }
    let drive = LocalDrive::new(&data_root);
    let key = app_key(about.app_folder, SETTINGS_FILE);
    let mut notices = Notices::default();
    let (settings, found) = settings::load(&drive, &key);
    match &found {
        Found::New | Found::Whole => {}
        Found::Partly { problem } => {
            notices.settings = Phrase::new("kit-settings-read-partly").arg("problem", problem.as_str()).into();
            eprintln!("[{}] {key}: {problem}", spec.binary);
        }
        Found::KeptBeside { problem, name } => {
            notices.settings = Phrase::new("kit-settings-kept-beside").arg("name", name.as_str()).into();
            eprintln!("[{}] {key}: {problem}; it is {name} now", spec.binary);
        }
        Found::NotRead { why } => {
            notices.settings = Phrase::new("kit-settings-unreadable").arg("detail", why.as_str()).into();
            eprintln!("[{}] {key}: {why}; it is not written over", spec.binary);
        }
    }
    // The shared config: the look the user chose in any Azlin app is this
    // one's too, over the app's own file (`crate::azlin_config`).
    let home = world.home.clone();
    // A `--shot` run is a regression fixture: it renders the app's own
    // defaults, never the look this user chose for their apps.
    let config_path = if args.shot.is_some() {
        None
    } else {
        azlin_config::config_path(world.config_var.as_deref(), home.as_deref())
    };
    let mut settings = settings;
    let mut look = Look::default();
    let mut trust = Ok(azlin_config::TrustPems::default());
    if let Some(path) = config_path.as_deref() {
        let state = AzlinConfig::read(path);
        // A file that is no config says so on the settings page: its trust policy is unknown, so
        // every connection is refused until it is fixed (AZ-CN1).
        if let ConfigState::Broken { why } = &state {
            notices.shared = Phrase::new("kit-config-broken")
                .arg("problem", why.as_str())
                .into();
        }
        let (shared, problem) = state.into_loaded();
        if let Some(problem) = problem {
            eprintln!("[{}] {}: {problem}", spec.binary, path.display());
        }
        trust = shared.trust.pems(path.parent(), home.as_deref());
        if let Err(why) = &trust {
            eprintln!("[{}] {why}: every TLS connection is refused", spec.binary);
        }
        look = Look::of(&shared);
        for choice in look.choices() {
            settings.choose(choice);
        }
    }
    let mut shortcuts = app_shortcuts.to_vec();
    shortcuts.extend(KIT_SHORTCUTS);
    RefAny::new(Kit {
        spec,
        about,
        shortcuts,
        args,
        settings,
        data_root,
        settings_open: false,
        settings_window: None,
        category: 0,
        app_categories: app_categories.iter().map(|c| (*c).to_string()).collect(),
        notices,
        mac: cfg!(target_os = "macos"),
        about_open: false,
        snapshot: None,
        tries: None,
        mode_by_itself: ModePref::System,
        reload: None,
        keys_routed: false,
        kept_on_cancel: Vec::new(),
        pinned_theme: None,
        shared: config_path.clone().map(|path| Arc::new(SharedLook::new(path, look))),
        config_path,
        outbox: Arc::new(Outbox::to(&found)),
        at_login: None,
        at_login_found: None,
        updates: None,
        font_credits: Vec::new(),
        data_credits: Vec::new(),
        look: String::new(),
        spelling: None,
        background: azul::app::ServiceSupport::NotNeeded,
        window_size: (0.0, 0.0),
        trust,
    })
}

/// Credits a typeface the app ships (`what`, its `license`): the About says it in a Fonts row,
/// after the icons. An app that registers a face of its own (`AppConfig::add_font`) calls it for
/// that face and for the faces it draws with, whose licenses ask for a credit. Call it after
/// [`create_kit`].
pub fn add_font_credit(kit_ref: &RefAny, what: &str, license: &str) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.font_credits.push((what.to_string(), license.to_string()));
    };
}

/// Credits a list the app brings and did not make (`what`, its `license`): the About says it in a Data row. Call it after [`create_kit`].
pub fn add_data_credit(kit_ref: &RefAny, what: &str, license: &str) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.data_credits.push((what.to_string(), license.to_string()));
    };
}

/// The rows of the About: [`about_rows_with_fonts`], and the lists of others in the app.
fn rows_of_about(k: &Kit) -> Vec<(String, String)> {
    let mut rows = about_rows_with_fonts(&k.about, &k.data_root, &k.font_credits, &k.look);
    if !k.data_credits.is_empty() {
        let lists: Vec<String> = k.data_credits.iter().map(|(what, license)| format!("{what}, {license}")).collect();
        rows.push((String::from("kit-about-data"), lists.join("; ")));
    }
    rows
}

/// Pins the app's theme: the app always shows `theme` (AzWriter flora,
/// AzSheets flora:green, AzShow flora:red), the user's shared choice is
/// neither read nor written by it, and the settings page says so instead of
/// offering a picker. The mode stays shared. Call it after [`create_kit`],
/// before [`app_config`]; a `--theme` switch still wins for one run.
pub fn pin_theme(kit_ref: &RefAny, theme: Theme) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.pinned_theme = Some(theme);
    };
}

/// The mode the app shows until a person chose one, in any Azlin app or on this app's own page (AzMusic is dark, like Spotify). Call it
/// after [`create_kit`], before [`app_config`]; a `--mode` switch still wins.
pub fn mode_until_chosen(kit_ref: &RefAny, mode: ModePref) {
    let mut kit = kit_ref.clone();
    let Some(mut k) = kit.downcast_mut::<Kit>() else {
        return;
    };
    k.mode_by_itself = mode;
    let chosen_for_all = k.shared.as_ref().is_some_and(|shared| shared.said().mode.is_some());
    if k.args.mode.is_none() && !chosen_for_all && !names_a_mode(&data::local_path(&k.data_root, &k.settings_key())) {
        k.settings.mode = mode;
    }
}

/// Whether the settings file at `path` names a mode (no file, a file that is not JSON or an empty `mode`: no).
fn names_a_mode(path: &Path) -> bool {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|file| file.get("mode").and_then(|mode| mode.as_str()).map(|mode| !mode.trim().is_empty()))
        .unwrap_or(false)
}

/// The app config: the app theme and the mode this run uses, the kit's
/// icons ([`add_kit_icons`]) and the app's typeface, Calmet UI ([`crate::typeface::use_calmet`]).
#[must_use]
pub fn app_config(kit: &RefAny) -> AppConfig {
    let mut kit = kit.clone();
    let (theme, mode) = match kit.downcast_ref::<Kit>() {
        Some(k) => k.effective(),
        None => (Theme::default(), ModePref::default()),
    };
    let trust = match kit.downcast_ref::<Kit>() {
        Some(k) => k.trust.clone(),
        None => Ok(azlin_config::TrustPems::default()),
    };
    let mut config = AppConfig::create()
        .with_theme(theme.name())
        .with_mode(mode_option(mode))
        .with_trust_roots(azlin_app_identity::trust_roots(trust));
    // `create_app` says it for every app; a program without an `app.toml` (AzCtl) is made without it.
    config = azlin_app_identity::with_a_frame(config);
    add_kit_icons(&mut config);
    // Calmet UI is the app's typeface; the framework keeps its own default.
    crate::typeface::use_calmet(&mut config);
    // appkit's own words (the settings page); an app adds its own with `l10n::register`.
    l10n::set_resources(&mut config, &[]);
    config
}

/// The roots the app's own TLS clients trust (AzMail's IMAP and SMTP, AzMaps' downloads), PEM,
/// one certificate each: the app's set (`AppConfig::trust_roots`, [`app_config`]), exactly what
/// azul's own connections trust. A set that does not load is empty: the app's own connections
/// then trust nothing rather than fall back to the public roots.
///
/// To be asked while the app runs: `App::create` makes the config's set the app's, and before it this answers the
/// public roots. A client that is made earlier takes [`roots_of_config`].
#[must_use]
pub fn trusted_roots_pem() -> Vec<String> {
    pems_of(&TrustRoots::app_default())
}

/// The roots `config` ([`app_config`]) will make the app trust, as [`trusted_roots_pem`] says them: for a client that is
/// made before the app is.
#[must_use]
pub fn roots_of_config(config: &AppConfig) -> Vec<String> {
    pems_of(&config.trust_roots)
}

fn pems_of(roots: &TrustRoots) -> Vec<String> {
    match roots.get_certificates_pem() {
        azul::error::ResultStringVecString::Ok(pems) => {
            pems.as_ref().iter().map(|pem| pem.as_str().to_string()).collect()
        }
        azul::error::ResultStringVecString::Err(why) => {
            eprintln!("[azul-appkit] the trusted roots: {}: every connection is refused", why.as_str());
            Vec::new()
        }
    }
}

/// Adds the kit's icons to azul's Material ones. These are its own vector icons for names the
/// Material font lacks ([`crate::icons::KIT_SVG_ICONS`], `function` for fx), drawn under every
/// theme in the ink of their node. With the `haiku-icons` feature Haiku's icons
/// (`azul_icons_haiku`) come before the Material ones while the app theme is flora. A theme
/// switch in the settings page changes them at once. Under flat they are not used.
/// [`app_config`] calls this. An app that builds its own `AppConfig` calls it too.
pub fn add_kit_icons(config: &mut AppConfig) {
    use azul::{vec::U8VecRef, window::IconMeta};

    for (name, svg) in crate::icons::KIT_SVG_ICONS {
        let svg = svg.as_bytes();
        if !config.icon_provider.register_svg_icon(
            crate::icons::KIT_PACK,
            *name,
            U8VecRef::from(svg),
            IconMeta::create_for_svg(U8VecRef::from(svg)),
        ) {
            eprintln!("[azul-appkit] the icon `{name}` did not register");
        }
    }
    #[cfg(feature = "haiku-icons")]
    azul_icons_haiku::register(&mut config.icon_provider);
}

/// Takes Haiku's icons out of `config` again: for an app whose design draws azul's monochrome
/// Material icons under flora too. Without the `haiku-icons` feature there is nothing to take
/// out. The kit's own vector icons stay: no Material icon takes their place.
pub fn remove_kit_icons(config: &mut AppConfig) {
    #[cfg(feature = "haiku-icons")]
    config.icon_provider.unregister_pack(azul_icons_haiku::PACK);
    #[cfg(not(feature = "haiku-icons"))]
    let _ = config;
}

/// The main window: the app's title, `NoTitle` (the app draws the title row), a minimum size,
/// the create callback, and where it opens ([`window_place`]): at the default size in the middle of
/// the screen on the first start, then where and as big as the user left it; a `--size` or `--shot`
/// run at its size. The engine makes no window larger than the usable part of its screen.
#[must_use]
pub fn window_options(
    kit: &RefAny,
    layout: LayoutCallbackType,
    default_size: (f32, f32),
    min_size: (f32, f32),
    on_create: CallbackType,
) -> WindowCreateOptions {
    let mut kit = kit.clone();
    let (name, startup) = match kit.downcast_mut::<Kit>() {
        Some(mut k) => {
            let scripted = k.args.size.is_some() || k.args.shot.is_some();
            let saved = if scripted {
                None
            } else {
                window_place::load(&k.window_place_path())
            };
            let startup =
                window_place::startup(saved, scripted, k.args.size.unwrap_or(default_size));
            k.window_size = startup.size;
            (k.spec.name.to_string(), startup)
        }
        None => (String::new(), window_place::startup(None, true, default_size)),
    };
    let size = startup.size;
    let mut window = WindowCreateOptions::create(layout);
    window.window_state.title = AzString::from(name.as_str());
    window.window_state.size.dimensions = LogicalSize::create(size.0, size.1);
    if let Some((x, y)) = startup.position {
        window.window_state.position = WindowPosition::Initialized(PhysicalPositionI32 { x, y });
    }
    if startup.maximized {
        window.window_state.flags.frame = WindowFrame::Maximized;
    }
    window.window_state.size.min_dimensions =
        OptionLogicalSize::Some(LogicalSize::create(min_size.0, min_size.1));
    window.window_state.flags.decorations = WindowDecorations::NoTitle;
    window.create_callback = Some(Callback::create(on_create)).into();
    window
}

/// The window's title row: azul's `Titlebar` (the window is `NoTitle`).
#[must_use]
pub fn title_row(title: &str) -> Dom {
    Titlebar::create(title).without_border_bottom().dom()
}

/// The strip along the top edge of a window without a title bar (a desktop's): as tall as the
/// window's controls (the traffic lights, the caption buttons) need, it holds them and moves the
/// window, and it names nothing. `None` on a phone, which has no window to move and no controls.
#[must_use]
pub fn drag_strip(info: &LayoutCallbackInfo) -> Option<Dom> {
    // a window that is a phone's, real or simulated, has nothing to move and no controls (the engine draws none on a simulated one)
    if cfg!(any(target_os = "android", target_os = "ios")) || (cfg!(target_os = "linux") && crate::shell::is_phone()) {
        return None;
    }
    let height = title_insets(info).height;
    Some(Dom::create_div().with_css(format!(
        "height: {height}px; flex-shrink: 0; -azul-app-region: drag;"
    )))
}

/// Where a ribbon app's tabs sit while its ribbon shows: there is no title row, the ribbon's
/// tab strip IS the title bar (`Ribbon::with_tabs_in_titlebar`) - a grab strip above the tabs,
/// the traffic lights' width before them on macOS, and everything around the tabs moves the
/// window. The screens without a ribbon (the backstage, the settings page) keep [`title_row`].
#[must_use]
pub fn tabs_in_titlebar() -> TabsInTitlebar {
    TabsInTitlebar::platform()
}

/// The room a strip an app draws along the window's top edge leaves for the window's own
/// controls. The window is `NoTitle`, so whatever the app puts at the top is the title bar: the
/// traffic lights sit over its left end on macOS, the caption buttons over its right end on
/// Windows when the content runs under them, the drawn controls on Linux. A strip that pads
/// itself by these keeps its buttons clear of the controls on every platform.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleInsets {
    /// Px to keep free at the strip's left end: the controls when they sit on the left (with
    /// the title bar's padding beside them) and the safe area there (a camera housing).
    pub left: f32,
    /// Px to keep free at the strip's right end, the same on the other side.
    pub right: f32,
    /// The title bar's height: a strip carrying the controls is at least this tall, so they
    /// sit inside it.
    pub height: f32,
}

/// The window's [`TitleInsets`], from the title-bar metrics the system reports. Reading them
/// makes a change of the system's metrics (another display, a theme) rebuild the window.
#[must_use]
pub fn title_insets(info: &LayoutCallbackInfo) -> TitleInsets {
    info.depends_on_system_style(SystemStyleDependency::Metrics);
    title_insets_on(title_insets_of(info.get_system_style_untracked()), crate::shell::is_phone())
}

/// `insets` as they are on a window of this form: on Linux the engine overlays its own window controls on a desktop's window and draws
/// none on a phone's (real, or simulated by a display preset), so a phone's strip keeps no room for them at either side. macOS's
/// traffic lights are the OS's and stay.
#[must_use]
pub fn title_insets_on(insets: TitleInsets, phone: bool) -> TitleInsets {
    if phone && cfg!(target_os = "linux") {
        TitleInsets { left: 0.0, right: 0.0, ..insets }
    } else {
        insets
    }
}

/// The [`TitleInsets`] a system `style` gives: the sides as azul's tab strip in the title bar
/// keeps them, the height as azul's own title bar has it (the platform's when the system
/// reports none). Both are the engine's computation, so an app's strip and azul's title bar
/// never disagree about where the controls are.
#[must_use]
pub fn title_insets_of(style: SystemStyle) -> TitleInsets {
    let height = Titlebar::from_system_style("", style.clone()).height;
    let sides = TabsInTitlebar::from_system_style(style);
    TitleInsets {
        left: sides.left,
        right: sides.right,
        height,
    }
}

/// A QR symbol as boxes, `module` px a module, with its quiet zone (four light modules) on
/// white: a row of dark runs and the light gaps between them for each row of modules. Black on
/// white whatever the mode, so a camera reads it off the screen as off paper.
#[must_use]
pub fn qr_dom(symbol: &QrCode, module: usize) -> Dom {
    let side = symbol.size() * module;
    let quiet = 4 * module;
    let mut rows = Dom::create_div().with_css(format!(
        "display: flex; flex-direction: column; flex-shrink: 0; width: {side}px; padding: \
         {quiet}px; background: #ffffff;"
    ));
    for y in 0..symbol.size() {
        let mut row = Dom::create_div().with_css(format!(
            "display: flex; flex-direction: row; flex-shrink: 0; width: {side}px; height: \
             {module}px;"
        ));
        let mut at = 0;
        for (start, len) in symbol.dark_runs(y) {
            if start > at {
                row.add_child(Dom::create_div().with_css(format!(
                    "flex-shrink: 0; width: {}px; height: {module}px;",
                    (start - at) * module
                )));
            }
            row.add_child(Dom::create_div().with_css(format!(
                "flex-shrink: 0; width: {}px; height: {module}px; background: #000000;",
                len * module
            )));
            at = start + len;
        }
        rows.add_child(row);
    }
    rows
}

/// The standard "Save changes?" guard around a window's `content`, for the open `document`,
/// its question and its three buttons in the window's language. azul's guard words are
/// English: an app that built its guard with `CloseGuard::create` asked a German user in
/// English.
#[must_use]
pub fn close_guard(content: Dom, document: &str) -> CloseGuard {
    CloseGuard::create(content, AzString::from(document))
        .with_question(
            t_args("kit-close-question", &[("document", l10n::Arg::from(document))]),
            l10n::t("kit-close-text"),
        )
        .with_labels(
            l10n::t("kit-close-save"),
            l10n::t("kit-close-discard"),
            l10n::t("kit-button-cancel"),
        )
}

/// Asks for a new frame of the image at `node` - its `RenderImageCallback` runs again before
/// the next frame - without a new DOM or a relayout: what a canvas being drawn on needs on
/// every pointer move (AzPaint's canvas, AzReview's ink).
pub fn redraw_image(info: &mut CallbackInfo, node: DomNodeId) {
    // `into_raw` is the 1-based encoding (0 = none); `NodeId` is 0-based. Handing it on as it
    // is asks for the node AFTER the canvas, and the stroke is not drawn until something else
    // repaints the window.
    let raw = node.node.into_raw();
    if raw != 0 {
        info.update_image_callback(node.dom, NodeId { inner: raw - 1 });
    }
}

/// Called from the app's window-created callback: the language of the app's words (the
/// Language setting, `--language`; the system's needs nothing), what is chosen in another Azlin
/// app from now on ([`crate::shared_look`]), and the `--shot` timer.
pub fn on_window_created(kit: &RefAny, info: &mut CallbackInfo) {
    let mut kit = kit.clone();
    shared_look::show_at_start(&kit, info);
    shared_look::watch(&kit, info);
    let shot = kit
        .downcast_ref::<Kit>()
        .and_then(|k| k.args.shot.clone().map(|p| (p, k.args.shot_delay_ms)));
    if let Some((path, delay_ms)) = shot {
        let timer = Timer::create(RefAny::new(ShotConfig { path }), shot_tick, info.get_system_time_fn())
            .with_delay(Duration::System(SystemTimeDiff::from_millis(delay_ms)));
        info.add_timer(TimerId::unique(), timer);
    }
    if kit.downcast_ref::<Kit>().is_some_and(|k| k.updates.is_some()) {
        crate::update::app::arm(&kit, info);
    }
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.look = look_changed_by(info.get_system_style().get_rice_status().files.as_slice());
    }
    watch_window_place(&kit, info);
}

/// How long after the window opened its place is first looked at: a maximize the OS does
/// after the window shows has landed by then.
const PLACE_DELAY_MS: u64 = 2000;

/// How often the window's place is looked at (a write only when it changed).
const PLACE_TICK_MS: u64 = 1000;

/// What the window-place timer keeps between its ticks.
struct PlaceWatch {
    /// The app's window-place file ([`Kit::window_place_path`]).
    path: PathBuf,
    /// The place the file holds: a tick writes only when the window's differs.
    last: Option<WindowPlace>,
    /// The restored size of a window that was only ever seen maximized.
    fallback: (f32, f32),
}

/// Keeps the main window's place while the app runs ([`window_place`]): a timer looks at it
/// every second and writes the file when it changed, so even a crash keeps the last place.
/// A scripted run (`--size`, `--shot`) leaves the file alone.
fn watch_window_place(kit: &RefAny, info: &mut CallbackInfo) {
    let mut kit = kit.clone();
    let watch = kit
        .downcast_ref::<Kit>()
        .filter(|k| k.args.size.is_none() && k.args.shot.is_none())
        .map(|k| {
            let path = k.window_place_path();
            let last = window_place::load(&path);
            PlaceWatch {
                path,
                last,
                fallback: k.window_size,
            }
        });
    let Some(watch) = watch else {
        return;
    };
    let timer = Timer::create(RefAny::new(watch), place_tick, info.get_system_time_fn())
        .with_delay(Duration::System(SystemTimeDiff::from_millis(PLACE_DELAY_MS)))
        .with_interval(Duration::System(SystemTimeDiff::from_millis(PLACE_TICK_MS)));
    info.add_timer(TimerId::unique(), timer);
}

extern "C" fn place_tick(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let state = info.callback_info.get_current_window_state();
    let seen = match state.flags.frame {
        WindowFrame::Maximized => Seen::Maximized,
        WindowFrame::Normal => Seen::Normal {
            size: (state.size.dimensions.width, state.size.dimensions.height),
            position: match state.position {
                WindowPosition::Initialized(p) => Some((p.x, p.y)),
                _ => None,
            },
        },
        _ => Seen::Other,
    };
    let Some(mut watch) = data.downcast_mut::<PlaceWatch>() else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    let next = window_place::observe(watch.last, seen, watch.fallback);
    if next != watch.last {
        if let Some(place) = next {
            match window_place::save(&watch.path, &place) {
                Ok(()) => watch.last = next,
                // Tried again on the next tick; a full disk must not end the app.
                Err(e) => eprintln!("[appkit] window place not kept at {}: {e}", watch.path.display()),
            }
        }
    }
    TimerCallbackReturn::continue_unchanged()
}

struct ShotConfig {
    path: PathBuf,
}

/// `--shot`: the window as a PNG, written, then the process ends (0 = written).
extern "C" fn shot_tick(mut data: RefAny, info: TimerCallbackInfo) -> TimerCallbackReturn {
    let Some(path) = data.downcast_ref::<ShotConfig>().map(|c| c.path.clone()) else {
        return TimerCallbackReturn::terminate_unchanged();
    };
    match info.callback_info.take_screenshot(DomId { inner: 0 }).into_result() {
        Ok(png) => match std::fs::write(&path, png.as_slice()) {
            Ok(()) => {
                eprintln!("[appkit] screenshot written: {}", path.display());
                std::process::exit(0);
            }
            Err(e) => {
                eprintln!("[appkit] screenshot not written to {}: {e}", path.display());
                std::process::exit(2);
            }
        },
        Err(e) => {
            eprintln!("[appkit] screenshot failed: {}", e.as_str());
            std::process::exit(2);
        }
    }
}

// ==== File jobs on a Thread ====

/// What a file thread hands back: the app's tag and every job's outcome.
pub struct FileReply {
    pub tag: u64,
    pub outcomes: Vec<FileOutcome>,
}

/// Takes the reply out of a write-back's message (`None` if it is not one).
#[must_use]
pub fn take_reply(msg: &mut RefAny) -> Option<FileReply> {
    let mut guard = msg.downcast_mut::<FileReply>()?;
    Some(FileReply {
        tag: guard.tag,
        outcomes: std::mem::take(&mut guard.outcomes),
    })
}

/// What a file thread does.
enum FileWork {
    Jobs(Vec<FileJob>),
    /// [`save_settings`]: the settings file at `key`, then what was chosen into the shared config ([`crate::shared_look`]).
    Settings { key: String, outbox: Arc<Outbox>, chosen: Option<Arc<SharedLook>> },
    /// The item that starts the app at login ([`crate::at_login`]).
    LoginItem(AtLogin, Wanted),
}

impl FileWork {
    fn run(self, drive: &LocalDrive) -> Vec<FileOutcome> {
        match self {
            FileWork::Jobs(jobs) => run_jobs(drive, jobs),
            FileWork::LoginItem(at_login, wanted) => at_login.work(wanted),
            FileWork::Settings { key, outbox, chosen } => {
                // The app's own file first: the shared one may wait for another app that holds it.
                let mut outcomes = match outbox.gate() {
                    Gate::Open => outbox.send(|bytes| run_jobs(drive, vec![FileJob::Put { key, bytes }])).unwrap_or_default(),
                    Gate::Closed(why) => vec![FileOutcome::Put { key, result: Err(why.clone()) }],
                };
                // Whether the shared config took the choice (it may be no config any more, the disk may be full): the settings page says it.
                if let Some(result) = chosen.map(|shared| shared.write()) {
                    outcomes.push(FileOutcome::Put { key: azlin_config::CONFIG_FILE.to_string(), result: result.map_err(|e| e.to_string()) });
                }
                outcomes
            }
        }
    }
}

struct FileThreadInit {
    root: PathBuf,
    /// `root` is the data tree (its drive keeps the `.azlin/cache`
    /// manifest); `false` for a folder outside it (`spawn_outside_read`).
    data_tree: bool,
    work: Option<FileWork>,
    tag: u64,
    on_done: WriteBackCallbackType,
}

/// Runs on the worker thread: the work on the data root's drive, then the outcomes to the UI
/// thread.
extern "C" fn file_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let Some((root, data_tree, work, tag, on_done)) = init.downcast_mut::<FileThreadInit>().and_then(|mut i| {
        let work = i.work.take()?;
        Some((i.root.clone(), i.data_tree, work, i.tag, i.on_done))
    }) else {
        return;
    };
    let drive = if data_tree {
        LocalDrive::new(root)
    } else {
        LocalDrive::without_manifest(root)
    };
    let outcomes = work.run(&drive);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_done,
        RefAny::new(FileReply { tag, outcomes }),
    )));
}

/// Runs `jobs` (in order) on an azul `Thread` against the drive at `root`;
/// `on_done(reply_to, FileReply, info)` gets the outcomes on the UI thread.
pub fn spawn_file_jobs(
    info: &mut CallbackInfo,
    root: &Path,
    jobs: Vec<FileJob>,
    reply_to: RefAny,
    tag: u64,
    on_done: WriteBackCallbackType,
) {
    if jobs.is_empty() {
        return;
    }
    spawn_work(info, root, true, FileWork::Jobs(jobs), reply_to, tag, on_done);
}

/// Reads `path` - a file the user picked OUTSIDE the data tree (a file to
/// import) - on an azul `Thread`, through a drive at its folder that keeps
/// no manifest ([`crate::files::outside_read`]); `on_done` gets one
/// `FileOutcome::Got` whose key is the file's name. `false` (nothing
/// spawned) for a path without a UTF-8 file name.
pub fn spawn_outside_read(
    info: &mut CallbackInfo,
    path: &Path,
    reply_to: RefAny,
    tag: u64,
    on_done: WriteBackCallbackType,
) -> bool {
    let Some((folder, job)) = crate::files::outside_read(path) else {
        return false;
    };
    spawn_work(info, &folder, false, FileWork::Jobs(vec![job]), reply_to, tag, on_done);
    true
}

/// The one file thread: `work` on the drive at `root` (`data_tree`: the
/// data root's drive with its manifest; else a folder outside it).
fn spawn_work(
    info: &mut CallbackInfo,
    root: &Path,
    data_tree: bool,
    work: FileWork,
    reply_to: RefAny,
    tag: u64,
    on_done: WriteBackCallbackType,
) {
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(FileThreadInit {
                root: root.to_path_buf(),
                data_tree,
                work: Some(work),
                tag,
                on_done,
            }),
            reply_to,
            file_thread,
        ),
    );
}

/// `wanted` of the app's login item, on the file thread; `on_done` gets the kit and the outcome.
pub(crate) fn spawn_login_item(info: &mut CallbackInfo, at_login: AtLogin, wanted: Wanted, kit_ref: &RefAny, on_done: WriteBackCallbackType) {
    let mut kit = kit_ref.clone();
    let Some(root) = kit.downcast_ref::<Kit>().map(|k| k.data_root.clone()) else {
        return;
    };
    spawn_work(info, &root, true, FileWork::LoginItem(at_login, wanted), kit_ref.clone(), SETTINGS_TAG, on_done);
}

/// Saves the kit's settings file, on the file thread. The look it holds is this app's own: only
/// what a person chooses ([`choose_theme`], [`choose_mode`], [`choose_language`]) goes into the
/// shared config every Azlin app reads, or an app that saves something of its own would put the
/// look back that it started with.
pub fn save_settings(kit_ref: &RefAny, info: &mut CallbackInfo) {
    save_with(kit_ref, info, &[]);
}

/// [`save_settings`], and `changes` of the look into the shared config, with the ones that it could not take before.
pub(crate) fn save_with(kit_ref: &RefAny, info: &mut CallbackInfo, changes: &[LookChange]) {
    let mut kit = kit_ref.clone();
    let Some((root, work)) = kit.downcast_ref::<Kit>().map(|k| {
        k.outbox.put(k.settings.to_json().into_bytes());
        let chosen = k.shared.clone().filter(|shared| shared.ask(changes));
        (k.data_root.clone(), FileWork::Settings { key: k.settings_key(), outbox: k.outbox.clone(), chosen })
    }) else {
        return;
    };
    spawn_work(info, &root, true, work, kit_ref.clone(), SETTINGS_TAG, on_settings_saved);
}

extern "C" fn on_settings_saved(mut kit: RefAny, mut msg: RefAny, _info: CallbackInfo) -> Update {
    let Some(reply) = take_reply(&mut msg) else {
        return Update::DoNothing;
    };
    let Some(mut k) = kit.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    // another thread wrote these settings with newer ones, and its answer says how that went
    if reply.outcomes.is_empty() {
        return Update::DoNothing;
    }
    let mut said = false;
    for outcome in &reply.outcomes {
        let error = outcome.error();
        let of_shared = matches!(outcome, FileOutcome::Put { key, .. } if key.as_str() == azlin_config::CONFIG_FILE);
        match &error {
            Some(e) => println!("{}_SETTINGS_ERROR {e}", k.spec.binary.to_uppercase()),
            None if of_shared => {}
            None => println!("{}_SETTINGS_SAVED {}", k.spec.binary.to_uppercase(), k.settings_key()),
        }
        let line = if of_shared { &mut k.notices.shared } else { &mut k.notices.settings };
        said |= notice_after_save(line, error.as_deref());
    }
    if said {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// Sets one of the app's own values and saves the settings file.
pub fn set_value(kit_ref: &RefAny, info: &mut CallbackInfo, key: &str, value: &str) {
    {
        let mut kit = kit_ref.clone();
        let Some(mut k) = kit.downcast_mut::<Kit>() else {
            return;
        };
        if k.settings.get(key) == Some(value) {
            return;
        }
        k.settings.set(key, value);
    }
    save_settings(kit_ref, info);
}

// ==== Opening and closing the settings ====

/// Shows the settings page, at the category named `category` if given ("Appearance" finds
/// General). The settings as they are now are what Cancel puts back; opening the page again
/// while it shows (F1 on it) keeps the first ones.
pub fn open_settings(kit_ref: &RefAny, category: Option<&str>) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        if !k.settings_open || k.snapshot.is_none() {
            let snapshot = Snapshot::take(&k.settings, &k.args);
            k.snapshot = Some(snapshot);
            k.tries = Some(Tries::new(k.shared.as_ref().map(|shared| shared.will_say()).unwrap_or_default()));
            k.at_login_found = k.at_login.as_ref().map(|at_login| at_login.now);
        }
        k.settings_open = true;
        if let Some(name) = category {
            if let Some(i) = category_index(&k.categories(), name) {
                k.category = i;
            }
        }
    };
}

/// Shows the settings page in a window of its own, the id `window_id` - Outlook 2010's Options
/// dialog is one: as [`open_settings`] (Cancel puts back what the page finds now), and OK,
/// Cancel and Escape close that window besides the page; the app's other windows stay as they
/// are. The app makes the window when this returns `true`: its layout callback draws
/// [`settings_page`] or [`settings_page_with_reload`], its key handler calls [`handle_key`],
/// its `CloseRequested` calls [`settings_window_closed`] (its close button is Cancel). `false`:
/// the page's window is open already, and only its category changed. An app whose page has a
/// window of its own opens it on Mod+, and F1 itself (in its other windows' key handlers).
pub fn open_settings_window(kit_ref: &RefAny, category: Option<&str>, window_id: &str) -> bool {
    let fresh = {
        let mut kit = kit_ref.clone();
        let Some(mut k) = kit.downcast_mut::<Kit>() else {
            return false;
        };
        let fresh = k.settings_window.is_none();
        if fresh {
            k.settings_window = Some(window_id.to_string());
        }
        fresh
    };
    open_settings(kit_ref, category);
    fresh
}

/// The id of the settings page's own window while it is open ([`open_settings_window`]).
#[must_use]
pub fn settings_window(kit_ref: &RefAny) -> Option<String> {
    let mut kit = kit_ref.clone();
    let id = kit
        .downcast_ref::<Kit>()
        .and_then(|k| k.settings_window.clone());
    id
}

/// The settings page's own window is closing: the app calls this from that window's
/// `CloseRequested`. While the page is still open - the window's close button, Alt+F4 - that is
/// Cancel; then the page has no window any more. `true` when this was the page's window (the
/// callback's window is it).
pub fn settings_window_closed(kit_ref: &RefAny, info: &mut CallbackInfo) -> bool {
    if !in_settings_window(kit_ref, info) {
        return false;
    }
    let open = {
        let mut kit = kit_ref.clone();
        let Some(mut k) = kit.downcast_mut::<Kit>() else {
            return false;
        };
        k.settings_window = None;
        k.settings_open
    };
    if open {
        let _changed_back = cancel_settings(kit_ref, info);
    }
    true
}

/// Whether the callback's window is the settings page's own one.
fn in_settings_window(kit_ref: &RefAny, info: &CallbackInfo) -> bool {
    settings_window(kit_ref)
        .is_some_and(|id| info.get_current_window_state().window_id.as_str() == id.as_str())
}

/// Whether the settings page shows in the callback's window: in the app's window (no window
/// of its own), or in its own one and this is it.
fn shown_here(kit_ref: &RefAny, info: &CallbackInfo) -> bool {
    settings_window(kit_ref).is_none() || in_settings_window(kit_ref, info)
}

/// After OK, Cancel or Escape on the page: its own window closes (when it has one and this is
/// it) and every window shows what changed back; else the app's window draws again.
fn after_page_closed(kit_ref: &RefAny, info: &mut CallbackInfo) -> Update {
    if in_settings_window(kit_ref, info) {
        info.close_window();
        Update::RefreshDomAllWindows
    } else {
        Update::RefreshDom
    }
}

/// Hides the settings page, keeping every change (the page's OK; an app's own Back).
pub fn close_settings(kit_ref: &RefAny) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.settings_open = false;
        k.snapshot = None;
        k.tries = None;
        k.reload = None;
    };
}

/// The page's Cancel (and Escape): puts back the settings the page found when it opened - the
/// look and the language shown again at once, `settings.json` written again, and what was chosen
/// here since taken back in the shared config - and hides the page.
/// The app's [`ReloadSettings`] (if it gave one) then re-reads its own copies of its values
/// (on every Cancel). `Some` = the kit's settings changed back.
pub fn cancel_settings(kit_ref: &RefAny, info: &mut CallbackInfo) -> Option<AppSettings> {
    let mut kit = kit_ref.clone();
    let (restored, back, way_back, settings, reload, at_login_found) = {
        let mut guard = kit.downcast_mut::<Kit>()?;
        let k: &mut Kit = &mut guard;
        let open = k.settings_open;
        k.settings_open = false;
        k.about_open = false;
        let reload = k.reload.take();
        let snapshot = k.snapshot.take()?;
        let way_back = k.tries.take().map(|tries| tries.way_back()).unwrap_or_default();
        if open {
            println!("{}_SETTINGS_CLOSED cancel", k.spec.binary.to_uppercase());
        }
        let chosen = k.settings.clone();
        let restored = snapshot.restore_keeping(&mut k.settings, &mut k.args, &k.kept_on_cancel);
        let mut back = k.settings.choices_since(&chosen);
        back.retain(|choice| shared_look::takes(k, *choice));
        (restored, back, way_back, k.settings.clone(), reload, k.at_login_found.take())
    };
    if let Some(found) = at_login_found {
        at_login::put_back(kit_ref, info, found);
    }
    for choice in &back {
        shared_look::show(info, *choice);
    }
    // A switch of the command line that a choice had ended is back: the window shows it again.
    if let Some((theme, mode)) = restored.look {
        let pinned = kit.downcast_ref::<Kit>().is_some_and(|k| k.pinned_theme.is_some());
        // A pinned app's theme never moved.
        if !pinned {
            info.set_theme(theme.name());
        }
        info.set_mode(mode_option(mode));
    }
    if restored.save || !way_back.is_empty() {
        save_with(kit_ref, info, &way_back);
        crate::background::follow(kit_ref, info);
    }
    // Every Cancel: the app may keep values of its own beside the kit's settings.
    if let Some(Reload { mut app, reload }) = reload {
        reload(&mut app, info, &settings);
    }
    (restored.save || restored.look.is_some()).then_some(settings)
}

/// The values whose key starts with `prefix` record what an action did (AzPasswordManager's
/// `device_unlock.<vault>`: a key put into the keyring), not a choice: Cancel leaves them as
/// they are. Called once, at the start.
pub fn keep_on_cancel(kit_ref: &RefAny, prefix: &str) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.kept_on_cancel.push(prefix.to_string());
    };
}

/// Whether the settings page is showing.
#[must_use]
pub fn settings_open(kit_ref: &RefAny) -> bool {
    let mut kit = kit_ref.clone();
    kit.downcast_ref::<Kit>().is_some_and(|k| k.settings_open)
}

/// The kit's keys, for the app's window key handler to call first:
/// Mod+, opens the settings, F1 opens them at the shortcuts, Escape closes
/// the About box or cancels the settings - in the window the page shows in
/// (its own window closes with it). `Some` = handled (the app returns it),
/// `None` = the app's key.
pub fn handle_key(kit_ref: &RefAny, info: &mut CallbackInfo) -> Option<Update> {
    {
        let mut kit = kit_ref.clone();
        if let Some(mut k) = kit.downcast_mut::<Kit>() {
            k.keys_routed = true;
        };
    }
    let key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option()?;
    let modifiers = info.get_key_modifiers();
    let command = modifiers.primary_down();
    match key {
        VirtualKeyCode::Comma if command => {
            open_settings(kit_ref, None);
            info.prevent_default();
            Some(Update::RefreshDom)
        }
        VirtualKeyCode::F1 => {
            open_settings(kit_ref, Some(SHORTCUTS_CATEGORY));
            info.prevent_default();
            Some(Update::RefreshDom)
        }
        VirtualKeyCode::Escape
            if (about_open(kit_ref) || settings_open(kit_ref)) && shown_here(kit_ref, info) =>
        {
            let update = escape(kit_ref, info);
            info.prevent_default();
            Some(update)
        }
        _ => None,
    }
}

/// Escape on the page: the About box closes first, then Cancel (and the page's own window
/// with it).
fn escape(kit_ref: &RefAny, info: &mut CallbackInfo) -> Update {
    if about_open(kit_ref) {
        set_about_open(kit_ref, false);
        Update::RefreshDom
    } else {
        let _changed_back = cancel_settings(kit_ref, info);
        after_page_closed(kit_ref, info)
    }
}

// ==== The settings page ====

/// One of the app's own sections: its category (an index into the app's
/// categories), its title (the band over it) and its content (its rows).
pub struct AppSection {
    pub category: usize,
    pub title: String,
    pub content: Dom,
}

/// A run of text (an inline span); the kit's pieces are in [`crate::pieces`].
pub use crate::pieces::text;
use crate::pieces::{column, strs};

/// A settings row and a line of secondary text: the look's ([`crate::look`]).
pub use crate::look::{note, row};
use crate::look::{row_with_label, section};

/// The settings every Azlin app begins with (the kit's General): the language, light or dark, the design, the start with the computer,
/// and what could not be saved. For an app whose settings are a page of its own; [`settings_page`] shows the same.
#[must_use]
pub fn general(kit_ref: &RefAny) -> Vec<Dom> {
    let mut kit = kit_ref.clone();
    let Some(k) = kit.downcast_ref::<Kit>() else {
        return Vec::new();
    };
    let mut sections = general_sections(&k, kit_ref);
    sections.extend(notice_line(&k));
    sections
}

/// Where the app keeps its files, as [`settings_page`] shows it. For an app whose settings are a page of its own.
#[must_use]
pub fn data_folder(kit_ref: &RefAny) -> Option<Dom> {
    let mut kit = kit_ref.clone();
    let k = kit.downcast_ref::<Kit>()?;
    Some(section("kit-section-data", data_section(&k)))
}

/// The keys of the app's own table, as [`settings_page`] shows them. For an app whose settings are a page of its own: the kit's keys are about
/// the page that such an app does not have.
#[must_use]
pub fn shortcuts(kit_ref: &RefAny) -> Option<Dom> {
    let mut kit = kit_ref.clone();
    let k = kit.downcast_ref::<Kit>()?;
    let own: Vec<Shortcut> = k.shortcuts.iter().filter(|key| !KIT_SHORTCUTS.contains(key)).copied().collect();
    Some(shortcuts_sections(&own, k.mac))
}

fn general_sections(k: &Kit, kit_ref: &RefAny) -> Vec<Dom> {
    let mut sections = vec![section("kit-section-appearance", appearance_section(k, kit_ref))];
    sections.extend(at_login::row_of(k, kit_ref).map(|row| section("kit-section-start", column("", vec![row]))));
    sections
}

/// The problems of the settings' files, a line each; nothing while there is none.
fn notice_line(k: &Kit) -> Option<Dom> {
    let lines: Vec<Dom> = k.notices.lines().map(text_dom).collect();
    (!lines.is_empty()).then(|| column("gap: 4px;", lines).with_id("appkit-settings-notice"))
}

fn appearance_section(k: &Kit, kit_ref: &RefAny) -> Dom {
    let mode_labels: Vec<&str> = ModePref::ALL.iter().map(|m| m.key()).collect();
    let size_labels: Vec<&str> = TextSize::ALL.iter().map(|size| size.key()).collect();
    let mut rows = vec![
        row("kit-general-language", language_switch(kit_ref, k.language())),
        row(
            "kit-general-mode",
            Segmented::create(strs(&mode_labels))
                .with_selected_index(k.settings.mode.index())
                .with_on_change(kit_ref.clone(), on_mode as SegmentedOnChangeCallbackType)
                .dom()
                .with_id("appkit-mode"),
        ),
        row(
            "kit-general-text-size",
            Segmented::create(strs(&size_labels))
                .with_selected_index(k.settings.text_size().index())
                .with_on_change(kit_ref.clone(), on_text_size as SegmentedOnChangeCallbackType)
                .dom()
                .with_id("appkit-text-size"),
        ),
    ];
    // an app that is always set in one theme has nothing to choose there
    if k.pinned_theme.is_none() {
        // The theme, then - for flora - its stone: the two pickers write
        // one choice (`flora:green`), shared with every Azlin app.
        let theme = k.settings.theme;
        rows.push(row(
            "kit-general-theme",
            Segmented::create(strs(&[Theme::Flat.key(), Theme::Flora.key()]))
                .with_selected_index(usize::from(theme.is_flora()))
                .with_on_change(kit_ref.clone(), on_theme as SegmentedOnChangeCallbackType)
                .dom()
                .with_id("appkit-theme"),
        ));
        if let Some(stone) = theme.stone_index() {
            let stone_labels: Vec<&str> = Theme::FLORA.iter().map(|t| t.stone_key()).collect();
            rows.push(row(
                "kit-general-stone",
                Segmented::create(strs(&stone_labels))
                    .with_selected_index(stone)
                    .with_on_change(kit_ref.clone(), on_stone as SegmentedOnChangeCallbackType)
                    .dom()
                    .with_id("appkit-stone"),
            ));
        }
    }
    if k.args.theme.is_some() || k.args.mode.is_some() || k.args.language.is_some() {
        rows.push(note("kit-general-switch-overrides"));
    }
    if let Ok(env) = std::env::var("AZ_THEME") {
        if !env.trim().is_empty() {
            rows.push(note_dom(phrase_dom(
                &Phrase::new("kit-general-az-theme").arg("value", env.trim()),
            )));
        }
    }
    column("", rows)
}

/// A [`note`] of a span with arguments.
fn note_dom(words: Dom) -> Dom {
    Dom::create_div()
        .with_css(format!(
            "padding: 4px 0px; font-size: 12px; color: {};",
            look::QUIET_TEXT
        ))
        .with_child(words)
}

fn data_section(k: &Kit) -> Dom {
    let folder = data::local_path(&k.data_root, k.about.app_folder);
    column("", vec![
        row(
            "kit-data-folder",
            Dom::create_div()
                .with_id("appkit-data-folder")
                .with_css(
                    "flex-grow: 1; min-width: 0px; font-size: 13px; overflow-wrap: anywhere;",
                )
                .with_child(text(folder.display().to_string())),
        ),
        note("kit-data-note"),
    ])
}

/// The shortcuts: one section per group, a row per shortcut (the keys, what they do).
fn shortcuts_sections(list: &[Shortcut], mac: bool) -> Dom {
    let sections = groups(list)
        .into_iter()
        .map(|(group, items)| {
            let rows = items
                .iter()
                .map(|s| {
                    let keys = shown_keys(s.keys, mac);
                    // The keys are a row of words and icons: the Mac's symbols are icons of the
                    // icon font (no face an app bundles draws them).
                    row_with_label(
                        Dom::create_key_hint(AzString::from(keys.as_str())),
                        &keys,
                        Dom::create_div()
                            .with_css("flex-grow: 1; min-width: 0px; font-size: 13px;")
                            .with_child(text(label(s.action))),
                    )
                })
                .collect();
            section(group, column("", rows))
        })
        .collect();
    column("min-width: 0px;", sections).with_id("appkit-shortcuts")
}

fn about_section(k: &Kit, kit_ref: &RefAny) -> Dom {
    let mut children = vec![
        Dom::create_div()
            .with_id("appkit-about-name")
            .with_css("font-size: 20px; font-weight: 600; padding-bottom: 4px;")
            .with_child(text(k.about.name)),
        note(&l10n::app_word(k.about.name, "about-summary", k.about.summary)),
    ];
    for (label, value) in rows_of_about(k) {
        children.push(row(
            &label,
            Dom::create_div()
                .with_css(
                    "flex-grow: 1; min-width: 0px; font-size: 13px; overflow-wrap: anywhere;",
                )
                .with_child(text(value)),
        ));
    }
    if let Some(spelling) = &k.spelling {
        children.extend(crate::spelling::licence_rows(spelling));
    }
    children.push(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; padding-top: 8px;")
            .with_child(
                Button::create(t_args("kit-about-open", &[("app", k.about.name.into())]))
                    .with_icon("info")
                    .with_on_click(kit_ref.clone(), on_about_open as ButtonOnClickCallbackType)
                    .dom()
                    .with_id("appkit-about-open"),
            ),
    );
    column("", children)
}

// ==== The About box: azul's standard AboutDialog in a Modal ====

/// Whether the About box is open.
#[must_use]
pub fn about_open(kit_ref: &RefAny) -> bool {
    let mut kit = kit_ref.clone();
    kit.downcast_ref::<Kit>().is_some_and(|k| k.about_open)
}

/// Opens or closes the About box (stdout `<APP>_ABOUT open|closed`, for
/// scripts).
pub fn set_about_open(kit_ref: &RefAny, open: bool) {
    let mut kit = kit_ref.clone();
    if let Some(mut k) = kit.downcast_mut::<Kit>() {
        k.about_open = open;
        println!(
            "{}_ABOUT {}",
            k.spec.binary.to_uppercase(),
            if open { "open" } else { "closed" }
        );
    };
}

/// The About box: the app's facts in azul's `AboutDialog` (the name, the
/// version, the summary, the rows of the About section as credits), in a
/// `Modal` that is open while the kit says so. Part of the settings page.
fn about_modal(k: &Kit, kit_ref: &RefAny) -> Dom {
    let mut dialog = AboutDialog::create(k.about.name, k.about.version)
        .with_icon("info")
        .with_description(l10n::app_word(k.about.name, "about-summary", k.about.summary))
        .with_copyright(format!("{} - {}", k.about.name, k.about.license))
        .with_on_event(kit_ref.clone(), on_about_event);
    for (name, value) in rows_of_about(k) {
        dialog = dialog.with_credit(t_label(&name), value);
    }
    Modal::create(dialog.dom())
        .with_title(t_args("kit-about-title", &[("app", k.about.name.into())]))
        .with_open(k.about_open)
        .with_on_close(kit_ref.clone(), on_about_close)
        .dom()
        .with_id("appkit-about")
}

extern "C" fn on_about_open(kit: RefAny, _info: CallbackInfo) -> Update {
    set_about_open(&kit, true);
    Update::RefreshDom
}

/// The About box's Close (its one button).
extern "C" fn on_about_event(kit: RefAny, _info: CallbackInfo, _event: StandardDialogEvent) -> Update {
    set_about_open(&kit, false);
    Update::RefreshDom
}

extern "C" fn on_about_close(kit: RefAny, _info: CallbackInfo, _state: ModalState) -> Update {
    set_about_open(&kit, false);
    Update::RefreshDom
}

// ==== The page: the category list, the options pane, OK / Cancel ====

/// The settings page, in the shape of Outlook 2010's Options dialog: the categories on the
/// left (the app's, then General, Data, Shortcuts, About), on the right the chosen category's
/// header line over its sections (a band, the rows under it), OK and Cancel under both. A
/// change takes effect at once; OK keeps it, Cancel and Escape put back what the page found.
///
/// An app that keeps its own copies of its values (not only in the kit's settings) hands
/// [`settings_page_with_reload`] how to read them again after Cancel.
#[must_use]
pub fn settings_page(kit_ref: &RefAny, app_sections: Vec<AppSection>) -> Dom {
    options_page(kit_ref, app_sections, None)
}

/// [`settings_page`] for an app that keeps its own copies of its values: after Cancel put
/// the settings back, `reload(app, info, settings)` reads them again.
#[must_use]
pub fn settings_page_with_reload(
    kit_ref: &RefAny,
    app_sections: Vec<AppSection>,
    app: &RefAny,
    reload: ReloadSettings,
) -> Dom {
    options_page(
        kit_ref,
        app_sections,
        Some(Reload {
            app: app.clone(),
            reload,
        }),
    )
}

fn options_page(kit_ref: &RefAny, app_sections: Vec<AppSection>, reload: Option<Reload>) -> Dom {
    {
        // Cancel - the page's button or Escape in the app's key handler - finds the reload
        // here; it is dropped when the page closes.
        let mut kit = kit_ref.clone();
        if let Some(mut k) = kit.downcast_mut::<Kit>() {
            k.reload = reload;
        };
    }
    let mut kit = kit_ref.clone();
    let Some(k) = kit.downcast_ref::<Kit>() else {
        return Dom::create_div();
    };
    let app_count = k.app_categories.len();
    let categories = k.categories();
    let chosen = k.category.min(categories.len().saturating_sub(1));
    let kind = Category::of(chosen, app_count);
    // The categories as the list shows them: an app's by its own message, the kit's by appkit's.
    let shown: Vec<String> = categories
        .iter()
        .enumerate()
        .map(|(index, name)| match Category::of(index, app_count) {
            Category::App(_) => l10n::named(k.about.name, "category", name),
            _ => t_label(category_label(name)),
        })
        .collect();

    let mut pane = Vec::new();
    match kind {
        Category::App(index) => {
            for s in app_sections.into_iter().filter(|s| s.category == index) {
                pane.push(section(&s.title, s.content));
            }
        }
        Category::General => pane.extend(general_sections(&k, kit_ref)),
        Category::Data => pane.push(section("kit-section-data", data_section(&k))),
        Category::Shortcuts => pane.push(shortcuts_sections(&k.shortcuts, k.mac)),
        Category::About => pane.push(section(
            &t_args("kit-about-title", &[("app", k.about.name.into())]),
            about_section(&k, kit_ref),
        )),
    }

    // a phone has no keys to list
    let phone = crate::shell::is_phone();
    let items: Vec<CategoryItem<'_>> = categories
        .iter()
        .enumerate()
        .filter(|&(index, _)| !phone || index == chosen || Category::of(index, app_count) != Category::Shortcuts)
        .map(|(index, name)| CategoryItem { name: shown[index].as_str(), id: category_id(name), index })
        .collect();
    let list = look::category_list(
        "appkit-settings-categories",
        &items,
        chosen,
        &|index| {
            RefAny::new(CategoryRef {
                kit: kit_ref.clone(),
                index,
            })
        },
        on_category,
    );
    let page_data = RefAny::new(PageRef {
        kit: kit_ref.clone(),
    });
    let notice = notice_line(&k);
    let buttons = look::dialog_buttons(
        "appkit-settings-buttons",
        notice,
        vec![
            look::dialog_button("kit-button-ok", true, "appkit-settings-ok", &page_data, on_ok),
            look::dialog_button(
                "kit-button-cancel",
                false,
                "appkit-settings-cancel",
                &page_data,
                on_cancel,
            ),
        ],
    );
    look::dialog(
        "appkit-settings",
        list,
        look::options_pane("appkit-settings-pane", pane),
        buttons,
    )
    // Escape for the apps that do not route their keys through `handle_key`.
    .with_callback(
        EventFilter::Window(WindowEventFilter::VirtualKeyDown),
        page_data,
        on_page_key,
    )
    .with_child(about_modal(&k, kit_ref))
}

// ==== The settings page's callbacks ====

/// A category of the list: the kit and its index.
struct CategoryRef {
    kit: RefAny,
    index: usize,
}

/// The page's OK / Cancel / Escape: the kit.
struct PageRef {
    kit: RefAny,
}

/// The kit of a page callback's data.
fn page_kit(data: &mut RefAny) -> Option<RefAny> {
    data.downcast_ref::<PageRef>().map(|p| p.kit.clone())
}

/// The user chose the app theme: in effect at once (every window), kept for every Azlin app
/// ([`crate::shared_look`]), and winning over a `--theme` switch from now on. The one path the
/// settings page and an app's own theme control take. A pinned app keeps its theme.
pub fn choose_theme(kit_ref: &RefAny, info: &mut CallbackInfo, theme: Theme) {
    shared_look::choose(kit_ref, info, Choice::Theme(theme));
}

/// The user chose light, dark or the system's mode: [`choose_theme`]'s twin.
pub fn choose_mode(kit_ref: &RefAny, info: &mut CallbackInfo, mode: ModePref) {
    shared_look::choose(kit_ref, info, Choice::Mode(mode));
}

/// The user chose the size of the text: [`choose_theme`]'s twin.
pub fn choose_text_size(kit_ref: &RefAny, info: &mut CallbackInfo, size: TextSize) {
    shared_look::choose(kit_ref, info, Choice::TextSize(size));
}

extern "C" fn on_text_size(kit: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let size = TextSize::ALL[state.selected_index.min(TextSize::ALL.len() - 1)];
    choose_text_size(&kit, &mut info, size);
    Update::RefreshDom
}

/// Flat or flora: flora keeps the stone it had (blue, coming from flat).
extern "C" fn on_theme(mut kit: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let current = kit
        .downcast_ref::<Kit>()
        .map_or(Theme::Flat, |k| k.settings.theme);
    let theme = match (state.selected_index, current.is_flora()) {
        (0, _) => Theme::Flat,
        (_, true) => current,
        (_, false) => Theme::Flora,
    };
    choose_theme(&kit, &mut info, theme);
    Update::RefreshDom
}

/// One of flora's stones (`flora`, `flora:green`, ...).
extern "C" fn on_stone(kit: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let theme = Theme::FLORA[state.selected_index.min(Theme::FLORA.len() - 1)];
    choose_theme(&kit, &mut info, theme);
    Update::RefreshDom
}

extern "C" fn on_mode(kit: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let mode = ModePref::ALL[state.selected_index.min(ModePref::ALL.len() - 1)];
    choose_mode(&kit, &mut info, mode);
    Update::RefreshDom
}

/// The switch for the language of the app's words: the system's, English, German (each in its own words). `now` is the one in
/// effect. For an app whose settings are a page of its own.
#[must_use]
pub fn language_switch(kit_ref: &RefAny, now: LanguagePref) -> Dom {
    let labels: Vec<&str> = LanguagePref::ALL.iter().map(|l| l.key()).collect();
    Segmented::create(strs(&labels))
        .with_selected_index(now.index())
        .with_on_change(kit_ref.clone(), on_language as SegmentedOnChangeCallbackType)
        .dom()
        .with_id("appkit-language")
}

extern "C" fn on_language(kit: RefAny, mut info: CallbackInfo, state: SegmentedState) -> Update {
    let language = LanguagePref::ALL[state.selected_index.min(LanguagePref::ALL.len() - 1)];
    choose_language(&kit, &mut info, language);
    Update::RefreshDom
}

/// The user chose the language of the app's words: [`choose_theme`]'s twin.
pub fn choose_language(kit_ref: &RefAny, info: &mut CallbackInfo, language: LanguagePref) {
    let mut kit = kit_ref.clone();
    let binary = kit.downcast_ref::<Kit>().map(|k| k.spec.binary.to_uppercase()).unwrap_or_default();
    println!("{binary}_LANGUAGE {}", language.name());
    shared_look::choose(kit_ref, info, Choice::Language(language));
}

/// The name a category of the page shows: the kit's own by their keys, an app's as it gave it
/// (a key, or plain words).
fn category_label(name: &str) -> &str {
    match name {
        "General" => "kit-category-general",
        "Data" => "kit-category-data",
        SHORTCUTS_CATEGORY => "kit-category-shortcuts",
        "About" => "kit-category-about",
        other => other,
    }
}

/// The kit's category of the shortcuts (F1).
const SHORTCUTS_CATEGORY: &str = "Shortcuts";

/// The keys of a shortcut as the user reads them: the Mac's symbols, or the modifier and key
/// names in the window's language (`Ctrl` is `Strg` in German).
#[must_use]
pub fn shown_keys(keys: &str, mac: bool) -> String {
    display_keys_with(keys, mac, &key_name)
}

/// The keys of a shortcut as words in the window's language (`Cmd+Shift+S`, `Strg+Umschalt+S`):
/// for a sentence, a tooltip and the name a screen reader reads, where the Mac's symbols of
/// [`shown_keys`] are no words (and no face an app bundles draws them).
#[must_use]
pub fn spoken_keys(keys: &str, mac: bool) -> String {
    spoken_keys_with(keys, mac, &key_name)
}

/// The name of a key in the window's language (`Ctrl` is `Strg` in German); a part with no name
/// is itself.
fn key_name(part: &str) -> String {
    let key = format!("kit-key-{}", part.to_ascii_lowercase());
    if part.len() > 1 && l10n::is_key(&key) {
        let shown = l10n::t(&key);
        if shown == key {
            part.to_string()
        } else {
            shown
        }
    } else {
        part.to_string()
    }
}

extern "C" fn on_category(mut data: RefAny, _info: CallbackInfo) -> Update {
    let Some((mut kit, index)) =
        data.downcast_ref::<CategoryRef>().map(|c| (c.kit.clone(), c.index))
    else {
        return Update::DoNothing;
    };
    let Some(mut k) = kit.downcast_mut::<Kit>() else {
        return Update::DoNothing;
    };
    if k.category == index {
        return Update::DoNothing;
    }
    k.category = index;
    Update::RefreshDom
}

/// OK: the changes stay (each was saved as it was made); the page closes, and its own window
/// with it.
extern "C" fn on_ok(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = page_kit(&mut data) else {
        return Update::DoNothing;
    };
    {
        let mut kit = kit_ref.clone();
        if let Some(k) = kit.downcast_ref::<Kit>() {
            println!("{}_SETTINGS_CLOSED ok", k.spec.binary.to_uppercase());
        };
    }
    close_settings(&kit_ref);
    after_page_closed(&kit_ref, &mut info)
}

/// Cancel: the settings the page found come back; the page closes, and its own window with it.
extern "C" fn on_cancel(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = page_kit(&mut data) else {
        return Update::DoNothing;
    };
    let _changed_back = cancel_settings(&kit_ref, &mut info);
    after_page_closed(&kit_ref, &mut info)
}

/// Escape on the page, for an app whose key handler does not call [`handle_key`] (that one
/// handles Escape for the others, before this runs: the app's handler sits on an ancestor).
extern "C" fn on_page_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(kit_ref) = page_kit(&mut data) else {
        return Update::DoNothing;
    };
    let routed = {
        let mut kit = kit_ref.clone();
        kit.downcast_ref::<Kit>().is_none_or(|k| k.keys_routed || !k.settings_open)
    };
    let escape_key = info
        .get_current_keyboard_state()
        .current_virtual_keycode
        .into_option()
        == Some(VirtualKeyCode::Escape);
    if routed || !escape_key {
        return Update::DoNothing;
    }
    let update = escape(&kit_ref, &mut info);
    info.prevent_default();
    update
}
