//! The app's state and the commands its ribbon, backstage, sidebar, status bar and
//! keys run.

use std::path::PathBuf;

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    font::FontCacheSnapshot,
    str::String as AzString,
    widgets::{RichAlign, RichBlockKind, RichFormat, RichTextCommand, SidebarState},
};
use azul_appkit::{
    docs::{self, DocRow, DocSync},
    flow_rules::Quick,
    job::{Board, JobId},
};

use crate::{model::DocumentModel, opening::Opening, storage::DocEntry};

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// The sidebar, the ribbon, the text, the status bar.
    Editor,
    /// File's old pages (`...` of the location, "New or open"): the backstage.
    Backstage,
}

/// A page of the backstage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackstagePage {
    Info,
    New,
    Open,
    Save,
    Export,
    Close,
}

/// The backstage's pages in the navigation's order.
pub static BACKSTAGE_NAV: [BackstagePage; 6] = [
    BackstagePage::Info,
    BackstagePage::New,
    BackstagePage::Open,
    BackstagePage::Save,
    BackstagePage::Export,
    BackstagePage::Close,
];

impl BackstagePage {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            BackstagePage::Info => "azwriter-page-info",
            BackstagePage::New => "azwriter-page-new",
            BackstagePage::Open => "azwriter-page-open",
            BackstagePage::Save => "azwriter-page-save",
            BackstagePage::Export => "azwriter-page-export",
            BackstagePage::Close => "azwriter-page-close",
        }
    }

    #[must_use]
    pub fn index(self) -> usize {
        BACKSTAGE_NAV.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// How the document is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    /// The text FLOWS: one continuous column as wide as is comfortable, like a mobile Markdown
    /// editor. The default, and where a phone always starts.
    #[default]
    Flow,
    /// A4 sheets, as printed: the page layout (a View option). A phone shows them as a read-only
    /// preview scaled to its width; another window narrower than a sheet shows the flow instead.
    Pages,
}

/// Both views, in the order of the View tab and the status bar's switcher.
pub static VIEWS: [View; 2] = [View::Flow, View::Pages];

impl View {
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            View::Flow => "notes",
            View::Pages => "description",
        }
    }

    /// The other view: where a switch from this one goes.
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            View::Flow => View::Pages,
            View::Pages => View::Flow,
        }
    }

    #[must_use]
    pub fn index(self) -> usize {
        VIEWS.iter().position(|v| *v == self).unwrap_or(0)
    }
}

/// The zoom range of the status bar (percent).
pub const ZOOM_MIN: f32 = 50.0;
pub const ZOOM_MAX: f32 = 200.0;

/// The ribbon's tabs (keys of the resources): File shows the location, Home the three rows, the rest are bands.
pub static TABS: [&str; 5] = [
    "azwriter-tab-file",
    "azwriter-tab-home",
    "azwriter-tab-insert",
    "azwriter-tab-layout",
    "azwriter-tab-review",
];

/// The icons of the tabs, where a phone's pills are icons (the same order as [`TABS`]).
pub static TAB_ICONS: [&str; 5] = ["folder", "home", "add_circle", "view_quilt", "rate_review"];

/// The tab the window starts on: Home, the three rows of the band.
pub const START_TAB: usize = 1;

/// Everything AzWriter knows.
pub struct AppState {
    /// azlin-appkit's kit: settings, data root, the settings page.
    pub kit: RefAny,
    /// The data root (the bucket's root, later).
    pub data_root: PathBuf,
    pub screen: Screen,
    pub backstage: BackstagePage,
    pub ribbon_tab: usize,
    /// The open documents, in the order of the sidebar.
    pub open: Vec<DocumentModel>,
    /// Which of them the main view shows (an index into `open`).
    pub active: usize,
    /// The documents in the data tree (the backstage's Open page).
    pub docs: Vec<DocEntry>,
    /// The list was read at least once.
    pub listed: bool,
    /// The window's fonts, for the pagination thread (taken in `layout`).
    pub fonts: Option<FontCacheSnapshot>,
    /// What is typed in the band's search line.
    pub find: String,
    /// What is typed in the band's title line and not yet taken (Enter or leaving the line takes it).
    pub title_draft: Option<String>,
    /// What is typed in the band's first line (a page, a heading, a line) and not yet gone to.
    pub jump_draft: Option<String>,
    /// The match of the last search that the text shows, counted from 0 among the blocks that hold it.
    pub find_at: usize,
    /// The state of the band's search and command bar.
    pub bar: azul_appkit::command_bar::BarState,
    /// The block to scroll to the top of the text once the next layout stands.
    /// A switch between the flow and the page layout sets it (`place::reveal_later`), and the timer of the switch takes it.
    pub reveal_block: Option<usize>,
    /// Ticks of the pagination timer since the text last changed (`paginate::is_due`). While the text flows, its pages wait for a rest.
    pub quiet_ticks: u32,
    pub zoom_percent: f32,
    pub view: View,
    /// Whether the view a person chose last time (`pages::VIEW_KEY`, kept per device) was looked at: once, at the first layout, when
    /// the window's width is known; it is applied only to a window that holds a sheet.
    pub view_applied: bool,
    /// The state of the sidebar: the rail (a phone starts there), expanded (a desktop starts so).
    pub sidebar: SidebarState,
    /// How many quick buttons the phone's rail left out the last time (said once per change).
    pub rail_note: azul_appkit::rail_budget_rules::RailNote,
    /// Whether the last layout was a phone's (an event handler asks what the layout decided).
    pub phone: bool,
    /// The form (phone or not) the sidebar's state was last decided for: the rail on a phone, open on a desktop (`shell::follow_form_factor`).
    pub form_seen: Option<bool>,
    /// The open document whose action sheet shows (a phone's long press on its row).
    pub sheet_doc: Option<usize>,
    /// The phone's formatting menu is open (the "More" of the band's quadrant).
    pub format_menu: bool,
    /// The last notice for the user ("" = none).
    pub notice: String,
    /// The saves on the way: `(document id, the Markdown it writes)`; a
    /// document is clean at that text once its save answers.
    pub pending_saves: Vec<(String, String)>,
    /// The sample document was made (`--sample`, once).
    pub sample_done: bool,
    /// A file named on the command line: it opens like a file the person picked, once the window is up (`crate::opening`).
    pub start_file: Option<PathBuf>,
    /// The window closes once the save on the way is done.
    pub close_after_save: bool,
    /// The "Save changes?" question is showing.
    pub asking_close: bool,
    pub about_open: bool,
    /// Fill an empty data folder with the sample document (`--sample`).
    pub sample: bool,
    /// The text node of the word count behind line 1 of the band (rewritten in place while typing).
    pub word_count_marker: AzString,
    /// The word count pane is open (the `220W` behind line 1 opens it).
    pub words_open: bool,
    /// The size of the word count pane where the person left it (0: the widget's default).
    pub words_size: f32,
    /// The drawer of all styles is open (the seventh item of the Styles group).
    pub styles_open: bool,
    /// Where the person left the size of the drawer of all styles, px (0: the widget's default).
    pub styles_size: f32,
    /// The typography of the document's text (the Typography group and its drawer).
    pub typography: crate::ui_typography::Typography,
    /// The drawer of the typography is open.
    pub typography_open: bool,
    /// Where the person left the size of that drawer, px (0: the widget's default).
    pub typography_size: f32,
    /// The jobs of the files that are opening: the status bar says "Opening ..." with the progress of the one in front, and Cancel stops it.
    pub board: Board,
    /// The Word files that are opening, each with its jobs and the first page its document shows meanwhile.
    pub opening: Vec<Opening>,
    /// The number the next opening takes.
    pub next_opening: u64,
    /// The jobs that write Word files (`crate::exporting`), until their results arrive.
    pub exporting: Vec<JobId>,
    /// The question "What is the password of this file?", while the dialog is open (`azul_appkit::office_password_ui`).
    pub password_ask: Option<azul_appkit::office_password::PasswordAsk>,
}

impl azul_appkit::office_password_ui::PasswordHost for AppState {
    fn password_ask(&mut self) -> &mut Option<azul_appkit::office_password::PasswordAsk> {
        &mut self.password_ask
    }

    fn open_with(&mut self, info: &mut CallbackInfo, app: &RefAny, answer: azul_appkit::office_password::Answer) -> Update {
        crate::opening::reopen(self, info, app, answer)
    }

    fn cancelled(&mut self, _name: &str) -> Update {
        self.notice = azul_appkit::l10n::t(azul_appkit::job::Stop::Cancelled.key());
        Update::RefreshDom
    }
}

/// The notice is taken away by the kit's timer ([`azul_appkit::notice`]) after it has stood for its time.
impl azul_appkit::notice::NoticeHost for AppState {
    fn notice(&self) -> &str {
        &self.notice
    }

    fn clear_notice(&mut self) {
        self.notice.clear();
    }
}

impl AppState {
    /// A fresh state for the kit's data root, no document open yet.
    #[must_use]
    pub fn new(kit: RefAny, data_root: PathBuf, sample: bool) -> Self {
        Self {
            kit,
            data_root,
            screen: Screen::Editor,
            backstage: BackstagePage::Info,
            ribbon_tab: START_TAB,
            open: Vec::new(),
            active: 0,
            docs: Vec::new(),
            listed: false,
            fonts: None,
            find: String::new(),
            title_draft: None,
            jump_draft: None,
            find_at: 0,
            bar: azul_appkit::command_bar::BarState::default(),
            reveal_block: None,
            quiet_ticks: 0,
            zoom_percent: 100.0,
            view: View::Flow,
            view_applied: false,
            sidebar: SidebarState::Rail,
            rail_note: azul_appkit::rail_budget_rules::RailNote::default(),
            phone: false,
            form_seen: None,
            sheet_doc: None,
            format_menu: false,
            notice: String::new(),
            pending_saves: Vec::new(),
            sample_done: false,
            start_file: None,
            close_after_save: false,
            asking_close: false,
            about_open: false,
            sample,
            word_count_marker: azul::uuid::Uuid::short(),
            words_open: false,
            words_size: 0.0,
            styles_open: false,
            styles_size: 0.0,
            typography: crate::ui_typography::Typography::default(),
            typography_open: false,
            typography_size: 0.0,
            board: Board::default(),
            opening: Vec::new(),
            next_opening: 0,
            exporting: Vec::new(),
            password_ask: None,
        }
    }

    /// The document the main view shows (`None`: nothing is open).
    #[must_use]
    pub fn doc(&self) -> Option<&DocumentModel> {
        self.open.get(self.active)
    }

    /// [`Self::doc`], to change it.
    pub fn doc_mut(&mut self) -> Option<&mut DocumentModel> {
        self.open.get_mut(self.active)
    }

    /// The open document with this id.
    #[must_use]
    pub fn doc_by_id(&self, id: &str) -> Option<&DocumentModel> {
        self.open.iter().find(|d| d.id == id)
    }

    /// The index of the open document with this id.
    #[must_use]
    pub fn index_of(&self, id: &str) -> Option<usize> {
        self.open.iter().position(|d| d.id == id)
    }

    /// A save is on the way.
    #[must_use]
    pub fn is_saving(&self) -> bool {
        !self.pending_saves.is_empty()
    }

    /// A save of document `id` is on the way.
    #[must_use]
    pub fn is_saving_doc(&self, id: &str) -> bool {
        self.pending_saves.iter().any(|(i, _)| i == id)
    }

    /// The shown document has changes its file does not.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.doc().is_some_and(DocumentModel::is_dirty)
    }

    /// Some open document has changes its file does not (what the close guard asks about).
    #[must_use]
    pub fn any_dirty(&self) -> bool {
        self.open.iter().any(DocumentModel::is_dirty)
    }

    /// Where the save of open document `index` stands, as its sidebar pie says it.
    #[must_use]
    pub fn sync_of(&self, index: usize) -> DocSync {
        match self.open.get(index) {
            Some(doc) => DocSync::of(doc.is_dirty(), self.is_saving_doc(&doc.id), doc.save_failed),
            None => DocSync::Saved,
        }
    }

    /// The rows of the open documents for the sidebar (`docs::DocRow`), the shown one selected.
    #[must_use]
    pub fn doc_rows(&self) -> Vec<DocRow> {
        self.open
            .iter()
            .enumerate()
            .map(|(index, doc)| DocRow {
                name: doc.title(),
                sync: self.sync_of(index),
                collab: doc.collab,
                selected: index == self.active,
            })
            .collect()
    }

    /// Whether one more document may be opened: [`docs::MAX_OPEN_DOCS`] is the most.
    #[must_use]
    pub fn can_open_more(&self) -> bool {
        self.open.len() < docs::MAX_OPEN_DOCS
    }

    /// Forgets what is typed in the band's title line and first line and not yet taken: the shown document is another one, and
    /// the line was typed for the one before (it would otherwise show there, and a leave of the line would rename it).
    pub fn drop_drafts(&mut self) {
        self.title_draft = None;
        self.jump_draft = None;
    }

    /// "Don't Save" in the close question: the documents with changes close without
    /// writing, their files keep what they had. The guard closes the window
    /// right after and judges that close by the DOM rebuilt from this
    /// state, so nothing may be left to save here.
    pub fn discard_document(&mut self) {
        self.open.retain(|d| !d.is_dirty());
        self.active = self.active.min(self.open.len().saturating_sub(1));
        self.asking_close = false;
    }

    /// The window's title: the document's, a star while unsaved.
    #[must_use]
    pub fn title(&self) -> String {
        match self.doc() {
            Some(doc) => format!(
                "{}{} - AzWriter",
                doc.title(),
                if doc.is_dirty() { " *" } else { "" }
            ),
            None => "AzWriter".to_string(),
        }
    }
}

/// What an export writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    /// The pages as a PDF.
    Pdf,
    /// The text as Markdown.
    Markdown,
    /// The document as a Word file.
    Word,
}

/// What a button, a key, a menu or the sidebar asks of the app.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// A command of the shared editor on the shown document (formats,
    /// block kinds, alignment, lists, undo / redo, inserts).
    Rich(RichTextCommand),
    /// A formatting button of the sidebar's rail.
    Quick(Quick),
    RibbonTab(usize),
    OpenBackstage(BackstagePage),
    CloseBackstage,
    NewDocument,
    /// Renames the shown document: the text of its first heading becomes this.
    SetTitle(String),
    /// Goes to the page, heading or line this text names (`crate::jump`).
    Jump(String),
    /// Shows open document `index`.
    Switch(usize),
    /// Closes open document `index` (saved first when it has changes).
    Close(usize),
    /// Switches collaboration for the shown document: on when it is off, off when it is on (the command `/collaboration`; UI only).
    ToggleCollab,
    /// Switches collaboration on or off for open document `index` (UI only).
    Collab(usize, bool),
    /// Opens the document at this index of the backstage's list.
    OpenDocument(usize),
    /// Asks for a Markdown or Word file to import as a new document.
    Import,
    Save,
    ExportPdf,
    ExportMarkdown,
    ExportWord,
    /// Asks where to put a Word copy of the shown document (the system's save dialog).
    SaveCopyWord,
    /// Exports open document `index` (the document's row of the sidebar: it is shown first, the pages are laid out for the shown one).
    ExportOf(usize, Export),
    /// Deletes the shown document's file (the document closes).
    DeleteDocument,
    CloseDocument,
    /// Opens the word count pane of the shown document.
    WordCount,
    /// Opens the phone's formatting menu (the "More" of the band's quadrant).
    FormatMenu,
    /// Opens the drawer of all styles (the Styles group's seventh item).
    StylesPane,
    /// Opens the drawer of the typography (the Typography group's More).
    TypographyPane,
    /// The zoom by this many percent.
    Zoom(i32),
    View(View),
    About,
    Settings,
}

impl Command {
    /// The editor's format toggle.
    #[must_use]
    pub fn format(format: RichFormat) -> Self {
        Command::Rich(RichTextCommand::ToggleFormat(format))
    }

    /// The editor's block kind.
    #[must_use]
    pub fn kind(kind: RichBlockKind) -> Self {
        Command::Rich(RichTextCommand::ToggleKind(kind))
    }

    /// The editor's alignment.
    #[must_use]
    pub fn align(align: RichAlign) -> Self {
        Command::Rich(RichTextCommand::SetAlign(align))
    }
}

/// The payload of a button that runs `cmd`.
pub struct CommandRef {
    pub app: RefAny,
    pub cmd: Command,
}

/// The `RefAny` a button carries to run `cmd` on `app`.
#[must_use]
pub fn command(app: &RefAny, cmd: Command) -> RefAny {
    RefAny::new(CommandRef {
        app: app.clone(),
        cmd,
    })
}

#[cfg(test)]
#[path = "app_test.rs"]
mod app_test;
