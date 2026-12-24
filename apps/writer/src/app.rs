//! The app's state and the commands its ribbon, backstage, sidebar, status bar and
//! keys run.

use std::path::PathBuf;

use azul::{
    callbacks::{CallbackInfo, RefAny, Update},
    font::FontCacheSnapshot,
    str::String as AzString,
    widgets::{RichTextCommand, SidebarState},
};
use azul_appkit::{
    docs::{self, DocRow, DocSync},
    flow_rules::Quick,
    job::{Board, JobId},
    safe_write::{Mark, Was},
};

use crate::{
    model::{DocumentModel, DocxOrigin},
    opening::Opening,
    storage::DocEntry,
};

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
    /// The spelling (azlin-appkit's `spelling`): the dictionaries, the marks under the words.
    pub(crate) spelling: RefAny,
    /// The text the marks belong to (`crate::spelling::follow`).
    pub(crate) looked: crate::spelling::Looked,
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
    /// Saves that wait for the one of the same document on its way: `(document id, the Markdown, what follows)`. Two writes of one file
    /// at the same time could land in the wrong order, and the older text would stay.
    pub queued_saves: Vec<(String, String, u64)>,
    /// The Word files of documents that were closed while their text was on its way (`None`: it is missing): a write that does not land brings
    /// the document back.
    pub closed_origins: std::collections::HashMap<String, Option<DocxOrigin>>,
    /// The same for where and when they became a version of their own (`DocumentModel::own`).
    pub closed_marks: std::collections::HashMap<String, String>,
    /// What the files of the same documents have, as long as the write has not landed.
    pub closed_files: std::collections::HashMap<String, ClosedFile>,
    /// Which text of several people the file of a document was written from (`crate::storage::with_text_mark`).
    pub text_marks: std::collections::HashMap<String, azlin_together_ui::TextMark>,
    /// The marks of the texts that are on their way to the files of documents.
    pub sent: std::collections::HashMap<String, Mark>,
    /// What the file of each document had when it was read or written the last time. A document that is not here has no file yet.
    pub on_disk: std::collections::HashMap<String, Mark>,
    /// The writes on their way that keep the Word file of a document beside it: the window waits for them.
    pub keeping: usize,
    /// What the Word file that is being saved to a place of the person's choice has less than the one it came from, as a sentence.
    pub exported_lost: String,
    /// The documents the person deleted in this session: a write that was on its way when the file went is taken back when it lands.
    pub deleted: Vec<String>,
    /// Ticks of the pagination timer since the documents were last written by themselves ([`autosave_due`]).
    pub autosave_ticks: u32,
    /// The sample document was made (`--sample`, once).
    pub sample_done: bool,
    /// The files named on the command line: they open like files the person picked, once the window is up (`crate::opening`).
    pub start_files: Vec<PathBuf>,
    /// The window closes once the save on the way is done.
    pub close_after_save: bool,
    /// The "Save changes?" question is showing.
    pub asking_close: bool,
    /// The "Delete the document?" question is showing.
    pub asking_delete: bool,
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
    /// The documents that are open with others, and the Share sheet (`crate::together`).
    pub shared: azlin_together_ui::program::WithOthers,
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
            spelling: azul_appkit::spelling::create(&kit),
            looked: crate::spelling::Looked::default(),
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
            queued_saves: Vec::new(),
            closed_origins: std::collections::HashMap::new(),
            closed_marks: std::collections::HashMap::new(),
            closed_files: std::collections::HashMap::new(),
            text_marks: std::collections::HashMap::new(),
            sent: std::collections::HashMap::new(),
            on_disk: std::collections::HashMap::new(),
            keeping: 0,
            exported_lost: String::new(),
            deleted: Vec::new(),
            autosave_ticks: 0,
            sample_done: false,
            start_files: Vec::new(),
            close_after_save: false,
            asking_close: false,
            asking_delete: false,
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
            shared: azlin_together_ui::program::WithOthers::default(),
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

    /// A save is on the way, or waits for one.
    #[must_use]
    pub fn is_saving(&self) -> bool {
        !self.pending_saves.is_empty() || !self.queued_saves.is_empty() || self.keeping > 0
    }

    /// What the app knows of the file of document `id`.
    #[must_use]
    pub fn known(&self, id: &str) -> Was {
        self.on_disk.get(id).cloned().map_or(Was::Absent, Was::Known)
    }

    /// How document `id`, which nobody writes together on this device, meets the text `file` that another device wrote into its file.
    pub fn meets(&self, id: &str, file: &str) -> Meets {
        let Some(doc) = self.doc_by_id(id) else {
            // (It was closed while its text was on its way.)
            let is_known = self.closed_files.get(id).is_some_and(|known| !known.text.is_empty() && known.text == file);
            return if is_known { Meets::SameText } else { Meets::Parts };
        };
        if doc.saved.is_empty() || doc.is_read_only() {
            Meets::Parts
        } else if doc.saved == file {
            Meets::SameText
        } else if doc.is_dirty() {
            Meets::Parts
        } else {
            Meets::Follows
        }
    }

    /// The file of document `id` was written by another device while `markdown` was on its way to it. The text of this device becomes a
    /// document of its own, with the id `new_id`; the other one keeps the file. Gives the title for the sentence, and `None` for a document
    /// that was deleted. The new document has changes, so the next write writes it.
    pub fn part_from_file(&mut self, id: &str, markdown: &str, new_id: &str) -> Option<String> {
        // the newest text: the document's own, or the one that waited for this write
        let queued = self.take_queued(id).map(|(_, text, _)| text);
        if self.deleted.iter().any(|gone| gone == id) {
            return None;
        }
        if self.index_of(id).is_none() {
            let doc = azul::widgets::RichTextDoc::create_from_markdown(queued.as_deref().unwrap_or(markdown));
            let mut model = DocumentModel::from_doc(id.to_string(), doc, String::new());
            self.give_origin_back(&mut model);
            self.open.push(model);
        }
        let doc = self.open.iter_mut().find(|d| d.id == id)?;
        doc.id = new_id.to_string();
        doc.saved = String::new();
        doc.save_failed = false;
        doc.mark_own(azul_appkit::own_version::mark_now());
        Some(doc.title())
    }

    /// Whether the write of `markdown` as document `id` has to wait for the write of that document on its way: it is kept, in place of
    /// one that waited already. A text that is on its way needs no second write.
    pub fn queue_save(&mut self, id: &str, markdown: &str, tag: u64) -> bool {
        let Some((_, on_its_way)) = self.pending_saves.iter().find(|(i, _)| i == id) else {
            return false;
        };
        let same = on_its_way == markdown;
        self.queued_saves.retain(|(i, ..)| i != id);
        if !same {
            self.queued_saves.push((id.to_string(), markdown.to_string(), tag));
        }
        true
    }

    /// The write of document `id` that waited, now that the one before it was answered.
    pub fn take_queued(&mut self, id: &str) -> Option<(String, String, u64)> {
        let at = self.queued_saves.iter().position(|(i, ..)| i == id)?;
        Some(self.queued_saves.remove(at))
    }

    /// The write of `markdown` as document `id` failed. A document that was closed while it was written is open again: the text is in no file.
    /// Not when a newer text waits (its own write answers for it), not for a document that was deleted, and not when the file has the text.
    pub fn keep_unwritten(&mut self, id: &str, markdown: &str) {
        let queued = self.queued_text(id).map(str::to_string);
        // The text that waits is the one the file had. This one may have reached the file all the same, so that the other one is new for it.
        if let Some(known) = self.closed_files.get_mut(id).filter(|known| queued.as_ref() == Some(&known.text) && known.text != markdown) {
            known.text.clear();
        }
        if queued.is_some() || self.index_of(id).is_some() || self.deleted.iter().any(|gone| gone == id) {
            return;
        }
        if self.had_nothing_new(id, markdown) {
            self.forget_closed(id);
            return;
        }
        let doc = azul::widgets::RichTextDoc::create_from_markdown(markdown);
        let mut model = DocumentModel::from_doc(id.to_string(), doc, String::new());
        self.give_origin_back(&mut model);
        self.open.push(model);
    }

    /// Whether document `id` was made from a Word file, here or not.
    #[must_use]
    pub fn is_from_word(&self, id: &str) -> bool {
        self.doc_by_id(id).map_or_else(|| self.closed_origins.contains_key(id), DocumentModel::is_from_word)
    }

    /// Where and when document `id` became this device's own version, for the last lines of its file.
    #[must_use]
    pub fn own_mark(&self, id: &str) -> Option<&str> {
        self.doc_by_id(id).map_or_else(|| self.closed_marks.get(id).map(String::as_str), DocumentModel::own_mark)
    }

    /// The document that was closed gets back what its file has, its Word file, and the mark of an own version.
    fn give_origin_back(&mut self, model: &mut DocumentModel) {
        if let Some(known) = self.closed_files.remove(&model.id) {
            match known.by {
                Writers::One => model.saved = known.text,
                // The others have the text already, and the mark is that of this text: what the file has is no older version to put it on top
                // of. (It has changes until a write lands.)
                Writers::Several => {}
            }
        }
        if let Some(origin) = self.closed_origins.remove(&model.id) {
            model.docx_missing = origin.is_none();
            model.docx_origin = origin;
        }
        if let Some(own) = self.closed_marks.remove(&model.id) {
            model.mark_own(own);
        }
    }

    /// Whether the write of `markdown`, the text of document `id`, which was closed, had nothing new for its file. (Its mark was new, or the
    /// Share sheet looked at the file.) This says nothing about a file that another device has written since: the text may be only here then.
    #[must_use]
    pub fn had_nothing_new(&self, id: &str, markdown: &str) -> bool {
        let known = self.closed_files.get(id).map(|known| known.text.as_str()).filter(|text| !text.is_empty());
        self.queued_text(id).is_none() && known == Some(markdown)
    }

    /// What was kept of document `id` when it was closed is not needed any more.
    pub fn forget_closed(&mut self, id: &str) {
        self.closed_origins.remove(id);
        self.closed_marks.remove(id);
        self.closed_files.remove(id);
    }

    /// The text of document `id` that waits for the write on its way.
    #[must_use]
    pub fn queued_text(&self, id: &str) -> Option<&str> {
        self.queued_saves.iter().find(|(i, ..)| i == id).map(|(_, text, _)| text.as_str())
    }

    /// The newest text of document `id` that is on its way to its file: what is in the file now is older.
    #[must_use]
    pub fn text_on_its_way(&self, id: &str) -> Option<&str> {
        self.queued_text(id).or_else(|| self.pending_saves.iter().find(|(i, _)| i == id).map(|(_, text)| text.as_str()))
    }

    /// Document `id` as it is on its way to its file, for a person who opens it again right after it was closed (`None`: it is not on its way,
    /// or it was deleted). It has changes until the write lands: the file may be another one by now.
    #[must_use]
    pub fn reopened(&mut self, id: &str) -> Option<DocumentModel> {
        if self.deleted.iter().any(|gone| gone == id) {
            return None;
        }
        let text = self.text_on_its_way(id)?.to_string();
        let doc = azul::widgets::RichTextDoc::create_from_markdown(text);
        let mut model = DocumentModel::from_doc(id.to_string(), doc, String::new());
        self.give_origin_back(&mut model);
        Some(model)
    }

    /// Whether the file of `doc` has another text than the window, also once the writes on their way have landed. (After an undo the window
    /// can have the text of the file again, while the one that was taken back is on its way there.)
    #[must_use]
    pub fn is_to_be_written(&self, doc: &DocumentModel) -> bool {
        match self.text_on_its_way(&doc.id) {
            Some(text) => !doc.is_read_only() && doc.markdown() != text,
            None => doc.is_dirty(),
        }
    }

    /// Some open document has changes that no file has and no write carries: what the close question is about. Changes that are being
    /// written only need the window to wait for them.
    #[must_use]
    pub fn has_unwritten_changes(&self) -> bool {
        self.open.iter().any(|doc| self.is_to_be_written(doc))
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
                name: doc.shown_title(),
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
        let open = std::mem::take(&mut self.open);
        self.open = open.into_iter().filter(|doc| !doc.is_dirty() && !self.is_to_be_written(doc)).collect();
        self.active = self.active.min(self.open.len().saturating_sub(1));
        self.asking_close = false;
    }

    /// The window's title: the document's, a star while unsaved.
    #[must_use]
    pub fn title(&self) -> String {
        match self.doc() {
            Some(doc) => format!(
                "{}{} - AzWriter",
                doc.shown_title(),
                if doc.is_dirty() { " *" } else { "" }
            ),
            None => "AzWriter".to_string(),
        }
    }
}

/// The file of a document that was closed while its text was on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedFile {
    /// The text that the file has. (Empty: there is none, or nobody knows.)
    pub text: String,
    /// Who wrote the text that is on its way.
    pub by: Writers,
}

/// Who writes in a document on this device.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writers {
    /// The person here.
    One,
    /// Others, too (`crate::together`): the mark of the text that is written is that of their text.
    Several,
}

/// What becomes of a document whose file another device wrote.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meets {
    /// The file has the text that is known here. New is only from which text it was made: another device opened it to others.
    SameText,
    /// Nobody changed the document here: it has the text of the file from now on.
    Follows,
    /// Both were changed: they are two documents.
    Parts,
}

/// Ticks of the pagination timer (400 ms each) the text rests before it is written: nobody waits for a write between two words.
pub const AUTOSAVE_REST_TICKS: u32 = 5;
/// The ticks between two writes of a text that rests, about 10 s.
pub const AUTOSAVE_TICKS: u32 = 25;
/// The ticks after which a text is written while the person goes on typing, about 30 s. A write that failed is tried again after them.
pub const AUTOSAVE_LATEST_TICKS: u32 = 75;

/// Whether the documents with changes are written now, without being asked: a crash or an empty battery then costs seconds of work and
/// not all of it. `since` are the ticks since the last time, `quiet` the ticks since the text last changed, `failed` says that the last
/// write of a document did not land.
#[must_use]
pub const fn autosave_due(since: u32, quiet: u32, failed: bool) -> bool {
    if since >= AUTOSAVE_LATEST_TICKS {
        return failed || quiet <= since;
    }
    !failed && since >= AUTOSAVE_TICKS && quiet <= since && quiet >= AUTOSAVE_REST_TICKS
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
    /// A command of the editor that is no tool of the kit's: a style, a family, a size, a table, a page break.
    Rich(RichTextCommand),
    /// A tool of the text (azlin-appkit's `text_ribbon`), wherever its button stands.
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
    /// Opens or closes the Share sheet of the shown document (the command `/collaboration`).
    ToggleCollab,
    /// Opens the Share sheet of open document `index`.
    Collab(usize),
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
    /// Asks whether to delete the shown document.
    DeleteDocument,
    /// Deletes the shown document's file (the document closes): the question was answered.
    DeleteConfirmed,
    CloseDocument,
    /// Opens the word count pane of the shown document.
    WordCount,
    /// Opens the small menu of the spelling: the check, the languages, their dictionaries.
    Spelling,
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
