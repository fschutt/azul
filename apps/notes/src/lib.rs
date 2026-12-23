//! AzNotes: notes on the public azul API, a WRITING app on azul's app frame (the widget family
//! every heavy Azlin app shares: `AppFrame`, `Sidebar`, `LocationBar`, `ActionSheet`).
//!
//! More like OneNote than like a mail client: the sidebar is the whole tree - the
//! library (All notes, Pinned, Trash), the notebooks with their sections, the PAGES of the shown
//! section, the tags - and the main view is ONLY the page, flowing like a mobile Markdown editor
//! (azlin-appkit's flow editor, the one AzWriter shares): no list, no Preview, so the text gets all
//! the room. Collapsed to the 18 px rail the sidebar holds the quick-access buttons (the page's
//! formatting and "New page", the most used last, nearest the thumb); the first tab, File, is the
//! LOCATION (the notebook over the page's title, the page's info, tags and links behind a (?));
//! Home, Insert and View are the ribbon (the formatting, the sort of the pages, the text size). On a
//! phone the same model is the rail, the drawer that pushes the page aside and the quick-action
//! sheet of a page row.
//!
//! The page's text is azul's shared rich-text editor (`editor.rs`) with Markdown shortcuts. As in
//! Apple Notes a note has no title or tag field: its first line is its title, the `#tags` in its
//! text are its tags. The bar (azlin-appkit's `command_bar`, Ctrl/Cmd+F) searches the pages, and
//! a `/` in it runs a command (open a page, new page, move to a notebook, ...: `commands.rs`).
//!
//! Every note is a Markdown file with a small front matter,
//! `notes/<notebook>/<uuid>.md`, its images next to it, a version per save
//! under `notes/.history/<uuid>/` (at most one every few minutes while
//! typing), written through azlin-storage's `Drive` - a `LocalDrive` on the
//! AzNotes folder today, the user's bucket later - from an azul `Thread`
//! (`jobs.rs`), never from a callback. Edits are saved 500 ms after the last
//! keystroke, when another note opens and when the window closes; files
//! changed by another program are read again when the window gets the
//! focus.
//!
//! The switches, the data root (`--data-dir`, else `AZLIN_DATA`, else
//! `Azlin` in the user's data folder: the notes are `<root>/notes/...`, the
//! layout the user's bucket will have), the settings file
//! (`notes/settings.json`: theme, mode and AzNotes' own values), the
//! settings page, the About facts and the shortcut table are azlin-appkit's.
//! `AZNOTES_FORM=phone|desktop` makes a window build the phone's layout or the desktop's whatever
//! its size is (the pictures and the scenarios of a desktop use it).
//!
//! On stdout, for scripts (`scripts/aznotes_e2e.py`): `AZNOTES_DATA <dir>`,
//! `AZNOTES_LOADED <notes>`, `AZNOTES_OPEN <id>`, `AZNOTES_NEW <id>`,
//! `AZNOTES_SAVED <id> <key>`, `AZNOTES_SCREEN <name>`.

pub mod args;
pub mod e2e_ops;
pub mod editor;
pub mod ids;
pub mod l10n;
#[cfg(test)]
mod l10n_tests;
mod jobs;
pub mod look;
pub mod markdown;
pub mod model;
pub mod sample;
mod sample_de;
pub mod store;
mod actions;
mod arrive;
mod commands;
mod import_other;
mod nav;
mod together;
mod ui;
mod ui_bar;
mod ui_frame;
mod ui_history;
mod ui_location;
mod ui_more;
mod ui_page;
mod ui_ribbon;
mod ui_sheet;
mod ui_sidebar;
mod ui_status;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::PathBuf,
    sync::Arc,
    time::Instant,
};

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    image::ImageRef,
    widgets::{FormFactor, SidebarState},
};
use azul_appkit::{about::AboutInfo, args::AppSpec, shortcuts::{with_text, Shortcut}, ui as kit};
use azul_storage::{Drive, LocalDrive};

pub use crate::args::Args;
use crate::{
    look::TextSize,
    model::{Library, Note, Query},
};

/// The environment variable that asks for the phone's layout (`phone`) or the desktop's (`desktop`) whatever the
/// window is: what the scenarios and the pictures of a desktop window use for the phone preset.
pub const FORM_VAR: &str = "AZNOTES_FORM";

// ==== The app's facts (azlin-appkit) ====

pub const SPEC: AppSpec = AppSpec {
    name: "AzNotes",
    binary: "AzNotes",
    summary: "notes as Markdown files, with a rich-text editor",
    screens: &args::Screen::NAMES,
    files_help: "",
};

pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzNotes",
    version: env!("CARGO_PKG_VERSION"),
    // The About page says it by `aznotes-about-summary` (l10n::app_word).
    summary: "Notes as plain Markdown files, with notebooks, tags, pinning, search, version \
              history and a rich-text editor.",
    license: "MIT",
    app_folder: model::APP_FOLDER,
};

/// The settings page's own categories (before the kit's Appearance, Data,
/// Shortcuts and About; said by `aznotes-category-<name>`).
pub const APP_CATEGORIES: [&str; 2] = ["Editor", "Storage"];

/// The keyboard shortcuts (the settings page and F1 list them).
pub const SHORTCUTS: [Shortcut; 8] = [
    Shortcut::new("aznotes-notes", "Mod+N", "aznotes-new-note"),
    Shortcut::new("aznotes-notes", "Mod+F", "aznotes-shortcut-palette"),
    Shortcut::new("aznotes-notes", "Mod+S", "aznotes-shortcut-save"),
    Shortcut::new("aznotes-notes", "Mod+Shift+P", "aznotes-shortcut-pin"),
    Shortcut::new("aznotes-notes", "Mod+Shift+H", "aznotes-version-history"),
    Shortcut::new("aznotes-notes", "Escape", "aznotes-shortcut-escape"),
    Shortcut::new("kit-shortcut-group-text", "Mod+Shift+K", "aznotes-link"),
    Shortcut::new("aznotes-shortcut-panes-group", "F6 / Shift+F6", "aznotes-shortcut-panes"),
];

// ==== State ====

/// A sheet over the window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Overlay {
    #[default]
    None,
    /// The name of a new notebook.
    NewNotebook { name: String, error: String },
    /// The URL to link the selection to.
    Link {
        url: String,
        /// The address the link has already (empty: none): left alone it stays as it is, also a
        /// relative one a Markdown file came with.
        was: String,
        /// The selection to link, `(block, start, end)`, taken when the
        /// sheet opened (the field takes the focus from the text); empty:
        /// the address goes in at the caret.
        spans: Vec<(usize, usize, usize)>,
    },
    /// Delete a trashed note for good.
    ConfirmDelete { id: String },
    /// The new path of a notebook: `from` is the one that is renamed.
    RenameNotebook { from: String, name: String, error: String },
    /// The notebook `path` and its pages go to the Trash.
    ConfirmTrashNotebook { path: String },
}

/// The save state the status bar shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Idle,
    Editing,
    Saving,
    Saved,
    Error(String),
}

impl Status {
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Status::Idle => String::new(),
            Status::Editing => azul_appkit::l10n::t("aznotes-status-edited"),
            Status::Saving => azul_appkit::l10n::t("aznotes-status-saving"),
            Status::Saved => azul_appkit::l10n::t("aznotes-status-saved"),
            Status::Error(e) => azul_appkit::l10n::t_args(
                "aznotes-status-not-saved",
                &[("why", azul_appkit::l10n::Arg::from(e.as_str()))],
            ),
        }
    }
}

/// The sidebar's own state (what it keeps besides the sidebar's open / rail state).
#[derive(Debug, Clone, PartialEq)]
pub struct NavState {
    /// Whether the Notebooks, Pages and Tags groups of the sidebar are open.
    pub groups_open: [bool; 3],
    /// Notebooks shown open in the tree.
    pub expanded: BTreeSet<String>,
}

impl Default for NavState {
    fn default() -> Self {
        NavState {
            groups_open: [true, true, true],
            expanded: BTreeSet::new(),
        }
    }
}

/// The phone's quick-action sheet that is open over the frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sheet {
    /// The actions of a page (a long press on its row in the drawer): the page's id.
    Page(String),
    /// File's old items (the `...` of the location).
    File,
    /// The actions of a notebook (a long press on its row in the drawer): its path.
    Notebook(String),
}

/// The open note's versions (the drawer of the history, open while the note's [`HistoryView`] is kept).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HistoryView {
    pub id: String,
    /// The versions, newest first.
    pub versions: Vec<store::Version>,
    pub selected: Option<usize>,
    /// The selected version's file.
    pub text: Option<String>,
    pub loading: bool,
    pub error: String,
}

/// AzNotes' own settings, values of the kit's settings file (the theme and
/// the mode are the kit's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub text_size: TextSize,
    /// Save this long after the last edit.
    pub autosave_ms: u64,
    /// Keep a version at most this often while typing (an explicit save,
    /// switching notes and closing always keep one).
    pub version_minutes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            text_size: TextSize::Medium,
            autosave_ms: 500,
            version_minutes: 5,
        }
    }
}

impl Settings {
    /// The settings' values as the kit's settings file keeps them.
    #[must_use]
    pub fn values(&self) -> [(&'static str, String); 3] {
        [
            ("text_size", self.text_size.name().to_string()),
            ("autosave_ms", self.autosave_ms.to_string()),
            ("version_minutes", self.version_minutes.to_string()),
        ]
    }

    /// The settings of the values `get` answers; unknown or bad values keep
    /// the defaults.
    #[must_use]
    pub fn from_values(get: impl Fn(&str) -> Option<String>) -> Settings {
        let mut s = Settings::default();
        if let Some(size) = get("text_size").and_then(|v| TextSize::from_name(v.trim())) {
            s.text_size = size;
        }
        if let Some(ms) = get("autosave_ms").and_then(|v| v.trim().parse::<u64>().ok()) {
            s.autosave_ms = ms.clamp(100, 60_000);
        }
        if let Some(m) = get("version_minutes").and_then(|v| v.trim().parse::<u64>().ok()) {
            s.version_minutes = m.min(24 * 60);
        }
        s
    }
}

/// The app.
pub struct AppState {
    pub args: Args,
    /// azlin-appkit's kit: the settings file, the data root, the settings page.
    pub kit: RefAny,
    /// The spelling (azlin-appkit's `spelling`): the dictionaries, the marks under the words of the page.
    pub spelling: RefAny,
    /// The import window (azlin-importer).
    pub(crate) importer: azul_importer::ui::Host,
    pub drive: Arc<dyn Drive>,
    /// The AzNotes folder (the LocalDrive's root).
    pub root: PathBuf,
    pub library: Library,
    /// The first load answered.
    pub loaded: bool,
    /// What the system asked the app to open before the library was read (the request that started the app): it becomes pages when the load
    /// answers.
    pub pending_open: Vec<azul_appkit::arrive::Opened>,
    /// A notice the status line shows instead of the status (an export's place, a file changed on disk, a read
    /// that failed): the next edit or command clears it.
    pub notice: String,
    /// The pages that are open with others, and the Share sheet (`together`).
    pub shared: azlin_together_ui::program::WithOthers,
    pub query: Query,
    /// The open note's id.
    pub open: Option<String>,
    pub nav: NavState,
    /// The open note's editor: its document, its ONE undo history, the
    /// caret (azul's shared rich-text editor; `editor.rs`).
    pub editor: azul::widgets::RichTextEditorState,
    pub overlay: Overlay,
    /// The bar's state: the text, the popup, the history (azlin-appkit's `command_bar`).
    pub bar: azul_appkit::command_bar::BarState,
    /// An action the bar left to run once its own call is over (an export renders with the state let go).
    pub(crate) deferred: Option<actions::Action>,
    /// The history of the open note: the drawer at the right of a desktop (at the bottom of a phone) is open while this is set.
    pub history: Option<HistoryView>,
    /// The history drawer's width or height as the person left it (0: the widget's own).
    pub history_size: f32,
    pub settings: Settings,
    /// The About box is open.
    pub about_open: bool,
    /// Notes with a save on the way.
    pub saving: BTreeSet<String>,
    /// The pages whose files do not say yet from which text they were made (`together`).
    pub unmarked: BTreeSet<String>,
    /// When the last edit happened (the autosave waits for a pause).
    pub last_edit: Option<Instant>,
    /// What the window showed around the text when it was built last ([`ui_sidebar::Around`]): a save builds it again only when that is
    /// something else now.
    pub(crate) around: Option<ui_sidebar::Around>,
    /// Since when the window waits for a rest to say the small things of a saved page (its words, when it was edited).
    pub behind_since: Option<Instant>,
    /// When each note's last version was kept.
    pub last_version: BTreeMap<String, u64>,
    /// The window waits for its saves to close.
    pub closing: bool,
    /// A close was held because a save failed, and the status says so: the next close goes ahead.
    pub close_refused: bool,
    /// When the pages a failed save left unsaved are tried again (`None`: no save failed).
    pub retry_at: Option<Instant>,
    /// Reads of the drive ([`store::Job::Rescan`]) on the way.
    pub scanning: usize,
    /// The notes written or deleted since the oldest of those reads started: what it read of them may
    /// be older than what the window has.
    pub touched_since_scan: BTreeSet<String>,
    /// The second files of a page (its id, the file, its time) the notice named already.
    pub second_files_said: BTreeSet<(String, String, u64)>,
    pub status: Status,
    /// Desktop or phone: `AZNOTES_FORM`, else the window decides.
    pub form: FormFactor,
    /// Whether the last layout was a phone's (`azul_appkit::form::phone_of`: the engine's rule, which
    /// sees a desktop window that simulates a phone): what an event handler asks.
    pub phone: bool,
    /// The form the sidebar's state was decided for (`azul_appkit::shell::follow_form_factor`): a window that becomes a phone's or a
    /// desktop's again gets the state of that form.
    pub form_seen: Option<bool>,
    /// The sidebar's state: the rail, expanded, or the handle.
    pub sidebar: SidebarState,
    /// The phone's quick-action sheet, when one is open.
    pub sheet: Option<Sheet>,
    /// The ribbon's tab: 0 File (the location), 1 Home, 2 Insert, 3 View.
    pub ribbon_tab: usize,
    /// Decoded images by key.
    pub images: HashMap<String, ImageRef>,
    /// Image keys asked for (loaded or on the way).
    pub images_requested: BTreeSet<String>,
    /// Storage jobs on the way.
    pub running: usize,
    /// Notebook moves on the way (`Job::MoveTrees`): the drive is half changed until they answer, so it is not read.
    pub moving: usize,
}

impl AppState {
    /// The open note.
    #[must_use]
    pub fn open_note(&self) -> Option<&Note> {
        self.open.as_deref().and_then(|id| self.library.get(id))
    }

    /// The open note, to change.
    pub fn open_note_mut(&mut self) -> Option<&mut Note> {
        let id = self.open.clone()?;
        self.library.get_mut(&id)
    }

    /// The open note was edited just now: dated, searchable, due a save.
    pub fn edited(&mut self) {
        let now = azul_storage::time::now_unix();
        if let Some(note) = self.open_note_mut() {
            note.touch(now);
            note.adopt_text();
        }
        self.last_edit = Some(Instant::now());
        self.behind_since = None;
        self.status = Status::Editing;
        // what the status line said about something else (an export, a file changed on disk) is old now
        self.notice.clear();
    }

    /// The local time's offset from UTC, seconds (the list's days).
    #[must_use]
    pub fn utc_offset() -> i64 {
        i64::from(chrono::Local::now().offset().local_minus_utc())
    }
}

// ==== Start ====

pub fn start(args: Args) {
    let kit_ref = kit::create_kit(SPEC, ABOUT, &with_text(&SHORTCUTS), &APP_CATEGORIES, args.app.clone());
    let (root, settings) = {
        let mut k = kit_ref.clone();
        let found = k.downcast_ref::<kit::Kit>().map(|k| {
            let settings = Settings::from_values(|key| k.settings.get(key).map(str::to_string));
            (k.data_root.clone(), settings)
        });
        found.unwrap_or_default()
    };
    // The page that is open is no setting: Cancel on the settings page leaves it alone.
    kit::keep_on_cancel(&kit_ref, jobs::LAST_PAGE);
    let query = {
        let mut k = kit_ref.clone();
        let kept = k.downcast_ref::<kit::Kit>().map(|k| {
            Query::sorted_as(k.settings.get(jobs::SORT_BY), k.settings.get(jobs::SORT_DOWN))
        });
        kept.unwrap_or_default()
    };
    let drive: Arc<dyn Drive> = Arc::new(LocalDrive::new(&root));
    println!("AZNOTES_DATA {}", root.display());

    match args.screen {
        args::Screen::Settings => kit::open_settings(&kit_ref, None),
        args::Screen::About => kit::open_settings(&kit_ref, Some("About")),
        args::Screen::Shortcuts => kit::open_settings(&kit_ref, Some("Shortcuts")),
        // the history opens once the library is read (`jobs`)
        args::Screen::History | args::Screen::Notes => {}
    }
    let overlay = Overlay::None;
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    e2e_ops::register_ops(&mut config);
    let form = azul_appkit::form::form_from_env(FORM_VAR);
    // a phone's window draws under the system bars: the tab strip takes the status bar's place (`azul_appkit::shell`); a writing app's
    // ribbon band starts folded there, the page has the window (the chevron unfolds it, the choice holds for the session)
    let phone_at_start = azul_appkit::form::starts_as_phone(form, azul_appkit::form::touch_platform());
    let window = azul_appkit::shell::start_folded(
        azul_appkit::shell::for_the_phone(kit::window_options(&kit_ref, ui::layout, (1200.0, 760.0), (720.0, 480.0), jobs::on_startup)),
        phone_at_start,
    );

    let state = AppState {
        args,
        spelling: azul_appkit::spelling::create(&kit_ref),
        kit: kit_ref,
        importer: azul_importer::ui::Host::default(),
        drive,
        root,
        library: Library::default(),
        loaded: false,
        pending_open: Vec::new(),
        notice: String::new(),
        shared: azlin_together_ui::program::WithOthers::default(),
        query,
        open: None,
        nav: NavState {
            groups_open: nav::groups_at_start(phone_at_start),
            ..NavState::default()
        },
        editor: editor::state_for(&azul::widgets::RichTextDoc::create()),
        overlay,
        bar: azul_appkit::command_bar::BarState::default(),
        deferred: None,
        history: None,
        history_size: 0.0,
        settings,
        about_open: false,
        saving: BTreeSet::new(),
        unmarked: BTreeSet::new(),
        last_edit: None,
        around: None,
        behind_since: None,
        last_version: BTreeMap::new(),
        closing: false,
        close_refused: false,
        retry_at: None,
        scanning: 0,
        touched_since_scan: BTreeSet::new(),
        second_files_said: BTreeSet::new(),
        status: Status::Idle,
        form,
        phone: false,
        form_seen: Some(phone_at_start),
        sidebar: azul_appkit::form::initial_sidebar(form, azul_appkit::form::touch_platform(), false),
        sheet: None,
        ribbon_tab: 1,
        images: HashMap::new(),
        images_requested: BTreeSet::new(),
        running: 0,
        moving: 0,
    };
    azlin_app_identity::this_app!().create_app(RefAny::new(state), config).run(window);
}

/// The entry point of the Android build: the activity loads the library and this constructor starts the app (a phone has
/// no command line: the defaults, the data root in the app's own folder).
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    start(Args::default());
}

/// `Update::RefreshDom` when `changed`.
#[must_use]
pub fn refresh_if(changed: bool) -> Update {
    if changed {
        Update::RefreshDom
    } else {
        Update::DoNothing
    }
}

/// Runs `f` on the state with the app handle and the callback info.
pub fn with_state(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut AppState, &mut CallbackInfo, &RefAny) -> Update,
) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    f(&mut guard, info, &app)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values_of<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key| pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| (*v).to_string())
    }

    #[test]
    fn settings_round_trip_and_bad_values_keep_the_defaults() {
        let s = Settings {
            text_size: TextSize::Large,
            autosave_ms: 2000,
            version_minutes: 10,
        };
        let values = s.values();
        let pairs: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
        assert_eq!(Settings::from_values(values_of(&pairs)), s);
        let bad = Settings::from_values(values_of(&[("autosave_ms", "fast"), ("text_size", "huge")]));
        assert_eq!(bad, Settings::default());
        assert_eq!(
            Settings::from_values(values_of(&[("autosave_ms", "1")])).autosave_ms,
            100,
            "clamped"
        );
    }

    #[test]
    fn a_page_of_file_has_a_stable_id() {
        assert_eq!(ids::backstage_page("settings").as_str(), "__aznotes_backstage-settings");
    }
}

#[cfg(test)]
mod ids_tests;
