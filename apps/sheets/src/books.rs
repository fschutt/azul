//! The open workbooks of AzSheets: several at once, the sidebar lists them, one is on screen.
//!
//! The workbook on screen lives in the fields of [`AppState`] (that is what the whole app reads and writes: the engine's sender, the
//! snapshot the grid draws, the selection, the zoom, the sheet, the document). A workbook that is open but not on screen is a
//! [`Book`] in `AppState::parked`: the same fields, parked. Showing another workbook SWAPS the two ([`AppState::show_book`]): nothing
//! is copied and nothing is rebuilt, the engine thread of each workbook keeps running, and every function of the app keeps working on
//! "the workbook on screen" without knowing there are others. An engine's reply names the workbook it is for (`ReplyMsg::book`): a
//! reply for a parked workbook is applied by swapping it in for that moment ([`AppState::with_book`]).
//!
//! `AppState::order` is the sidebar's order of the open workbooks (the ids; the one on screen is in it): a new workbook opens right
//! after the one that was shown ([`docs::insert_at`]), closing the shown one shows the one that slid into its place
//! ([`docs::active_after_close`]). At most [`MAX_BOOKS`] are open: each has an engine thread of its own.

use std::{
    collections::HashMap,
    sync::{mpsc::Sender, Arc},
};

use azul::widgets::CellGridView;
use azul_appkit::docs::{self, DocRow, DocSync};

use crate::{chart_history::History, charts::ChartSpec, conditional_panel::RuleText, page_layout::ViewMode, worker::EngineMsg, AppState, DocInfo, Pending, ViewCache};

/// The most renames (Save As) kept for the replies that are still on their way under an old id.
const MAX_RENAMES: usize = 32;

/// The most workbooks open at once. Each has an engine thread of its own (a 256 MB stack, reserved and used only as the workbook
/// needs it), and a person rarely works in more than a few spreadsheets at a time.
pub const MAX_BOOKS: usize = 8;

/// What belongs to ONE workbook while it is not the one on screen: the fields of [`AppState`] that are per workbook.
pub struct Book {
    /// Where messages to this workbook's engine go.
    pub engine: Option<Sender<EngineMsg>>,
    /// The newest reply applied.
    pub applied: u64,
    /// Messages sent to its engine, not yet answered.
    pub in_flight: usize,
    /// What those messages were for, by number.
    pub pending: HashMap<u64, Pending>,
    /// The snapshot its grid draws from.
    pub cache: Arc<ViewCache>,
    /// The sheet shown.
    pub sheet: u32,
    /// The grid's view: selection, scroll, edit.
    pub view: CellGridView,
    /// Percent.
    pub zoom: u32,
    pub show_headers: bool,
    /// The file id, the title, whether it changed since its last save.
    pub doc: DocInfo,
    /// The name box's text while typed in.
    pub name_box: Option<String>,
    /// A sheet being renamed.
    pub renaming: Option<(u32, String)>,
    /// The collaboration icon of its row (UI only).
    pub collab: bool,
    /// Its last save failed.
    pub save_failed: bool,
    /// Writes of it on their way.
    pub saving: usize,
    /// Nothing was ever typed in it and it is in no file: a new workbook replaces it instead of opening beside it.
    pub blank: bool,
    /// The number of the last message that changed it (a save covers the changes sent before it, not the ones after).
    pub last_change: u64,
    /// The number of the message whose write (Save, or the one that comes by itself) has its changes in the data folder.
    pub kept: u64,
    /// Its charts (saved in its sidecar).
    pub charts: Vec<ChartSpec>,
    /// The functions of its conditional formats (saved in its sidecar).
    pub rule_texts: Vec<RuleText>,
    /// The steps of Undo and Redo that concern its charts.
    pub chart_log: History,
    /// The chart whose view is open.
    pub chart_open: Option<u32>,
    /// What is typed in the title of the open chart's view.
    pub chart_title: Option<String>,
    /// The worksheet whose quick actions are open.
    pub sheet_menu: Option<u32>,
    /// How it is shown: the flow or the pages.
    pub view_mode: ViewMode,
}

impl Book {
    /// A workbook with nothing in it yet, on `engine`, under the file id `id`.
    #[must_use]
    pub fn new(engine: Option<Sender<EngineMsg>>, id: &str, title: &str) -> Self {
        Self {
            engine,
            applied: 0,
            in_flight: 0,
            pending: HashMap::new(),
            cache: Arc::new(ViewCache::default()),
            sheet: 0,
            view: CellGridView::create(),
            zoom: 100,
            show_headers: false,
            doc: DocInfo {
                id: id.to_string(),
                title: title.to_string(),
                dirty: false,
                origin: None,
                origin_seen: None,
            },
            name_box: None,
            renaming: None,
            collab: false,
            save_failed: false,
            saving: 0,
            blank: true,
            last_change: 0,
            kept: 0,
            charts: Vec::new(),
            rule_texts: Vec::new(),
            chart_log: History::default(),
            chart_open: None,
            chart_title: None,
            sheet_menu: None,
            view_mode: ViewMode::Flow,
        }
    }
}

impl AppState {
    /// Swaps the workbook on screen with `other`: afterwards the fields hold what `other` held and `other` holds what was on screen.
    fn swap_book(&mut self, other: &mut Book) {
        std::mem::swap(&mut self.engine, &mut other.engine);
        std::mem::swap(&mut self.applied, &mut other.applied);
        std::mem::swap(&mut self.in_flight, &mut other.in_flight);
        std::mem::swap(&mut self.pending, &mut other.pending);
        std::mem::swap(&mut self.cache, &mut other.cache);
        std::mem::swap(&mut self.sheet, &mut other.sheet);
        std::mem::swap(&mut self.view, &mut other.view);
        std::mem::swap(&mut self.zoom, &mut other.zoom);
        std::mem::swap(&mut self.show_headers, &mut other.show_headers);
        std::mem::swap(&mut self.doc, &mut other.doc);
        std::mem::swap(&mut self.name_box, &mut other.name_box);
        std::mem::swap(&mut self.renaming, &mut other.renaming);
        std::mem::swap(&mut self.collab, &mut other.collab);
        std::mem::swap(&mut self.save_failed, &mut other.save_failed);
        std::mem::swap(&mut self.saving, &mut other.saving);
        std::mem::swap(&mut self.blank, &mut other.blank);
        std::mem::swap(&mut self.last_change, &mut other.last_change);
        std::mem::swap(&mut self.kept, &mut other.kept);
        std::mem::swap(&mut self.charts, &mut other.charts);
        std::mem::swap(&mut self.rule_texts, &mut other.rule_texts);
        std::mem::swap(&mut self.chart_log, &mut other.chart_log);
        std::mem::swap(&mut self.chart_open, &mut other.chart_open);
        std::mem::swap(&mut self.chart_title, &mut other.chart_title);
        std::mem::swap(&mut self.sheet_menu, &mut other.sheet_menu);
        std::mem::swap(&mut self.view_mode, &mut other.view_mode);
    }

    /// The workbook `id` is open (on screen or parked).
    #[must_use]
    pub fn is_open(&self, id: &str) -> bool {
        self.doc.id == id || self.parked.iter().any(|b| b.doc.id == id)
    }

    /// How many workbooks are open.
    #[must_use]
    pub fn open_count(&self) -> usize {
        1 + self.parked.len()
    }

    /// Whether any open workbook has changes that are not written.
    #[must_use]
    pub fn any_dirty(&self) -> bool {
        self.doc.dirty || self.parked.iter().any(|b| b.doc.dirty)
    }

    /// The writes on their way, over every open workbook.
    #[must_use]
    pub fn saving_total(&self) -> usize {
        self.saving + self.parked.iter().map(|b| b.saving).sum::<usize>()
    }

    /// The ids of the open workbooks that have unwritten changes.
    #[must_use]
    pub fn dirty_ids(&self) -> Vec<String> {
        self.order
            .iter()
            .filter(|id| {
                if **id == self.doc.id {
                    self.doc.dirty
                } else {
                    self.parked.iter().any(|b| b.doc.id == **id && b.doc.dirty)
                }
            })
            .cloned()
            .collect()
    }

    /// The ids of the open workbooks with changes that are in no file of the data folder, and no write on its way.
    #[must_use]
    pub fn unkept_ids(&self) -> Vec<String> {
        let shown = (self.doc.dirty && self.last_change > self.kept && self.saving == 0).then(|| self.doc.id.clone());
        let parked = self.parked.iter().filter(|b| b.doc.dirty && b.last_change > b.kept && b.saving == 0).map(|b| b.doc.id.clone());
        shown.into_iter().chain(parked).collect()
    }

    /// The number of the newest message that changed one of the open workbooks.
    #[must_use]
    pub fn newest_change(&self) -> u64 {
        self.parked.iter().map(|b| b.last_change).fold(self.last_change, u64::max)
    }

    /// What the sidebar's row of workbook `id` says: its title, whether it has unwritten changes, the writes on their way, whether its
    /// last write failed, its collaboration icon. `None` when `id` is not open.
    fn facts_of(&self, id: &str) -> Option<(&str, bool, usize, bool, bool)> {
        if self.doc.id == id {
            return Some((self.doc.title.as_str(), self.doc.dirty, self.saving, self.save_failed, self.collab));
        }
        let book = self.parked.iter().find(|b| b.doc.id == id)?;
        Some((book.doc.title.as_str(), book.doc.dirty, book.saving, book.save_failed, book.collab))
    }

    /// The sidebar's rows: every open workbook in order, with its name, its save state and its collaboration icon; the one on screen
    /// is selected.
    #[must_use]
    pub fn doc_rows(&self) -> Vec<DocRow> {
        self.order
            .iter()
            .filter_map(|id| {
                let (title, dirty, saving, failed, collab) = self.facts_of(id)?;
                let mut row = DocRow::new(title);
                row.sync = DocSync::of(dirty, saving > 0, failed);
                row.collab = collab;
                row.selected = *id == self.doc.id;
                Some(row)
            })
            .collect()
    }

    /// The id of the workbook the sidebar's row `index` is for.
    #[must_use]
    pub fn id_at(&self, index: usize) -> Option<String> {
        self.order.get(index).cloned()
    }

    /// The position of the workbook on screen in the sidebar's order.
    #[must_use]
    pub fn shown_index(&self) -> usize {
        self.order.iter().position(|id| *id == self.doc.id).unwrap_or(0)
    }

    /// The title, the save state and the collaboration icon of workbook `id`, as its row says them.
    #[must_use]
    pub fn row_of(&self, id: &str) -> Option<(String, DocSync, bool)> {
        let (title, dirty, saving, failed, collab) = self.facts_of(id)?;
        Some((title.to_string(), DocSync::of(dirty, saving > 0, failed), collab))
    }

    /// Shows the parked workbook `id` (the one on screen is parked in its place). `false` when `id` is not parked (it is the one on
    /// screen, or it is not open).
    pub fn show_book(&mut self, id: &str) -> bool {
        let Some(at) = self.parked.iter().position(|b| b.doc.id == id) else {
            return false;
        };
        let mut book = self.parked.remove(at);
        self.swap_book(&mut book);
        // the one that was on screen takes the place of the one that came
        self.parked.insert(at, book);
        true
    }

    /// Runs `f` with the workbook `id` on screen, then puts things back as they were: for a reply that belongs to a parked workbook, or
    /// a save of one. `None` when `id` is not open.
    pub fn with_book<R>(&mut self, id: &str, f: impl FnOnce(&mut AppState) -> R) -> Option<R> {
        if self.doc.id == id {
            return Some(f(self));
        }
        let at = self.parked.iter().position(|b| b.doc.id == id)?;
        let mut book = self.parked.remove(at);
        self.swap_book(&mut book);
        let result = f(self);
        self.swap_book(&mut book);
        self.parked.insert(at, book);
        Some(result)
    }

    /// Makes room for a workbook about to be shown under the file id `id`. A blank workbook on screen (nothing typed, in no file) is
    /// replaced: it only takes the new id, and its engine is reused. Otherwise the workbook on screen is parked, the new one opens
    /// right after it in the sidebar's order and the fields start over on an engine `spawn` makes. `false`, with the reason in
    /// `message`, when [`MAX_BOOKS`] are open or the engine cannot start.
    pub fn make_room(&mut self, id: &str, spawn: impl FnOnce() -> std::io::Result<Sender<EngineMsg>>) -> bool {
        if self.blank {
            if let Some(slot) = self.order.iter_mut().find(|i| **i == self.doc.id) {
                *slot = id.to_string();
            } else {
                self.order.push(id.to_string());
            }
            self.doc.id = id.to_string();
            return true;
        }
        if self.open_count() >= MAX_BOOKS {
            self.message = azul_appkit::l10n::t_args(
                "azsheets-too-many-workbooks",
                &[("count", azul_appkit::l10n::Arg::from(MAX_BOOKS))],
            );
            return false;
        }
        let engine = match spawn() {
            Ok(tx) => Some(tx),
            Err(e) => {
                self.message = azul_appkit::l10n::t_args(
                    "azsheets-engine-start-failed",
                    &[("why", azul_appkit::l10n::Arg::from(e.to_string()))],
                );
                return false;
            }
        };
        let mut fresh = Book::new(engine, id, "");
        self.swap_book(&mut fresh);
        // `fresh` now holds the workbook that was on screen
        let after = self.order.iter().position(|i| *i == fresh.doc.id).unwrap_or(self.order.len().saturating_sub(1));
        self.parked.push(fresh);
        let at = docs::insert_at(self.order.len(), after);
        self.order.insert(at, id.to_string());
        true
    }

    /// Takes the workbook `id` out of the open ones (nothing is written: the caller saved it first when it had to). When it is on
    /// screen the workbook that slid into its place is shown. The id of the workbook shown afterwards; `None` when `id` was not open or
    /// it was the only one (the caller then starts a new blank workbook).
    pub fn drop_book(&mut self, id: &str) -> Option<String> {
        let closed_at = self.order.iter().position(|i| i == id)?;
        let shown_at = self.shown_index();
        let next_at = docs::active_after_close(self.order.len(), shown_at, closed_at)?;
        if self.doc.id == id {
            // the next one comes on screen, the closed one is the parked one now: it goes
            let next = self.order.get(if next_at >= closed_at { next_at + 1 } else { next_at })?.clone();
            self.show_book(&next);
            self.parked.retain(|b| b.doc.id != id);
        } else {
            self.parked.retain(|b| b.doc.id != id);
        }
        self.order.remove(closed_at);
        Some(self.doc.id.clone())
    }

    /// The workbook on screen gets the file id `new_id` (Save As): its row of the sidebar keeps its place, and a reply that was on its
    /// way under the old id still finds it ([`Self::current_id`]).
    pub fn rename_shown(&mut self, new_id: &str) {
        let old = std::mem::replace(&mut self.doc.id, new_id.to_string());
        if let Some(slot) = self.order.iter_mut().find(|i| **i == old) {
            *slot = new_id.to_string();
        }
        if self.renamed.len() >= MAX_RENAMES {
            self.renamed.remove(0);
        }
        self.renamed.push((old, new_id.to_string()));
    }

    /// The id workbook `id` has now: itself while it is open under that id, else the one a Save As gave it since (a reply carries the
    /// id its message was sent under).
    #[must_use]
    pub fn current_id(&self, id: &str) -> String {
        let mut id = id.to_string();
        for _ in 0..=MAX_RENAMES {
            if self.is_open(&id) {
                break;
            }
            match self.renamed.iter().rev().find(|(old, _)| *old == id) {
                Some((_, new)) => id = new.clone(),
                None => break,
            }
        }
        id
    }

    /// The id of the workbook the answer to message `seq` is for, sent under the id `sent`. An id a workbook gave up can be open again (the
    /// other device's workbook, opened from the list): the workbook that waits for the message has it then.
    #[must_use]
    pub fn book_of(&self, sent: &str, seq: u64) -> String {
        if self.renamed.iter().any(|(old, _)| old == sent) {
            if self.pending.contains_key(&seq) {
                return self.doc.id.clone();
            }
            if let Some(book) = self.parked.iter().find(|book| book.pending.contains_key(&seq)) {
                return book.doc.id.clone();
            }
        }
        self.current_id(sent)
    }

    /// The open workbook `id` was written under the id `own`, because another device changed its file: it has that id from now on, on screen
    /// or parked. What names it follows: a close that waits for its write, its action sheet, the cells copied in it.
    pub fn moved_to(&mut self, id: &str, own: &str) {
        if self.with_book(id, |s| s.rename_shown(own)).is_none() {
            return;
        }
        let copied = self.clipboard.as_mut().map(|clip| &mut clip.book);
        for name in self.closing.iter_mut().chain(self.sheet_book.as_mut()).chain(copied) {
            if name == id {
                *name = own.to_string();
            }
        }
    }

    /// The workbook on screen became this device's own version, titled `title`. Gives the title it had. One that got another title while its
    /// write was on the way keeps that one.
    pub fn take_own_title(&mut self, title: &str) -> String {
        let before = self.doc.title.clone();
        if azul_appkit::own_version::is_of(title, &before) {
            self.doc.title = title.to_string();
        }
        before
    }

    /// Switches the collaboration icon of the workbook on screen (the command `/collaboration`; UI only). Returns the new state.
    pub fn toggle_collab(&mut self) -> bool {
        self.collab = !self.collab;
        self.collab
    }

    /// Sets the collaboration icon of workbook `id` (UI only).
    pub fn set_collab(&mut self, id: &str, on: bool) {
        if self.doc.id == id {
            self.collab = on;
        } else if let Some(book) = self.parked.iter_mut().find(|b| b.doc.id == id) {
            book.collab = on;
        }
    }
}

#[cfg(test)]
#[path = "books_test.rs"]
mod books_test;
