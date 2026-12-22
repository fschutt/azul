//! The app's state: the open decks and the one shown, the screen and view, the backstage page, the
//! canvas's zoom and its transient drawing (snap guides, marquee), the notes pane, the slide show in
//! flight; and the [`Command`]s the ribbon, the backstage, the sidebar, the menus and the keys run.

use std::{cell::Cell, collections::HashMap, path::PathBuf, sync::Arc, time::Instant};

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    image::ImageRef,
    option::OptionString,
    vec::MonitorVec,
    window::WindowFrame,
    widgets::{AdornerFrame, AdornerGuide, SidebarState},
};
use azul_appkit::{
    docs::{self, DocRow, DocSync},
    flow::Quick as TextTool,
    job::Board,
    l10n::{t, t_args, Arg},
};
use azul_storage::{Drive, LocalDrive};

use crate::{
    args::Args,
    editor::Editor,
    flow_ui::Reveal,
    flow_view::FlowSession,
    limits,
    opening::{Opening, Pictures},
    pane,
    model::{
        AnimationEffect, Background, Blank, ChartKind, Color, Deck, ImageFit, LayoutKind, ObjectKind, ShapeKind,
        ShowState, SlideSize, TransitionKind, ZOrder,
    },
    storage::DeckSummary,
    template_store::{Pick, TemplateSummary},
};

/// What the editor area shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    /// The deck as one flowing document (`flow_ui`): the view a presentation is written in.
    Flow,
    /// The rail, the slide, the notes.
    Slides,
    /// The slide sorter.
    Sorter,
    /// The notes page.
    NotesPage,
}

impl View {
    /// The view buttons of the Present tab, in order.
    pub const ALL: [View; 4] = [View::Flow, View::Slides, View::Sorter, View::NotesPage];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            View::Flow => "Flow",
            View::Slides => "Slides",
            View::Sorter => "Slide Sorter",
            View::NotesPage => "Notes Page",
        }
    }

    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            View::Flow => "article",
            View::Slides => "view_compact",
            View::Sorter => "grid_view",
            View::NotesPage => "sticky_note_2",
        }
    }

    #[must_use]
    pub fn index(self) -> usize {
        View::ALL.iter().position(|v| *v == self).unwrap_or(0)
    }
}

/// The backstage's pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackstagePage {
    Info,
    New,
    Open,
    Save,
    Export,
    /// The templates: a look with its layouts for the whole deck.
    Template,
    Close,
    Options,
    About,
}

impl BackstagePage {
    /// The navigation, top to bottom.
    pub const NAV: [BackstagePage; 9] = [
        BackstagePage::Info,
        BackstagePage::New,
        BackstagePage::Open,
        BackstagePage::Save,
        BackstagePage::Export,
        BackstagePage::Template,
        BackstagePage::Close,
        BackstagePage::Options,
        BackstagePage::About,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            BackstagePage::Info => "Info",
            BackstagePage::New => "New",
            BackstagePage::Open => "Open",
            BackstagePage::Save => "Save",
            BackstagePage::Export => "Export",
            BackstagePage::Template => "Template",
            BackstagePage::Close => "Close",
            BackstagePage::Options => "Options",
            BackstagePage::About => "About",
        }
    }

    /// The glyph of the page's row in the list of the File pages.
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            BackstagePage::Info => "info",
            BackstagePage::New => "note_add",
            BackstagePage::Open => "folder_open",
            BackstagePage::Save => "save",
            BackstagePage::Export => "ios_share",
            BackstagePage::Template => "dashboard_customize",
            BackstagePage::Close => "close",
            BackstagePage::Options => "settings",
            BackstagePage::About => "help",
        }
    }

    #[must_use]
    pub fn index(self) -> usize {
        BackstagePage::NAV.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// The window's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// The ribbon and a view.
    Editor,
    /// File: the backstage.
    Backstage,
    /// The slide show (the presenter view is a second window).
    Show,
}

/// Where a transition comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransitionFrom {
    /// The slide with this index.
    Slide(usize),
    /// A black screen (the editor's preview of the first slide's transition).
    Black,
}

/// A build or a transition playing, in the show or as the editor's preview
/// on the canvas. Every frame of it is the slide drawn at its progress: the
/// player's timer (`on_play_tick`) rebuilds the window until it is done.
#[derive(Debug, Clone)]
pub struct Play {
    /// The slide it plays on (its index).
    pub slide: usize,
    /// The elements whose build plays (empty for a transition).
    pub ids: Vec<u64>,
    /// A transition into `slide` from here.
    pub transition: Option<TransitionFrom>,
    pub started: Instant,
    pub duration_ms: u32,
    /// The id of the timer that plays it (`TimerId::id`): a timer finding
    /// another play in its place stops - every play has its own.
    pub timer: usize,
    /// How many frames were drawn while it played (`AZSHOW_PLAYED`).
    pub frames: Cell<u32>,
}

impl Play {
    /// A play on `slide` starting now (its timer is armed by `commands::armed`).
    #[must_use]
    pub fn new(slide: usize, ids: Vec<u64>, transition: Option<TransitionFrom>, duration_ms: u32) -> Self {
        Self {
            slide,
            ids,
            transition,
            started: Instant::now(),
            duration_ms,
            timer: 0,
            frames: Cell::new(0),
        }
    }

    /// 0..1, how far it has played.
    #[must_use]
    pub fn progress(&self) -> f32 {
        let ms = self.started.elapsed().as_secs_f32() * 1000.0;
        (ms / self.duration_ms.max(1) as f32).clamp(0.0, 1.0)
    }

    #[must_use]
    pub fn done(&self) -> bool {
        self.progress() >= 1.0
    }

    /// One more frame of it was drawn.
    pub fn count_frame(&self) {
        self.frames.set(self.frames.get().saturating_add(1));
    }
}

/// The payload of a play's timer: the app and the timer's own id.
pub struct PlayTick {
    pub app: RefAny,
    pub timer: usize,
}

/// The slide show in flight.
#[derive(Debug, Clone)]
pub struct ShowRuntime {
    pub state: ShowState,
    pub started: Instant,
    /// The presenter window is open.
    pub presenter: bool,
    pub play: Option<Play>,
    /// Digits typed for "number + Enter".
    pub typed: String,
    /// The view to go back to.
    pub return_view: View,
    /// The frame of the window before the show: a maximized window is maximized again.
    pub return_frame: WindowFrame,
}

/// Where the presenter view opens (PowerPoint's Slide Show > Monitors): on a
/// screen of its own when there is one, or on the monitor the user picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PresenterMonitor {
    #[default]
    Automatic,
    /// The monitor with this index (`Monitor::monitor_id.index`).
    Monitor(u32),
}

impl PresenterMonitor {
    /// The key of the choice in the kit's settings.json.
    pub const SETTING: &'static str = "presenter_monitor";

    /// The choice a settings value names: a monitor index, else automatic.
    #[must_use]
    pub fn parse(value: Option<&str>) -> Self {
        value
            .and_then(|v| v.trim().parse::<u32>().ok())
            .map_or(PresenterMonitor::Automatic, PresenterMonitor::Monitor)
    }

    /// The settings value of the choice.
    #[must_use]
    pub fn to_setting(self) -> String {
        match self {
            PresenterMonitor::Automatic => String::from("auto"),
            PresenterMonitor::Monitor(index) => index.to_string(),
        }
    }

    /// The monitor the presenter window opens on, among the connected
    /// `monitors` (their indices) while the show runs on `show`: the chosen
    /// one while it is connected, else the first one that is not the show's;
    /// `None` (the system's choice) with one screen.
    #[must_use]
    pub fn resolve(self, monitors: &[u32], show: Option<u32>) -> Option<u32> {
        if let PresenterMonitor::Monitor(index) = self {
            if monitors.contains(&index) {
                return Some(index);
            }
        }
        match show {
            Some(show) => monitors.iter().copied().find(|m| *m != show),
            None => monitors.get(1).copied(),
        }
    }

    /// The monitors a presenter view can open on, as `(index, label)`:
    /// "Monitor 1 (primary)", "Monitor 2: DELL U2720Q" (in the window's language).
    #[must_use]
    pub fn choices(monitors: &MonitorVec) -> Vec<(u32, String)> {
        monitors
            .as_ref()
            .iter()
            .enumerate()
            .map(|(n, m)| {
                let mut label = t_args("azshow-monitor", &[("n", Arg::from((n + 1).to_string()))]);
                if let OptionString::Some(name) = &m.monitor_name {
                    if !name.as_str().is_empty() {
                        label.push_str(": ");
                        label.push_str(name.as_str());
                    }
                }
                if m.is_primary_monitor {
                    label = t_args("azshow-monitor-primary", &[("monitor", Arg::from(label))]);
                }
                (m.monitor_id.index as u32, label)
            })
            .collect()
    }
}

/// Whether the presenter's window opens: on the monitor it has (`on`), or when nobody can say how many there are. With one screen it would
/// stand in front of the slides.
#[must_use]
pub const fn presenter_has_room(monitors: usize, on: Option<u32>) -> bool {
    monitors == 0 || on.is_some()
}

/// What an export writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    /// Every shown slide as a page of a PDF.
    Pdf,
    /// A copy of the deck as a `.show` file, which another AzShow opens.
    Deck,
    /// The deck as a PowerPoint file.
    Pptx,
    /// The deck as a folder with a Markdown file and its pictures.
    Markdown,
}

/// The layout a new slide gets from the ribbon's New Slide, from its key and from the rail's "+": one
/// place, so the three agree.
pub const NEW_SLIDE_LAYOUT: LayoutKind = LayoutKind::TitleAndContent;

/// The ribbon's tabs (keys of the resources): File shows the location of the deck, Home the three rows, the rest are bands.
pub static TABS: [&str; 5] = [
    "azshow-tab-file",
    "azshow-tab-home",
    "azshow-tab-insert",
    "azshow-tab-design",
    "azshow-tab-present",
];

/// The contextual tab that follows them while something is selected.
pub const FORMAT_TAB: &str = "azshow-tab-format";

/// The icons of the tabs, where a phone's pills are icons: the order of [`TABS`], the Format tab's
/// last.
pub static TAB_ICONS: [&str; 6] = ["folder", "home", "add_circle", "palette", "slideshow", "format_shapes"];

/// The tab the window starts on: Home, the three rows of the band.
pub const START_TAB: usize = 1;

/// One open deck: its editing session and what the app keeps of it beside the deck itself.
pub struct OpenDeck {
    /// The editing session: the deck, the slide on the canvas, the selection, the undo history.
    pub editor: Editor,
    /// The deck's pictures, decoded, by media key (a key is relative to the deck's folder, so two
    /// decks may use the same one).
    pub media: HashMap<String, ImageRef>,
    /// Collaboration is switched on for the deck (UI only until the sync kit exists).
    pub collab: bool,
    /// A write of the deck is on its way.
    pub saving: bool,
    /// Save was asked for while a write was on its way: the deck is written once more when that one has landed.
    pub save_again: bool,
    /// The last write of the deck failed.
    pub save_failed: bool,
    /// The deck closes as soon as its write has landed: on a full disk it stays, with everything in it.
    pub closing: bool,
    /// The write on its way came by itself (`commands::autosave`): nothing is said when it lands.
    pub autosaved: bool,
    /// The deck has a file: it was opened from one, or written once.
    pub written: bool,
    /// The window's view when the deck was last left (`AppState::show_deck` hands it back).
    pub view: View,
    /// The window's zoom when the deck was last left.
    pub zoom: Option<f32>,
    /// The number of the opening (`crate::opening`) whose whole file has not replaced this deck yet: the deck is the first slides of a
    /// PowerPoint file that is still being read. Such a deck is read-only, is not written, and counts as unchanged.
    pub opening: Option<u64>,
    /// The flow view's document of the deck, from the first time the flow is shown (`crate::flow_ui::prepare`).
    pub flow: Option<FlowSession>,
}

impl OpenDeck {
    /// An open deck, in the view a presentation is written in: `written` says its file exists already (it was read from it).
    #[must_use]
    pub fn new(deck: Deck, media: HashMap<String, ImageRef>, written: bool) -> Self {
        Self {
            editor: Editor::new(deck),
            media,
            collab: false,
            saving: false,
            save_again: false,
            save_failed: false,
            closing: false,
            autosaved: false,
            written,
            view: View::Flow,
            zoom: None,
            opening: None,
            flow: None,
        }
    }

    /// Whether the deck is the first slides of a file that is still opening: nothing may change it until the whole file replaces it
    /// (what is edited now would be lost at that moment, and what is written now would be a part of the file).
    #[must_use]
    pub const fn is_loading(&self) -> bool {
        self.opening.is_some()
    }

    /// Where the deck's save stands, as its pie in the sidebar says it.
    #[must_use]
    pub fn sync(&self) -> DocSync {
        DocSync::of(self.editor.dirty, self.saving, self.save_failed)
    }

    /// A deck nobody touched and nobody wrote (and no write is on its way, which a deck left with
    /// changes has): opening another deck replaces it rather than leaving an empty one behind.
    #[must_use]
    pub fn is_pristine(&self) -> bool {
        !self.written && !self.editor.dirty && !self.saving && !self.save_failed && !self.is_loading()
    }
}

/// Everything the app holds.
pub struct AppState {
    /// The open decks, in the order of the sidebar.
    pub open: Vec<OpenDeck>,
    /// Which of them the main view shows (an index into `open`).
    pub active: usize,
    pub screen: Screen,
    /// The shown deck's view.
    pub view: View,
    pub page: BackstagePage,
    pub ribbon_tab: usize,
    /// The shown deck's zoom in percent; `None` fits the slide to the room it has.
    pub zoom: Option<f32>,
    /// The zoom that fits the slide, as the last layout worked it out (the zoom buttons step from
    /// it).
    pub fit_percent: Cell<f32>,
    /// The notes pane was asked for: it holds the shown slide's notes while it is open.
    pub notes_open: bool,
    /// The size the person dragged the pane to, px (0: the default).
    pub notes_size: f32,
    /// The slide thumbnails stand beside (on a phone: under) the slide.
    pub thumbs: bool,
    /// The state of the sidebar: the rail (a phone starts there), expanded (a desktop starts so).
    pub sidebar: SidebarState,
    /// How many quick buttons the phone's rail left out the last time (said once per change).
    pub rail_note: azul_appkit::rail_budget_rules::RailNote,
    /// The form (phone or not) the sidebar's state and the thumbnails were last decided for (`shell::follow_form_factor`).
    pub form_seen: Option<bool>,
    /// Whether the last layout was a phone's (an event handler asks what the layout decided).
    pub phone: bool,
    /// The open deck whose action sheet shows (a phone's long press on its row).
    pub sheet_deck: Option<usize>,
    /// The list whose action sheet shows (a phone's "+", text or shape button, or the group icon of the rail).
    pub insert_sheet: Option<crate::insert::Overflow>,
    /// The name of the deck is a text field in the location now.
    pub renaming: bool,
    /// What the band's search line holds and where its last find was (the find pane has its own, `find`).
    pub search: crate::find::FindState,
    /// The state of the band's search and command bar.
    pub bar: azul_appkit::command_bar::BarState,
    /// What the field holds.
    pub rename_text: String,
    /// The section whose title is being typed in the row over the slides: the id of the slide it starts at (the slide may move or go
    /// while the title is typed; its place does not name it), and what is typed so far.
    pub renaming_section: Option<(u64, String)>,
    /// The snap guides of the drag in flight, handed back to the adorner.
    pub guides: Vec<AdornerGuide>,
    /// The marquee of the drag in flight.
    pub marquee: Option<AdornerFrame>,
    /// The decks File > Open lists.
    pub decks: Vec<DeckSummary>,
    /// The templates of the data folder, as File > Template lists them after the ones the app brings.
    pub templates: Vec<TemplateSummary>,
    /// The titles of the slides changed while the person types in the flow: the slide list is drawn again on the next tick.
    pub flow_titles: bool,
    /// The click in the flow that is being answered was a bubble's (`crate::flow_ui`).
    pub flow_bubble: bool,
    /// Where the flow scrolls to once its document is laid out again.
    /// The reveal that waits, the number of the layout it was asked in, and how often it is looked for yet.
    pub flow_reveal: Option<(Reveal, u64, u32)>,
    /// Where the caret was last in the flow: the block and the byte in its text.
    pub flow_caret: Option<(usize, usize)>,
    /// How often the window has been laid out.
    pub layouts: u64,
    /// The picture of the slide that waits for the slide to be in the window: the number of the layout it was asked in, the tries left.
    pub picture_waits: Option<(u64, u32)>,
    /// The id of the deck the flow is at (`crate::flow_ui::arrive`); `None` while something else is shown.
    pub flow_at: Option<String>,
    /// The object the picture that is being picked takes the place of; `None` for a picture of its own.
    pub replace_object: Option<u64>,
    /// What the system's clipboard held as text when an object was copied: something else there now was copied after the object.
    pub object_copied_over: Option<String>,
    /// File > New: the theme, its colour variant, the font scheme, the size.
    pub new_theme: usize,
    pub new_variant: usize,
    pub new_fonts: usize,
    pub new_size: SlideSize,
    pub show: Option<ShowRuntime>,
    /// `<data root>`: decks are under `<data root>/show/` (for the user's
    /// eyes: files go through `drive`).
    pub data_root: PathBuf,
    /// The ONE drive every storage job goes through - a `LocalDrive` on
    /// `data_root` today, an `S3Drive` later with no other change
    /// (DEDUP_OFFICE D21: a root path per job was an S3 blocker).
    pub drive: Arc<dyn Drive>,
    /// What the decks of the data folder were when the window last saw them: a save writes over nothing else.
    pub seen: Arc<azul_appkit::safe_write::Seen>,
    /// azlin-appkit's kit (settings, data root, shortcuts, About); `None` in
    /// the unit tests.
    pub kit: Option<RefAny>,
    /// The status bar's last message ("Saved", an error).
    pub message: String,
    /// Storage jobs in flight.
    pub busy: usize,
    pub args: Args,
    /// The DOM id (a text's editing host, a table's cell) that gets the
    /// focus after the next layout.
    pub focus_text: Option<String>,
    /// The editor's preview of the current slide's transition or a build,
    /// playing on the canvas (TRANSITIONS / ANIMATIONS > Preview, and a pick
    /// in their galleries).
    pub preview: Option<Play>,
    /// The Find / Replace pane, while it is open.
    pub find: Option<crate::find::FindState>,
    /// The window is asking "save changes?" (the close guard).
    pub asking_close: bool,
    /// Seconds since the decks with changes were last written by themselves.
    pub autosave_secs: u32,
    /// The window closes once every write in flight is done and nothing is left to write.
    pub close_after_save: bool,
    /// Where the presenter view opens (remembered in settings.json).
    pub presenter_monitor: PresenterMonitor,
    /// The frame the window goes back to after the last show.
    pub return_frame: WindowFrame,
    /// The jobs of the files that are opening: the status bar says "Opening ..." with the progress of the one in front, and Cancel stops it.
    pub board: Board,
    /// The PowerPoint files that are opening, each with its jobs and the first slides its deck shows meanwhile.
    pub opening: Vec<Opening>,
    /// The number the next opening takes.
    pub next_opening: u64,
    /// The pictures of decks that are not decoded yet, decoded a few at a time (`crate::opening`).
    pub pictures: Vec<Pictures>,
    /// The question "What is the password of this file?", while the dialog is open (`azul_appkit::office_password_ui`).
    pub password_ask: Option<azul_appkit::office_password::PasswordAsk>,
}

/// The notice is taken away by the kit's timer ([`azul_appkit::notice`]) after it has stood for its time.
impl azul_appkit::notice::NoticeHost for AppState {
    fn notice(&self) -> &str {
        &self.message
    }

    fn clear_notice(&mut self) {
        self.message.clear();
    }
}

impl azul_appkit::office_password_ui::PasswordHost for AppState {
    fn password_ask(&mut self) -> &mut Option<azul_appkit::office_password::PasswordAsk> {
        &mut self.password_ask
    }

    fn open_with(&mut self, info: &mut CallbackInfo, app: &RefAny, answer: azul_appkit::office_password::Answer) -> Update {
        crate::opening::reopen(self, info, app, answer)
    }

    fn cancelled(&mut self, _name: &str) -> Update {
        self.message = t(azul_appkit::job::Stop::Cancelled.key());
        Update::RefreshDom
    }
}

impl AppState {
    #[must_use]
    pub fn new(args: Args, data_root: PathBuf) -> Self {
        Self {
            open: Vec::new(),
            active: 0,
            screen: Screen::Editor,
            view: View::Flow,
            page: BackstagePage::New,
            ribbon_tab: START_TAB,
            zoom: None,
            fit_percent: Cell::new(100.0),
            notes_open: false,
            notes_size: 0.0,
            thumbs: true,
            sidebar: SidebarState::Rail,
            rail_note: azul_appkit::rail_budget_rules::RailNote::default(),
            form_seen: None,
            phone: false,
            sheet_deck: None,
            insert_sheet: None,
            renaming: false,
            search: crate::find::FindState::default(),
            bar: azul_appkit::command_bar::BarState::default(),
            rename_text: String::new(),
            renaming_section: None,
            guides: Vec::new(),
            marquee: None,
            decks: Vec::new(),
            templates: Vec::new(),
            flow_titles: false,
            flow_bubble: false,
            flow_reveal: None,
            layouts: 0,
            flow_caret: None,
            picture_waits: None,
            flow_at: None,
            replace_object: None,
            object_copied_over: None,
            new_theme: 1,
            new_variant: 0,
            new_fonts: 0,
            new_size: SlideSize::Wide,
            show: None,
            drive: Arc::new(LocalDrive::new(data_root.clone())),
            seen: Arc::default(),
            data_root,
            kit: None,
            message: String::new(),
            busy: 0,
            args,
            focus_text: None,
            preview: None,
            find: None,
            asking_close: false,
            close_after_save: false,
            autosave_secs: 0,
            presenter_monitor: PresenterMonitor::Automatic,
            return_frame: WindowFrame::Normal,
            board: Board::default(),
            opening: Vec::new(),
            next_opening: 0,
            pictures: Vec::new(),
            password_ask: None,
        }
    }

    /// Before the window is built: the Format tab goes with the object it was for, and the next object does not bring it back by itself.
    pub fn leave_format_tab(&mut self) {
        if self.ribbon_tab >= TABS.len() && self.editor().is_none_or(|ed| ed.selection.is_empty()) {
            self.ribbon_tab = START_TAB;
        }
    }

    /// Whether the deck `index` waits for its write to close and it landed: it goes now, unless it was edited again meanwhile.
    #[must_use]
    pub fn may_go(&self, index: usize) -> bool {
        self.open.get(index).is_some_and(|d| d.closing && !d.saving && !d.save_failed && !d.editor.dirty)
    }

    /// Whether the shown deck is the first slides of a file that is still opening: it is read-only (`crate::opening`).
    #[must_use]
    pub fn is_frozen(&self) -> bool {
        self.deck().is_some_and(OpenDeck::is_loading)
    }

    /// The deck the main view shows (`None`: nothing is open).
    #[must_use]
    pub fn deck(&self) -> Option<&OpenDeck> {
        self.open.get(self.active)
    }

    /// [`Self::deck`], to change it.
    pub fn deck_mut(&mut self) -> Option<&mut OpenDeck> {
        self.open.get_mut(self.active)
    }

    /// The editing session of the shown deck.
    #[must_use]
    pub fn editor(&self) -> Option<&Editor> {
        self.deck().map(|d| &d.editor)
    }

    /// [`Self::editor`], to change it.
    pub fn editor_mut(&mut self) -> Option<&mut Editor> {
        self.deck_mut().map(|d| &mut d.editor)
    }

    /// The index of the open deck with this id.
    #[must_use]
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.open.iter().position(|d| d.editor.deck.id == id)
    }

    /// A write is on its way for some deck.
    #[must_use]
    pub fn is_saving(&self) -> bool {
        self.open.iter().any(|d| d.saving)
    }

    /// Some open deck has changes its file does not (or its write is not answered yet): what the
    /// close guard asks about.
    #[must_use]
    pub fn any_dirty(&self) -> bool {
        self.open.iter().any(|d| d.editor.dirty || d.saving)
    }

    /// Where the save of open deck `index` stands, as its sidebar pie says it.
    #[must_use]
    pub fn sync_of(&self, index: usize) -> DocSync {
        self.open.get(index).map_or(DocSync::Saved, OpenDeck::sync)
    }

    /// The rows of the open decks for the sidebar (`docs::DocRow`), the shown one selected.
    #[must_use]
    pub fn doc_rows(&self) -> Vec<DocRow> {
        self.open
            .iter()
            .enumerate()
            .map(|(index, d)| DocRow {
                name: d.editor.deck.title.clone(),
                sync: d.sync(),
                collab: d.collab,
                selected: index == self.active,
            })
            .collect()
    }

    /// Whether one more deck may be opened: [`limits::MAX_OPEN_DECKS`] is the most.
    #[must_use]
    pub fn can_open_more(&self) -> bool {
        limits::can_open_more(self.open.len())
    }

    /// Whether the pane shows now (the notes were asked for, or a Find is open).
    #[must_use]
    pub fn pane_shown(&self) -> bool {
        pane::shown(self.notes_open, self.find.is_some(), self.view == View::NotesPage)
    }

    /// Whether the pane holds the notes field now.
    #[must_use]
    pub fn pane_holds_notes(&self) -> bool {
        pane::holds_notes(self.notes_open, self.view == View::NotesPage)
    }

    /// Makes open deck `index` the shown one: the window's view and zoom are kept for the deck it
    /// leaves and taken from the one it shows; what belongs to the deck left (a drag in flight, a
    /// preview, the text to focus, the place a Find stood at) is dropped.
    pub fn show_deck(&mut self, index: usize) {
        if index >= self.open.len() {
            return;
        }
        let (view, zoom) = (self.view, self.zoom);
        if let Some(left) = self.open.get_mut(self.active) {
            left.view = view;
            left.zoom = zoom;
        }
        self.active = index;
        let (view, zoom) = (self.open[index].view, self.open[index].zoom);
        self.view = view;
        self.zoom = zoom;
        self.forget_transients();
    }

    /// Takes open deck `index` out of the list; the one that takes the screen is the neighbour
    /// that slid into its place (`docs::active_after_close`). `None` for an index past the list.
    pub fn remove_deck(&mut self, index: usize) -> Option<OpenDeck> {
        if index >= self.open.len() {
            return None;
        }
        let before = self.open.len();
        let was_shown = index == self.active;
        let removed = self.open.remove(index);
        self.sheet_deck = None;
        match docs::active_after_close(before, self.active, index) {
            Some(active) => {
                self.active = active;
                if was_shown {
                    let (view, zoom) = (self.open[active].view, self.open[active].zoom);
                    self.view = view;
                    self.zoom = zoom;
                    self.forget_transients();
                }
            }
            None => {
                self.active = 0;
                self.view = View::Flow;
                self.zoom = None;
                self.forget_transients();
            }
        }
        Some(removed)
    }

    /// "Don't Save" in the close question: the decks with changes close without writing, their
    /// files keep what they had. The guard closes the window right after and judges that close by
    /// the DOM rebuilt from this state, so nothing may be left to save here.
    pub fn discard_dirty(&mut self) {
        let mut at = 0;
        while at < self.open.len() {
            if self.open[at].editor.dirty {
                let _ = self.remove_deck(at);
            } else {
                at += 1;
            }
        }
        self.asking_close = false;
    }

    /// What belongs to the shown deck's moment and not to the deck: the drag in flight, a preview
    /// playing, the text that gets the focus, where a Find stood.
    fn forget_transients(&mut self) {
        self.guides.clear();
        self.marquee = None;
        self.preview = None;
        self.focus_text = None;
        self.renaming = false;
        if let Some(find) = self.find.as_mut() {
            find.last = None;
            find.status.clear();
        }
    }

    /// The px per slide unit that fit the shown slide into `room` (the phone fits the width alone).
    #[must_use]
    pub fn fit_scale(&self, room: pane::Room, phone: bool) -> f32 {
        let (sw, sh) = self
            .editor()
            .map_or((1920.0, 1080.0), |e| (e.deck.size.width(), e.deck.size.height()));
        pane::fit_scale(room, sw, sh, phone)
    }

    /// The canvas's px per slide unit in `room`: the zoom, or the slide fitted into the room.
    #[must_use]
    pub fn canvas_scale(&self, room: pane::Room, phone: bool) -> f32 {
        match self.zoom {
            Some(percent) => pane::scale_of(percent),
            None => self.fit_scale(room, phone),
        }
    }

    /// The zoom the status bar's slider shows: the canvas's scale in whole percent.
    #[must_use]
    pub fn zoom_percent(&self, room: pane::Room, phone: bool) -> f32 {
        pane::percent_of(self.canvas_scale(room, phone))
    }
}

/// The zoom range in percent: what the zoom buttons reach and what the
/// status bar's slider spans.
pub const ZOOM_MIN: f32 = 10.0;
/// See [`ZOOM_MIN`].
pub const ZOOM_MAX: f32 = 400.0;

/// Everything the user can ask for, from the ribbon, the backstage, the sidebar, a context menu or
/// a key.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    // ---- file ----
    OpenBackstage(BackstagePage),
    CloseBackstage,
    NewDeck,
    NewTheme(usize),
    NewVariant(usize),
    NewFonts(usize),
    NewSize(SlideSize),
    OpenDeck(String),
    OpenSample,
    Save,
    ExportPdf,
    ExportImages,
    /// Asks where to put a PowerPoint copy of the shown deck (the system's save dialog).
    SaveCopyPptx,
    /// Closes the shown deck (written first when it has changes).
    CloseDeck,
    // ---- the open decks ----
    /// Shows open deck `index`.
    SwitchDeck(usize),
    /// Closes open deck `index` (written first when it has changes).
    CloseDeckAt(usize),
    /// Switches collaboration on or off for open deck `index` (UI only).
    Collab(usize, bool),
    /// Switches collaboration for the shown deck: on when it is off, off when it is on (the command `/collaboration`; UI only).
    ToggleCollab,
    /// Exports open deck `index`; it is shown first.
    ExportOf(usize, Export),
    /// Asks for a file to open as a new deck: `.show`, a PowerPoint file, Markdown.
    ImportDeck,
    /// The shown deck takes this template.
    TakeTemplate(Pick),
    /// Asks for a template file (`.azshowtpl`) to add to the templates.
    ImportTemplate,
    /// Writes the saved template with this id as a file.
    ExportTemplate(String),
    /// The shown deck takes this title (typed in the location).
    Rename(String),
    /// The section that starts at the slide with this id takes this title (typed in the row over the slides).
    RenameSection(u64, String),
    /// Opens a list of actions at the button that asked for it: a menu, on a phone an action sheet (`insert`).
    Overflow(crate::insert::Overflow),
    // ---- edit ----
    /// A tool of the text (azlin-appkit's `text_ribbon`): of the caret's text in the flow and in a box that is edited, of the chosen boxes
    /// as a whole otherwise.
    Text(TextTool),
    Duplicate,
    Delete,
    SelectAll,
    /// The Find / Replace pane (`true`: with the replace field).
    Find(bool),
    /// Leaves the text being edited (Escape).
    StopEditing,
    // ---- slides ----
    NewSlide(LayoutKind),
    Layout(LayoutKind),
    /// The shown slide takes the layout after its own (the rail's layout button).
    NextLayout,
    ResetSlide,
    AddSection,
    ToggleHidden,
    DuplicateSlides,
    DeleteSlides,
    // ---- the look of a text ----
    TextColor(Option<Color>),
    Font(Option<String>),
    // ---- drawing / insert ----
    Shape(ShapeKind),
    TextBox,
    Table,
    Chart(ChartKind),
    Video,
    Picture,
    Arrange(ZOrder),
    /// The selected pictures' fit (FORMAT > Picture).
    ImageFit(ImageFit),
    Group,
    Ungroup,
    Fill(Option<Color>),
    Outline(Option<Color>),
    // ---- design ----
    Theme(usize),
    /// The deck takes the theme after its own (the rail's theme colour button).
    NextTheme,
    Variant(usize),
    FontScheme(usize),
    SlideSize(SlideSize),
    Background(Option<Background>, bool),
    // ---- transitions / animations ----
    Transition(TransitionKind),
    TransitionDuration(i32),
    TransitionToAll,
    Animation(Option<AnimationEffect>),
    MoveAnimation(i32),
    /// TRANSITIONS > Preview: the current slide's transition on the canvas.
    PreviewTransition,
    /// ANIMATIONS > Preview: the selection's build (else the slide's first)
    /// on the canvas.
    PreviewBuild,
    // ---- slide show ----
    StartShow { from_current: bool },
    ShowNext,
    ShowPrev,
    ShowEnd,
    ShowBlank(Blank),
    ShowGoto(usize),
    // ---- view ----
    View(View),
    /// Slide `n` (0-based): scrolled to in the flow, on the canvas in any other view.
    GoToSlide(usize),
    /// The object with this id is selected in the flow and its options are shown (the Format tab).
    SelectObject(u64),
    /// The selected object becomes another kind of object where it stands; a picture is asked for with the file dialog.
    ObjectKind(ObjectKind),
    /// The object selected in the flow is shown on its slide.
    ShowOnSlide,
    /// The slide that holds the object with this id is shown (the label of a slide's shapes in the flow).
    ShowSlideOf(u64),
    /// The label of this setting of slide `n` (0-based) was chosen in the flow: the name of its section is typed, any other opens its tab.
    SlideSetting(usize, String),
    Zoom(i32),
    ZoomFit,
    /// Opens or closes the notes pane.
    ToggleNotes,
    /// Closes the pane: the notes and a Find.
    ClosePane,
    /// Shows or hides the slide thumbnails.
    ToggleThumbs,
    /// Says which slide is on the canvas and how many there are, in the status line (`/slide count`).
    SlideCount,
    RibbonTab(usize),
    /// Slide Show > Monitors: where the presenter view opens.
    PresenterMonitor(PresenterMonitor),
}

/// A button's payload: the app and the command it runs.
pub struct CommandData {
    pub app: RefAny,
    pub cmd: Command,
}

/// The payload of a control that runs `cmd` on `app`.
#[must_use]
pub fn command(app: &RefAny, cmd: Command) -> RefAny {
    RefAny::new(CommandData {
        app: app.clone(),
        cmd,
    })
}

#[cfg(test)]
#[path = "app_test.rs"]
mod app_test;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_presenter_view_opens_on_a_screen_of_its_own_or_on_the_chosen_one() {
        let auto = PresenterMonitor::Automatic;
        // The show on the primary (0): the presenter on the other screen.
        assert_eq!(auto.resolve(&[0, 1], Some(0)), Some(1));
        assert_eq!(auto.resolve(&[0, 1], Some(1)), Some(0));
        assert_eq!(auto.resolve(&[0, 1, 2], Some(1)), Some(0));
        // One screen: the system places it.
        assert_eq!(auto.resolve(&[0], Some(0)), None);
        assert_eq!(auto.resolve(&[], None), None);
        // The show's monitor unknown: the second screen, if any.
        assert_eq!(auto.resolve(&[0, 1], None), Some(1));
        // A chosen monitor wins while it is connected, even the show's own.
        let chosen = PresenterMonitor::Monitor(2);
        assert_eq!(chosen.resolve(&[0, 1, 2], Some(0)), Some(2));
        assert_eq!(PresenterMonitor::Monitor(0).resolve(&[0, 1], Some(0)), Some(0));
        // Unplugged: automatic again.
        assert_eq!(chosen.resolve(&[0, 1], Some(0)), Some(1));
        // The choice survives settings.json.
        for choice in [auto, chosen] {
            assert_eq!(PresenterMonitor::parse(Some(&choice.to_setting())), choice);
        }
        assert_eq!(PresenterMonitor::parse(None), auto);
        assert_eq!(PresenterMonitor::parse(Some("not a monitor")), auto);
    }

    #[test]
    fn the_views_and_pages_know_their_place() {
        assert_eq!(View::Sorter.index(), 2);
        assert_eq!(BackstagePage::Open.index(), 2);
        assert_eq!(BackstagePage::Template.index(), 5);
        assert_eq!(BackstagePage::NAV.len(), 9);
        assert_eq!(BackstagePage::About.label(), "About");
    }
}
