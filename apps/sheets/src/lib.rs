//! AzSheets: a spreadsheet on the public azul API: the ribbon (FILE opens
//! the File pages inside the frame, in place of the grid: Info / New / Open /
//! Save / Save As / Export / Close / Options / About; HOME, INSERT,
//! FORMULAS, DATA, VIEW), the formula bar (the name box, fx and the cell's formula with
//! function autocomplete) and the CellGrid widget. The sheets are in the
//! sidebar (a pen on each row opens its quick actions); the only footer is
//! a thin message bar that exists while the app has something to say.
//!
//! THE ENGINE is IronCalc behind the `SheetEngine` trait (`engine.rs`), on
//! its own thread with a 256 MB stack (`worker.rs`: IronCalc evaluates
//! recursively and a ~3000-cell dependency chain overflows a normal stack).
//! The UI talks to it by MESSAGES: a callback sends an `EngineMsg` (the
//! command plus the window it wants to see) and starts one short azul
//! `Thread` that waits for the `Reply` and writes it back; the UI thread
//! never blocks. Every reply carries a `Snapshot` of the window (the cells
//! in view with their text, input and style, widths, heights, frozen
//! panes, the selection's statistics), which the grid's data and style
//! callbacks read.
//!
//! FILES (the S3 split): a workbook is `sheets/<uuid>.xlsx` plus
//! `sheets/<uuid>.json` (title, zoom, sheet, cursor) in the data folder,
//! written and read through the app's ONE azlin-storage `Drive` (a
//! `LocalDrive` on azlin-appkit's data root: `--data-dir`, `AZLIN_DATA`, the
//! user's data folder) from an azul `Thread`. Exports go to
//! `sheets/exports/` through the same drive.
//!
//! On stdout, for scripts: `AZSHEETS_READY`, `AZSHEETS_REPLY <seq> ok|err`,
//! `AZSHEETS_CELL <A1> <shown text>` (the active cell after a reply),
//! `AZSHEETS_STATS count=<n> sum=<s>`, `AZSHEETS_FROZEN <rows> <columns>`,
//! `AZSHEETS_SAVED <id>`, `AZSHEETS_OPENED <id>`, `AZSHEETS_EXPORTED <path>`,
//! `AZSHEETS_SHEETS <name>,..`, `AZSHEETS_DOC <title>` (the title of the workbook `start()` made
//! before a window existed, told once the window is up: a phone's output is not read earlier).

pub mod args;
pub mod autosave;
pub mod books;
mod cell_styles;
pub mod chart_data;
pub mod chart_history;
pub mod charts;
pub mod clip;
pub mod conditional_panel;
pub mod csv_tsv;
mod desk;
pub mod engine;
pub mod easy;
pub mod fake_engine;
pub mod format_cells;
mod format_dialog;
pub mod functions;
pub mod ids;
pub mod ironcalc_engine;
pub mod lossless;
pub mod limits;
mod l10n;
#[cfg(test)]
mod l10n_tests;
pub mod model;
pub mod ops;
pub mod page_layout;
pub mod refs;
pub mod sample;
mod sample_de;
pub mod storage;
mod ui_band;
mod ui_chart;
mod ui_commands;
mod ui_frame;
mod ui_location;
mod ui_pages;
mod ui_pane;
mod ui_sheet;
mod ui_sidebar;
mod ui_styles;
mod ui_worksheet;
mod unlock;
pub mod undo_groups;
pub mod worker;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        mpsc::{Receiver, Sender},
        Arc, Mutex, PoisonError,
    },
    time::Instant,
};

use azul::{
    callbacks::{
        ButtonOnClickCallbackType,
        CellGridDataSourceCallbackType, CellGridOnEventCallbackType,
        CellGridStyleSourceCallbackType, RibbonOnTabClickCallbackType,
        CloseGuardOnEventCallbackType,
        StandardDialogOnEventCallbackType, TimerCallbackInfo, TimerCallbackReturn,
        TextInputOnTextInputCallbackType, TextInputOnVirtualKeyDownCallbackType,
    },
    dialog::{FileDialog, FileOpenResult},
    dom::{AccessibilityInfo, AccessibilityRole, AttributeType, ClipboardContent, LifecycleEvent, VirtualKeyCode},
    option::{OptionColorU, OptionFileTypeList, OptionLifecycleEvent, OptionString},
    pdf::Pdf,
    prelude::*,
    shells::{ShellThemeAccent, ShellThemeScope},
    str::String as AzString,
    task::{Timer, TimerId},
    time::{Duration as AzDuration, SystemTimeDiff},
    vec::{CellGridRangeVec, CellGridSizeVec, StringVec, StyledTextRunVec},
    widgets::{
        AboutDialog, Button, CellGrid, CellGridCell,
        CloseGuardEvent, CloseGuardEventKind,
        CellGridCellKind, CellGridCellRef, CellGridCellStyle, CellGridEditMode, CellGridEvent,
        CellGridEventKind, CellGridHorizontalAlign, CellGridRange, CellGridSize,
        CellGridVerticalAlign, CellGridView, OnTextInputReturn, Ribbon,
        RibbonGroup, RibbonItem, RibbonTab,
        FindReplaceDialog, SidebarState, StandardDialogEvent, StandardDialogEventKind, StatusBarSegment,
        TextInput, TextInputState,
        TextInputValid,
    },
};
use azul_appkit::{
    file_pages::{self, actions, line, FileRow},
    pages_view::{found_pages, pages_view, Page, SETTINGS_TERMS},
    home_band::{Binding, HomeBand, Row},
    job::{Board, JobId, Outcome, Stop, Token},
    job_ui,
    l10n::{label, t, t_args, t_text, Arg, Phrase, Text},
    own_version::without_mark,
    ribbon::{column, group, icon_button, large, large_toggle, row, small, toggle, RibbonCommand},
    safe_write::{write_new, Landed, Seen},
    shell,
    ui as kit, AboutInfo, Shortcut,
};
use azul_storage::{file_name::FileName, local::LocalDrive, Drive};

pub use crate::args::Args;
use crate::{
    engine::{
        BorderPreset, CellAddr, CellArea, CellStyle, HAlign, SheetInfo, StylePatch, VAlign,
        LAST_COLUMN, LAST_ROW,
    },
    ironcalc_engine::IronCalcEngine,
    storage::Sidecar,
    worker::{Command, EngineMsg, Reply, Snapshot, ValueKind, ViewRequest},
};

/// The least px the chrome above the grid takes (the tab strip, the ribbon's band and the formula line: measured 136 px on a desktop of
/// 1280 x 800, more on a phone). There is no sheet tab strip and no status bar under the grid. The rest of the window is the grid's
/// viewport; the viewport is never smaller than the room the grid has (rows the grid shows beyond the viewport are fetched too, and a
/// viewport that is too small leaves the row numbers and the cells short of the bottom), so this is a floor and not an estimate.
const CHROME_HEIGHT: f32 = 120.0;
/// The suggestions the formula bar offers at most.
const SUGGESTIONS: usize = 6;
/// The height of the row of suggestions, px: the card of a formula stands under it.
const SUGGESTIONS_ROW_PX: u32 = 32;

// ==== The app's facts (azlin-appkit) ====

/// What the About box and the settings page say.
pub const ABOUT: AboutInfo = AboutInfo {
    name: "AzSheets",
    version: env!("CARGO_PKG_VERSION"),
    summary: "A spreadsheet: workbooks as .xlsx files, IronCalc as the engine on its own thread, \
              the CellGrid widget as the sheet. Part of the Azlin apps, built with azul.",
    license: "MIT",
    app_folder: storage::DIR,
};

/// The keys AzSheets answers, as the settings page lists them (`Mod` = Cmd
/// on macOS, Ctrl elsewhere). The window's and the grid's handlers are the
/// ones that act; this table is what they do.
pub static SHORTCUTS: [Shortcut; 25] = [
    Shortcut::new("azsheets-shortcuts-file", "Mod+S", "azsheets-shortcut-save"),
    Shortcut::new("azsheets-shortcuts-file", "Mod+O", "azsheets-open-workbook"),
    Shortcut::new("azsheets-shortcuts-file", "Mod+N", "azsheets-shortcut-new"),
    Shortcut::new("azsheets-shortcuts-file", "Mod+W", "azsheets-shortcut-close-workbook"),
    Shortcut::new("azsheets-shortcuts-edit", "Mod+Z", "azsheets-undo"),
    Shortcut::new("azsheets-shortcuts-edit", "Mod+Y / Mod+Shift+Z", "azsheets-redo"),
    Shortcut::new("azsheets-shortcuts-edit", "Mod+C / Mod+X / Mod+V", "azsheets-shortcut-clipboard"),
    Shortcut::new("azsheets-shortcuts-edit", "Delete", "azsheets-shortcut-clear"),
    Shortcut::new("azsheets-shortcuts-edit", "Mod+F / Mod+H", "azsheets-shortcut-find"),
    Shortcut::new("azsheets-shortcuts-format", "Mod+B / Mod+I / Mod+U", "azsheets-shortcut-font"),
    Shortcut::new("azsheets-shortcuts-format", "Mod+1", "azsheets-format-cells"),
    Shortcut::new("azsheets-shortcuts-cells", "F2", "azsheets-shortcut-edit-cell"),
    Shortcut::new("azsheets-shortcuts-cells", "F4", "azsheets-shortcut-cycle-reference"),
    Shortcut::new("azsheets-shortcuts-cells", "Enter / Tab", "azsheets-shortcut-commit"),
    Shortcut::new("azsheets-shortcuts-cells", "Escape", "azsheets-shortcut-cancel-edit"),
    Shortcut::new("azsheets-shortcuts-move", "Arrows", "azsheets-shortcut-move-cursor"),
    Shortcut::new("azsheets-shortcuts-move", "Mod+Arrows", "azsheets-shortcut-data-edge"),
    Shortcut::new("azsheets-shortcuts-move", "Shift+Arrows", "azsheets-shortcut-extend"),
    Shortcut::new("azsheets-shortcuts-move", "Mod+Home / Mod+End", "azsheets-shortcut-first-last"),
    Shortcut::new("azsheets-shortcuts-move", "PageUp / PageDown", "azsheets-shortcut-screen"),
    Shortcut::new("azsheets-shortcuts-select", "Mod+A", "azsheets-shortcut-select-sheet"),
    Shortcut::new("azsheets-shortcuts-sheets", "Mod+PageDown / Mod+PageUp", "azsheets-shortcut-next-sheet"),
    Shortcut::new("azsheets-shortcuts-sheets", "Shift+F10", "azsheets-shortcut-sheet-menu"),
    Shortcut::new("azsheets-shortcuts-select", "Shift+Space / Ctrl+Space", "azsheets-shortcut-select-row-column"),
    Shortcut::new("azsheets-shortcuts-formulas", "F9", "azsheets-shortcut-calculate"),
];

// ==== The state ====

/// Which screen the window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Workbook,
    Backstage,
}

/// The backstage's panes, in the nav's order: identifiers (what the code matches), shown as
/// `azsheets-backstage-<name>` ([`backstage_word`]).
pub const BACKSTAGE_ITEMS: [&str; 9] = [
    "Info", "New", "Open", "Save", "Save As", "Export", "Close", "Options", "About",
];
/// "Options" in [`BACKSTAGE_ITEMS`].
pub const OPTIONS_PANE: usize = 7;

/// The tab the window starts on: Home, the three rows of the band.
const START_TAB: usize = 1;

/// A side panel over the grid's right edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    None,
    /// Insert Function: the catalogue by category.
    Functions,
    /// The Name Manager.
    Names,
    /// Find.
    Find,
    /// The view of the open chart: the drawer of a phone (a desktop shows it in the sidebar).
    Chart,
    /// Conditional Formatting: add a rule to the selection, clear, list.
    Conditional,
    /// All the cell styles, one per row.
    Styles,
}

/// What a message to the engine was for.
#[derive(Clone, Debug, PartialEq)]
pub enum Pending {
    /// Nothing beyond the snapshot.
    Other,
    /// `Reply::found`: move the cursor there.
    Find,
    /// `Reply::count`: cells changed by Replace All.
    Replaced,
    /// `Reply::area`: propose `=SUM(area)` in this cell's editor.
    SumRange(CellAddr),
    /// `Reply::count`: duplicates removed.
    RemoveDuplicates,
    /// `Reply::count`: rows hidden by the filter.
    Filter,
    /// The workbook `id` was loaded: the job that reports it on the board, and the sentences to add to "Opened X." (what the file has that
    /// the app does not keep).
    Opened { id: String, job: Option<JobId>, note: String },
    /// The workbook was written (`AZSHEETS_SAVED`).
    Saved,
    /// The workbook was written by itself (`autosave`), into the data folder only.
    Kept,
    /// `Reply::csv` is the text of the copied area, for the clipboard of the system.
    Copied(CellArea),
    /// The snapshot has the cells of the PDF.
    Pdf,
    /// The CSV was written.
    Exported,
    /// `Reply::saved` is the workbook as a file for the person to save where they choose, under this name.
    Copy(String),
    /// The command makes a sheet that is shown as soon as it is there: when the engine refuses it, the sheet shown is this one again.
    Show(u32),
}

/// The workbook on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct DocInfo {
    /// The file id (`sheets/<id>.xlsx`).
    pub id: String,
    pub title: String,
    /// Changed since the last save.
    pub dirty: bool,
    /// The file it was opened from on a desktop, which a save writes back to ([`Sidecar::origin`]).
    pub origin: Option<String>,
    /// What that file held when it was opened ([`Sidecar::origin_seen`]).
    pub origin_seen: Option<u64>,
}

/// The snapshot the grid draws from, indexed: (row, column), 1-based, to
/// its cell; the styles already in the grid's terms.
#[derive(Debug, Default)]
pub struct ViewCache {
    pub snapshot: Snapshot,
    pub cells: HashMap<(i32, i32), usize>,
    pub styles: Vec<CellGridCellStyle>,
}

impl ViewCache {
    /// The cache of `snapshot`.
    #[must_use]
    pub fn of(snapshot: Snapshot) -> Self {
        let cells = snapshot
            .cells
            .iter()
            .enumerate()
            .map(|(i, c)| ((c.row, c.column), i))
            .collect();
        let styles = snapshot.styles.iter().map(grid_style).collect();
        Self {
            snapshot,
            cells,
            styles,
        }
    }

    /// The cell at `row`, `column` (1-based), if the snapshot holds it.
    #[must_use]
    pub fn cell(&self, row: i32, column: i32) -> Option<&worker::CellView> {
        self.cells
            .get(&(row, column))
            .and_then(|i| self.snapshot.cells.get(*i))
    }

    /// The input (formula or typed text) of a cell; "" when empty or not
    /// fetched.
    #[must_use]
    pub fn input(&self, row: i32, column: i32) -> String {
        self.cell(row, column)
            .map(|c| c.input.clone())
            .unwrap_or_default()
    }

    /// The text a cell shows.
    #[must_use]
    pub fn shown(&self, row: i32, column: i32) -> String {
        self.cell(row, column)
            .map(|c| c.formatted.clone())
            .unwrap_or_default()
    }
}

/// The app's state.
pub struct AppState {
    /// Where messages to the engine thread go (`None` when it could not
    /// start; the UI then says so).
    pub engine: Option<Sender<EngineMsg>>,
    /// The last message's number.
    pub seq: u64,
    /// The newest reply applied (older ones arriving late are dropped).
    pub applied: u64,
    /// Messages sent, not yet answered (CALCULATING while any).
    pub in_flight: usize,
    /// What the messages in flight were for, by number (a reply's extras
    /// mean something only for the command that asked).
    pub pending: HashMap<u64, Pending>,
    pub cache: Arc<ViewCache>,
    /// The sheet shown.
    pub sheet: u32,
    /// The grid's view: selection, scroll, edit, drag (0-based).
    pub view: CellGridView,
    /// Percent.
    pub zoom: u32,
    pub show_headers: bool,
    pub doc: DocInfo,
    pub screen: Screen,
    pub backstage_pane: usize,
    pub ribbon_tab: usize,
    /// The name box's text while the user types in it.
    pub name_box: Option<String>,
    /// A sheet being renamed: (sheet, text).
    pub renaming: Option<(u32, String)>,
    pub panel: Panel,
    /// The Find / Replace dialog's fields, options and result line.
    pub find: String,
    /// The state of the band's search and command bar.
    pub bar: azul_appkit::command_bar::BarState,
    pub replace: String,
    pub find_opts: ops::FindOptions,
    pub find_status: String,
    /// The dialog shows the replace field (Mod+H, HOME > Replace).
    pub show_replace: bool,
    /// A line for the user (an error, a result).
    pub message: String,
    /// What the message says about the last copy when the clipboard has answered it: nothing for one that the grid made (Ctrl+C).
    pub(crate) copying: azul_appkit::copying::Copying<Option<String>>,
    /// A workbook the person asked for is being read ("Opening ..." is the message): when it is open the message says so. A workbook
    /// opened at the start is no such request, and says nothing.
    pub opening: bool,
    /// The running jobs of the app: the message bar says "Opening ..." and offers Cancel for the one in front.
    pub board: Board,
    /// The workbook each opening job is for (the job's number, the file id), until its load answers or it is stopped.
    pub opening_jobs: Vec<(JobId, String)>,
    /// The question "What is the password of this file?", while the dialog is open (`azul_appkit::office_password_ui`).
    pub password_ask: Option<azul_appkit::office_password::PasswordAsk>,
    /// The file the question is about, and how it was asked to open (`unlock`).
    pub unlock: Option<unlock::Unlock>,
    /// The jobs of the messages to an engine that take a while (a save, a CSV export), by the number of the message, until it is answered.
    pub engine_jobs: Vec<(u64, JobId)>,
    /// The cells the last Copy or Cut took (the text of them is on the clipboard of the system).
    pub clipboard: Option<clip::Clip>,
    /// The data folder (for the user's eyes: files go through `drive`).
    pub data_root: PathBuf,
    /// The ONE drive every file job of the app goes through - a `LocalDrive`
    /// on `data_root` today, an `S3Drive` later with no other change
    /// (DEDUP_OFFICE D21: a fresh drive per job was an S3 blocker).
    pub drive: Arc<dyn Drive>,
    /// azlin-appkit's kit (settings, data root, shortcuts, About); `None` in
    /// the unit tests.
    pub kit: Option<RefAny>,
    /// The workbooks in the data folder (the backstage's Open list).
    pub workbooks: Vec<(String, Sidecar)>,
    /// The window size the last layout saw.
    pub window: (f32, f32),
    /// The command line, until the window's startup has acted on it.
    pub args: Option<Args>,
    /// The Format Cells dialog, while it is open.
    pub format: Option<format_cells::FormatDraft>,
    /// The Conditional Formatting panel's choices.
    pub cond: conditional_panel::CondDraft,
    /// The window is asking "save changes?" (the close guard).
    pub asking_close: bool,
    /// The window closes once the saves in flight are written.
    pub close_after_save: bool,
    /// The workbooks that are open but not on screen (`books.rs`: showing one swaps it with the fields above).
    pub parked: Vec<books::Book>,
    /// The ids of every open workbook in the sidebar's order, the one on screen included.
    pub order: Vec<String>,
    /// The collaboration icon of the workbook on screen (UI only: the sync kit does not exist).
    pub collab: bool,
    /// The last write of the workbook on screen failed.
    pub save_failed: bool,
    /// Writes of the workbook on screen on their way.
    pub saving: usize,
    /// The workbook on screen is blank: nothing typed in it, in no file. A new workbook replaces it.
    pub blank: bool,
    /// The number of the last message that changed the workbook on screen (a save covers the changes sent before it).
    pub last_change: u64,
    /// The number of the message whose write has the changes of the workbook on screen in the data folder.
    pub kept: u64,
    /// When the workbooks are written by themselves.
    pub autosave: autosave::Autosave,
    /// The workbooks that close as soon as their write has landed.
    pub closing: Vec<String>,
    /// The person was told that a workbook can only close without its last changes.
    pub told_unsaved: Option<ToldUnsaved>,
    /// The newest write of each workbook, for the threads that write them.
    pub written: Written,
    /// What the workbooks of the data folder were when this window last saw them: a write goes over nothing else.
    pub seen: Arc<Seen>,
    /// What is said with the next export that is written: what it left out.
    pub export_note: String,
    /// The sidebar: the 18 px rail, or the open drawer.
    pub sidebar: SidebarState,
    /// The form (phone or not) the sidebar's state was last decided for (`shell::follow_form_factor`).
    pub form_seen: Option<bool>,
    /// The system's text size as the last layout read it (1.0 is the normal size): the grid is a px grid and pins the system's size, so the
    /// app gives it this as part of its zoom ([`AppState::grid_zoom`]).
    pub text_scale: f32,
    /// The last layout was a phone's.
    pub phone: bool,
    /// The workbook whose quick-action sheet is open (a long press on its row, on a phone).
    pub sheet_book: Option<String>,
    /// The worksheet whose quick actions are open in an action sheet (the pen of its row, a long press on it, on a phone).
    pub sheet_menu: Option<u32>,
    /// The menu of the quadrant's dots is open (on a phone).
    pub more_menu: bool,
    /// Save As renames, `(old id, new id)`, newest last: a reply that was on its way under the old id (`AppState::current_id`).
    pub renamed: Vec<(String, String)>,
    /// The size the person dragged the pane to (0: the default).
    pub pane_size: f32,
    /// The charts anchored in the workbook (saved in its sidecar).
    pub charts: Vec<charts::ChartSpec>,
    /// The functions of the conditional formats, kept with the rules (saved in the sidecar).
    pub rule_texts: Vec<conditional_panel::RuleText>,
    /// The steps of Undo and Redo that concern the charts ([`chart_history`]).
    pub chart_log: chart_history::History,
    /// The charts as they were when the pointer took a chart up, while it is moved or sized (one step of the history for the whole drag).
    pub chart_drag: Option<Vec<charts::ChartSpec>>,
    /// The chart whose view is open: in the sidebar of a desktop, in the drawer of a phone.
    pub chart_open: Option<u32>,
    /// What is typed in the title of the open chart's view, while it is edited.
    pub chart_title: Option<String>,
    /// How the workbook is shown: the flow (the grid, the default) or the pages of the report side by side.
    pub view_mode: page_layout::ViewMode,
}

/// The notice is taken away by the kit's timer ([`azul_appkit::notice`]) after it has stood for its time.
impl azul_appkit::notice::NoticeHost for AppState {
    fn notice(&self) -> &str {
        &self.message
    }

    fn clear_notice(&mut self) {
        self.message.clear();
    }

    fn say(&mut self, sentence: String) {
        self.message = sentence;
    }
}

impl AppState {
    /// The save or export message `seq` was answered, or its workbook is gone: its job leaves the board.
    fn finish_engine_job(&mut self, seq: u64) {
        if let Some(at) = self.engine_jobs.iter().position(|(q, _)| *q == seq) {
            let (_, job) = self.engine_jobs.remove(at);
            self.board.finish(job);
        }
    }

    /// A load was answered, or never will be: its job `job` leaves the board.
    fn finish_opening(&mut self, job: Option<JobId>) {
        if let Some(job) = job {
            self.opening_jobs.retain(|(there, _)| *there != job);
            self.board.finish(job);
        }
    }

    /// The engine of the workbook on screen stopped for good and message `seq` gets no answer. What waited for the answer goes on without
    /// it: a write is a failed one, and the workbook stays open with what is on screen.
    fn answer_lost(&mut self, seq: u64) {
        let Some(pending) = self.pending.remove(&seq) else {
            return;
        };
        self.in_flight = self.in_flight.saturating_sub(1);
        self.charts_settled(seq, 0);
        match pending {
            Pending::Saved | Pending::Kept => {
                self.saving = self.saving.saturating_sub(1);
                self.save_failed = true;
                self.close_after_save = false;
            }
            Pending::Opened { job, .. } => {
                self.finish_opening(job);
                self.opening = false;
            }
            Pending::Show(back) => {
                self.sheet = back;
                self.view = CellGridView::create();
            }
            Pending::Other
            | Pending::Find
            | Pending::Replaced
            | Pending::SumRange(_)
            | Pending::RemoveDuplicates
            | Pending::Filter
            | Pending::Copied(_)
            | Pending::Pdf
            | Pending::Exported
            | Pending::Copy(_) => {}
        }
        self.engine = None;
        self.message = t_args("azsheets-engine-stopped", &[("title", Arg::from(self.doc.title.as_str()))]);
    }

    /// What the person was told about closing the workbook `id`, when the sentence is on screen `now` and stood there long enough to be read.
    fn still_told(&mut self, id: &str, now: Instant) -> Option<ToldUnsaved> {
        let told = self.told_unsaved.take()?;
        let read = now.saturating_duration_since(told.since) >= READ_IN;
        (read && told.book == id && told.sentence == self.message).then_some(told)
    }

    /// What closing the workbook `id` does when it has changes that its file does not have, and no write of them is on its way. `told`: what
    /// was on screen when the person closed it, at `now`.
    fn close_unsaved(&mut self, id: &str, told: Option<ToldUnsaved>, now: Instant) -> CloseUnsaved {
        let stopped = self.with_book(id, |s| s.engine.is_none().then(|| (s.doc.title.clone(), s.kept, s.last_change))).flatten();
        let Some((title, kept, last_change)) = stopped else {
            return CloseUnsaved::Stays;
        };
        // everything is in the data folder: the list has it, marked as ahead of its file
        if told.is_some() || may_close(true, kept, last_change) {
            return CloseUnsaved::Goes;
        }
        self.message = t_args("azsheets-close-unsaved", &[("title", Arg::from(title.as_str()))]);
        self.told_unsaved = Some(ToldUnsaved { book: id.to_string(), sentence: self.message.clone(), since: now });
        CloseUnsaved::Stays
    }

    /// A fresh state for the data folder `data_root`, nothing open yet.
    #[must_use]
    pub fn new(data_root: PathBuf) -> Self {
        let id = storage::new_id();
        Self {
            engine: None,
            seq: 0,
            applied: 0,
            in_flight: 0,
            pending: HashMap::new(),
            cache: Arc::new(ViewCache::default()),
            sheet: 0,
            view: CellGridView::create(),
            zoom: 100,
            show_headers: false,
            doc: DocInfo {
                id: id.clone(),
                title: model::next_book_title(&[]),
                dirty: false,
                origin: None,
                origin_seen: None,
            },
            screen: Screen::Workbook,
            backstage_pane: 0,
            ribbon_tab: START_TAB,
            name_box: None,
            renaming: None,
            panel: Panel::None,
            find: String::new(),
            replace: String::new(),
            find_opts: ops::FindOptions::default(),
            find_status: String::new(),
            bar: azul_appkit::command_bar::BarState::default(),
            show_replace: false,
            message: String::new(),
            copying: azul_appkit::copying::Copying::default(),
            opening: false,
            board: Board::default(),
            opening_jobs: Vec::new(),
            password_ask: None,
            unlock: None,
            engine_jobs: Vec::new(),
            clipboard: None,
            drive: Arc::new(LocalDrive::new(data_root.clone())),
            data_root,
            kit: None,
            workbooks: Vec::new(),
            window: (1280.0, 800.0),
            args: None,
            format: None,
            cond: conditional_panel::CondDraft::default(),
            asking_close: false,
            close_after_save: false,
            parked: Vec::new(),
            order: vec![id],
            collab: false,
            save_failed: false,
            saving: 0,
            blank: true,
            last_change: 0,
            kept: 0,
            autosave: autosave::Autosave::default(),
            closing: Vec::new(),
            told_unsaved: None,
            written: Written::default(),
            seen: Arc::new(Seen::default()),
            export_note: String::new(),
            sidebar: SidebarState::Rail,
            form_seen: None,
            text_scale: 1.0,
            phone: false,
            sheet_book: None,
            sheet_menu: None,
            more_menu: false,
            renamed: Vec::new(),
            pane_size: 0.0,
            charts: Vec::new(),
            rule_texts: Vec::new(),
            chart_log: chart_history::History::default(),
            chart_drag: None,
            chart_open: None,
            chart_title: None,
            view_mode: page_layout::ViewMode::Flow,
        }
    }

    /// Runs `change` on the charts. A change that left them different is a step of the history of the charts (Undo takes it back) and
    /// the workbook has unwritten changes.
    pub(crate) fn edit_charts<R>(&mut self, change: impl FnOnce(&mut Vec<charts::ChartSpec>) -> R) -> R {
        let before = self.charts.clone();
        let result = change(&mut self.charts);
        if self.charts != before {
            self.charts_changed();
            self.chart_log.charts_step(before, self.charts.clone());
        }
        result
    }

    /// The charts are others than before: the workbook has unwritten changes, which the next message to the engine is the first to know of
    /// (a save already on its way has the charts from before).
    pub(crate) fn charts_changed(&mut self) {
        self.doc.dirty = true;
        self.blank = false;
        self.last_change = self.seq + 1;
    }

    /// An Undo or a Redo is about to be sent: the history of the charts takes its step, which puts the charts back (or forward) when
    /// the step moved them. `false` when the step was one of the charts alone and the engine is not to be asked. Any other command: `true`.
    pub(crate) fn chart_turn(&mut self, command: &Command) -> bool {
        let turn = match command {
            Command::Undo => self.chart_log.undo(self.cache.snapshot.can_undo),
            Command::Redo => self.chart_log.redo(self.cache.snapshot.can_redo),
            _ => return true,
        };
        if let Some(charts) = turn.charts {
            set_charts(self, charts);
        }
        turn.engine
    }

    /// The message `self.seq` is on its way and can push steps to the engine's undo stack. It is written down as one step now, so an
    /// Undo sent after it finds it, and the reply says how many it made ([`AppState::charts_settled`]). When it moves the charts
    /// (`edit`) they follow now, and the history keeps the charts as they were.
    pub(crate) fn charts_follow(&mut self, edit: Option<charts::Edit>) {
        let before = self.charts.clone();
        if let Some(edit) = edit {
            charts::shift_all(&mut self.charts, edit);
            forget_closed_chart(self);
        }
        self.chart_log.engine_steps(self.seq, 1, &before, &self.charts);
    }

    /// The engine answered message `seq` and made `steps` steps (what it counted itself): the history has as many entries for it. With
    /// no step, the charts it moved come back, when no other change touched them since.
    pub(crate) fn charts_settled(&mut self, seq: u64, steps: usize) {
        if let Some(back) = self.chart_log.settled(seq, steps, &self.charts) {
            self.charts = back;
            forget_closed_chart(self);
        }
    }

    /// The active cell, 1-based, on the sheet shown.
    #[must_use]
    pub fn active(&self) -> CellAddr {
        to_addr(self.sheet, self.view.active)
    }

    /// How the active cell looks (the plain style while the cell is not in the fetched rows).
    #[must_use]
    pub fn active_style(&self) -> CellStyle {
        let at = self.active();
        self.cache
            .cell(at.row, at.column)
            .and_then(|c| self.cache.snapshot.styles.get(c.style as usize))
            .cloned()
            .unwrap_or_default()
    }

    /// The current range, 1-based.
    #[must_use]
    pub fn current_area(&self) -> CellArea {
        to_area(self.sheet, self.view.current_range())
    }

    /// Every selected range, 1-based.
    #[must_use]
    pub fn areas(&self) -> Vec<CellArea> {
        self.view
            .ranges
            .as_ref()
            .iter()
            .map(|r| to_area(self.sheet, *r))
            .collect()
    }

    /// The zoom the grid is laid out at: the person's own (the View tab's zoom buttons) times the system's text size, so that the rows, the
    /// columns and the glyphs of a grid that pins the system's size grow together for a user with a large text size.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn grid_zoom(&self) -> f32 {
        self.zoom.max(10) as f32 / 100.0 * self.text_scale.clamp(0.5, 3.0)
    }

    /// The height in px the grid is given as its viewport: the window's below the chrome's floor (at least 120 px).
    #[must_use]
    pub fn grid_viewport_height(&self) -> f32 {
        (self.window.1 - CHROME_HEIGHT).max(120.0)
    }

    /// Rows and columns the grid shows at once (an estimate from the
    /// window and the default sizes; the overscan covers the rest).
    #[must_use]
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    pub fn window_cells(&self) -> (i32, i32) {
        let zoom = self.grid_zoom();
        let rows = (self.grid_viewport_height() / (20.0 * zoom)).ceil();
        let columns = (self.window.0.max(200.0) / (64.0 * zoom)).ceil();
        (rows as i32, columns as i32)
    }

    /// The view request for the window in view and the selection.
    #[must_use]
    pub fn view_request(&self) -> ViewRequest {
        let (rows, columns) = self.window_cells();
        let snap = &self.cache.snapshot;
        let (mut row_spans, mut column_spans) = model::spans_to_fetch(
            i32::try_from(self.view.top_row).unwrap_or(LAST_ROW - 1) + 1,
            i32::try_from(self.view.left_column).unwrap_or(LAST_COLUMN - 1) + 1,
            rows,
            columns,
            snap.frozen,
            snap.extent,
        );
        if self.view_mode == page_layout::ViewMode::Pages {
            // the pages show the whole sheet (to the limits of the page view), not the window of a grid
            row_spans.push((1, snap.extent.0.clamp(1, page_layout::FETCH_ROWS)));
            column_spans.push((1, snap.extent.1.clamp(1, page_layout::FETCH_COLUMNS)));
            row_spans = model::merge(row_spans);
            column_spans = model::merge(column_spans);
        }
        if let Some(chart) = self.chart_open.and_then(|id| charts::find(&self.charts, id)).filter(|chart| chart.sheet == self.sheet) {
            // the open chart draws its whole range, also the rows that are not on screen
            let area = ui_chart::area_of(chart);
            let most = |cells: usize| i32::try_from(cells).unwrap_or(i32::MAX);
            row_spans.push((area.row, area.last_row().min(area.row.saturating_add(most(chart_data::MAX_CATEGORIES)))));
            column_spans.push((area.column, area.last_column().min(area.column.saturating_add(most(chart_data::MAX_CATEGORIES)))));
            row_spans = model::merge(row_spans);
            column_spans = model::merge(column_spans);
        }
        ViewRequest {
            sheet: self.sheet,
            rows: row_spans,
            columns: column_spans,
            selection: self.areas(),
        }
    }

    /// Whether the snapshot already holds the window in view.
    #[must_use]
    pub fn window_fetched(&self) -> bool {
        let want = self.view_request();
        let snap = &self.cache.snapshot;
        snap.sheet == self.sheet
            && model::covers(&snap.rows, &want.rows)
            && model::covers(&snap.columns, &want.columns)
    }
}

/// A grid cell (0-based) as an engine address (1-based).
#[must_use]
pub fn to_addr(sheet: u32, cell: CellGridCellRef) -> CellAddr {
    CellAddr::new(
        sheet,
        i32::try_from(cell.row).unwrap_or(LAST_ROW - 1) + 1,
        i32::try_from(cell.column).unwrap_or(LAST_COLUMN - 1) + 1,
    )
}

/// A grid range (0-based) as an engine area (1-based).
#[must_use]
pub fn to_area(sheet: u32, range: CellGridRange) -> CellArea {
    let a = to_addr(sheet, range.first);
    let b = to_addr(sheet, range.last);
    CellArea::spanning(sheet, a.row, a.column, b.row, b.column)
}

/// An engine area (1-based) as a grid range (0-based).
#[must_use]
pub fn to_range(area: CellArea) -> CellGridRange {
    CellGridRange {
        first: to_cell(CellAddr::new(area.sheet, area.row, area.column)),
        last: to_cell(CellAddr::new(area.sheet, area.last_row(), area.last_column())),
    }
}

/// An engine address as a grid cell.
#[must_use]
pub fn to_cell(at: CellAddr) -> CellGridCellRef {
    CellGridCellRef {
        row: u32::try_from(at.row - 1).unwrap_or(0),
        column: u32::try_from(at.column - 1).unwrap_or(0),
    }
}

/// "B7" for an engine address.
#[must_use]
pub fn a1(at: CellAddr) -> String {
    CellGrid::cell_label(to_cell(at)).as_str().to_string()
}

/// "B3:B6" for an engine area ("B3" for one cell).
#[must_use]
pub fn a1_area(area: CellArea) -> String {
    let first = a1(CellAddr::new(area.sheet, area.row, area.column));
    if area.width <= 1 && area.height <= 1 {
        return first;
    }
    let last = a1(CellAddr::new(area.sheet, area.last_row(), area.last_column()));
    format!("{first}:{last}")
}

/// The selected range as the band says it: "B3:D9" ("B7" for one cell).
#[must_use]
pub fn range_text(area: CellArea) -> String {
    let first = a1(CellAddr::new(area.sheet, area.row, area.column));
    if area.width <= 1 && area.height <= 1 {
        return first;
    }
    let last = a1(CellAddr::new(area.sheet, area.last_row(), area.last_column()));
    format!("{first}:{last}")
}

/// What the name box names: "B7", "B3:D6" (also written "B3 - D6"), "Sheet2!A1" (`sheets`
/// resolves the sheet name) - the sheet and the 0-based range.
#[must_use]
pub fn parse_reference(text: &str, sheets: &[SheetInfo], current: u32) -> Option<(u32, CellGridRange)> {
    let text = text.trim();
    let (sheet, range) = match text.rsplit_once('!') {
        Some((name, range)) => {
            let name = name.trim_matches('\'');
            let index = sheets
                .iter()
                .position(|s| s.name.eq_ignore_ascii_case(name))?;
            (u32::try_from(index).ok()?, range)
        }
        None => (current, text),
    };
    let cell = |t: &str| CellGrid::parse_cell_label(AzString::from(t)).into_option();
    // the band says a range as "B3 - D9": the dash (or an en dash) between the corners is the colon
    let normalised = range.replace(" - ", ":").replace('\u{2013}', ":");
    let range = normalised.trim();
    let range = match range.split_once(':') {
        Some((a, b)) => {
            let (a, b) = (cell(a.trim())?, cell(b.trim())?);
            CellGridRange {
                first: CellGridCellRef {
                    row: a.row.min(b.row),
                    column: a.column.min(b.column),
                },
                last: CellGridCellRef {
                    row: a.row.max(b.row),
                    column: a.column.max(b.column),
                },
            }
        }
        None => {
            let c = cell(range)?;
            CellGridRange { first: c, last: c }
        }
    };
    Some((sheet, range))
}

/// Where a defined name points: `='Budget'!$B$3:$B$9` or `=Budget!$B$3` is the sheet and the 0-based range; `None` for a formula
/// that is no plain reference (a constant, a calculation).
#[must_use]
pub fn name_target(formula: &str, sheets: &[SheetInfo], current: u32) -> Option<(u32, CellGridRange)> {
    let text = formula.trim().trim_start_matches('=').replace('$', "");
    parse_reference(&text, sheets, current)
}

/// An engine colour ("#RRGGBB") as the grid's.
fn color_of(hex: &Option<String>) -> OptionColorU {
    hex.as_deref().map_or(OptionColorU::None, ColorU::parse_hex)
}

/// An engine style in the grid's terms.
#[must_use]
pub fn grid_style(s: &CellStyle) -> CellGridCellStyle {
    #[allow(clippy::cast_precision_loss)]
    let font_size = if s.font_size > 0 && s.font_size != engine::DEFAULT_FONT_SIZE {
        // IronCalc's sizes are points; the grid's px at 96 dpi.
        s.font_size as f32 * 4.0 / 3.0
    } else {
        0.0
    };
    CellGridCellStyle {
        font_size,
        align: match s.h_align {
            HAlign::General => CellGridHorizontalAlign::General,
            HAlign::Left => CellGridHorizontalAlign::Left,
            HAlign::Center => CellGridHorizontalAlign::Center,
            HAlign::Right => CellGridHorizontalAlign::Right,
        },
        vertical_align: match s.v_align {
            VAlign::Bottom => CellGridVerticalAlign::Bottom,
            VAlign::Center => CellGridVerticalAlign::Center,
            VAlign::Top => CellGridVerticalAlign::Top,
        },
        fill: color_of(&s.fill),
        // files say black for the automatic text: on the plain grid it is the theme's (black cannot be read on the dark one)
        ink: if s.fill.is_none() && s.font_color.as_deref() == Some("#000000") { OptionColorU::None } else { color_of(&s.font_color) },
        border_top: color_of(&s.borders.top),
        border_right: color_of(&s.borders.right),
        border_bottom: color_of(&s.borders.bottom),
        border_left: color_of(&s.borders.left),
        bold: s.bold,
        italic: s.italic,
        underline: s.underline,
        strike: s.strike,
        wrap: s.wrap,
    }
}

/// An engine value kind as the grid's cell kind.
#[must_use]
pub const fn grid_kind(kind: ValueKind) -> CellGridCellKind {
    match kind {
        ValueKind::Empty => CellGridCellKind::Empty,
        ValueKind::Number => CellGridCellKind::Number,
        ValueKind::Text => CellGridCellKind::Text,
        ValueKind::Boolean => CellGridCellKind::Boolean,
        ValueKind::Error => CellGridCellKind::Error,
    }
}

// ==== The engine: messages out, replies back ====

/// What the thread waiting for a reply does with it before handing it to
/// the UI: the file I/O a save or an export needs (through the `Drive`,
/// never on the UI thread).
enum Post {
    None,
    /// `sheets/<id>.xlsx` and `.json` from `Reply::saved`.
    Save {
        drive: Arc<dyn Drive>,
        /// What the window knows of the data folder ([`AppState::seen`]).
        seen: Arc<Seen>,
        /// The newest write of each workbook ([`Written`]).
        written: Written,
        id: String,
        /// The number of the write among all of the window ([`Seen::number`]).
        number: u64,
        sidecar: Sidecar,
        /// The file the workbook was opened from is written too.
        origin: bool,
    },
    /// `exports/<name>.csv` from `Reply::csv`, into the data tree.
    Csv { drive: Arc<dyn Drive>, name: String },
}

/// The newest write of a workbook that is in the data folder.
#[derive(Clone, Debug, Default)]
pub struct Newest {
    /// The number of the write ([`Seen::number`]).
    number: u64,
    /// The sidecar it left: what this window knows of the workbook when another device has written over it since.
    sidecar: Option<Sidecar>,
    /// The mark of the file the workbook came from, when it was written and the sidecar could not be told (a full disk).
    file: Option<u64>,
}

/// The newest write of each workbook, by the workbook's file id. Every write has a thread of its own: a write holds this while it goes on,
/// and one that comes late leaves the newer workbook alone.
pub type Written = Arc<Mutex<std::collections::BTreeMap<String, Newest>>>;

/// Why something was not written, as the person reads it.
struct Unwritten {
    why: Text,
    /// The workbook itself is in the data folder: only the file it was opened from was not written.
    kept: bool,
}

impl From<Text> for Unwritten {
    fn from(why: Text) -> Self {
        Self { why, kept: false }
    }
}

/// A waiting thread's start data, taken out once.
struct WaitInit {
    /// The number of the message.
    seq: u64,
    rx: Option<Receiver<Reply>>,
    post: Option<Post>,
    /// The file id of the workbook the message was for.
    book: String,
}

/// What the post step did.
struct Posted {
    /// The id saved, the file written, or the error.
    io: Result<String, Unwritten>,
    /// The workbook is under this id and has this title: another device changed the one it was sent under.
    own: Option<(String, String)>,
}

/// What a waiting thread has at the end.
enum Answer {
    /// The engine's reply, and what the post step did (`None`: the message had none).
    Came { reply: Box<Reply>, posted: Option<Posted> },
    /// The engine stopped for good before it answered message `seq`.
    Lost { seq: u64 },
}

/// Waits for the reply to message `seq` and does the post step.
fn answer_to(rx: &Receiver<Reply>, seq: u64, post: Post) -> Answer {
    match rx.recv() {
        Ok(reply) => {
            let posted = run_post(post, &reply);
            Answer::Came { reply: Box::new(reply), posted }
        }
        Err(std::sync::mpsc::RecvError) => Answer::Lost { seq },
    }
}

/// An answer on its way to the UI, taken out once.
struct ReplyMsg {
    answer: Option<Answer>,
    /// The file id of the workbook the answer is for.
    book: String,
}

/// A worker's failure `key` with its `$why` (the error's own words), for the UI thread to say.
fn failed(key: &str, why: &dyn std::fmt::Display) -> Text {
    Text::from(Phrase::new(key).arg("why", why.to_string()))
}

/// The name of the file at `path` without its folder, for a sentence the person reads (a status line names the file, not the folder it lies
/// in): the whole path when it has no name (`/`, `..`).
#[must_use]
pub(crate) fn file_name_of(path: &std::path::Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned())
}

/// The file the workbook was opened from, written with the workbook's new version (nothing for a workbook made here). A file another app
/// changed since the app last saw it (`seen`) is left as it is: the workbook is in the data folder, and the person decides.
fn write_back(origin: Option<&str>, seen: Option<u64>, bytes: &[u8]) -> Result<(), Text> {
    let Some(origin) = origin else {
        return Ok(());
    };
    let path = std::path::Path::new(origin);
    if let (Some(seen), Ok(now)) = (seen, std::fs::read(path)) {
        if storage::mark_of(&now) != seen {
            return Err(Text::from(Phrase::new("azsheets-origin-changed").arg("name", file_name_of(path))));
        }
    }
    azul_storage::durable::replace(path, bytes, azul_storage::durable::Mode::Shared)
        .map_err(|e| Text::from(Phrase::new("azsheets-write-origin-failed").arg("name", file_name_of(path)).arg("why", e.to_string())))
}

/// The file a workbook was opened from, in one write of the workbook.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OriginStep {
    /// It is written.
    Write,
    /// It is left for the next Save: the data folder is ahead of it.
    Later,
    /// It cannot be written without a loss, and the person is told.
    Told,
}

/// One write of a workbook, as the window sent it.
struct BookWrite<'a> {
    /// The id it had then.
    id: &'a str,
    /// The number of the write ([`Seen::number`]).
    number: u64,
    bytes: &'a [u8],
    sidecar: Sidecar,
    step: OriginStep,
}

/// The workbook written into the data folder and, when its step says so, into the file it came from. Nothing another device wrote is
/// written over: the workbook goes under an id of its own then ([`storage::save`]).
fn write_book(drive: &dyn Drive, seen: &Seen, written: &Written, write: BookWrite<'_>) -> Posted {
    let mut written = written.lock().unwrap_or_else(PoisonError::into_inner);
    let mut id = storage::home(seen, write.id, write.number);
    let mut title = write.sidecar.title.clone();
    let io = write_in_turn(drive, seen, &mut written, &mut id, &mut title, &write);
    // the window takes the other id also when the write failed: part of the workbook can be there already, and the next write goes there
    Posted { io: io.map(|()| id.clone()), own: Some((id, title)).filter(|(id, _)| id != write.id) }
}

/// [`storage::save`]. `id` is where the workbook belongs from then on, also when the write failed: what this window knows of its file goes
/// along then, for the sidecar may not be there yet.
fn put_book(
    drive: &dyn Drive,
    seen: &Seen,
    written: &mut std::collections::BTreeMap<String, Newest>,
    id: &mut String,
    bytes: &[u8],
    sidecar: &mut Sidecar,
    number: u64,
) -> Result<(), azul_storage::DriveError> {
    let saved = storage::save(drive, seen, id, bytes, sidecar, number);
    let own = storage::home(seen, id, number);
    if own != *id {
        *id = own;
        written.insert(id.clone(), Newest { number: 0, sidecar: Some(sidecar.clone()), file: None });
    }
    saved?;
    written.insert(id.clone(), Newest { number, sidecar: Some(sidecar.clone()), file: None });
    Ok(())
}

/// [`write_book`] while no other write of the window goes on. `id`: where the write belongs, and after it, where it went; `title`: what the
/// workbook is called there.
fn write_in_turn(
    drive: &dyn Drive,
    seen: &Seen,
    written: &mut std::collections::BTreeMap<String, Newest>,
    id: &mut String,
    title: &mut String,
    write: &BookWrite<'_>,
) -> Result<(), Unwritten> {
    let not_saved = |e: azul_storage::DriveError| Unwritten::from(failed("azsheets-save-failed", &e));
    let BookWrite { number, bytes, step, .. } = *write;
    let mut sidecar = write.sidecar.clone();
    let newest = written.get(id.as_str());
    let before = storage::known_sidecar(drive, seen, id, newest.and_then(|newest| newest.sidecar.as_ref()));
    sidecar.origin_seen = newest.and_then(|newest| newest.file).or_else(|| storage::origin_seen(before.as_ref(), &sidecar));
    if id != write.id {
        // sent before the window knew that its workbook is another one now: that one has its title already
        if let Some(named) = before.as_ref().filter(|named| azul_appkit::own_version::is_of(&named.title, &sidecar.title)) {
            sidecar.title.clone_from(&named.title);
        }
    }
    let has_origin = sidecar.origin.is_some();
    // a newer version is in the data folder already and stays there
    let late = newest.map(|newest| newest.number).filter(|newest| *newest > number);
    if late.is_none() {
        // until the file is written too, the data folder has more than it
        sidecar.ahead = has_origin && step != OriginStep::Told;
        // a workbook that went under another id is one the person was told of
        let apart = step == OriginStep::Told || id != write.id || before.as_ref().is_some_and(|before| before.apart);
        sidecar.apart = has_origin && (apart || storage::stands_apart(drive, id));
        let put = put_book(drive, seen, written, id, bytes, &mut sidecar, number).map_err(not_saved);
        title.clone_from(&sidecar.title);
        put?;
    } else {
        title.clone_from(&sidecar.title);
    }
    if !has_origin || step != OriginStep::Write || (late.is_some() && before.as_ref().is_some_and(storage::origin_is_newest)) {
        return Ok(());
    }
    let back = write_back(sidecar.origin.as_deref(), sidecar.origin_seen, bytes).map_err(|why| Unwritten { why, kept: true });
    if back.is_ok() {
        sidecar.origin_seen = Some(storage::mark_of(bytes));
        if let Some(newest) = written.get_mut(id.as_str()) {
            newest.file = sidecar.origin_seen;
        }
    }
    if let Some(number) = late {
        back?;
        storage::origin_written(drive, seen, id, sidecar.origin_seen, number).map_err(not_saved)?;
        if let Some(newest) = written.get_mut(id.as_str()) {
            newest.file = None;
            if let Some(there) = newest.sidecar.as_mut() {
                there.origin_seen = sidecar.origin_seen;
            }
        }
        return Ok(());
    }
    // the file has all of it now, or it did not take the version the person saved
    sidecar.ahead = back.is_err();
    sidecar.apart = back.is_err();
    if let Landed::Changed(_) = storage::save_sidecar(drive, seen, id, &sidecar, number).map_err(not_saved)? {
        // another device's arrived at this moment
        let put = put_book(drive, seen, written, id, bytes, &mut sidecar, number).map_err(not_saved);
        title.clone_from(&sidecar.title);
        put?;
    }
    written.insert(id.clone(), Newest { number, sidecar: Some(sidecar), file: None });
    back
}

/// The post step of a reply.
fn run_post(post: Post, reply: &Reply) -> Option<Posted> {
    match post {
        Post::None => None,
        Post::Save { drive, seen, written, id, number, sidecar, origin } => {
            let bytes = reply.saved.as_ref()?;
            // the file the workbook came from is written only when nothing of it is lost (the engine's own file is not)
            let step = match (origin, reply.lossy.is_empty()) {
                (true, true) => OriginStep::Write,
                (true, false) => OriginStep::Told,
                (false, _) => OriginStep::Later,
            };
            Some(write_book(&*drive, &seen, &written, BookWrite { id: &id, number, bytes, sidecar, step }))
        }
        Post::Csv { drive, name } => {
            let csv = reply.csv.as_ref()?;
            // the mark in front tells a spreadsheet that the umlauts are UTF-8
            let bytes = ["\u{feff}".as_bytes(), csv.as_bytes()].concat();
            let io = write_new(&*drive, &storage::export_key(&name, "csv"), &bytes)
                .map(|key| storage::shown_path(&*drive, &key))
                .map_err(|e| Unwritten::from(failed("azsheets-export-failed", &e)));
            Some(Posted { io, own: None })
        }
    }
}

/// The waiting thread: blocks on the reply (this thread, never the UI),
/// does the post step, writes the answer back. The window hears of a lost one too: a save that waits
/// for ever is a workbook that cannot be closed.
extern "C" fn wait_thread(mut init: RefAny, mut sender: ThreadSender, _receiver: ThreadReceiver) {
    let taken = init
        .downcast_mut::<WaitInit>()
        .and_then(|mut w| Some((w.rx.take()?, w.seq, w.post.take().unwrap_or(Post::None), w.book.clone())));
    let Some((rx, seq, post, book)) = taken else {
        return;
    };
    let answer = answer_to(&rx, seq, post);
    let _sent = sender.send(ThreadReceiveMsg::WriteBack(ThreadWriteBackMsg::create(
        on_reply,
        RefAny::new(ReplyMsg { answer: Some(answer), book }),
    )));
}

/// Sends `command` to the engine with the window in view, and starts the
/// thread that waits for its reply.
fn send(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, command: Command, pending: Pending, post: Post) {
    let view = s.view_request();
    send_viewing(info, app, s, command, pending, post, view);
}

/// [`send`] whose reply shows `view` in place of the window.
fn send_viewing(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut AppState,
    command: Command,
    pending: Pending,
    post: Post,
    view: ViewRequest,
) {
    let Some(engine) = s.engine.clone() else {
        s.message = t("azsheets-engine-not-running");
        return;
    };
    // Undo and Redo ask the history of the charts first: a step of the charts alone is taken back here and the engine is not asked
    if !s.chart_turn(&command) {
        return;
    }
    // what the charts have to know of this command once it is on its way
    let may_push = may_push_steps(&command);
    let edit = chart_edit(&command, s.cache.snapshot.sheets.len());
    s.seq += 1;
    // a save or an export takes a while on the engine's thread, and so may an edit of a heavy workbook (every edit calculates the whole
    // of it): the message bar says so until the message is answered, an edit only when it takes longer than a second
    let verb = match &command {
        // a write that comes by itself is no news
        Command::Save => Some(("kit-job-saving", pending != Pending::Kept)),
        Command::ExportCsv { .. } => Some(("kit-job-exporting", true)),
        Command::Fetch | Command::Load { .. } | Command::Find { .. } | Command::SumRange { .. } | Command::CopyText { .. } => None,
        _ => Some(("kit-job-calculating", false)),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let msg = EngineMsg {
        seq: s.seq,
        command,
        view,
        reply: tx,
    };
    if engine.send(msg).is_err() {
        s.engine = None;
        s.message = t_args("azsheets-engine-stopped", &[("title", Arg::from(s.doc.title.as_str()))]);
        return;
    }
    if let Some((verb, at_once)) = verb {
        let (job, _) = if at_once { s.board.start_fixed(verb, &s.doc.title) } else { s.board.start_quiet(verb, &s.doc.title) };
        s.engine_jobs.push((s.seq, job));
        job_ui::ensure_poll(info, &s.board, Some(job_hooks(app)));
    }
    s.in_flight += 1;
    s.pending.insert(s.seq, pending);
    // The charts are anchored to cells: rows and columns inserted or deleted, a sheet deleted, moved or copied move them with it. The
    // message is in order with the ones before it, so the charts follow at once; a reply that says the engine made no step puts them back.
    if may_push {
        s.charts_follow(edit);
    }
    info.add_thread(
        ThreadId::unique(),
        Thread::create(
            RefAny::new(WaitInit {
                seq: s.seq,
                rx: Some(rx),
                post: Some(post),
                book: s.doc.id.clone(),
            }),
            app.clone(),
            wait_thread,
        ),
    );
}

/// `send` for a command with no extras and no post step.
fn run(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, command: Command) {
    run_with(info, app, s, command, Pending::Other);
}

/// `run` for a command whose reply is for something (`pending`).
fn run_with(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, command: Command, pending: Pending) {
    // what is typed or pasted into a cell is held to the limits, and the message bar says so
    let (command, cut) = limits::capped(command);
    if let Some(cut) = cut {
        s.message = t_args(cut.key(), &[("max", Arg::from(cut.max()))]);
    }
    if s.clipboard.as_ref().is_some_and(|clip| clip::ends(clip, &command)) {
        s.clipboard = None;
    }
    let changes = !matches!(command, Command::Fetch | Command::Save | Command::ExportCsv { .. } | Command::CopyText { .. });
    if changes {
        send_changing(info, app, s, command, pending, Post::None);
    } else {
        send(info, app, s, command, pending, Post::None);
    }
}

/// What the charts have to follow in `command`: rows or columns inserted or deleted, a sheet deleted, moved or copied (`sheets` sheets
/// are in the workbook now, so a copy is the one at that number).
fn chart_edit(command: &Command, sheets: usize) -> Option<charts::Edit> {
    Some(match *command {
        Command::InsertRows { sheet, row, count } => charts::Edit::InsertRows { sheet, at: row, count },
        Command::DeleteRows { sheet, row, count } => charts::Edit::DeleteRows { sheet, at: row, count },
        Command::InsertColumns { sheet, column, count } => charts::Edit::InsertColumns { sheet, at: column, count },
        Command::DeleteColumns { sheet, column, count } => charts::Edit::DeleteColumns { sheet, at: column, count },
        Command::DeleteSheet { sheet } => charts::Edit::SheetDeleted { sheet },
        Command::MoveSheet { sheet, to } => charts::Edit::SheetMoved { from: sheet, to },
        Command::DuplicateSheet { sheet } => charts::Edit::SheetCopied { from: sheet, to: u32::try_from(sheets).unwrap_or(u32::MAX) },
        _ => return None,
    })
}

/// Whether `command` can push steps to the engine's undo stack: not what only looks at the workbook or writes it out, not Undo and
/// Redo, and not the commands that start the workbook over. How many it pushed is the reply's (`Reply::steps`).
const fn may_push_steps(command: &Command) -> bool {
    !matches!(
        command,
        Command::Fetch
            | Command::Save
            | Command::ExportCsv { .. }
            | Command::CopyText { .. }
            | Command::Find { .. }
            | Command::SumRange { .. }
            | Command::Evaluate
            | Command::Undo
            | Command::Redo
            | Command::New { .. }
            | Command::Load { .. }
            | Command::Sample { .. }
    )
}

/// The charts are these now (Undo or Redo put them back): the workbook has unwritten changes, and the view of a chart that is gone closes.
fn set_charts(s: &mut AppState, charts: Vec<charts::ChartSpec>) {
    s.charts = charts;
    s.charts_changed();
    forget_closed_chart(s);
}

/// The chart view closes when its chart is not there any more.
fn forget_closed_chart(s: &mut AppState) {
    let Some(id) = s.chart_open else {
        return;
    };
    if charts::find(&s.charts, id).is_some() {
        return;
    }
    s.chart_open = None;
    s.chart_title = None;
    if s.panel == Panel::Chart {
        s.panel = Panel::None;
    }
}

/// Whether a workbook still has unwritten changes after the save whose message was number `save_seq` was written: the save covers the
/// changes sent before it, not the ones sent after it (`last_change` is the number of the last message that changed the workbook).
#[must_use]
pub const fn dirty_after_save(last_change: u64, save_seq: u64) -> bool {
    last_change > save_seq
}

/// `send` for a command that changes the workbook: it has unwritten changes from now, nothing typed in it is blank any more, and a
/// save sent before this message does not cover it (`AppState::last_change`).
fn send_changing(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, command: Command, pending: Pending, post: Post) {
    s.doc.dirty = true;
    s.blank = false;
    send(info, app, s, command, pending, post);
    // (an Undo of the charts alone sends nothing: its change is in the next message)
    s.last_change = s.last_change.max(s.seq);
}

/// Fetches the window again if the snapshot does not hold it (a scroll, a
/// sheet switch) and nothing is on its way that will.
fn fetch_if_needed(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    // while the workbook loads, a view message is answered at once from the first picture, so it need not wait for the load's answer
    let loading = s.pending.values().any(|p| matches!(p, Pending::Opened { .. }));
    if (s.in_flight == 0 || loading) && !s.window_fetched() {
        send(info, app, s, Command::Fetch, Pending::Other, Post::None);
    }
}

/// The lines scripts read after a reply.
fn announce(s: &AppState) {
    let at = s.active();
    println!(
        "AZSHEETS_CELL {} {}",
        a1(at),
        s.cache.shown(at.row, at.column)
    );
    let stats = &s.cache.snapshot.stats;
    println!(
        "AZSHEETS_STATS count={} sum={}",
        stats.count,
        model::format_number(stats.sum, false)
    );
    let (fr, fc) = s.cache.snapshot.frozen;
    println!("AZSHEETS_FROZEN {fr} {fc}");
    let names: Vec<&str> = s.cache.snapshot.sheets.iter().map(|x| x.name.as_str()).collect();
    println!("AZSHEETS_SHEETS {}", names.join(","));
}

/// The cursor on `at`, the window scrolled to show it (a few rows of
/// context above).
fn go_to(s: &mut AppState, sheet: u32, range: CellGridRange) {
    s.sheet = sheet;
    let mut view = CellGridView::create();
    view.active = range.first;
    view.anchor = range.first;
    view.ranges = CellGridRangeVec::from_vec(vec![range]);
    let (rows, columns) = s.window_cells();
    let (rows, columns) = (u32::try_from(rows).unwrap_or(30), u32::try_from(columns).unwrap_or(12));
    if range.first.row >= view.top_row + rows.saturating_sub(2) {
        view.top_row = range.first.row.saturating_sub(3);
    }
    if range.first.column >= view.left_column + columns.saturating_sub(1) {
        view.left_column = range.first.column.saturating_sub(1);
    }
    s.view = view;
}

/// A reply arrives: the snapshot (if it is the newest), the command's
/// extras, the post step's outcome.
fn apply_reply(
    info: &mut CallbackInfo,
    app: &RefAny,
    s: &mut AppState,
    reply: Reply,
    io: Option<Result<String, Unwritten>>,
) {
    s.in_flight = s.in_flight.saturating_sub(1);
    let pending = s.pending.remove(&reply.seq).unwrap_or(Pending::Other);
    // a write that came back with no outcome at all (the engine could not make the file) is a failed write too
    let write_without_outcome = matches!(pending, Pending::Saved | Pending::Kept) && io.is_none();
    println!(
        "AZSHEETS_REPLY {} {}",
        reply.seq,
        if reply.result.is_ok() { "ok" } else { "err" }
    );
    match &reply.result {
        Ok(()) => {}
        Err(e) => {
            s.message = t_text(&engine::error_text(e));
        }
    }
    // the history of the charts has as many entries for the command as the engine made steps (a refused command can have made some)
    s.charts_settled(reply.seq, reply.steps);
    match io {
        Some(Ok(text)) => match pending {
            Pending::Saved => {
                s.saving = s.saving.saturating_sub(1);
                s.save_failed = false;
                s.kept = s.kept.max(reply.seq);
                // the write covers the changes sent before it, not the ones sent after it
                s.doc.dirty = dirty_after_save(s.last_change, reply.seq);
                s.message = t_args("azsheets-saved", &[("title", Arg::from(&s.doc.title))]);
                if let (false, Some(origin)) = (reply.lossy.is_empty(), s.doc.origin.as_ref()) {
                    let list = reply.lossy.iter().map(|key| t(key)).collect::<Vec<_>>().join(", ");
                    s.message = t_args("azsheets-saved-origin-kept", &[("name", Arg::from(file_name_of(std::path::Path::new(origin)))), ("list", Arg::from(list.as_str()))]);
                }
                println!("AZSHEETS_SAVED {text}");
                if s.close_after_save && s.saving_total() == 0 {
                    // "Save" in the close question: every workbook is written, now the window goes.
                    s.close_after_save = false;
                    info.close_window();
                }
            }
            Pending::Kept => {
                s.saving = s.saving.saturating_sub(1);
                s.save_failed = false;
                s.kept = s.kept.max(reply.seq);
                s.autosave.took(reply.elapsed_ms);
                // the file a workbook was opened from still has the old version: only Save writes it
                if s.doc.origin.is_none() {
                    s.doc.dirty = dirty_after_save(s.last_change, reply.seq);
                }
                if s.close_after_save && s.saving_total() == 0 && !s.any_dirty() {
                    s.close_after_save = false;
                    info.close_window();
                }
            }
            Pending::Exported => {
                s.message = share_out(info, s, &text);
                println!("AZSHEETS_EXPORTED {text}");
            }
            _ => {}
        },
        Some(Err(e)) => {
            if matches!(pending, Pending::Saved | Pending::Kept) {
                s.saving = s.saving.saturating_sub(1);
                s.save_failed = true;
                if e.kept {
                    s.kept = s.kept.max(reply.seq);
                }
            }
            // A failed save keeps the window (and the work) open.
            s.close_after_save = false;
            s.message = t_text(&e.why);
        }
        None => {}
    }
    if write_without_outcome {
        s.saving = s.saving.saturating_sub(1);
        s.save_failed = true;
        s.close_after_save = false;
    }
    match &pending {
        Pending::Find => match reply.found {
            Some(at) => {
                let cell = to_cell(at);
                go_to(s, at.sheet, CellGridRange { first: cell, last: cell });
                s.find_status = t_args("azsheets-found-in", &[("cell", Arg::from(a1(at)))]);
                s.bar.set_search_status(azul_appkit::command_bar::SearchStatus { total: 1, current: 1 });
            }
            None => {
                s.bar.set_search_status(azul_appkit::command_bar::SearchStatus::default());
                s.find_status = t_args("azsheets-not-found", &[("text", Arg::from(&s.find))]);
                // the search line has no dialog to say it in
                if s.panel != Panel::Find {
                    s.message = s.find_status.clone();
                }
            }
        },
        Pending::Replaced => {
            if let Some(n) = reply.count {
                s.find_status = t_args("azsheets-cells-replaced", &[("count", Arg::from(n))]);
            }
        }
        Pending::SumRange(at) => {
            let formula = match reply.area {
                Some(area) => format!("=SUM({})", a1_area(area)),
                None => String::from("=SUM()"),
            };
            let cursor = if reply.area.is_some() {
                formula.chars().count()
            } else {
                5
            };
            let cell = to_cell(*at);
            if s.view.active == cell {
                s.view.edit_mode = CellGridEditMode::Edit;
                s.view.edit_text = AzString::from(formula);
                s.view.edit_cursor = u32::try_from(cursor).unwrap_or(0);
            }
        }
        Pending::RemoveDuplicates => {
            if let Some(n) = reply.count {
                s.message = t_args("azsheets-duplicates-removed", &[("count", Arg::from(n))]);
            }
        }
        Pending::Filter => {
            if let Some(n) = reply.count {
                s.message = t_args("azsheets-rows-filtered", &[("count", Arg::from(n))]);
            }
        }
        Pending::Opened { id, job, note } => {
            s.finish_opening(*job);
            if reply.result.is_ok() {
                said_opened(s);
                if !note.is_empty() {
                    s.message = format!("{} {note}", s.message);
                }
                println!("AZSHEETS_OPENED {id}");
            } else {
                s.opening = false;
            }
        }
        Pending::Copied(area) => {
            // the grid put what is on screen on the clipboard; this is all of the area, unless something else was copied meanwhile
            if let (Some(text), Some(clip)) = (&reply.csv, s.clipboard.as_mut().filter(|clip| clip.area == *area && reply.csv.as_ref() != Some(&clip.text))) {
                info.set_clipboard_content(plain_text(text));
                clip.text.clone_from(text);
                // the clipboard answers the last copy only
                let says = s.copying.taken_back().flatten();
                s.copying.asked(says);
            }
        }
        Pending::Pdf => write_pdf(info, app, s, &ViewCache::of(reply.snapshot.clone())),
        Pending::Copy(name) => match reply.saved.clone() {
            Some(bytes) => azul_appkit::share::save_copy(name, XLSX_MIME, bytes, app.clone(), on_copy_saved),
            None => s.message = t("azsheets-copy-failed"),
        },
        Pending::Other | Pending::Saved | Pending::Kept | Pending::Exported | Pending::Show(_) => {}
    }
    let refused = reply.result.is_err();
    // The answer to a load is the finished workbook: it is shown although the views asked for while it loaded (the first picture) carry
    // higher numbers.
    let loaded = matches!(pending, Pending::Opened { .. });
    // A view answered from the first picture that arrives after the answer to the load is out of date: the workbook is on screen.
    let stale_picture = reply.provisional && !s.pending.values().any(|p| matches!(p, Pending::Opened { .. }));
    if !stale_picture && (reply.seq >= s.applied || loaded) {
        s.applied = s.applied.max(reply.seq);
        let snapshot = reply.snapshot;
        if snapshot.sheet != s.sheet {
            // The sheet shown is gone (deleted): the engine clamped it.
            s.sheet = snapshot.sheet;
            s.view = CellGridView::create();
        }
        s.cache = Arc::new(ViewCache::of(snapshot));
        announce(s);
    }
    if let (Pending::Show(back), true) = (&pending, refused) {
        // the sheet that was to be shown is not there: the one that was shown stays
        s.sheet = *back;
        s.view = CellGridView::create();
    }
    fetch_if_needed(info, app, s);
}

/// The MIME type of an Excel workbook.
const XLSX_MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

/// The person answered the "Save a copy" dialog (a cancel says nothing).
extern "C" fn on_copy_saved(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let answer = azul_appkit::share::copy_answer(result);
    with_app(&mut data, &mut info, |_info, _app, s| s.message = answer.sentence().unwrap_or_default())
}

/// The writeback of a reply.
extern "C" fn on_reply(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let taken = msg
        .downcast_mut::<ReplyMsg>()
        .and_then(|mut m| Some((m.answer.take()?, m.book.clone())));
    let Some((answer, sent)) = taken else {
        return Update::DoNothing;
    };
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let (reply, posted) = match answer {
        Answer::Came { reply, posted } => (*reply, posted),
        Answer::Lost { seq } => {
            s.finish_engine_job(seq);
            let book = s.book_of(&sent, seq);
            s.with_book(&book, |s| s.answer_lost(seq));
            finish_closing(&mut info, &handle, s, &book);
            return Update::RefreshDom;
        }
    };
    s.finish_engine_job(reply.seq);
    let (io, own) = posted.map_or((None, None), |posted| (Some(posted.io), posted.own));
    let mut book = s.book_of(&sent, reply.seq);
    let mut was_called = None;
    if let Some((own, title)) = own.as_ref().filter(|_| book == sent) {
        // another device changed the file it had: this window's workbook is the one with the new id
        s.moved_to(&sent, own);
        book.clone_from(own);
        was_called = s.with_book(own, |s| s.take_own_title(title));
    }
    if s.is_open(&book) {
        let moved = own.as_ref().is_some_and(|(own, _)| *own == book);
        if moved {
            // the window that was to close with this write stays: the person has not read yet that there are two workbooks now
            s.close_after_save = false;
        }
        // a workbook that is not on screen is on screen for the moment its reply is applied
        let said = s.with_book(&book, |s| {
            let saved = s.pending.get(&reply.seq) == Some(&Pending::Saved);
            let file_left = matches!(io, Some(Err(_))) || (saved && !reply.lossy.is_empty() && s.doc.origin.is_some());
            apply_reply(&mut info, &handle, s, reply, io);
            (s.doc.title.clone(), file_left)
        });
        finish_closing(&mut info, &handle, s, &book);
        if let (true, Some((title, file_left))) = (moved, said) {
            // the sentence names the document as the person knows it
            let title = was_called.unwrap_or(title);
            let changed = t_args("azsheets-changed-elsewhere", &[("title", Arg::from(title.as_str()))]);
            // that the file it came from was not written, or nothing at all, is said too
            s.message = if file_left { format!("{changed} {}", s.message) } else { changed };
        }
    } else if let Some(Err(e)) = io {
        // the workbook was closed while its message was on the way; a write that went wrong still says so
        s.message = t_text(&e.why);
    }
    Update::RefreshDom
}

// ==== Storage jobs: listing, loading, importing, writing a file ====

/// A blocking storage call for a worker thread.
enum Job {
    /// The workbooks in the data folder.
    List { drive: Arc<dyn Drive> },
    /// `sheets/<id>.xlsx` and its sidecar.
    Load { drive: Arc<dyn Drive>, id: String },
    /// An `.xlsx` the user picked from anywhere on disk (outside the data
    /// tree: read once, saved into the tree like any workbook).
    Import { path: PathBuf, in_place: bool },
    /// The same file once the person typed the password it asked for: the bytes it was read as, so the disk is not read twice.
    ImportProtected { path: PathBuf, in_place: bool, bytes: Arc<Vec<u8>>, password: String },
    /// A CSV file the user picked from anywhere on disk: read, its delimiter found, turned into the table the engine pastes.
    /// `comma`: the engine that takes it reads numbers with a decimal comma.
    ImportCsv { path: PathBuf, comma: bool },
    /// Bytes to `key` in the data tree (the PDF export).
    Write { drive: Arc<dyn Drive>, key: String, bytes: Vec<u8> },
}

/// A workbook a job loaded.
struct LoadedBook {
    id: String,
    bytes: Vec<u8>,
    sidecar: Sidecar,
    /// What its files in the data folder were when they were read (none for a file from outside).
    marks: storage::Marks,
    /// Read from a file outside the data tree.
    imported: bool,
    /// What the file has that the app does not keep (`None` for a workbook of the data tree).
    lost: Option<azoffice::report::Report>,
    /// The person opened the file in place, but the copy has another form (the file is old or protected), so it is not written back.
    left_alone: bool,
    /// How the file was read: as a package, an old binary file read through a conversion, or a file whose end was missing.
    origin: azoffice::open::Origin,
    /// The first picture of a workbook that is heavy: what the grid shows while the engine loads it.
    peek: Option<Arc<azoffice::xlsx_peek::Peek>>,
}

/// What a job answers (its failure as words the UI thread says: a worker has no language).
enum JobDone {
    Listed(Result<Vec<(String, Sidecar)>, Text>),
    Loaded(Result<LoadedBook, Text>),
    /// The file is protected, or the password was not its own: the question for the person, with the file's bytes.
    Asks { path: PathBuf, in_place: bool, refusal: azoffice::package::Refusal, bytes: Arc<Vec<u8>> },
    Wrote(Result<String, Text>),
    /// (id, the table, the title): a CSV file read.
    LoadedCsv(Result<(String, csv_tsv::Parsed, String), Text>),
}

/// `Err` with the sentence of the stop when the job was cancelled or ran out of time: the work of a job asks between its steps.
fn stopped(token: &Token) -> Result<(), Text> {
    token.check().map_err(|stop| Text::from(Phrase::new(stop.key())))
}

fn run_job(job: Job, token: &Token) -> JobDone {
    match job {
        Job::List { drive } => JobDone::Listed(
            storage::list(&*drive).map_err(|e| failed("azsheets-list-failed", &e)),
        ),
        Job::Load { drive, id } => JobDone::Loaded(
            storage::load(&*drive, &id)
                .map_err(|e| failed("azsheets-open-failed", &e))
                .and_then(|(bytes, sidecar, marks)| {
                    token.progress(0.35, "kit-job-word-checking");
                    stopped(token)?;
                    checked_xlsx(&bytes)?;
                    token.progress(0.7, "kit-job-word-parsing");
                    stopped(token)?;
                    let peek = first_look(&bytes, Some(sidecar.sheet as usize))?;
                    let origin = azoffice::open::Origin::Package;
                    Ok(LoadedBook { id: id.clone(), bytes, sidecar, marks, imported: false, lost: None, left_alone: false, origin, peek })
                }),
        ),
        Job::Import { path, in_place } => import_file(&path, in_place, None, token),
        Job::ImportProtected { path, in_place, bytes, password } => import_file(&path, in_place, Some((bytes, password)), token),
        Job::ImportCsv { path, comma } => JobDone::LoadedCsv(
            std::fs::read(&path)
                .map_err(|e| {
                    Text::from(
                        Phrase::new("azsheets-read-failed")
                            .arg("name", file_name_of(&path))
                            .arg("why", e.to_string()),
                    )
                })
                .and_then(|bytes| {
                    csv_tsv::to_tsv_for(&csv_tsv::text_of(&bytes), comma).map_err(|why| {
                        Text::from(
                            Phrase::new("azsheets-read-failed")
                                .arg("name", file_name_of(&path))
                                .arg("why", why),
                        )
                    })
                })
                .map(|parsed| {
                    let title = path
                        .file_stem()
                        .map_or_else(|| String::from("Imported"), |s| s.to_string_lossy().into_owned());
                    (storage::new_id(), parsed, title)
                }),
        ),
        Job::Write { drive, key, bytes } => JobDone::Wrote(
            write_new(&*drive, &key, &bytes)
                .map(|key| storage::shown_path(&*drive, &key))
                .map_err(|e| {
                    Text::from(Phrase::new("azsheets-write-failed").arg("name", file_name_of(std::path::Path::new(&key))).arg("why", e.to_string()))
                }),
        ),
    }
}

/// The workbook file at `path`, read, checked and made ready for an engine. `unlocked` is the file's bytes and the password the person typed
/// for it, when the file asked for one before: the disk is not read twice. A protected file without its password is a question
/// ([`JobDone::Asks`]), not a failure.
fn import_file(path: &std::path::Path, in_place: bool, unlocked: Option<(Arc<Vec<u8>>, String)>, token: &Token) -> JobDone {
    token.progress(0.1, "kit-job-word-reading");
    let (file, password) = match unlocked {
        Some((bytes, password)) => (bytes, Some(password)),
        None => match std::fs::read(path) {
            Ok(file) => (Arc::new(file), None),
            Err(e) => {
                let said = Phrase::new("azsheets-read-failed").arg("name", file_name_of(path)).arg("why", e.to_string());
                return JobDone::Loaded(Err(Text::from(said)));
            }
        },
    };
    token.progress(0.35, "kit-job-word-checking");
    if let Err(text) = stopped(token) {
        return JobDone::Loaded(Err(text));
    }
    let checked = match checked_xlsx_with(&file, password.as_deref()) {
        Ok(checked) => checked,
        Err(Unchecked::Asks(refusal)) => return JobDone::Asks { path: path.to_path_buf(), in_place, refusal, bytes: file },
        Err(Unchecked::Said(text)) => return JobDone::Loaded(Err(text)),
    };
    let seen = storage::mark_of(&file);
    JobDone::Loaded(loaded_book(path, in_place, checked, token).map(|mut book| {
        book.sidecar.origin_seen = book.sidecar.origin.is_some().then_some(seen);
        book
    }))
}

/// The workbook of a file that was checked: its title, where a save goes, and the first picture of a heavy one.
fn loaded_book(path: &std::path::Path, in_place: bool, checked: Checked, token: &Token) -> Result<LoadedBook, Text> {
    let Checked { package: bytes, report: lost, origin } = checked;
    token.progress(0.7, "kit-job-word-parsing");
    stopped(token)?;
    let title = path.file_stem().map_or_else(|| String::from("Imported"), |s| s.to_string_lossy().into_owned());
    let mut sidecar = Sidecar::titled(&title);
    // a desktop's file is saved back to where it came from, as long as the save loses nothing of it
    // (`lossless`); a phone's is the system's working copy
    // (an old or protected file is never written back: the copy has another form)
    let left_alone = in_place && origin != azoffice::open::Origin::Package;
    sidecar.origin = (in_place && !left_alone).then(|| path.display().to_string());
    let peek = first_look(&bytes, None)?;
    Ok(LoadedBook { id: storage::new_id(), bytes, sidecar, marks: storage::Marks::default(), imported: true, lost: Some(lost), left_alone, origin, peek })
}

/// The workbook limits: a sheet of a million cells inflates to a few hundred MiB of XML, so a part may be bigger than a document's.
static WORKBOOK_LIMITS: azoffice::package::Limits = azoffice::package::Limits {
    max_file_bytes: 64 << 20,
    max_entries: 10_000,
    max_part_bytes: 256 << 20,
    max_xml_bytes: 256 << 20,
    max_total_bytes: 768 << 20,
    max_ratio: 250,
    ratio_from_bytes: 8 << 20,
    max_legacy_sheet_bytes: 12 << 20,
};

/// A workbook file checked before the engine sees it: within the limits, no zip bomb, an Excel file; and what it has that the app does
/// not keep (charts, pivot tables, notes, pictures on the sheet), for the message bar. An old `.xls` file or one with a default
/// password comes back as the package the engine reads.
struct Checked {
    package: Vec<u8>,
    report: azoffice::report::Report,
    origin: azoffice::open::Origin,
}

fn checked_xlsx(bytes: &[u8]) -> Result<Checked, Text> {
    checked_xlsx_with(bytes, None).map_err(|why| match why {
        Unchecked::Said(text) => text,
        Unchecked::Asks(refusal) => Text::from(azul_appkit::office::refusal_phrase(&refusal)),
    })
}

/// Why a workbook file was not checked: a sentence, or the question for its password.
enum Unchecked {
    Said(Text),
    Asks(azoffice::package::Refusal),
}

/// [`checked_xlsx`] with the password of a protected file; a protected file without it, or with a wrong one, is [`Unchecked::Asks`].
fn checked_xlsx_with(bytes: &[u8], password: Option<&str>) -> Result<Checked, Unchecked> {
    use azoffice::{open::Family, package::Refusal};
    let said = |refusal: &Refusal| Unchecked::Said(Text::from(azul_appkit::office::refusal_phrase(refusal)));
    let opened = match azoffice::open::open(bytes, &WORKBOOK_LIMITS, password) {
        Ok(opened) => opened,
        Err(refusal) if unlock::asks_for_a_password(&refusal) => return Err(Unchecked::Asks(refusal)),
        Err(refusal) => return Err(said(&refusal)),
    };
    if opened.family != Family::Excel {
        return Err(said(&Refusal::WrongKind { found: opened.family.kind() }));
    }
    azoffice::xlsx::check_sheets(&opened.package).map_err(|r| said(&r))?;
    let report = azoffice::report::xlsx(&opened.package, &opened.info, &[]);
    Ok(Checked { package: opened.package, report, origin: opened.origin })
}

/// The most a workbook may take to open before the app gives up on it: the load runs on, nobody waits for it, and the window says so.
const OPEN_BUDGET: std::time::Duration = std::time::Duration::from_secs(600);

/// The pre-analysis of a workbook file, before an engine sees it: a file over the limits of what an engine holds is refused with a
/// sentence, and a heavy workbook gets the first picture that is shown while the engine loads it (the saved values of one sheet).
fn first_look(bytes: &[u8], sheet: Option<usize>) -> Result<Option<Arc<azoffice::xlsx_peek::Peek>>, Text> {
    let limits = if cfg!(any(target_os = "android", target_os = "ios")) {
        &azoffice::xlsx_scan::PHONE_LIMITS
    } else {
        &azoffice::xlsx_scan::DESKTOP_LIMITS
    };
    let scan = azoffice::xlsx_scan::scan(bytes).map_err(|refusal| Text::from(azul_appkit::office::refusal_phrase(&refusal)))?;
    scan.within(limits).map_err(|refusal| Text::from(azul_appkit::office::refusal_phrase(&refusal)))?;
    Ok(scan.is_heavy().then(|| azoffice::xlsx_peek::Peek::open(bytes, sheet).ok()).flatten().map(Arc::new))
}

/// What a job says it does, to what, and how the message bar shows it: the listing of the workbooks is no news until it takes a while, and
/// a write has no Cancel.
fn job_label(job: &Job) -> (&'static str, String, job_ui::How) {
    let name_of = |path: &std::path::Path| path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    match job {
        Job::List { .. } => ("kit-job-opening", String::new(), job_ui::How::Quiet),
        Job::Load { id, .. } => ("kit-job-opening", id.clone(), job_ui::How::Cancellable),
        Job::Import { path, .. } | Job::ImportProtected { path, .. } | Job::ImportCsv { path, .. } => ("kit-job-opening", name_of(path), job_ui::How::Cancellable),
        Job::Write { key, .. } => ("kit-job-exporting", key.rsplit('/').next().unwrap_or(key).to_string(), job_ui::How::Fixed),
    }
}

/// Starts `job` on a thread as a job of the board: the window stays free, the status bar says what it does, and Cancel stops it.
fn spawn_job(info: &mut CallbackInfo, app: &RefAny, board: &Board, job: Job) {
    let (verb, subject, how) = job_label(&job);
    let spec = job_ui::Spec { verb, subject: &subject, budget: Some(OPEN_BUDGET) };
    job_ui::spawn_as(info, app, board, spec, how, move |token| Ok(run_job(job, token)), on_job_done, Some(on_job_stopped));
}

/// A job's answer.
extern "C" fn on_job_done(mut app: RefAny, mut msg: RefAny, mut info: CallbackInfo) -> Update {
    let handle = app.clone();
    let Some(mut guard) = app.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    let s = &mut *guard;
    let Some((_, outcome)) = job_ui::finished::<JobDone>(&mut msg, &s.board) else {
        return Update::DoNothing;
    };
    let done = match outcome {
        Outcome::Done(done) => done,
        // cancelled or out of time: the window said so when it stopped, and what the work made is thrown away
        Outcome::Stopped(stop) => {
            s.opening = false;
            s.message = t(stop.key());
            return Update::RefreshDom;
        }
        Outcome::Failed(text) => {
            s.opening = false;
            s.message = t_text(&text);
            return Update::RefreshDom;
        }
    };
    match done {
        JobDone::Listed(Ok(list)) => s.workbooks = list,
        JobDone::Listed(Err(e)) | JobDone::Wrote(Err(e)) | JobDone::Loaded(Err(e)) | JobDone::LoadedCsv(Err(e)) => {
            s.message = t_text(&e);
            s.opening = false;
        }
        JobDone::LoadedCsv(Ok((id, parsed, title))) => open_csv(&mut info, &handle, s, id, parsed, title),
        JobDone::Asks { path, in_place, refusal, bytes } => {
            s.opening = false;
            unlock::ask_for_password(s, &refusal, path, in_place, bytes);
        }
        JobDone::Wrote(Ok(path)) => {
            s.message = share_out(&mut info, s, &path);
            let note = std::mem::take(&mut s.export_note);
            if !note.is_empty() {
                s.message = format!("{} {note}", s.message).trim_start().to_string();
            }
            println!("AZSHEETS_EXPORTED {path}");
        }
        JobDone::Loaded(Ok(LoadedBook { id, bytes, sidecar, marks, imported, lost, left_alone, origin, peek })) => {
            // said after "Opened X.": what the file has that the app does not show (a save keeps it in the file), that it is an old
            // file read through a conversion or a file whose end was missing, and that it is not written back
            let mut note = lost.as_ref().and_then(azul_appkit::office::lost_kept).unwrap_or_default();
            if let Some(how) = azul_appkit::office::origin_note(origin) {
                if !note.is_empty() {
                    note.push(' ');
                }
                note.push_str(&how);
            }
            if left_alone {
                if !note.is_empty() {
                    note.push(' ');
                }
                note.push_str(&t("azsheets-origin-left-alone"));
            }
            open_bytes(&mut info, &handle, s, OpenedBook { id, bytes, sidecar, marks, imported, peek, note });
        }
    }
    Update::RefreshDom
}

/// The status bar says which workbook was opened, when the person asked for it (`AppState::opening`): it said "Opening ..." while the
/// file was read on its thread, and that sentence would stay over a workbook that is open.
fn said_opened(s: &mut AppState) {
    if std::mem::take(&mut s.opening) {
        s.message = t_args("azsheets-opened", &[("name", Arg::from(s.doc.title.clone()))]);
    }
}

/// A workbook file that was read and checked, on its way to an engine.
struct OpenedBook {
    id: String,
    bytes: Vec<u8>,
    sidecar: Sidecar,
    marks: storage::Marks,
    imported: bool,
    /// The first picture of a heavy workbook.
    peek: Option<Arc<azoffice::xlsx_peek::Peek>>,
    /// The sentences said after "Opened X.".
    note: String,
}

/// The app's part of a job that was stopped from the outside (Cancel, the time budget): its book is taken out of the open ones, the
/// engine thread of it is let go (it finishes its load alone and finds nobody), and the window says so.
fn on_job_stopped(app: &mut RefAny, info: &mut CallbackInfo, job: JobId, stop: Stop) {
    let _ = with_app(app, info, |info, app, s| {
        s.opening = false;
        s.message = t(stop.key());
        // A job on a thread of the kit stays on the board until its result arrives (`job_ui::finished` ignores it). The load of a
        // workbook is the engine's: it has no result to wait for once its book is gone.
        let Some(at) = s.opening_jobs.iter().position(|(j, _)| *j == job) else {
            return;
        };
        let (_, book) = s.opening_jobs.remove(at);
        s.board.finish(job);
        abandon_book(info, app, s, &book);
    });
}

/// The part of the app the board's timer and the Cancel button tell.
fn job_hooks(app: &RefAny) -> job_ui::Hooks {
    job_ui::Hooks { app: app.clone(), on_stopped: on_job_stopped }
}

/// Takes the workbook `id` out of the open ones without writing it: what Cancel does to a workbook that is still loading. The only open
/// workbook is replaced by a new blank one.
fn abandon_book(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    s.sheet_book = None;
    s.sheet_menu = None;
    if !s.is_open(id) {
        return;
    }
    if s.open_count() == 1 {
        new_workbook(info, app, s, false);
    }
    s.drop_book(id);
    s.screen = Screen::Workbook;
}

/// Shows a loaded workbook: the engine loads the bytes, the view comes
/// from the sidecar.
fn open_bytes(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, book: OpenedBook) {
    let OpenedBook { id, bytes, sidecar, marks, imported, peek, note } = book;
    if s.is_open(&id) {
        // the same file twice: the one that is open is shown
        switch_book(info, app, s, &id);
        said_opened(s);
        return;
    }
    commit_in_place(info, app, s);
    if !s.make_room(&id, spawn_book_engine) {
        s.opening = false;
        return;
    }
    storage::shown(&s.seen, &id, marks);
    s.blank = false;
    s.last_change = 0;
    s.kept = 0;
    s.save_failed = false;
    s.saving = 0;
    s.collab = false;
    s.doc = DocInfo {
        id: id.clone(),
        title: if sidecar.title.is_empty() {
            id.clone()
        } else {
            sidecar.title.clone()
        },
        // a file opened where it is has everything already; a copy the system handed over is in no file
        // of the person's yet; one from the data folder can be ahead of its file
        dirty: sidecar.ahead || (imported && sidecar.origin.is_none()),
        origin: sidecar.origin.clone(),
        origin_seen: sidecar.origin_seen,
    };
    s.zoom = sidecar.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
    s.charts = sidecar.charts.clone();
    s.charts.truncate(charts::MAX_CHARTS);
    s.rule_texts = sidecar.rule_texts.clone();
    s.rule_texts.truncate(conditional_panel::TEXTS_MAX);
    s.chart_log.clear();
    s.chart_open = None;
    s.chart_title = None;
    s.sheet_menu = None;
    s.view_mode = page_layout::ViewMode::Flow;
    s.screen = Screen::Workbook;
    let active = to_cell(CellAddr::new(sidecar.sheet, sidecar.active.0.max(1), sidecar.active.1.max(1)));
    go_to(s, sidecar.sheet, CellGridRange { first: active, last: active });
    s.view.top_row = u32::try_from(sidecar.top_left.0 - 1).unwrap_or(0);
    s.view.left_column = u32::try_from(sidecar.top_left.1 - 1).unwrap_or(0);
    let name = s.doc.title.clone();
    // The load is a job on the board: the status bar says "Opening ..." with its progress and Cancel stops it. The engine builds the
    // workbook in the background; the view message sent right behind it is answered at once, from the first picture.
    let (job, token) = s.board.start("kit-job-opening", &name, Some(OPEN_BUDGET));
    s.opening_jobs.push((job, id.clone()));
    job_ui::ensure_poll(info, &s.board, Some(job_hooks(app)));
    let has_picture = peek.is_some();
    let command = Command::Load { bytes: Arc::new(bytes), name, peek, token: Some(token) };
    send(info, app, s, command, Pending::Opened { id, job: Some(job), note }, Post::None);
    // the window is drawn from the first picture while the workbook is built; a workbook with none is drawn when it is built
    if has_picture {
        send(info, app, s, Command::Fetch, Pending::Other, Post::None);
    }
}

/// Shows a CSV file as a new workbook: the engine starts an empty one and the table is pasted at A1 (a workbook nobody saved yet).
fn open_csv(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: String, parsed: csv_tsv::Parsed, title: String) {
    commit_in_place(info, app, s);
    if !s.make_room(&id, spawn_book_engine) {
        s.opening = false;
        return;
    }
    s.blank = false;
    s.last_change = 0;
    s.kept = 0;
    s.save_failed = false;
    s.saving = 0;
    s.collab = false;
    s.doc = DocInfo {
        id,
        title: title.clone(),
        dirty: true,
        origin: None,
        origin_seen: None,
    };
    said_opened(s);
    s.sheet = 0;
    s.view = CellGridView::create();
    s.zoom = 100;
    s.screen = Screen::Workbook;
    s.panel = Panel::None;
    send(info, app, s, Command::New { name: title }, Pending::Other, Post::None);
    let cut = (parsed.cut_rows, parsed.cut_columns);
    let command = Command::Paste {
        at: CellAddr::new(0, 1, 1),
        tsv: parsed.tsv,
    };
    send_changing(info, app, s, command, Pending::Other, Post::None);
    if cut != (0, 0) {
        s.message = t_args(
            "azsheets-csv-cut",
            &[
                ("rows", Arg::from(csv_tsv::MAX_ROWS)),
                ("columns", Arg::from(csv_tsv::MAX_COLUMNS)),
            ],
        );
    }
}

/// The sidecar of the workbook on screen.
fn sidecar_of(s: &AppState) -> Sidecar {
    let at = s.active();
    Sidecar {
        title: s.doc.title.clone(),
        zoom: s.zoom,
        sheet: s.sheet,
        active: (at.row, at.column),
        top_left: (
            i32::try_from(s.view.top_row).unwrap_or(0) + 1,
            i32::try_from(s.view.left_column).unwrap_or(0) + 1,
        ),
        modified: storage::now_secs(),
        origin: s.doc.origin.clone(),
        origin_seen: s.doc.origin_seen,
        ahead: false,
        apart: false,
        charts: s.charts.clone(),
        rule_texts: s.rule_texts.clone(),
        own_title: azul_appkit::own_version::title_now(&s.doc.title),
    }
}

/// Saves the workbook on screen as `sheets/<id>.xlsx` (+ sidecar), and into the file it was opened from. A cell being edited is part
/// of what is saved.
fn save(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    commit_in_place(info, app, s);
    write(info, app, s, Pending::Saved);
}

/// Writes the workbook on screen: all of it for a Save, the copy in the data folder for a write that comes by itself (`Pending::Kept`).
fn write(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, pending: Pending) {
    let post = Post::Save {
        drive: Arc::clone(&s.drive),
        seen: Arc::clone(&s.seen),
        written: Arc::clone(&s.written),
        id: s.doc.id.clone(),
        number: s.seen.number(),
        sidecar: sidecar_of(s),
        origin: pending == Pending::Saved,
    };
    let before = s.in_flight;
    send(info, app, s, Command::Save, pending, post);
    if s.in_flight > before {
        s.saving += 1;
    }
}

/// Once a second: the workbooks with changes are written when they are due ([`autosave::Autosave`]). A cell that is being edited stays
/// open, its text is written when it is entered.
extern "C" fn on_autosave_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    let app = data.clone();
    if let Some(mut guard) = data.downcast_mut::<AppState>() {
        let s = &mut *guard;
        let newest = s.newest_change();
        if s.autosave.tick(newest) {
            for id in s.unkept_ids() {
                s.with_book(&id, |s| write(&mut info.callback_info, &app, s, Pending::Kept));
            }
        }
    }
    TimerCallbackReturn::continue_unchanged()
}

/// The text typed into a cell and not entered yet (`None`: nothing is edited, or it is what the cell has).
fn open_edit(s: &AppState) -> Option<String> {
    let at = s.active();
    let typed = s.view.edit_text.as_str();
    (s.view.edit_mode != CellGridEditMode::None && typed != s.cache.input(at.row, at.column)).then(|| typed.to_string())
}

/// Enters what is typed in the cell being edited; the cursor stays on it. The workbook is about to be written, left or closed, and what
/// is typed belongs to it.
fn commit_in_place(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    let typed = open_edit(s);
    let at = s.active();
    if s.view.edit_mode != CellGridEditMode::None {
        cancel_edit(s);
    }
    if let Some(input) = typed {
        run(info, app, s, Command::SetInput { at, input });
    }
}

/// Whether the numbers of a new engine have a decimal comma: the language of the window says it.
fn decimal_comma() -> bool {
    azul_appkit::l10n::locale().to_ascii_lowercase().starts_with("de")
}

/// `text` as the content of the clipboard of the system.
fn plain_text(text: &str) -> ClipboardContent {
    ClipboardContent {
        plain_text: AzString::from(text),
        styled_runs: StyledTextRunVec::create(),
        html: OptionString::None,
        files: StringVec::create(),
        image: azul::option::OptionU8Vec::None,
        link: OptionString::None,
        concealed: false,
    }
}

/// Takes the cells of `area` for a paste. The grid put what it shows on the clipboard of the system already (`by_grid`), for the ribbon it
/// is done here. The window holds the rows on screen: the engine is asked for the cells, and for the text of an area that goes on below them.
fn copy(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, area: CellArea, cut: bool, by_grid: bool) {
    let text = clip::shown_text(&s.cache, area);
    if !by_grid {
        info.set_clipboard_content(plain_text(&text));
    }
    let says = (!by_grid).then(|| {
        let said = if cut { "azsheets-cut-area" } else { "azsheets-copied-area" };
        t_args(said, &[("area", Arg::from(a1_area(area)))])
    });
    s.copying.asked(says);
    s.clipboard = Some(clip::Clip { book: s.doc.id.clone(), area, cut, text });
    // the engine takes the cells themselves, as they are now
    run_with(info, app, s, Command::CopyText { area }, Pending::Copied(area));
}

/// Pastes at `at`: the cells copied here as long as `text`, what the clipboard of the system has, is theirs, else that text.
fn paste(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, at: CellAddr, text: Option<&str>) {
    match clip::pasted(s.clipboard.as_ref(), &s.doc.id, text) {
        clip::Pasted::Cells(clip) => {
            if !clip::stays(&clip, at) {
                run(info, app, s, Command::CopyCells { source: clip.area, to: at, cut: clip.cut });
            }
            if clip.cut {
                // a cut moves its cells once
                s.clipboard = None;
            }
        }
        clip::Pasted::Text(tsv) => run(info, app, s, Command::Paste { at, tsv }),
        clip::Pasted::Nothing => s.message = t("azsheets-nothing-copied"),
    }
}

/// Writes every open workbook that has changes (the app is leaving the foreground, or the window's close question was answered Save).
fn save_all(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    commit_in_place(info, app, s);
    for id in s.dirty_ids() {
        s.with_book(&id, |s| save(info, app, s));
    }
}

/// The engine of a workbook opened beside the others: its own thread.
fn spawn_book_engine() -> std::io::Result<Sender<EngineMsg>> {
    let comma = decimal_comma();
    worker::spawn_engine_with(move || make_engine(comma), ironcalc_builder(comma))
}

/// Shows the open workbook `id` (the one on screen is parked in its place).
fn switch_book(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    if s.doc.id != id {
        commit_in_place(info, app, s);
    }
    s.screen = Screen::Workbook;
    s.sheet_book = None;
    s.sheet_menu = None;
    if s.show_book(id) {
        // the window may have changed size while it was parked
        fetch_if_needed(info, app, s);
    }
}

/// Closes workbook `id`. One with changes is written first and goes when the write has landed ([`finish_closing`]): on a full disk it
/// stays, with everything in it. Then the one that slid into its place is shown. The only open workbook is replaced by a new blank one.
fn close_book(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    s.sheet_book = None;
    s.sheet_menu = None;
    // before the write below says something of its own
    let now = Instant::now();
    let told = s.still_told(id, now);
    if !s.is_open(id) {
        return;
    }
    if s.doc.id == id {
        commit_in_place(info, app, s);
    }
    if s.dirty_ids().iter().any(|dirty| dirty == id) {
        s.with_book(id, |s| save(info, app, s));
    }
    if s.with_book(id, |s| s.saving).unwrap_or(0) > 0 {
        if !s.closing.iter().any(|closing| closing == id) {
            s.closing.push(id.to_string());
        }
        s.screen = Screen::Workbook;
        return;
    }
    if s.with_book(id, |s| s.doc.dirty).unwrap_or(false) {
        // nothing could be sent: what is on screen is the last there is of it
        match s.close_unsaved(id, told, now) {
            CloseUnsaved::Stays => return,
            // the write that was tried said to close this workbook, and the sentence would stand over the next one
            CloseUnsaved::Goes => s.message.clear(),
        }
    }
    let_go(info, app, s, id);
}

/// How long the sentence of [`ToldUnsaved`] stands before a close counts as an answer to it. A double click, and a key that is held down on the
/// Close button, come sooner.
const READ_IN: std::time::Duration = std::time::Duration::from_secs(1);

/// The sentence that said that the workbook `book` can only close without its last changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToldUnsaved {
    book: String,
    sentence: String,
    since: Instant,
}

/// Whether a workbook whose changes cannot be written closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseUnsaved {
    /// The message says why.
    Stays,
    /// Its engine has stopped, so nothing can save the changes any more, and the person closed it again when they had time to read the
    /// sentence about it. Or the data folder has all of them.
    Goes,
}

/// Takes workbook `id` out of the window.
fn let_go(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    if s.open_count() == 1 {
        if s.blank {
            // nothing to close: it is the empty workbook already
            return;
        }
        new_workbook(info, app, s, false);
    }
    s.drop_book(id);
    s.screen = Screen::Workbook;
}

/// Whether a workbook that waited for its write may close: the write landed (`failed` is false), or only the file it was opened from could
/// not be written and everything up to its last change is in the data folder, where the list has it, marked as ahead of its file.
#[must_use]
pub const fn may_close(failed: bool, kept: u64, last_change: u64) -> bool {
    !failed || (kept > 0 && kept >= last_change)
}

/// A message of workbook `id` was answered: when it waits for its write to close, it closes now, or stays when the write failed.
fn finish_closing(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, id: &str) {
    let Some(at) = s.closing.iter().position(|closing| closing == id) else {
        return;
    };
    let (saving, failed, kept, last_change) = s.with_book(id, |s| (s.saving, s.save_failed, s.kept, s.last_change)).unwrap_or((0, false, 0, 0));
    if saving > 0 {
        return;
    }
    s.closing.remove(at);
    if !failed {
        close_book(info, app, s, id);
    } else if may_close(failed, kept, last_change) {
        // the message says why its file was not written, and it stands while the workbook goes
        let said = std::mem::take(&mut s.message);
        let_go(info, app, s, id);
        s.message = said;
    }
}

/// Whether a save writes the file the workbook was opened from: a desktop's own file, never a phone's working copy.
const fn writes_back() -> bool {
    cfg!(not(any(target_os = "android", target_os = "ios")))
}

/// The biggest `.xlsx` AzSheets reads to open it: the file is a zip of XML, which unpacks to many times its size.
const OPEN_CAP_BYTES: u64 = 32 << 20;

/// The ONE function of AzSheets for a file that comes from outside the data tree (the Open dialog's pick, the command line; the file
/// the system hands to the app, when that API is on master): refused with a sentence above the cap, else read on a worker thread and
/// saved into the tree like any workbook.
fn open_external(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, path: PathBuf, in_place: bool) {
    if let Some(sentence) = azul_appkit::share::open_refusal_at(&path, OPEN_CAP_BYTES) {
        s.message = sentence;
        return;
    }
    s.message = t_args("azsheets-opening-path", &[("name", Arg::from(file_name_of(&path)))]);
    s.opening = true;
    let job = if csv_tsv::is_csv(&path) {
        Job::ImportCsv { path, comma: decimal_comma() }
    } else {
        Job::Import { path, in_place: in_place && writes_back() }
    };
    spawn_job(info, app, &s.board, job);
}

/// The ONE function of AzSheets for a file that goes out: what the person is told once the export is written into the data tree's
/// exports folder (`path`); the platform's share sheet takes the place of the sentence in `azul_appkit::share::share_out`.
fn share_out(info: &mut CallbackInfo, s: &AppState, path: &str) -> String {
    azul_appkit::share::share_out(info, path, without_mark(&s.doc.title))
}

// ==== The grid's data and looks ====

/// What the grid's data and style callbacks read: the snapshot, shared.
struct GridSource {
    cache: Arc<ViewCache>,
}

/// The cell `cell` (0-based) of the snapshot.
fn source_cell(data: &mut RefAny, cell: CellGridCellRef) -> Option<(String, ValueKind, CellGridCellStyle)> {
    let src = data.downcast_ref::<GridSource>()?;
    let row = i32::try_from(cell.row).ok()? + 1;
    let column = i32::try_from(cell.column).ok()? + 1;
    let v = src.cache.cell(row, column)?;
    let style = src
        .cache
        .styles
        .get(v.style as usize)
        .cloned()
        .unwrap_or_else(CellGridCellStyle::create);
    Some((v.formatted.clone(), v.kind, style))
}

extern "C" fn cell_data(mut data: RefAny, cell: CellGridCellRef) -> CellGridCell {
    match source_cell(&mut data, cell) {
        Some((text, kind, _)) => CellGridCell {
            text: AzString::from(text),
            kind: grid_kind(kind),
        },
        None => CellGridCell {
            text: AzString::from(""),
            kind: CellGridCellKind::Empty,
        },
    }
}

extern "C" fn cell_look(mut data: RefAny, cell: CellGridCellRef) -> CellGridCellStyle {
    source_cell(&mut data, cell).map_or_else(CellGridCellStyle::create, |(_, _, style)| style)
}

/// The most common of `sizes` (the sheet's default), else `fallback`.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn common_size(sizes: &[(i32, f64)], fallback: f32) -> f32 {
    let mut counts: HashMap<i64, usize> = HashMap::new();
    for (_, px) in sizes {
        let key = (*px * 10.0).round() as i64;
        *counts.entry(key).or_insert(0) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|(k, n)| (*n, *k))
        .map_or(fallback, |(k, _)| k as f32 / 10.0)
}

/// The sizes that differ from `default`, as the grid's overrides.
fn size_overrides(sizes: &[(i32, f64)], default: f32) -> CellGridSizeVec {
    #[allow(clippy::cast_possible_truncation)]
    let v: Vec<CellGridSize> = sizes
        .iter()
        .filter(|(_, px)| (*px as f32 - default).abs() > 0.05)
        .map(|(i, px)| CellGridSize {
            size: *px as f32,
            index: u32::try_from(*i - 1).unwrap_or(0),
        })
        .collect();
    CellGridSizeVec::from_vec(v)
}

fn grid(s: &AppState, app: &RefAny) -> Dom {
    let snap = &s.cache.snapshot;
    let column_default = common_size(&snap.column_widths, 100.0);
    let row_default = common_size(&snap.row_heights, 25.0);
    let name = snap
        .sheets
        .get(s.sheet as usize)
        .map_or_else(|| t("azsheets-sheet"), |x| x.name.clone());
    let source = RefAny::new(GridSource {
        cache: Arc::clone(&s.cache),
    });
    let grid = CellGrid::create(
        u32::try_from(LAST_ROW).unwrap_or(1_048_576),
        u32::try_from(LAST_COLUMN).unwrap_or(16_384),
    )
    .with_id(ids::GRID)
    .with_accessibility_name(AzString::from(name))
    .with_view(s.view.clone())
    .with_viewport(s.window.0, s.grid_viewport_height())
    .with_zoom(s.grid_zoom())
    .with_default_sizes(column_default, row_default)
    .with_column_widths(size_overrides(&snap.column_widths, column_default))
    .with_row_heights(size_overrides(&snap.row_heights, row_default))
    .with_merges(CellGridRangeVec::from_vec(
        snap.merges.iter().map(|m| to_range(*m)).collect(),
    ))
    // each chart is a bubble at the bottom right corner of its anchor cell: the flow of the sheet is the plain grid and the bubbles
    .with_markers(CellGridRangeVec::from_vec(
        charts::on_sheet(&s.charts, s.sheet)
            .map(|c| {
                let cell = to_cell(CellAddr::new(c.sheet, c.row, c.column));
                CellGridRange { first: cell, last: cell }
            })
            .collect(),
    ))
    .with_frozen(
        u32::try_from(snap.frozen.0).unwrap_or(0),
        u32::try_from(snap.frozen.1).unwrap_or(0),
    )
    .with_content_extent(
        u32::try_from(snap.extent.0).unwrap_or(0),
        u32::try_from(snap.extent.1).unwrap_or(0),
    )
    // no lines: a small cross where the corners of the cells would be (the workbook's gridlines setting turns the crosses on or off)
    .with_show_grid_lines(false)
    .with_grid_dots(snap.grid_lines)
    // No column letters and no row numbers unless the View tab asks for them (a phone never): the address of the selection stands on
    // the selection itself.
    .with_show_headers(s.show_headers && !s.phone)
    .with_data_source(source.clone(), cell_data as CellGridDataSourceCallbackType)
    .with_style_source(source, cell_look as CellGridStyleSourceCallbackType)
    .with_on_event(app.clone(), on_grid_event as CellGridOnEventCallbackType)
    .dom();
    // the keyboard is the grid's as soon as it is there: a person types into a new workbook without a click (a phone would open its keyboard)
    if s.phone { grid } else { grid.with_attribute(AttributeType::Autofocus) }
}

// ==== The ribbon ====

/// A command of the ribbon (and of the keyboard shortcuts).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The Format Cells dialog on its tab (0 Number .. 4 Fill).
    FormatCells(u8),
    /// Merge & Center the selection, or unmerge the merge the cursor is in.
    MergeCenter,
    /// The Conditional Formatting panel.
    Conditional,
    /// Sets the cell style at this index of `cell_styles::NAMES` on the selected cells.
    ApplyStyle(usize),
    /// The drawer of all the cell styles.
    AllStyles,
    /// Shows the workbook as the flow (the grid) or as the pages of the report.
    SetViewMode(page_layout::ViewMode),
    Undo,
    Redo,
    Paste,
    Cut,
    Copy,
    Bold,
    Italic,
    Underline,
    Strike,
    Grow,
    Shrink,
    InkRed,
    InkAuto,
    FillYellow,
    FillGreen,
    FillNone,
    AlignLeft,
    AlignCenter,
    AlignRight,
    AlignTop,
    AlignMiddle,
    AlignBottom,
    Wrap,
    FormatCurrency,
    FormatPercent,
    DecimalMore,
    DecimalLess,
    BordersAll,
    BordersOutline,
    BordersNone,
    InsertRow,
    InsertColumn,
    DeleteRow,
    DeleteColumn,
    InsertSheet,
    /// Collaboration of the workbook on screen: on when it is off, off when it is on (the command `/collaboration`; UI only).
    ToggleCollab,
    DeleteSheet,
    DuplicateSheet,
    RenameSheet,
    SheetLeft,
    SheetRight,
    TabColor,
    AutoSum,
    FillDown,
    FillRight,
    SortAsc,
    SortDesc,
    Filter,
    ClearFilter,
    RemoveDuplicates,
    Find,
    Replace,
    ClearContents,
    ClearFormats,
    Chart,
    InsertFunction,
    NameManager,
    DefineName,
    CalculateNow,
    FreezePanes,
    FreezeTopRow,
    FreezeFirstColumn,
    Unfreeze,
    Gridlines,
    Headings,
    ZoomIn,
    ZoomOut,
    Zoom100,
    Save,
    ExportCsv,
    ExportPdf,
    /// Save a copy as an Excel file where the person chooses (the system's save dialog).
    SaveCopyFile,
    /// The tick of the File band: enter what is typed in the formula field.
    CommitEdit,
    /// The cross of the File band: give up what is typed.
    CancelEdit,
    /// The File pages (the backstage).
    FilePages,
    /// The dots of a phone's quadrant: the menu of the commands that have no button of their own (`ui_sheet::more_sheet`).
    MoreMenu,
    /// The chart pane's Export as PDF: the chart of the selected range on a page.
    ExportChartPdf,
}

/// A ribbon button's click data.
struct ActionRef {
    app: RefAny,
    action: Action,
}

/// Every ribbon button runs an [`Action`] through `on_action` (azlin-appkit's ribbon
/// builder).
impl RibbonCommand for Action {
    fn click_data(self, app: &RefAny) -> RefAny {
        action_ref(app, self)
    }

    fn on_click() -> ButtonOnClickCallbackType {
        on_action
    }
}

/// A ribbon tab named `name` (a key, said in the window's language).
fn tab(name: &str, groups: Vec<RibbonGroup>) -> RibbonTab {
    RibbonTab::create(label(name)).with_groups(groups)
}

fn ribbon(s: &AppState, app: &RefAny, strip: &shell::Strip) -> Dom {
    let style = s.active_style();
    let (fr, fc) = s.cache.snapshot.frozen;
    // HOME: the Text and Cells commands are rows of icon-only buttons (named for assistive technology) and the styles are chips, so the
    // whole tab fits a 1280 px window (labelled, Cells and Editing fell off its right edge and could not be clicked).
    let home = tab(
        "azsheets-tab-home",
        vec![
            group(
                "azsheets-clipboard",
                vec![
                    large(app, "content_paste", "azsheets-paste", Action::Paste),
                    column(vec![
                        small(app, "content_cut", "azsheets-cut", Action::Cut),
                        small(app, "content_copy", "azsheets-copy", Action::Copy),
                    ]),
                ],
            ),
            // Bold, Italic and Underline: three small icons
            group(
                "azsheets-text",
                vec![column(vec![row(vec![
                    icon_button(app, "format_bold", "azsheets-bold", Action::Bold, style.bold),
                    icon_button(app, "format_italic", "azsheets-italic", Action::Italic, style.italic),
                    icon_button(app, "format_underlined", "azsheets-underline", Action::Underline, style.underline),
                ])])],
            )
            .with_icon(AzString::from("text_format")),
            // The cell styles as seven chips and "All styles" (the drawer of every style), the style of the cursor's cell lit; Rules (the
            // conditional formats) and Format Cells (the dialog with everything a style does not set) stand beside them
            group(
                "azsheets-styles",
                vec![
                    RibbonItem::Custom(ui_styles::chips(app, cell_styles::lit(&style))),
                    column(vec![
                        small(app, "rule", "azsheets-rules", Action::Conditional),
                        small(app, "tune", "azsheets-format-cells", Action::FormatCells(0)),
                    ]),
                ],
            )
            .with_icon(AzString::from("style")),
            group(
                "azsheets-cells",
                vec![column(vec![
                    row(vec![
                        icon_button(app, "table_rows", "azsheets-insert-row", Action::InsertRow, false),
                        icon_button(app, "view_column", "azsheets-insert-column", Action::InsertColumn, false),
                        icon_button(app, "add_box", "azsheets-insert-sheet", Action::InsertSheet, false),
                    ]),
                    row(vec![
                        icon_button(app, "delete_sweep", "azsheets-delete-row", Action::DeleteRow, false),
                        icon_button(app, "delete", "azsheets-delete-column", Action::DeleteColumn, false),
                        icon_button(app, "delete_forever", "azsheets-delete-sheet", Action::DeleteSheet, false),
                    ]),
                    row(vec![
                        icon_button(app, "drive_file_rename_outline", "azsheets-rename-sheet", Action::RenameSheet, false),
                        icon_button(app, "arrow_back", "azsheets-move-sheet-left", Action::SheetLeft, false),
                        icon_button(app, "arrow_forward", "azsheets-move-sheet-right", Action::SheetRight, false),
                        icon_button(app, "palette", "azsheets-tab-color", Action::TabColor, false),
                    ]),
                ])],
            ),
            group(
                "azsheets-editing",
                vec![
                    large(app, "functions", "azsheets-autosum", Action::AutoSum),
                    column(vec![
                        small(app, "sort_by_alpha", "azsheets-sort-a-z", Action::SortAsc),
                        small(app, "filter_alt", "azsheets-filter", Action::Filter),
                        row(vec![
                            icon_button(app, "arrow_downward", "azsheets-fill-down", Action::FillDown, false),
                            icon_button(app, "arrow_forward", "azsheets-fill-right", Action::FillRight, false),
                            icon_button(app, "backspace", "azsheets-clear-contents", Action::ClearContents, false),
                            icon_button(app, "find_replace", "azsheets-replace", Action::Replace, false),
                        ]),
                    ]),
                    large(app, "search", "azsheets-find", Action::Find),
                ],
            ),
            // the last ones, as in the other document apps
            group(
                "azsheets-steps",
                vec![column(vec![
                    icon_button(app, "undo", "azsheets-undo", Action::Undo, false),
                    icon_button(app, "redo", "azsheets-redo", Action::Redo, false),
                ])],
            ),
        ],
    );
    let insert = tab(
        "azsheets-tab-insert",
        vec![
            group(
                "azsheets-charts",
                vec![
                    large(app, "insert_chart", "azsheets-chart", Action::Chart),
                    column(vec![small(app, "picture_as_pdf", "azsheets-chart-export-pdf", Action::ExportChartPdf)]),
                ],
            ),
            group("azsheets-functions", vec![large(app, "functions", "azsheets-function", Action::InsertFunction)]),
        ],
    );
    let formulas = tab(
        "azsheets-tab-formulas",
        vec![
            group(
                "azsheets-function-library",
                vec![
                    large(app, "functions", "azsheets-insert-function", Action::InsertFunction),
                    large(app, "functions", "azsheets-autosum", Action::AutoSum),
                ],
            ),
            group(
                "azsheets-defined-names",
                vec![
                    large(app, "badge", "azsheets-name-manager", Action::NameManager),
                    column(vec![small(app, "label", "azsheets-define-name", Action::DefineName)]),
                ],
            ),
            group(
                "azsheets-calculation",
                vec![large(app, "calculate", "azsheets-calculate-now", Action::CalculateNow)],
            ),
        ],
    );
    let data = tab(
        "azsheets-tab-data",
        vec![
            group(
                "azsheets-sort-filter",
                vec![
                    column(vec![
                        small(app, "arrow_upward", "azsheets-sort-a-z", Action::SortAsc),
                        small(app, "arrow_downward", "azsheets-sort-z-a", Action::SortDesc),
                    ]),
                    large(app, "filter_alt", "azsheets-filter", Action::Filter),
                    column(vec![small(app, "filter_alt_off", "azsheets-clear-filter", Action::ClearFilter)]),
                ],
            ),
            group(
                "azsheets-data-tools",
                vec![large(app, "cleaning_services", "azsheets-remove-duplicates", Action::RemoveDuplicates)],
            ),
            group(
                "azsheets-export",
                vec![
                    large(app, "description", "azsheets-csv", Action::ExportCsv),
                    large(app, "picture_as_pdf", "azsheets-pdf", Action::ExportPdf),
                ],
            ),
        ],
    );
    let view = tab(
        "azsheets-tab-view",
        vec![
            group(
                "azsheets-show",
                vec![column(vec![
                    toggle(app, "grid_on", "azsheets-gridlines", Action::Gridlines, s.cache.snapshot.grid_lines),
                    toggle(app, "view_headline", "azsheets-headings", Action::Headings, s.show_headers),
                ])],
            ),
            group(
                "azsheets-group-views",
                [page_layout::ViewMode::Flow, page_layout::ViewMode::Pages]
                    .into_iter()
                    .map(|mode| large_toggle(app, mode.icon(), mode.key(), Action::SetViewMode(mode), s.view_mode == mode))
                    .collect(),
            ),
            group(
                "azsheets-window",
                vec![
                    large(app, "view_compact", "azsheets-freeze-panes", Action::FreezePanes),
                    column(vec![
                        toggle(app, "vertical_align_top", "azsheets-freeze-top-row", Action::FreezeTopRow, fr == 1 && fc == 0),
                        toggle(app, "border_left", "azsheets-freeze-first-column", Action::FreezeFirstColumn, fr == 0 && fc == 1),
                        small(app, "grid_off", "azsheets-unfreeze-panes", Action::Unfreeze),
                    ]),
                ],
            ),
            group(
                "azsheets-zoom",
                vec![column(vec![
                    small(app, "zoom_in", "azsheets-zoom-in", Action::ZoomIn),
                    small(app, "zoom_out", "azsheets-zoom-out", Action::ZoomOut),
                    small(app, "fit_screen", "100%", Action::Zoom100),
                ])],
            ),
        ],
    );
    // File (tab 0) is the location of the workbook. Home (tab 1) is the three rows: on a phone they are the whole tab, on a desktop the
    // groups follow them. The other tabs are the bands.
    let file = RibbonTab::create(label("azsheets-tab-file"))
        .with_icon("folder")
        .with_location(crate::ui_location::location(s, app, strip.width));
    let home = if strip.phone { tab("azsheets-tab-home", Vec::new()) } else { home };
    let tabs = vec![
        file,
        home.with_icon("home").with_location(band(s, app, strip.phone, strip.width)),
        insert.with_icon("add_circle"),
        formulas.with_icon("functions"),
        data.with_icon("table_chart"),
        view.with_icon("visibility"),
    ];
    // FILE is the selected pill while the File pages are on screen
    let active = if backstage_shown(s) { 0 } else { s.ribbon_tab.min(tabs.len() - 1) };
    shell::dress_ribbon(
        Ribbon::create(tabs)
            .with_active_tab(active)
            .with_on_tab_click(app.clone(), on_ribbon_tab as RibbonOnTabClickCallbackType),
        strip,
    )
    .dom_desktop()
    .with_id(ids::RIBBON)
}

// ==== The formula bar ====

/// Text inputs reporting to the app with their purpose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    NameBox,
    Formula,
    Rename,
    /// The title in the view of a chart.
    ChartTitle,
}

pub(crate) struct FieldRef {
    pub(crate) app: RefAny,
    pub(crate) field: Field,
}

/// A field reporting as `which`; its placeholder a key (or nothing).
fn field(app: &RefAny, which: Field, text: &str, placeholder: &str) -> TextInput {
    let data = || {
        RefAny::new(FieldRef {
            app: app.clone(),
            field: which,
        })
    };
    TextInput::create()
        .with_text(AzString::from(text))
        .with_placeholder(label(placeholder))
        .with_on_text_input(data(), on_field_text as TextInputOnTextInputCallbackType)
        .with_on_virtual_key_down(data(), on_field_key as TextInputOnVirtualKeyDownCallbackType)
}

/// A function the autocomplete offers, clicked.
struct SuggestionRef {
    app: RefAny,
    name: &'static str,
}

/// One button of the band's grid: an icon, a name for a screen reader, the action it runs. A button that has nothing to do says why.
fn band_icon(app: &RefAny, icon: &str, key: &str, action: Action, unavailable: Option<&str>, phone: bool) -> Dom {
    azul_appkit::edit_line::band_button(
        icon,
        key,
        action_ref(app, action),
        on_action as ButtonOnClickCallbackType,
        None,
        unavailable,
        phone,
    )
}

/// The Home tab's band, three rows.
///
/// - The selected range, small, in a fixed-width face, with a pencil in front (the name box: a cell address typed there goes to the cell).
/// - The content of the cell, or what is being typed, big and without a box, with a pencil in front. Beside the rows stand four buttons
///   of one size in a 2x2 grid: the tick and the cross (they act only while a cell is edited), the sum and the File pages (the fourth
///   slot, the menu). The quadrant stands over the whole height of the band.
/// - A search bar for the sheet, a line of italic text with a magnifier in front and, on a desktop, the quick actions of the commands
///   at its right end. A line that starts with a slash is a command.
///
/// On a phone the band is the whole tab. On a desktop it stands at the left of the groups.
///
/// The function catalogue is the rail's button, and the sum is the rail's too; both are here for a mouse as well.
fn band(s: &AppState, app: &RefAny, phone: bool, window_width: f32) -> Dom {
    let at = s.active();
    let range = s.name_box.clone().unwrap_or_else(|| ui_band::name_of(s));
    let editing = s.view.edit_mode != CellGridEditMode::None;
    let formula = if editing {
        s.view.edit_text.as_str().to_string()
    } else {
        s.cache.input(at.row, at.column)
    };
    let reporting = |which: Field| RefAny::new(FieldRef { app: app.clone(), field: which });
    let binding = |id: &str, text: &str, name: &str, which: Field| {
        Binding::create(id, text, name)
            .with_on_text(reporting(which), on_field_text as TextInputOnTextInputCallbackType)
            .with_on_key(reporting(which), on_field_key as TextInputOnVirtualKeyDownCallbackType)
    };
    let mut formula_line = binding(ids::FORMULA.as_str(), &formula, "azsheets-formula-bar", Field::Formula);
    // a desktop's quadrant is the tab's groups: while a cell is edited the ✓ and the ✗ stand in front of the formula (R-095)
    if editing && !phone {
        formula_line = formula_line.with_leading(edit_keys(app));
    }
    let band = HomeBand::create(
        ids::FORMULA_ROW.as_str(),
        Row::Edit(binding(ids::NAME_BOX.as_str(), &range, "azsheets-name-box", Field::NameBox)),
        Row::Edit(formula_line),
        azul_appkit::command_bar::command_bar::<AppState>(app, s, window_width),
    )
    .with_buttons(quadrant(app, editing, phone))
    .with_phone(phone);
    if phone {
        band.dom()
    } else {
        band.with_width(azul_appkit::home_band::LEAD_PX).dom()
    }
}

/// The glyph of the ✓ and the ✗ in front of a desktop's formula bar, px: small beside the big line, the spreadsheet convention.
const EDIT_KEY_GLYPH_PX: u32 = 18;

/// The ✓ and the ✗ in front of a desktop's formula bar while a cell is edited: Enter and Escape for the mouse and a touch laptop
/// (the keys, and a click away, keep working).
pub(crate) fn edit_keys(app: &RefAny) -> Vec<Dom> {
    [
        (ids::FORMULA_COMMIT, "check", "azsheets-enter-edit", Action::CommitEdit),
        (ids::FORMULA_CANCEL, "close", "azsheets-cancel-edit", Action::CancelEdit),
    ]
    .into_iter()
    .map(|(id, icon, key, action)| {
        azul_appkit::edit_line::bare_icon_button(
            icon,
            label(key),
            action_ref(app, action),
            on_action as ButtonOnClickCallbackType,
            None,
            None,
            EDIT_KEY_GLYPH_PX,
            "flex-grow: 0; flex-shrink: 0; min-width: 28px; min-height: 28px; margin-right: 2px;",
        )
        .with_id(id)
    })
    .collect()
}

/// The four buttons of a phone's quadrant. While no cell is edited: the chart of the selection, the function catalogue, the percent format
/// and the menu of the rest ([`ui_sheet::more_sheet`]). While a cell is edited: Enter, Cancel, the sum and the same menu.
pub(crate) fn quadrant_actions(editing: bool) -> [(&'static str, &'static str, Action); 4] {
    if editing {
        [
            ("check", "azsheets-enter-edit", Action::CommitEdit),
            ("close", "azsheets-cancel-edit", Action::CancelEdit),
            ("functions", "azsheets-sum", Action::AutoSum),
            ("more_horiz", "azsheets-more", Action::MoreMenu),
        ]
    } else {
        [
            ("insert_chart", "azsheets-chart", Action::Chart),
            ("functions", "azsheets-function-catalogue", Action::InsertFunction),
            ("percent", "azsheets-percent", Action::FormatPercent),
            ("more_horiz", "azsheets-more", Action::MoreMenu),
        ]
    }
}

fn quadrant(app: &RefAny, editing: bool, phone: bool) -> Vec<Dom> {
    quadrant_actions(editing).into_iter().map(|(icon, key, action)| band_icon(app, icon, key, action, None, phone)).collect()
}

/// The functions whose name starts with what is typed in the cell (the autocomplete), as a row of links above the grid; `None`
/// while nothing is typed or nothing matches.
fn suggestions(s: &AppState, app: &RefAny) -> Option<Dom> {
    if s.view.edit_mode == CellGridEditMode::None {
        return None;
    }
    let text = s.view.edit_text.as_str();
    let (_, prefix) = functions::typed_name(text, s.view.edit_cursor as usize)?;
    let found = functions::by_prefix(&prefix, SUGGESTIONS);
    if found.is_empty() {
        return None;
    }
    let mut row = Dom::create_div().with_id(ids::SUGGESTIONS).with_css(
        "display: flex; flex-direction: row; align-items: center; flex-grow: 0; padding: 2px 8px; font-size: 0.8rem; \
         overflow-x: auto;",
    );
    for f in found {
        row.add_child(
            Button::with_type(AzString::from(f.signature()), azul::widgets::ButtonType::Link)
                .with_on_click(
                    RefAny::new(SuggestionRef {
                        app: app.clone(),
                        name: f.name,
                    }),
                    on_suggestion as ButtonOnClickCallbackType,
                )
                .dom()
                .with_css("margin-right: 8px;"),
        );
    }
    Some(row)
}

/// The workbook's body: the autocomplete row while a formula is typed, the name a sheet is being given, the grid, the Format Cells
/// dialog while open. The worksheets are in the sidebar (each with its pen) and not under the grid.
fn workbook_body(s: &AppState, app: &RefAny) -> Dom {
    let mut document = Dom::create_div()
        .with_id(ids::WORKBOOK)
        .with_css("position: relative; display: flex; flex-direction: column; flex-grow: 1; min-height: 0px;");
    let completing = suggestions(s, app);
    // the card of the formula stands over the grid, under the row of the functions the typed letters name
    let card_top = if completing.is_some() { SUGGESTIONS_ROW_PX } else { 0 };
    if let Some(row) = completing {
        document.add_child(row);
    }
    if let Some(card) = ui_band::card(s, card_top) {
        document.add_child(card);
    }
    if let Some(row) = rename_row(s, app) {
        document.add_child(row);
    }
    document.add_child(
        Dom::create_div()
            .with_css("display: flex; flex-direction: row; flex-grow: 1; min-height: 0px;")
            .with_child(match s.view_mode {
                page_layout::ViewMode::Flow => grid(s, app),
                page_layout::ViewMode::Pages => ui_pages::strip(s, app),
            }),
    );
    if let Some(d) = &s.format {
        document.add_child(format_dialog::dialog(d, app));
    }
    document
}

// ==== The name of a sheet ====

/// The row above the grid while a sheet is being renamed (the pen of its row in the sidebar opens it): the sheet's name in a field,
/// Enter keeps it and Escape leaves it as it was. `None` while no sheet is being renamed.
fn rename_row(s: &AppState, app: &RefAny) -> Option<Dom> {
    let (_, text) = s.renaming.as_ref()?;
    Some(
        Dom::create_div()
            .with_css(
                "display: flex; flex-direction: row; align-items: center; flex-grow: 0; padding: 4px 8px; \
                 border-bottom: 1px solid rgba(128, 128, 128, 0.35); @theme(flora) { border-bottom: 1px solid system:separator; }",
            )
            .with_child(
                field(app, Field::Rename, text, "azsheets-sheet-name")
                    .with_accessibility_name(label("azsheets-sheet-name"))
                    .dom()
                    .with_id(ids::SHEET_RENAME)
                    .with_attribute(AttributeType::Autofocus)
                    .with_css("flex-grow: 1; max-width: 320px; margin: 0px;"),
            ),
    )
}

// ==== Zoom and labels ====

/// The zoom range in percent: what the zoom buttons and the zoom commands reach.
const ZOOM_MIN: u32 = 10;
/// See [`ZOOM_MIN`].
const ZOOM_MAX: u32 = 400;

/// Labels for a Segmented / DropDown / TabHeader (one helper for the
/// app's dialogs and panels): keys said in the window's language.
pub(crate) fn strs<'a>(items: impl IntoIterator<Item = &'a str>) -> StringVec {
    StringVec::from_vec(items.into_iter().map(label).collect())
}

/// The data of a button that runs `action`.
fn action_ref(app: &RefAny, action: Action) -> RefAny {
    RefAny::new(ActionRef {
        app: app.clone(),
        action,
    })
}

/// The thin bar at the foot of the window. It exists only while the app has something to say: a job that runs (its line and Cancel) or a
/// message.
fn message_bar(s: &AppState, app: &RefAny) -> Dom {
    let mut segments = job_ui::segments(&s.board, Some(job_hooks(app)));
    let mut spoken = s.board.line().map(|line| job_ui::text(&line)).unwrap_or_default();
    if !s.message.is_empty() {
        segments.push(StatusBarSegment::create(AzString::from(s.message.as_str())));
        if !spoken.is_empty() {
            spoken.push_str(". ");
        }
        spoken.push_str(&s.message);
    }
    // a live region: a screen reader hears that a calculation or a save runs, and every message, as the bar shows it
    azul_appkit::notice::strip(segments).with_accessibility_info(AccessibilityInfo {
        is_live_region: true,
        ..AccessibilityInfo::named(AzString::from(spoken), AccessibilityRole::StatusBar)
    })
}

/// Whether the thin bar at the foot has something to say.
pub(crate) fn has_to_say(s: &AppState) -> bool {
    !s.message.is_empty() || s.board.line().is_some()
}

// ==== The side panel ====

/// A function picked in the Insert Function panel.
struct FunctionRef {
    app: RefAny,
    name: &'static str,
}

/// A defined name to delete.
struct NameRef {
    app: RefAny,
    index: usize,
}

/// What the pane that opens on demand holds: its title (a key) and its content. `None` while no panel is asked for.
fn panel_content(s: &AppState, app: &RefAny) -> Option<(&'static str, Dom)> {
    let body = || {
        Dom::create_div()
            .with_id(ids::SIDE_PANEL)
            .with_css("display: flex; flex-direction: column; flex-grow: 1; min-height: 0px; padding: 8px; overflow-y: auto;")
    };
    // A key said, plain words (a name and its formula) as they are.
    let line = |text: &str| Dom::create_p_with_text(label(text)).with_css("font-size: 0.8rem; margin: 2px 0px;");
    match s.panel {
        Panel::None => None,
        Panel::Conditional => Some(("azsheets-cond-rule", conditional_panel::panel(s, app))),
        Panel::Styles => Some(("azsheets-all-styles", ui_styles::drawer(s, app))),
        Panel::Functions => {
            let mut p = body();
            for category in functions::Category::ALL {
                p.add_child(line(category.label()).with_css("font-weight: 600; margin-top: 6px;"));
                for f in functions::in_category(category) {
                    p.add_child(
                        Button::with_type(AzString::from(f.signature()), azul::widgets::ButtonType::Link)
                            .with_on_click(
                                RefAny::new(FunctionRef {
                                    app: app.clone(),
                                    name: f.name,
                                }),
                                on_insert_function as ButtonOnClickCallbackType,
                            )
                            .dom(),
                    );
                }
            }
            Some(("azsheets-insert-function", p))
        }
        Panel::Names => {
            let mut p = body();
            if s.cache.snapshot.names.is_empty() {
                p.add_child(line("azsheets-no-names"));
            }
            for (i, n) in s.cache.snapshot.names.iter().enumerate() {
                p.add_child(line(&format!("{}  {}", n.name, n.formula)));
                p.add_child(
                    Button::with_type(label("azsheets-delete"), azul::widgets::ButtonType::Link)
                        .with_on_click(
                            RefAny::new(NameRef {
                                app: app.clone(),
                                index: i,
                            }),
                            on_delete_name as ButtonOnClickCallbackType,
                        )
                        .dom(),
                );
            }
            Some(("azsheets-name-manager", p))
        }
        Panel::Find => {
            // The standard Find / Replace dialog (DEDUP_OFFICE D12): its fields, options and buttons report to on_find_event.
            let mut dialog = FindReplaceDialog::create(AzString::from(s.find.as_str()))
                .with_options(s.find_opts.match_case, s.find_opts.whole_word)
                .with_status(AzString::from(s.find_status.as_str()))
                .with_on_event(app.clone(), on_find_event as StandardDialogOnEventCallbackType);
            if s.show_replace {
                dialog = dialog.with_replace(AzString::from(s.replace.as_str()));
            }
            let title = if s.show_replace { "azsheets-find-replace" } else { "azsheets-find" };
            Some((title, body().with_child(dialog.dom().with_id(ids::FIND))))
        }
        Panel::Chart => ui_chart::body(s, app).map(|body| ("", body)),
    }
}

// ==== The backstage ====

/// A workbook of the Open list, clicked.
struct OpenRef {
    app: RefAny,
    index: usize,
}

/// A row of the File pages, clicked: its page opens (Options: the kit's settings).
struct NavRef {
    app: RefAny,
    index: usize,
}

/// The File pages inside the frame (`azul_appkit::pages_view`): on a desktop the list of pages at the left and the selected page beside it,
/// on a phone every page under its heading in one scroll. The kit's settings are the Options page while they are open.
pub(crate) fn backstage(s: &AppState, app: &RefAny, phone: bool) -> Dom {
    let pages: Vec<Page> = BACKSTAGE_ITEMS
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let page = Page::create(
                &backstage_word(name),
                BACKSTAGE_ICONS[index],
                backstage_page(s, app, name),
                RefAny::new(NavRef { app: app.clone(), index }),
                on_nav_row as ButtonOnClickCallbackType,
            )
            .with_row_id(&ids::backstage_row(name));
            if *name == "Options" {
                page.with_gap_before().with_terms(SETTINGS_TERMS)
            } else {
                page
            }
        })
        .collect();
    // the band's search line finds pages by their names and the names of their settings
    let (pages, selected) = found_pages(pages, backstage_row(s), azul_appkit::pages_view::needle_of(&s.bar, phone));
    pages_view(pages, selected, phone)
}

/// The row of the File pages that is selected: Options while the kit's settings are open, else the page the person chose.
pub(crate) fn backstage_row(s: &AppState) -> usize {
    if s.kit.as_ref().is_some_and(kit::settings_open) {
        OPTIONS_PANE
    } else {
        s.backstage_pane.min(BACKSTAGE_ITEMS.len() - 1)
    }
}

/// Whether the File pages are on screen (in place of the grid): the person chose one, or the kit's settings are open.
pub(crate) fn backstage_shown(s: &AppState) -> bool {
    s.screen == Screen::Backstage || s.kit.as_ref().is_some_and(kit::settings_open)
}

/// The glyphs of the rows of [`BACKSTAGE_ITEMS`], in their order.
static BACKSTAGE_ICONS: [&str; 9] = ["info", "note_add", "folder_open", "save", "save_as", "ios_share", "close", "settings", "help"];

/// One page of the File pages: its content under the list (desktop) or under its heading (phone).
fn backstage_page(s: &AppState, app: &RefAny, name: &str) -> Dom {
    let button = |name: &str, main: bool, action: Action| file_pages::button(name, main, action_ref(app, action), on_action as ButtonOnClickCallbackType);
    let of_app = |name: &str, main: bool, run: ButtonOnClickCallbackType| file_pages::button(name, main, app.clone(), run);
    let saved = || line(if s.doc.dirty { file_pages::CHANGED_KEY } else { file_pages::SAVED_KEY });
    // the file the workbook was opened from is written as well: the person has to know
    let origin = || s.doc.origin.as_ref().map(|path| line(&t_args("azsheets-save-origin", &[("path", Arg::from(path.as_str()))])));
    let parts = match name {
        "Info" => {
            let count = s.cache.snapshot.sheets.len();
            let mut parts = vec![file_pages::title(&s.doc.title), line(&t_args("azsheets-info-sheets", &[("count", Arg::from(count))])), saved()];
            parts.extend(origin());
            parts.push(actions(vec![button("azsheets-save", true, Action::Save)]));
            parts
        }
        "New" => vec![actions(vec![
            of_app("azsheets-blank-workbook", true, on_new_blank).with_id(ids::NEW_BLANK),
            of_app("azsheets-sample-workbook", false, on_new_sample).with_id(ids::NEW_SAMPLE),
        ])],
        "Open" => {
            let mut parts = vec![actions(vec![of_app(file_pages::OPEN_FILE_KEY, true, on_browse)])];
            if s.workbooks.is_empty() {
                parts.push(line("azsheets-no-workbooks"));
            } else {
                let row = |(index, (id, sidecar)): (usize, &(String, Sidecar))| {
                    let title = if sidecar.title.is_empty() { id.as_str() } else { sidecar.title.as_str() };
                    FileRow::create("table_chart", title, RefAny::new(OpenRef { app: app.clone(), index }), on_open_entry as ButtonOnClickCallbackType)
                        .with_id(ids::open_row(index))
                };
                parts.push(file_pages::rows(s.workbooks.iter().enumerate().map(row).collect()));
            }
            parts
        }
        "Save" => {
            let mut parts = vec![saved()];
            parts.extend(origin());
            parts.push(actions(vec![button("azsheets-save", true, Action::Save)]));
            parts
        }
        "Save As" => vec![actions(vec![
            button("azsheets-save-copy-file", true, Action::SaveCopyFile),
            of_app("azsheets-save-copy", false, on_save_as),
        ])],
        "Export" => {
            let row = |icon: &str, title: &str, action: Action| FileRow::create(icon, title, action_ref(app, action), on_action as ButtonOnClickCallbackType);
            vec![
                line("azsheets-export-pane"),
                file_pages::rows(vec![
                    row("table_rows", "azsheets-format-csv", Action::ExportCsv),
                    row("picture_as_pdf", "azsheets-format-pdf", Action::ExportPdf),
                ]),
            ]
        }
        "Close" => vec![actions(vec![of_app("azsheets-close-workbook", true, on_close_workbook)])],
        "Options" => match s.kit.as_ref().filter(|&k| kit::settings_open(k)) {
            // the kit's settings page, built only where it shows (it reads the kit's snapshot of the settings)
            Some(kit_ref) => vec![kit::settings_page(kit_ref, Vec::new())],
            None if s.kit.is_some() => {
                let open = RefAny::new(NavRef { app: app.clone(), index: OPTIONS_PANE });
                vec![actions(vec![file_pages::button(&backstage_word("Options"), true, open, on_nav_row as ButtonOnClickCallbackType)])]
            }
            None => vec![line("azsheets-no-settings")],
        },
        _ => {
            // The standard About box (DEDUP_OFFICE D12); OK goes back.
            vec![AboutDialog::create(AzString::from(ABOUT.name), AzString::from(ABOUT.version))
                    .with_icon(AzString::from("grid_on"))
                    .with_description(AzString::from(azul_appkit::l10n::app_word(ABOUT.name, "about-summary", ABOUT.summary)))
                    .with_copyright(label("azsheets-copyright"))
                    .with_credit(AzString::from("IronCalc 0.9.1"), AzString::from("MIT OR Apache-2.0"))
                    .with_credit(AzString::from("azul"), AzString::from("MIT"))
                    .with_on_event(app.clone(), on_about_event as StandardDialogOnEventCallbackType)
                    .dom()]
        }
    };
    file_pages::page(parts).with_id(ids::backstage_page(name))
}

extern "C" fn on_nav_row(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<NavRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |info, app, s| open_backstage_row(info, app, s, index))
}

/// A row of the File pages chosen: Save saves at once (like Excel's, the page only confirms), Options opens the kit's settings, any other
/// row leaves the settings and shows its page.
fn open_backstage_row(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, index: usize) {
    if index != OPTIONS_PANE {
        if let Some(kit_ref) = &s.kit {
            kit::close_settings(kit_ref);
        }
    }
    match BACKSTAGE_ITEMS.get(index).copied() {
        Some("Save") => {
            save(info, app, s);
            s.screen = Screen::Backstage;
            s.backstage_pane = index;
        }
        _ => backstage_pane(info, app, s, index),
    }
}

/// A backstage pane's name in the window's language (`azsheets-backstage-save-as` for
/// "Save As"; the name as it is without one).
fn backstage_word(name: &str) -> String {
    azul_appkit::l10n::named(ABOUT.name, "backstage", name)
}

// ==== The window ====

extern "C" fn layout(mut data: RefAny, info: LayoutCallbackInfo) -> Dom {
    // Reading the mode makes a light / dark switch rebuild the window.
    let _mode = info.get_mode();
    let window = (info.get_window_width(), info.get_window_height());
    let app = data.clone();
    // The engine's one rule for a phone's layout, asked while the DOM is built (a resize across 600 dp builds it again).
    let phone = shell::is_phone();
    // The system's text size (asking declares that this layout depends on it: it runs again when the user changes it).
    let text_scale = info.get_accessibility_preferences().text_scale.into_option().unwrap_or(1.0);
    // What the grid has room for is the window less the sidebar (the rail on a phone, the open sidebar on a desktop).
    let beside_sidebar = data.downcast_ref::<AppState>().map(|s| {
        let sidebar = ui_sidebar::sidebar(&s, &app, &info);
        (window.0 - sidebar.column().in_frame(window.0)).max(200.0)
    });
    if let Some(mut s) = data.downcast_mut::<AppState>() {
        if window.0 > 0.0 && window.1 > 0.0 {
            s.window = (beside_sidebar.unwrap_or(window.0), window.1);
        }
        s.phone = phone;
        s.text_scale = text_scale;
        // The sidebar is the rail on a phone and open on a desktop, from the first layout and whenever the window crosses between the two.
        let s = &mut *s;
        shell::follow_form_factor(&mut s.form_seen, &mut s.sidebar, phone);
    }
    let Some(guard) = data.downcast_ref::<AppState>() else {
        return Dom::create_body();
    };
    let s = &*guard;
    // The frame: the sidebar, the ribbon (the tabs are the title bar; on a phone they stand in the status bar's band beside the camera),
    // the grid or the File pages in its place, the message bar, the pane that opens on demand.
    let content = ui_frame::workbook_frame(s, &app, &info, phone);
    // "Save changes?" before the window closes with unsaved work: the close
    // request is held while a workbook is dirty (the standard question
    // over the window, the answer in on_close_guard).
    let mut guarded = kit::close_guard(content, &s.doc.title)
        // a write on its way counts: the window takes its threads with it
        .with_dirty(s.any_dirty() || s.saving_total() > 0 || open_edit(s).is_some())
        .with_asking(s.asking_close)
        .with_on_event(app.clone(), on_close_guard as CloseGuardOnEventCallbackType)
        .dom();
    // A protected file asks for its password in a dialog over the window (`unlock::ask_for_password`).
    if let Some(ask) = &s.password_ask {
        guarded.add_child(azul_appkit::office_password_ui::dialog::<AppState>(ask, &app));
    }
    // The scope as the window's body (SMALL6's engine fix): no UA margin,
    // the full window height - the shell's rows share it, the grid takes
    // what is left and clips, the status bar stays on screen.
    ShellThemeScope::create(guarded)
        .with_accent(ShellThemeAccent::Leaf)
        .body()
        .with_callback(
            EventFilter::Window(WindowEventFilter::CopyAnswered),
            app.clone(),
            on_copy_answer,
        )
        .with_callback(
            EventFilter::Window(WindowEventFilter::VirtualKeyDown),
            app,
            on_window_key,
        )
}

// ==== Callbacks ====

/// The clipboard has answered the last copy: the message says what is copied, or why it is not.
extern "C" fn on_copy_answer(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, _, s| {
        let Some(heard) = s.copying.heard(info) else { return };
        match (azul_appkit::copying::trouble(heard.answer), heard.kept) {
            (Some(key), _) => s.message = t(key),
            (None, Some(says)) => s.message = says,
            (None, None) => {}
        }
    })
}

/// The close guard's answers: ask, save then close, close without saving,
/// or stay.
extern "C" fn on_close_guard(mut data: RefAny, mut info: CallbackInfo, event: CloseGuardEvent) -> Update {
    with_app(&mut data, &mut info, |info, app, s| match event.kind {
        CloseGuardEventKind::Ask => {
            commit_in_place(info, app, s);
            if s.any_dirty() {
                s.asking_close = true;
            } else if s.saving_total() > 0 {
                // everything is on its way to its file: the window goes when the last write lands
                s.close_after_save = true;
            } else {
                info.close_window();
            }
        }
        CloseGuardEventKind::Save => {
            s.asking_close = false;
            s.close_after_save = true;
            save_all(info, app, s);
            if s.saving_total() == 0 {
                s.close_after_save = false;
                // the last write landed while the question stood; else nothing could be sent (the engine is gone): the window stays,
                // the message says why
                if !s.any_dirty() {
                    info.close_window();
                }
            }
        }
        CloseGuardEventKind::Discard => {
            // The guard closes the window itself. What was written by itself goes too, where the person has a file to go back to.
            s.asking_close = false;
            let mut written = s.written.lock().unwrap_or_else(PoisonError::into_inner);
            for id in s.dirty_ids() {
                // a write that is still on its way comes too late, the ones after this are in time
                let number = s.seen.number();
                written.entry(id.clone()).or_default().number = number;
                if let Err(e) = storage::back_to_origin(&*s.drive, &s.seen, &id, number) {
                    eprintln!("[azsheets] {id}: {e}");
                }
            }
            drop(written);
            s.doc.dirty = false;
            for book in &mut s.parked {
                book.doc.dirty = false;
            }
        }
        CloseGuardEventKind::Cancel => s.asking_close = false,
    })
}

/// Runs `f` on the app state and rebuilds.
fn with_app(
    data: &mut RefAny,
    info: &mut CallbackInfo,
    f: impl FnOnce(&mut CallbackInfo, &RefAny, &mut AppState),
) -> Update {
    let app = data.clone();
    let Some(mut guard) = data.downcast_mut::<AppState>() else {
        return Update::DoNothing;
    };
    f(info, &app, &mut guard);
    Update::RefreshDom
}

/// The block of filled cells around `at` (Excel's "current region"): grown
/// while a filled cell touches its edge, within the snapshot.
#[must_use]
pub fn current_region(cache: &ViewCache, at: CellAddr) -> CellArea {
    let filled = |r: i32, c: i32| cache.cell(r, c).is_some_and(|v| !v.input.is_empty() || !v.formatted.is_empty());
    let (mut r0, mut c0, mut r1, mut c1) = (at.row, at.column, at.row, at.column);
    loop {
        let mut grew = false;
        if r0 > 1 && (c0.max(1) - 1..=c1 + 1).any(|c| filled(r0 - 1, c)) {
            r0 -= 1;
            grew = true;
        }
        if r1 < LAST_ROW && (c0.max(1) - 1..=c1 + 1).any(|c| filled(r1 + 1, c)) {
            r1 += 1;
            grew = true;
        }
        if c0 > 1 && (r0.max(1) - 1..=r1 + 1).any(|r| filled(r, c0 - 1)) {
            c0 -= 1;
            grew = true;
        }
        if c1 < LAST_COLUMN && (r0.max(1) - 1..=r1 + 1).any(|r| filled(r, c1 + 1)) {
            c1 += 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    CellArea::spanning(at.sheet, r0, c0, r1, c1)
}

/// What a sort, a filter or Remove Duplicates works on: the selection when it is more than one cell (`chosen` makes the command of it),
/// else the table around the cell, which the engine finds (`what`): the window has only the rows on screen.
fn on_data(s: &AppState, chosen: impl FnOnce(CellArea) -> Command, what: worker::TableOp) -> Command {
    let area = s.current_area();
    if area.width > 1 || area.height > 1 {
        chosen(area)
    } else {
        Command::OnTable { at: s.active(), what }
    }
}

/// "$B$3:$D$6" (absolute) for a defined name.
fn absolute(area: CellArea) -> String {
    let dollar = |at: CellAddr| {
        let cell = to_cell(at);
        format!(
            "${}${}",
            CellGrid::column_label(cell.column).as_str(),
            at.row
        )
    };
    let first = dollar(CellAddr::new(area.sheet, area.row, area.column));
    if area.width <= 1 && area.height <= 1 {
        return first;
    }
    format!("{first}:{}", dollar(CellAddr::new(area.sheet, area.last_row(), area.last_column())))
}

/// What a name made in the name box points at, in the form the engine reads a reference in: the sheet in quotes (a quote in its name doubled), then
/// the area as absolute cells ("'Summary'!$B$3:$C$6").
fn name_formula(sheet_name: &str, area: CellArea) -> String {
    format!("'{}'!{}", sheet_name.replace('\'', "''"), absolute(area))
}

/// Whether `text` can be a defined name (a letter or '_' first, then
/// letters, digits, '_' and '.').
fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|c| c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

/// A grid event: store the view the grid computed, then do what the event
/// asks of the engine.
fn grid_event(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, event: CellGridEvent) {
    let before = s.view.clone();
    s.view = event.view.clone();
    s.name_box = None;
    let sheet = s.sheet;
    match event.kind {
        CellGridEventKind::Select | CellGridEventKind::Drag | CellGridEventKind::Scroll => {
            if before.ranges.as_ref() != s.view.ranges.as_ref() {
                if event.kind == CellGridEventKind::Select {
                    follow_selection_with_chart(s);
                }
                // The statistics of the selection are the engine's.
                send(info, app, s, Command::Fetch, Pending::Other, Post::None);
            } else {
                fetch_if_needed(info, app, s);
            }
        }
        CellGridEventKind::EditStart => {
            if s.view.edit_mode == CellGridEditMode::Edit && s.view.edit_text.as_str().is_empty() {
                // F2 / double-click: the edit starts from the cell's input.
                let at = s.active();
                let input = s.cache.input(at.row, at.column);
                s.view.edit_cursor = u32::try_from(input.chars().count()).unwrap_or(0);
                s.view.edit_text = AzString::from(input);
            }
        }
        CellGridEventKind::EditCommit => {
            let at = to_addr(sheet, event.range.first);
            enter(info, app, s, at, event.text.as_str());
        }
        CellGridEventKind::Fill => {
            let source = to_area(sheet, before.current_range());
            let reach = to_area(sheet, event.range);
            if let Some(to) = model::fill_to(source, reach) {
                run(info, app, s, Command::Fill { source, to });
            }
        }
        CellGridEventKind::ResizeColumn | CellGridEventKind::AutoFitColumn => {
            let column = i32::try_from(event.index).unwrap_or(0) + 1;
            let px = if event.kind == CellGridEventKind::AutoFitColumn {
                let texts: Vec<String> = s
                    .cache
                    .snapshot
                    .cells
                    .iter()
                    .filter(|c| c.column == column)
                    .map(|c| c.formatted.clone())
                    .collect();
                model::autofit_px(texts.iter().map(String::as_str), 13.0)
            } else {
                f64::from(event.size)
            };
            run(
                info,
                app,
                s,
                Command::ColumnWidth {
                    sheet,
                    first: column,
                    last: column,
                    px,
                },
            );
        }
        CellGridEventKind::ResizeRow => {
            let row = i32::try_from(event.index).unwrap_or(0) + 1;
            run(
                info,
                app,
                s,
                Command::RowHeight {
                    sheet,
                    first: row,
                    last: row,
                    px: f64::from(event.size),
                },
            );
        }
        CellGridEventKind::Copy | CellGridEventKind::Cut => {
            let area = to_area(sheet, event.range);
            copy(info, app, s, area, event.kind == CellGridEventKind::Cut, true);
        }
        CellGridEventKind::Paste => {
            let at = to_addr(sheet, event.range.first);
            paste(info, app, s, at, Some(event.text.as_str()));
        }
        CellGridEventKind::Delete => {
            let areas = s.areas();
            run(info, app, s, Command::Clear { areas });
        }
        CellGridEventKind::MarkerClicked => {
            // a bubble of the sheet: the chart anchored at its cell opens (the selection stays where it was)
            let at = to_addr(sheet, event.range.first);
            let id = charts::on_sheet(&s.charts, sheet).find(|c| c.row == at.row && c.column == at.column).map(|c| c.id);
            if let Some(id) = id {
                show_chart(s, id);
            }
        }
        _ => {}
    }
}

extern "C" fn on_grid_event(mut data: RefAny, mut info: CallbackInfo, event: CellGridEvent) -> Update {
    with_app(&mut data, &mut info, |info, app, s| grid_event(info, app, s, event))
}

/// Style changes to the selection: ONE undo step per area, however many
/// changes (a ribbon button's one, Format Cells' OK's several).
fn restyle(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, patches: Vec<StylePatch>) {
    let areas = s.areas();
    run(info, app, s, Command::Styles { areas, patches });
}

/// A ribbon command (or its keyboard shortcut).
#[allow(clippy::too_many_lines)]
fn act(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, action: Action) {
    let at = s.active();
    let area = s.current_area();
    let sheet = s.sheet;
    let style = s
        .cache
        .cell(at.row, at.column)
        .and_then(|c| s.cache.snapshot.styles.get(c.style as usize))
        .cloned()
        .unwrap_or_default();
    let color = |hex: &str| Some(String::from(hex));
    // these leave the cell that is being edited, or move it: what is typed in it is entered first
    if matches!(
        action,
        Action::InsertSheet
            | Action::DuplicateSheet
            | Action::DeleteSheet
            | Action::SheetLeft
            | Action::SheetRight
            | Action::InsertRow
            | Action::InsertColumn
            | Action::DeleteRow
            | Action::DeleteColumn
            | Action::SortAsc
            | Action::SortDesc
            | Action::RemoveDuplicates
            | Action::ExportCsv
            | Action::ExportPdf
            | Action::SaveCopyFile
    ) {
        commit_in_place(info, app, s);
    }
    match action {
        Action::FormatCells(tab) => format_dialog::open(s, style.clone(), usize::from(tab)),
        Action::Conditional => s.panel = Panel::Conditional,
        Action::MergeCenter => {
            let merged = s
                .cache
                .snapshot
                .merges
                .iter()
                .copied()
                .find(|m| m.sheet == sheet && m.contains(at.row, at.column));
            match merged {
                Some(m) => run(info, app, s, Command::Unmerge { area: m }),
                None if area.width * area.height > 1 => run(info, app, s, Command::MergeCenter { area }),
                None => s.message = t("azsheets-merge-needs-cells"),
            }
        }
        Action::Undo => run(info, app, s, Command::Undo),
        Action::Redo => run(info, app, s, Command::Redo),
        Action::Copy | Action::Cut => {
            copy(info, app, s, area, action == Action::Cut, false);
        }
        Action::Paste => {
            let text = info.get_system_clipboard().into_option().map(|content| content.plain_text.as_str().to_string());
            paste(info, app, s, at, text.as_deref());
        }
        Action::Bold => restyle(info, app, s, vec![StylePatch::Bold(!style.bold)]),
        Action::Italic => restyle(info, app, s, vec![StylePatch::Italic(!style.italic)]),
        Action::Underline => restyle(info, app, s, vec![StylePatch::Underline(!style.underline)]),
        Action::Strike => restyle(info, app, s, vec![StylePatch::Strike(!style.strike)]),
        Action::Grow => restyle(info, app, s, vec![StylePatch::FontSizeDelta(1)]),
        Action::Shrink => restyle(info, app, s, vec![StylePatch::FontSizeDelta(-1)]),
        Action::InkRed => restyle(info, app, s, vec![StylePatch::FontColor(color("#C00000"))]),
        Action::InkAuto => restyle(info, app, s, vec![StylePatch::FontColor(None)]),
        Action::FillYellow => restyle(info, app, s, vec![StylePatch::Fill(color("#FFF2CC"))]),
        Action::FillGreen => restyle(info, app, s, vec![StylePatch::Fill(color("#E2EFDA"))]),
        Action::FillNone => restyle(info, app, s, vec![StylePatch::Fill(None)]),
        Action::AlignLeft => restyle(info, app, s, vec![StylePatch::HAlign(HAlign::Left)]),
        Action::AlignCenter => restyle(info, app, s, vec![StylePatch::HAlign(HAlign::Center)]),
        Action::AlignRight => restyle(info, app, s, vec![StylePatch::HAlign(HAlign::Right)]),
        Action::AlignTop => restyle(info, app, s, vec![StylePatch::VAlign(VAlign::Top)]),
        Action::AlignMiddle => restyle(info, app, s, vec![StylePatch::VAlign(VAlign::Center)]),
        Action::AlignBottom => restyle(info, app, s, vec![StylePatch::VAlign(VAlign::Bottom)]),
        Action::Wrap => restyle(info, app, s, vec![StylePatch::Wrap(!style.wrap)]),
        Action::FormatCurrency => restyle(info, app, s, cell_styles::patches(cell_styles::MONEY)),
        Action::FormatPercent => restyle(info, app, s, cell_styles::patches(cell_styles::PERCENT)),
        Action::DecimalMore => {
            restyle(info, app, s, vec![StylePatch::NumberFormat(model::step_decimals(&style.num_fmt, true))]);
        }
        Action::DecimalLess => {
            restyle(info, app, s, vec![StylePatch::NumberFormat(model::step_decimals(&style.num_fmt, false))]);
        }
        Action::ApplyStyle(index) => {
            let patches = cell_styles::patches(index);
            if !patches.is_empty() {
                restyle(info, app, s, patches);
            }
        }
        Action::AllStyles => s.panel = Panel::Styles,
        Action::BordersAll | Action::BordersOutline | Action::BordersNone => {
            let preset = match action {
                Action::BordersAll => BorderPreset::All,
                Action::BordersOutline => BorderPreset::Outer,
                _ => BorderPreset::None,
            };
            restyle(
                info,
                app,
                s,
                vec![StylePatch::Borders {
                    preset,
                    color: String::from("#000000"),
                }],
            );
        }
        Action::InsertRow => run(info, app, s, Command::InsertRows { sheet, row: area.row, count: area.height }),
        Action::InsertColumn => run(
            info,
            app,
            s,
            Command::InsertColumns {
                sheet,
                column: area.column,
                count: area.width,
            },
        ),
        Action::DeleteRow => run(info, app, s, Command::DeleteRows { sheet, row: area.row, count: area.height }),
        Action::DeleteColumn => run(
            info,
            app,
            s,
            Command::DeleteColumns {
                sheet,
                column: area.column,
                count: area.width,
            },
        ),
        Action::InsertSheet => {
            // the new sheet is asked for with the command; when the engine refuses it, the reply puts the sheet shown back
            let next = u32::try_from(s.cache.snapshot.sheets.len()).unwrap_or(0);
            let back = s.sheet;
            s.sheet = next;
            s.view = CellGridView::create();
            run_with(info, app, s, Command::AddSheet, Pending::Show(back));
        }
        Action::DuplicateSheet => {
            let next = u32::try_from(s.cache.snapshot.sheets.len()).unwrap_or(0);
            let back = s.sheet;
            s.sheet = next;
            s.view = CellGridView::create();
            run_with(info, app, s, Command::DuplicateSheet { sheet }, Pending::Show(back));
        }
        Action::ToggleCollab => {
            let on = s.toggle_collab();
            s.message = if on { t(azul_appkit::docs::COLLAB_NOTE_KEY) } else { String::new() };
        }
        Action::DeleteSheet => {
            if s.cache.snapshot.sheets.len() > 1 {
                run(info, app, s, Command::DeleteSheet { sheet });
                s.sheet = sheet.saturating_sub(1);
                s.view = CellGridView::create();
            } else {
                s.message = t("azsheets-last-sheet");
            }
        }
        Action::RenameSheet => {
            let name = s
                .cache
                .snapshot
                .sheets
                .get(sheet as usize)
                .map(|x| x.name.clone())
                .unwrap_or_default();
            s.renaming = Some((sheet, name));
        }
        Action::SheetLeft => {
            if sheet > 0 {
                run(info, app, s, Command::MoveSheet { sheet, to: sheet - 1 });
                s.sheet = sheet - 1;
            }
        }
        Action::SheetRight => {
            if (sheet as usize) + 1 < s.cache.snapshot.sheets.len() {
                run(info, app, s, Command::MoveSheet { sheet, to: sheet + 1 });
                s.sheet = sheet + 1;
            }
        }
        Action::TabColor => {
            const COLORS: [Option<&str>; 5] = [Some("#C00000"), Some("#70AD47"), Some("#4472C4"), Some("#ED7D31"), None];
            let current = s.cache.snapshot.sheets.get(sheet as usize).and_then(|x| x.color.clone());
            let index = COLORS
                .iter()
                .position(|c| c.map(str::to_ascii_uppercase) == current.as_deref().map(str::to_ascii_uppercase))
                .map_or(0, |i| (i + 1) % COLORS.len());
            let color = COLORS[index].map(String::from);
            run(info, app, s, Command::SheetColor { sheet, color });
        }
        Action::AutoSum => send(info, app, s, Command::SumRange { at }, Pending::SumRange(at), Post::None),
        Action::FillDown => {
            if area.height > 1 {
                let source = CellArea::spanning(sheet, area.row, area.column, area.row, area.last_column());
                run(
                    info,
                    app,
                    s,
                    Command::Fill {
                        source,
                        to: engine::FillTo::Row(area.last_row()),
                    },
                );
            }
        }
        Action::FillRight => {
            if area.width > 1 {
                let source = CellArea::spanning(sheet, area.row, area.column, area.last_row(), area.column);
                run(
                    info,
                    app,
                    s,
                    Command::Fill {
                        source,
                        to: engine::FillTo::Column(area.last_column()),
                    },
                );
            }
        }
        Action::SortAsc | Action::SortDesc => {
            let descending = action == Action::SortDesc;
            let chosen = |area: CellArea| Command::Sort {
                area,
                key_column: at.column.clamp(area.column, area.last_column()),
                descending,
                has_header: false,
            };
            let command = on_data(s, chosen, worker::TableOp::Sort { descending });
            run(info, app, s, command);
        }
        Action::Filter | Action::ClearFilter => {
            let keep = (action == Action::Filter).then(|| s.cache.shown(at.row, at.column));
            let what = if keep.is_some() { worker::TableOp::Filter } else { worker::TableOp::ClearFilter };
            let command = on_data(s, |area| Command::Filter { area, column: at.column, keep }, what);
            send_changing(info, app, s, command, Pending::Filter, Post::None);
        }
        Action::RemoveDuplicates => {
            let command = on_data(s, |area| Command::RemoveDuplicates { area, has_header: false }, worker::TableOp::RemoveDuplicates);
            s.clipboard = None;
            send_changing(info, app, s, command, Pending::RemoveDuplicates, Post::None);
        }
        Action::Find | Action::Replace => {
            s.panel = Panel::Find;
            s.show_replace = action == Action::Replace;
            s.find_status.clear();
        }
        Action::ClearContents => {
            let areas = s.areas();
            run(info, app, s, Command::Clear { areas });
        }
        Action::ClearFormats => {
            let areas = s.areas();
            run(info, app, s, Command::ClearFormats { areas });
        }
        Action::CommitEdit => {
            if s.view.edit_mode != CellGridEditMode::None {
                commit_formula(info, app, s, true, false);
            }
        }
        Action::CancelEdit => cancel_edit(s),
        Action::FilePages => backstage_pane(info, app, s, 0),
        Action::MoreMenu => s.more_menu = true,
        Action::ExportChartPdf => export_chart_pdf(info, app, s),
        Action::Chart => match ui_chart::open_or_add(s) {
            Some(id) => show_chart(s, id),
            None => s.message = t_args("azsheets-chart-too-many", &[("max", Arg::from(charts::MAX_CHARTS))]),
        },
        Action::InsertFunction => s.panel = Panel::Functions,
        Action::NameManager => s.panel = Panel::Names,
        Action::DefineName => {
            s.message = t("azsheets-define-name-how");
        }
        Action::CalculateNow => run(info, app, s, Command::Evaluate),
        Action::FreezePanes => {
            let cell = s.view.active;
            run(
                info,
                app,
                s,
                Command::Freeze {
                    sheet,
                    rows: i32::try_from(cell.row).unwrap_or(0),
                    columns: i32::try_from(cell.column).unwrap_or(0),
                },
            );
        }
        Action::FreezeTopRow => run(info, app, s, Command::Freeze { sheet, rows: 1, columns: 0 }),
        Action::FreezeFirstColumn => run(info, app, s, Command::Freeze { sheet, rows: 0, columns: 1 }),
        Action::Unfreeze => run(info, app, s, Command::Freeze { sheet, rows: 0, columns: 0 }),
        Action::Gridlines => {
            let show = !s.cache.snapshot.grid_lines;
            run(info, app, s, Command::GridLines { sheet, show });
        }
        Action::Headings => s.show_headers = !s.show_headers,
        Action::SetViewMode(mode) => {
            s.view_mode = mode;
            fetch_if_needed(info, app, s);
        }
        Action::ZoomIn | Action::ZoomOut | Action::Zoom100 => {
            s.zoom = match action {
                Action::ZoomIn => (s.zoom + 10).min(ZOOM_MAX),
                Action::ZoomOut => s.zoom.saturating_sub(10).max(ZOOM_MIN),
                _ => 100,
            };
            fetch_if_needed(info, app, s);
        }
        Action::Save => save(info, app, s),
        Action::ExportCsv => {
            let post = Post::Csv {
                drive: Arc::clone(&s.drive),
                name: without_mark(&s.doc.title).to_string(),
            };
            send(info, app, s, Command::ExportCsv { sheet }, Pending::Exported, post);
        }
        Action::ExportPdf => export_pdf(info, app, s),
        Action::SaveCopyFile => {
            let name = FileName::of_title(without_mark(&s.doc.title), "workbook", "xlsx").into();
            send(info, app, s, Command::Save, Pending::Copy(name), Post::None);
        }
    }
}

extern "C" fn on_action(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, action)) = data
        .downcast_ref::<ActionRef>()
        .map(|r| (r.app.clone(), r.action))
    else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |info, app, s| act(info, app, s, action))
}

/// The most rows and columns of a sheet a PDF has: more would keep the window busy for minutes, and the message says what is left out.
const PDF_ROWS: i32 = 2000;
const PDF_COLUMNS: i32 = 40;
/// The columns that stand side by side on a page of a PDF (80 px each, a border and the padding, on A4 with 48 px of margin).
const PDF_PAGE_COLUMNS: i32 = 8;

/// The columns of a PDF, page by page: a table wider than a page goes on under itself and is not cut at the edge of the paper.
#[must_use]
pub fn pdf_bands(columns: i32) -> Vec<(i32, i32)> {
    (0..(columns + PDF_PAGE_COLUMNS - 1) / PDF_PAGE_COLUMNS)
        .map(|band| (band * PDF_PAGE_COLUMNS + 1, ((band + 1) * PDF_PAGE_COLUMNS).min(columns)))
        .collect()
}

/// Asks the engine for the cells of the sheet (the window has only the ones on screen); [`write_pdf`] makes the PDF of them.
fn export_pdf(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    let (max_row, max_column) = s.cache.snapshot.extent;
    if max_row == 0 || max_column == 0 {
        s.message = t("azsheets-nothing-to-export");
        return;
    }
    let view = ViewRequest {
        sheet: s.sheet,
        rows: vec![(1, max_row.min(PDF_ROWS))],
        columns: vec![(1, max_column.min(PDF_COLUMNS))],
        selection: s.areas(),
    };
    send_viewing(info, app, s, Command::Fetch, Pending::Pdf, Post::None, view);
}

/// The sheet's data as a plain table, rendered to PDF, written to
/// `exports/<title>.pdf` from a worker thread. `cells` holds all of it.
fn write_pdf(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, cells: &ViewCache) {
    let (max_row, max_column) = cells.snapshot.extent;
    if max_row > PDF_ROWS || max_column > PDF_COLUMNS {
        s.export_note = t_args("azsheets-pdf-cut", &[("rows", Arg::from(PDF_ROWS)), ("columns", Arg::from(PDF_COLUMNS))]);
    }
    let mut table = Dom::create_div().with_css("font-size: 10px;");
    for (band, (first, last)) in pdf_bands(max_column.min(PDF_COLUMNS)).into_iter().enumerate() {
        let mut part = Dom::create_div().with_css(if band == 0 { "display: block;" } else { "display: block; break-before: page;" });
        for r in 1..=max_row.min(PDF_ROWS) {
            part.add_child(pdf_row(cells, r, first, last));
        }
        table.add_child(part);
    }
    pdf_of_table(info, app, s, table);
}

/// The cells `first` to `last` of row `r` as a line of the PDF's table.
fn pdf_row(cells: &ViewCache, r: i32, first: i32, last: i32) -> Dom {
    let mut line = Dom::create_div().with_css("display: flex; flex-direction: row;");
    for c in first..=last {
        let text = cells.shown(r, c);
        let numeric = cells.cell(r, c).is_some_and(|v| v.kind == ValueKind::Number);
        line.add_child(
            Dom::create_div()
                .with_css(format!(
                    "width: 80px; min-width: 80px; padding: 1px 3px; border: 1px solid #cccccc; \
                     overflow: hidden; text-align: {};",
                    if numeric { "right" } else { "left" }
                ))
                .with_child(Dom::create_p_with_text(AzString::from(text))),
        );
    }
    line
}

/// The PDF of `table` under the workbook's title, on its way to its file.
fn pdf_of_table(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, table: Dom) {
    let doc = Dom::create_body()
        .with_css("margin: 0px; padding: 48px; background: white; color: black; font-family: sans-serif;")
        .with_child(
            Dom::create_p_with_text(AzString::from(without_mark(&s.doc.title)))
                .with_css("font-size: 16px; font-weight: bold; margin: 0px 0px 12px 0px;"),
        )
        .with_child(table);
    let bytes = Pdf::create()
        .from_dom_in_callback(*info, doc, 794.0, 1123.0)
        .as_ref()
        .to_vec();
    if bytes.is_empty() {
        s.message = t("azsheets-pdf-empty");
        return;
    }
    spawn_job(
        info,
        app,
        &s.board,
        Job::Write {
            drive: Arc::clone(&s.drive),
            key: storage::export_key(without_mark(&s.doc.title), "pdf"),
            bytes,
        },
    );
}

/// The chart of the selected range (what the chart pane previews) as a one-page PDF, written to `exports/<title>-chart.pdf` from a
/// worker thread and handed to the person by `share_out`.
fn export_chart_pdf(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState) {
    // the chart on view, else the selected range as columns
    let (spec, data) = match s.chart_open.and_then(|id| charts::find(&s.charts, id)).cloned() {
        Some(spec) => {
            let data = chart_data::from_range_by(&s.cache, ui_chart::area_of(&spec), spec.by_rows);
            (spec, data)
        }
        None => (charts::ChartSpec::default(), chart_data::from_range(&s.cache, s.current_area())),
    };
    if data.series.is_empty() {
        s.message = t("azsheets-chart-nothing-to-export");
        return;
    }
    let doc = Dom::create_body()
        .with_css("margin: 0px; padding: 48px; background: white; color: black; font-family: sans-serif;")
        .with_child(
            Dom::create_p_with_text(AzString::from(without_mark(&s.doc.title)))
                .with_css("font-size: 16px; font-weight: bold; margin: 0px 0px 12px 0px;"),
        )
        .with_child(ui_chart::chart_dom(&spec, &ui_chart::title_of(&s.charts, &spec), &data, 640.0, 400.0));
    let bytes = Pdf::create().from_dom_in_callback(*info, doc, 794.0, 1123.0).as_ref().to_vec();
    if bytes.is_empty() {
        s.message = t("azsheets-pdf-empty");
        return;
    }
    spawn_job(
        info,
        app,
        &s.board,
        Job::Write {
            drive: Arc::clone(&s.drive),
            key: storage::export_key(&format!("{}-chart", FileName::whole(without_mark(&s.doc.title), "workbook")), "pdf"),
            bytes,
        },
    );
}

extern "C" fn on_ribbon_tab(mut data: RefAny, mut info: CallbackInfo, index: usize) -> Update {
    with_app(&mut data, &mut info, |info, app, s| choose_tab(info, app, s, index))
}

/// The text of a field's state.
fn state_text(state: &TextInputState) -> String {
    state.get_text().as_str().to_string()
}

const fn text_return(update: Update) -> OnTextInputReturn {
    OnTextInputReturn {
        update,
        valid: TextInputValid::Yes,
    }
}

pub(crate) extern "C" fn on_field_text(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let Some((mut app, which)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field)) else {
        return text_return(Update::DoNothing);
    };
    let text = state_text(&state);
    let mut rebuild = false;
    with_app(&mut app, &mut info, |_, _, s| match which {
        Field::NameBox => s.name_box = Some(text),
        Field::Rename => {
            if let Some((sheet, _)) = s.renaming.clone() {
                s.renaming = Some((sheet, text));
            }
        }
        Field::ChartTitle => s.chart_title = Some(text),
        Field::Formula => {
            // The formula bar edits the active cell: the grid shows the
            // same edit in the cell.
            if s.view.edit_mode == CellGridEditMode::None {
                s.view.edit_mode = CellGridEditMode::Edit;
            }
            s.view.edit_cursor = u32::try_from(text.chars().count()).unwrap_or(0);
            s.view.edit_text = AzString::from(text);
            rebuild = true;
        }
    });
    text_return(if rebuild { Update::RefreshDom } else { Update::DoNothing })
}

/// Gives the open chart the title typed (one Undo step when it differs). An empty title is the default "Chart n" again.
pub(crate) fn set_chart_title(s: &mut AppState, text: &str) {
    s.chart_title = None;
    let Some(id) = s.chart_open else {
        return;
    };
    let title = text.trim().to_string();
    if charts::find(&s.charts, id).is_some_and(|spec| spec.title == title) {
        return;
    }
    s.edit_charts(|charts| {
        if let Some(spec) = charts::find_mut(charts, id) {
            spec.title = title;
        }
    });
}

/// Leaving the title of a chart gives the chart what was typed; leaving another field keeps what it does on Return for Return.
pub(crate) extern "C" fn on_field_blur(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> Update {
    let Some((mut app, which)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field)) else {
        return Update::DoNothing;
    };
    if which != Field::ChartTitle {
        return Update::DoNothing;
    }
    let text = state_text(&state);
    with_app(&mut app, &mut info, |_, _, s| {
        if s.chart_title.is_some() {
            set_chart_title(s, &text);
        }
    })
}

/// While the chart drawer is open, a new selection of at least two cells with a number among them becomes the open chart's data range
/// (one Undo step: `edit_charts`); a single cell, or cells without a number, change no chart. The drawer stays open.
pub(crate) fn follow_selection_with_chart(s: &mut AppState) {
    if s.panel != Panel::Chart {
        return;
    }
    let Some(id) = s.chart_open else {
        return;
    };
    if charts::find(&s.charts, id).map_or(true, |c| c.sheet != s.sheet) {
        return;
    }
    let area = s.current_area();
    if area.width.max(1) * area.height.max(1) < 2 {
        return;
    }
    // a look at the first rows and columns is enough to know whether the cells hold numbers
    let rows = area.row..area.row + area.height.clamp(1, 200);
    let has_number = rows.into_iter().any(|row| {
        (area.column..area.column + area.width.clamp(1, 50)).any(|column| chart_data::parse_number(&s.cache.input(row, column), s.cache.snapshot.decimal_comma).is_some())
    });
    if !has_number {
        return;
    }
    s.edit_charts(|charts| {
        if let Some(spec) = charts::find_mut(charts, id) {
            spec.first_row = area.row;
            spec.first_column = area.column;
            spec.last_row = area.row + area.height.max(1) - 1;
            spec.last_column = area.column + area.width.max(1) - 1;
        }
    });
}

/// Opens the view of chart `id` in the drawer of the window: at the right of a desktop's grid, at the bottom of a phone.
pub(crate) fn show_chart(s: &mut AppState, id: u32) {
    s.chart_open = Some(id);
    s.chart_title = None;
    // the chart has the drawer of the window: at the right of a desktop's grid, at the bottom of a phone
    s.panel = Panel::Chart;
    // A phone's drawer opens at 60 % of the window height the first time. The default peek is too short to show the chart.
    if s.phone && s.pane_size <= 0.0 {
        s.pane_size = (s.window.1 * 0.6).round();
    }
}

/// Gives up the edit in progress (Escape in the formula field, the cross of the File band).
fn cancel_edit(s: &mut AppState) {
    s.view.edit_mode = CellGridEditMode::None;
    s.view.edit_text = AzString::from("");
    s.view.edit_cursor = 0;
}

/// The cell Enter (`down`) or Tab goes to from `at`, the one before it with Shift (`back`); it stays on the sheet.
#[must_use]
pub fn cell_after(at: CellGridCellRef, down: bool, back: bool) -> CellGridCellRef {
    let step = |index: u32, last: i32| {
        if back {
            index.saturating_sub(1)
        } else {
            index.saturating_add(1).min(u32::try_from(last - 1).unwrap_or(u32::MAX))
        }
    };
    if down {
        CellGridCellRef { row: step(at.row, LAST_ROW), column: at.column }
    } else {
        CellGridCellRef { row: at.row, column: step(at.column, LAST_COLUMN) }
    }
}

/// Enters `input` in the cell at `at`, unless it is what the cell has: an edit that was opened and closed again changes nothing, neither
/// the cell nor the mark of the workbook. While a message is on its way nobody knows here what the cell has.
fn enter(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, at: CellAddr, input: &str) {
    let known = s.in_flight == 0 && at.sheet == s.cache.snapshot.sheet && clip::is_whole(&s.cache, CellArea::cell(at));
    if !(known && s.cache.input(at.row, at.column) == input) {
        run(info, app, s, Command::SetInput { at, input: input.to_string() });
    }
}

/// Commits the edit in progress at the active cell and moves on (Enter in
/// the formula bar).
fn commit_formula(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, down: bool, back: bool) {
    let at = s.active();
    let input = s.view.edit_text.as_str().to_string();
    s.view.edit_mode = CellGridEditMode::None;
    s.view.edit_text = AzString::from("");
    s.view.edit_cursor = 0;
    enter(info, app, s, at, &input);
    let next = cell_after(s.view.active, down, back);
    s.view.active = next;
    s.view.anchor = next;
    s.view.ranges = CellGridRangeVec::from_vec(vec![CellGridRange { first: next, last: next }]);
}

pub(crate) extern "C" fn on_field_key(mut data: RefAny, mut info: CallbackInfo, state: TextInputState) -> OnTextInputReturn {
    let Some((mut app, which)) = data.downcast_ref::<FieldRef>().map(|r| (r.app.clone(), r.field)) else {
        return text_return(Update::DoNothing);
    };
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let text = state_text(&state);
    let handled = matches!(key, Some(VirtualKeyCode::Return | VirtualKeyCode::Escape | VirtualKeyCode::Tab));
    // (the system's BACK arrives as an Escape, and does not drop what was typed)
    if !handled || info.is_system_back() {
        return text_return(Update::DoNothing);
    }
    let back = info.get_key_modifiers().shift;
    let update = with_app(&mut app, &mut info, |info, app, s| match (which, key) {
        (Field::NameBox, Some(VirtualKeyCode::Return)) => {
            commit_in_place(info, app, s);
            let sheets = s.cache.snapshot.sheets.clone();
            let names = s.cache.snapshot.names.clone();
            // what line 1 said before it was typed in: giving it back is no new name
            let shown = ui_band::name_of(s);
            let typed = text.trim().to_string();
            // an address, a range or a defined name goes there; any other word that can be a name is the name of the selection
            let target = parse_reference(&text, &sheets, s.sheet).or_else(|| ui_band::named_target(&names, &sheets, s.sheet, &text));
            match target {
                Some((sheet, range)) => {
                    let switched = sheet != s.sheet;
                    go_to(s, sheet, range);
                    if switched {
                        send(info, app, s, Command::Fetch, Pending::Other, Post::None);
                    } else {
                        fetch_if_needed(info, app, s);
                    }
                }
                None if typed == shown => {}
                None if is_name(&typed) => {
                    let area = s.current_area();
                    let sheet_name = sheets.get(s.sheet as usize).map(|x| x.name.clone()).unwrap_or_default();
                    let formula = name_formula(&sheet_name, area);
                    // the name the selection has goes: the new one is its name
                    if let Some(old) = ui_band::defined_name_of(&names, &sheets, area) {
                        run(info, app, s, Command::DeleteName { name: old.name.clone(), scope: old.scope });
                    }
                    run(
                        info,
                        app,
                        s,
                        Command::DefineName {
                            name: typed.clone(),
                            scope: None,
                            formula,
                        },
                    );
                    s.message = t_args(
                        "azsheets-name-defined",
                        &[("name", Arg::from(typed.as_str())), ("area", Arg::from(a1_area(area)))],
                    );
                }
                None => s.message = t_args("azsheets-not-a-reference", &[("text", Arg::from(text.as_str()))]),
            }
            s.name_box = None;
        }
        (Field::NameBox, _) => s.name_box = None,
        (Field::Formula, Some(VirtualKeyCode::Escape)) => cancel_edit(s),
        (Field::Formula, Some(VirtualKeyCode::Tab)) => commit_formula(info, app, s, false, back),
        (Field::Formula, _) => commit_formula(info, app, s, true, back),
        (Field::Rename, Some(VirtualKeyCode::Return)) => {
            if let Some((sheet, name)) = s.renaming.take() {
                let name = name.trim().to_string();
                if !name.is_empty() {
                    run(info, app, s, Command::RenameSheet { sheet, name });
                }
            }
        }
        (Field::Rename, _) => s.renaming = None,
        (Field::ChartTitle, Some(VirtualKeyCode::Escape)) => s.chart_title = None,
        (Field::ChartTitle, _) => set_chart_title(s, &text),
    });
    text_return(update)
}

extern "C" fn on_suggestion(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, name)) = data.downcast_ref::<SuggestionRef>().map(|r| (r.app.clone(), r.name)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |_, _, s| {
        let text = s.view.edit_text.as_str().to_string();
        let (completed, cursor) = functions::complete(&text, s.view.edit_cursor as usize, name);
        s.view.edit_text = AzString::from(completed);
        s.view.edit_cursor = u32::try_from(cursor).unwrap_or(0);
        if s.view.edit_mode == CellGridEditMode::None {
            s.view.edit_mode = CellGridEditMode::Edit;
        }
    })
}

extern "C" fn on_insert_function(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, name)) = data.downcast_ref::<FunctionRef>().map(|r| (r.app.clone(), r.name)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |_, _, s| {
        let mut text = s.view.edit_text.as_str().to_string();
        if s.view.edit_mode == CellGridEditMode::None || text.is_empty() {
            text = String::from("=");
        }
        text.push_str(name);
        text.push('(');
        s.view.edit_mode = CellGridEditMode::Edit;
        s.view.edit_cursor = u32::try_from(text.chars().count()).unwrap_or(0);
        s.view.edit_text = AzString::from(text);
        s.panel = Panel::None;
    })
}

extern "C" fn on_delete_name(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<NameRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |info, app, s| {
        if let Some(n) = s.cache.snapshot.names.get(index).cloned() {
            run(
                info,
                app,
                s,
                Command::DeleteName {
                    name: n.name,
                    scope: n.scope,
                },
            );
        }
    })
}

extern "C" fn on_panel_close(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |_, _, s| s.panel = Panel::None)
}

/// Switches to `sheet`: a fresh view of it, fetched.
fn switch_sheet(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, sheet: u32) {
    if s.sheet != sheet {
        commit_in_place(info, app, s);
        s.sheet = sheet;
        s.view = CellGridView::create();
        send(info, app, s, Command::Fetch, Pending::Other, Post::None);
    }
}

/// Enters the backstage's `pane`; the Open pane lists the data folder. Options is the kit's
/// settings page (Outlook's Options dialog): it covers the window, and OK / Cancel return to
/// the workbook.
fn backstage_pane(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, pane: usize) {
    if pane == OPTIONS_PANE {
        if let Some(kit_ref) = &s.kit {
            kit::open_settings(kit_ref, None);
            s.screen = Screen::Workbook;
            return;
        }
    }
    s.screen = Screen::Backstage;
    s.backstage_pane = pane.min(BACKSTAGE_ITEMS.len() - 1);
    if BACKSTAGE_ITEMS[s.backstage_pane] == "Open" {
        spawn_job(
            info,
            app,
            &s.board,
            Job::List {
                drive: Arc::clone(&s.drive),
            },
        );
    }
}

/// Replace with the active cell in the grid's own edit: the replacement goes
/// into the text being edited (committing the edit would overwrite a
/// replacement made in the stored input). Whether it replaced; `false` with
/// no edit in progress (the engine replaces) or no match in it.
fn replace_in_edit(s: &mut AppState, needle: &str, replacement: &str, opts: ops::FindOptions) -> bool {
    if s.view.edit_mode == CellGridEditMode::None {
        return false;
    }
    let Some(text) = ops::replace_text(s.view.edit_text.as_str(), needle, replacement, opts) else {
        return false;
    };
    s.view.edit_cursor = u32::try_from(text.chars().count()).unwrap_or(0);
    s.view.edit_text = AzString::from(text);
    true
}

/// The Find / Replace dialog: its fields and options are kept in the state
/// (no rebuild while typing - the field shows its own text), its buttons ask
/// the engine.
extern "C" fn on_find_event(mut data: RefAny, mut info: CallbackInfo, event: StandardDialogEvent) -> Update {
    if event.kind == StandardDialogEventKind::FieldChanged {
        if let Some(mut s) = data.downcast_mut::<AppState>() {
            let text = event.text.as_str().to_string();
            if event.index == 0 {
                s.find = text;
            } else {
                s.replace = text;
            }
        }
        return Update::DoNothing;
    }
    with_app(&mut data, &mut info, |info, app, s| {
        let needle = s.find.clone();
        let opts = s.find_opts;
        match event.kind {
            StandardDialogEventKind::OptionToggled => {
                if event.index == 0 {
                    s.find_opts.match_case = event.checked;
                } else {
                    s.find_opts.whole_word = event.checked;
                }
            }
            StandardDialogEventKind::FindNext | StandardDialogEventKind::FindPrevious if !needle.is_empty() => {
                let opts = ops::FindOptions {
                    backwards: event.kind == StandardDialogEventKind::FindPrevious,
                    ..opts
                };
                let from = s.active();
                send(info, app, s, Command::Find { from, needle, opts }, Pending::Find, Post::None);
            }
            StandardDialogEventKind::Replace if !needle.is_empty() && s.view.edit_mode != CellGridEditMode::None => {
                // The active cell is in the grid's own edit: replace there.
                let replacement = s.replace.clone();
                s.find_status = if replace_in_edit(s, &needle, &replacement, opts) {
                    t("azsheets-replaced-in-edit")
                } else {
                    t_args("azsheets-not-in-edit", &[("text", Arg::from(&needle))])
                };
            }
            StandardDialogEventKind::Replace if !needle.is_empty() => {
                let at = s.active();
                let replacement = s.replace.clone();
                let command = Command::Replace {
                    at,
                    needle,
                    replacement,
                    opts,
                };
                send_changing(info, app, s, command, Pending::Find, Post::None);
            }
            StandardDialogEventKind::ReplaceAll if !needle.is_empty() => {
                let sheet = s.sheet;
                let replacement = s.replace.clone();
                let command = Command::ReplaceAll {
                    sheet,
                    needle,
                    replacement,
                    opts,
                };
                send_changing(info, app, s, command, Pending::Replaced, Post::None);
            }
            StandardDialogEventKind::Cancel => s.panel = Panel::None,
            _ => {}
        }
    })
}

/// The About box's OK: back to the workbook.
extern "C" fn on_about_event(mut data: RefAny, mut info: CallbackInfo, _event: StandardDialogEvent) -> Update {
    with_app(&mut data, &mut info, |_, _, s| s.screen = Screen::Workbook)
}

/// A tab of the ribbon chosen: FILE opens the File pages inside the frame (at the page shown last); any other tab leaves them (and the
/// kit's settings) for the grid.
fn choose_tab(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, index: usize) {
    if index == 0 {
        let page = if s.screen == Screen::Backstage { s.backstage_pane } else { 0 };
        backstage_pane(info, app, s, page);
        return;
    }
    s.ribbon_tab = index;
    leave_backstage(s);
}

/// Back to the grid from the File pages and from the kit's settings.
fn leave_backstage(s: &mut AppState) {
    s.screen = Screen::Workbook;
    if let Some(kit_ref) = &s.kit {
        kit::close_settings(kit_ref);
    }
}

/// A new workbook (blank or the sample) under a fresh id.
fn new_workbook(info: &mut CallbackInfo, app: &RefAny, s: &mut AppState, sample: bool) {
    let mut taken: Vec<String> = s.workbooks.iter().map(|(_, c)| c.title.clone()).collect();
    taken.extend(s.doc_rows().into_iter().map(|row| row.name));
    let title = if sample {
        crate::sample::name(&azul_appkit::l10n::locale())
    } else {
        model::next_book_title(&taken)
    };
    let id = storage::new_id();
    commit_in_place(info, app, s);
    if !s.make_room(&id, spawn_book_engine) {
        s.screen = Screen::Workbook;
        return;
    }
    s.blank = !sample;
    s.last_change = 0;
    s.kept = 0;
    s.save_failed = false;
    s.saving = 0;
    s.collab = false;
    s.doc = DocInfo {
        id,
        title: title.clone(),
        dirty: sample,
        origin: None,
        origin_seen: None,
    };
    s.sheet = 0;
    s.view = CellGridView::create();
    s.charts.clear();
    s.chart_log.clear();
    s.chart_open = None;
    s.chart_title = None;
    s.sheet_menu = None;
    s.view_mode = page_layout::ViewMode::Flow;
    s.screen = Screen::Workbook;
    s.panel = Panel::None;
    let command = if sample {
        Command::Sample { language: azul_appkit::l10n::locale() }
    } else {
        Command::New { name: title }
    };
    send(info, app, s, command, Pending::Other, Post::None);
}

extern "C" fn on_close_workbook(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, app, s| {
        let id = s.doc.id.clone();
        close_book(info, app, s, &id);
    })
}

extern "C" fn on_new_blank(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, app, s| new_workbook(info, app, s, false))
}

extern "C" fn on_new_sample(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, app, s| new_workbook(info, app, s, true))
}

extern "C" fn on_save_as(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, app, s| {
        s.rename_shown(&storage::new_id());
        // the copy is a workbook of its own: a save does not write over the file the first one came from
        s.doc.origin = None;
        s.doc.title = t_args("azsheets-copy-title", &[("title", Arg::from(without_mark(&s.doc.title)))]);
        save(info, app, s);
        s.screen = Screen::Workbook;
    })
}

extern "C" fn on_open_entry(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut app, index)) = data.downcast_ref::<OpenRef>().map(|r| (r.app.clone(), r.index)) else {
        return Update::DoNothing;
    };
    with_app(&mut app, &mut info, |info, app, s| {
        if let Some((id, _)) = s.workbooks.get(index).cloned() {
            if s.is_open(&id) {
                switch_book(info, app, s, &id);
                return;
            }
            s.message = t("azsheets-opening");
            s.opening = true;
            spawn_job(
                info,
                app,
                &s.board,
                Job::Load {
                    drive: Arc::clone(&s.drive),
                    id,
                },
            );
        }
    })
}

extern "C" fn on_browse(data: RefAny, _info: CallbackInfo) -> Update {
    let _request = FileDialog::open_file(
        AzString::from(t("azsheets-open-workbook")),
        OptionString::None,
        OptionFileTypeList::None,
        data,
        on_picked,
    );
    Update::DoNothing
}

extern "C" fn on_picked(mut data: RefAny, mut info: CallbackInfo, result: RefAny) -> Update {
    let Some(picked) = FileOpenResult::downcast(result).into_option() else {
        return Update::DoNothing;
    };
    let Some(path) = picked.path.into_option() else {
        return Update::DoNothing; // cancelled
    };
    let path = PathBuf::from(path.as_string().as_str());
    with_app(&mut data, &mut info, |info, app, s| open_external(info, app, s, path, true))
}

/// The shortcuts no widget takes (the grid has its own keys).
extern "C" fn on_window_key(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // The kit's settings page covers the workbook: its keys (Escape = Cancel, F1), and no
    // workbook key acts under it.
    let kit_ref = data.downcast_ref::<AppState>().and_then(|s| s.kit.clone());
    if let Some(kit_ref) = kit_ref.filter(kit::settings_open) {
        return kit::handle_key(&kit_ref, &mut info).unwrap_or(Update::DoNothing);
    }
    let key = info.get_current_keyboard_state().current_virtual_keycode.into_option();
    let modifiers = info.get_key_modifiers();
    let command = modifiers.primary_down();
    let action = match key {
        Some(VirtualKeyCode::S) if command => Some(Action::Save),
        Some(VirtualKeyCode::Z) if command && modifiers.shift => Some(Action::Redo),
        Some(VirtualKeyCode::Z) if command => Some(Action::Undo),
        Some(VirtualKeyCode::Y) if command => Some(Action::Redo),
        Some(VirtualKeyCode::B) if command => Some(Action::Bold),
        Some(VirtualKeyCode::I) if command => Some(Action::Italic),
        Some(VirtualKeyCode::U) if command => Some(Action::Underline),
        Some(VirtualKeyCode::H) if command => Some(Action::Replace),
        Some(VirtualKeyCode::Key1) if command => Some(Action::FormatCells(0)),
        Some(VirtualKeyCode::F9) => Some(Action::CalculateNow),
        _ => None,
    };
    if let Some(action) = action {
        return with_app(&mut data, &mut info, |info, app, s| act(info, app, s, action));
    }
    match key {
        Some(VirtualKeyCode::O) if command => {
            with_app(&mut data, &mut info, |info, app, s| backstage_pane(info, app, s, 2))
        }
        Some(VirtualKeyCode::N) if command => {
            with_app(&mut data, &mut info, |info, app, s| new_workbook(info, app, s, false))
        }
        // held down, the key comes again and again: one press closes one workbook
        Some(VirtualKeyCode::W) if command && info.is_key_repeat() => Update::DoNothing,
        // Close the workbook on screen (written first when it has changes); the one that slid into its place is shown.
        Some(VirtualKeyCode::W) if command => with_app(&mut data, &mut info, |info, app, s| {
            let id = s.doc.id.clone();
            close_book(info, app, s, &id);
        }),
        // Excel's sheet keys: the next / previous visible sheet.
        Some(key @ (VirtualKeyCode::PageDown | VirtualKeyCode::PageUp)) if command => {
            with_app(&mut data, &mut info, |info, app, s| {
                let forward = key == VirtualKeyCode::PageDown;
                if let Some(next) = model::step_sheet(&s.cache.snapshot.sheets, s.sheet, forward) {
                    switch_sheet(info, app, s, next);
                }
            })
        }
        // The menu of the sheet on screen (rename, duplicate, move, colour, delete): the key for what the pen of a sheet in the sidebar
        // opens with the pointer.
        Some(VirtualKeyCode::F10) if modifiers.shift => with_app(&mut data, &mut info, |info, app, s| {
            let sheet = s.sheet;
            ui_worksheet::open(info, app, s, sheet, ui_worksheet::AskedWith::Button);
        }),
        // F4 while a formula is being edited: the reference at the caret
        // cycles through $A$1, A$1, $A1, A1 (Excel).
        Some(VirtualKeyCode::F4) => with_app(&mut data, &mut info, |_, _, s| {
            if s.view.edit_mode != CellGridEditMode::None {
                let cursor = s.view.edit_cursor as usize;
                if let Some((text, caret)) = refs::cycle_reference(s.view.edit_text.as_str(), cursor) {
                    s.view.edit_text = AzString::from(text);
                    s.view.edit_cursor = u32::try_from(caret).unwrap_or(u32::MAX);
                }
            }
        }),
        // The kit's keys (every Azlin app): Mod+, opens the settings, F1
        // opens them at the shortcuts - here, the backstage's Options pane.
        Some(VirtualKeyCode::Comma) if command => with_app(&mut data, &mut info, |info, app, s| {
            backstage_pane(info, app, s, OPTIONS_PANE);
        }),
        Some(VirtualKeyCode::F1) => with_app(&mut data, &mut info, |info, app, s| {
            if let Some(kit_ref) = &s.kit {
                kit::open_settings(kit_ref, Some("Shortcuts"));
            }
            backstage_pane(info, app, s, OPTIONS_PANE);
        }),
        Some(VirtualKeyCode::Escape) => with_app(&mut data, &mut info, |info, _, s| {
            // the system's BACK arrives as an Escape: a step back in the app does not leave it as well
            if info.is_system_back() && s.phone && s.sidebar == SidebarState::Expanded {
                // the open drawer closes itself (`AppFrame`)
                return;
            }
            let panel = s.view.edit_mode == CellGridEditMode::None && s.panel != Panel::None;
            if info.is_system_back() && (s.format.is_some() || s.screen == Screen::Backstage || panel) {
                info.prevent_default();
            }
            if s.format.is_some() {
                s.format = None;
            } else if s.screen == Screen::Backstage {
                s.screen = Screen::Workbook;
            } else if s.view.edit_mode == CellGridEditMode::None {
                // the drawer over the grid
                s.panel = Panel::None;
            }
        }),
        _ => Update::DoNothing,
    }
}

/// What the system hands to the app (`CallbackInfo::set_open_handler`): every file of the request opens like a file the person picked
/// ([`open_external`]: capped, read on a worker thread, then a workbook of its own); one that did not arrive says why.
extern "C" fn on_open(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(request) = info.get_open_request().into_option() else {
        return Update::DoNothing;
    };
    let arrived = azul_appkit::share::arrived_files(&request);
    if arrived.is_empty() {
        return Update::DoNothing;
    }
    with_app(&mut data, &mut info, move |info, app, s| {
        for file in arrived {
            match file {
                azul_appkit::share::Arrived::File { path, .. } => open_external(info, app, s, path, false),
                azul_appkit::share::Arrived::Failed { sentence } => s.message = sentence,
            }
        }
    })
}

/// The window is up: act on the command line (and start appkit's `--shot`).
extern "C" fn startup(mut data: RefAny, mut info: CallbackInfo) -> Update {
    with_app(&mut data, &mut info, |info, app, s| {
        if let Some(kit_ref) = s.kit.clone() {
            kit::on_window_created(&kit_ref, info);
        }
        println!("AZSHEETS_DOC {}", s.doc.title);
        let args = s.args.take().unwrap_or_default();
        // the app's life: what is open is written when the app leaves the foreground
        info.set_lifecycle_handler(app.clone(), on_lifecycle);
        // what the system hands to the app (a file shared to it, "Open with"): the files open like a file the person picked
        info.set_open_handler(app.clone(), on_open);
        // what the app said stays for the time its length asks, then the timer takes it away
        azul_appkit::notice::watch::<AppState>(app, info);
        let timer = Timer::create(app.clone(), on_autosave_tick, info.get_system_time_fn())
            .with_interval(AzDuration::System(SystemTimeDiff::from_millis(1_000)));
        info.add_timer(TimerId::unique(), timer);
        if let Some(path) = args.open.clone() {
            open_external(info, app, s, path, true);
        } else if args.sample() {
            new_workbook(info, app, s, true);
        } else {
            send(info, app, s, Command::Fetch, Pending::Other, Post::None);
        }
        match args.screen {
            args::Screen::Workbook => {}
            args::Screen::BackstageInfo => backstage_pane(info, app, s, 0),
            args::Screen::BackstageNew => backstage_pane(info, app, s, 1),
            args::Screen::BackstageOpen => backstage_pane(info, app, s, 2),
            args::Screen::Options => backstage_pane(info, app, s, OPTIONS_PANE),
        }
        println!("AZSHEETS_READY {}", s.data_root.display());
    })
}

/// The app's life (`CallbackInfo::set_lifecycle_handler`): a phone ends a background process without another word, so every open
/// workbook with changes is written when the app leaves the foreground, and once more when it is about to end.
extern "C" fn on_lifecycle(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let leaving = matches!(
        info.get_lifecycle_event(),
        OptionLifecycleEvent::Some(LifecycleEvent::Paused | LifecycleEvent::WillTerminate)
    );
    if !leaving {
        return Update::DoNothing;
    }
    with_app(&mut data, &mut info, save_all)
}

// ==== Entry ====

/// The engine the app runs: IronCalc, built on the engine thread.
fn make_engine(comma: bool) -> Box<dyn engine::SheetEngine> {
    Box::new(IronCalcEngine::new_empty_in(comma))
}

/// Builds the workbook of an `.xlsx` file with IronCalc, on the loader thread of a load (`worker::Command::Load`).
fn ironcalc_builder(comma: bool) -> Arc<worker::Builder> {
    Arc::new(move |bytes, name, token| {
        IronCalcEngine::from_xlsx_bytes_with(bytes, name, token, comma).map(|engine| Box::new(engine) as Box<dyn engine::SheetEngine>)
    })
}

/// The data root the kit resolved (`--data-dir`, `AZLIN_DATA`, the user's
/// data folder).
fn kit_data_root(kit_ref: &RefAny) -> PathBuf {
    let mut k = kit_ref.clone();
    k.downcast_ref::<kit::Kit>()
        .map_or_else(|| PathBuf::from(azul_appkit::data::ROOT_DIR), |k| k.data_root.clone())
}

/// Starts AzSheets on azlin-appkit: the kit reads the settings file (the
/// app theme and the mode the user picked last time), the data root and
/// the switches; the window is the kit's (`NoTitle`, `--size`, a minimum).
pub fn start(args: Args) {
    let kit_ref = kit::create_kit(args::SPEC, ABOUT, &SHORTCUTS, &[], args.kit.clone());
    // AzSheets is always set in flora's green, whatever the other apps show.
    kit::pin_theme(&kit_ref, azul_appkit::Theme::FloraGreen);
    // The words first: from here on everything is said in the language chosen (Settings,
    // `--language`; the system's otherwise).
    let mut config = kit::app_config(&kit_ref);
    let _words = crate::l10n::register(&mut config);
    let mut kit_now = kit_ref.clone();
    let language = kit_now.downcast_ref::<kit::Kit>().map(|k| k.language());
    let _language = language
        .filter(|l| *l != azul_appkit::args::LanguagePref::System)
        .map(|language| azul_appkit::l10n::set_locale(language.tag()));
    let mut state = AppState::new(kit_data_root(&kit_ref));
    state.kit = Some(kit_ref.clone());
    match spawn_book_engine() {
        Ok(tx) => state.engine = Some(tx),
        Err(e) => state.message = t_args("azsheets-engine-start-failed", &[("why", Arg::from(e.to_string()))]),
    }
    state.window = args.size().unwrap_or((1280.0, 800.0));
    eprintln!("[azsheets] data folder {}", state.data_root.display());
    state.args = Some(args);
    // A phone's window draws under the system bars: the ribbon's strip takes the status bar's band, as in the other apps.
    let window = shell::for_the_phone(kit::window_options(&kit_ref, layout, (1280.0, 800.0), (720.0, 480.0), startup));
    azlin_app_identity::this_app!().create_app(RefAny::new(state), config).run(window);
}

/// The Android entry: the activity loads the library, which starts the app (a phone has no command line).
#[cfg(target_os = "android")]
#[ctor::ctor(unsafe)]
fn azul_android_init() {
    if let Ok(args) = Args::parse(std::iter::empty::<String>()) {
        start(args);
    }
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod lib_test;

#[cfg(test)]
#[path = "edit_keys_test.rs"]
mod edit_keys_test;

#[cfg(test)]
#[path = "recovered_test.rs"]
mod recovered_test;

#[cfg(test)]
#[path = "odf_test.rs"]
mod odf_test;

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;
    use crate::{
        engine::{SheetEngine, StylePatch},
        fake_engine::FakeEngine,
        worker::{handle, CellView},
    };

    fn cell(row: u32, column: u32) -> CellGridCellRef {
        CellGridCellRef { row, column }
    }

    fn sheets(names: &[&str]) -> Vec<SheetInfo> {
        names
            .iter()
            .map(|n| SheetInfo {
                name: (*n).to_string(),
                color: None,
                hidden: false,
            })
            .collect()
    }

    /// Every text of `dom`, depth first.
    fn texts(dom: &Dom, out: &mut Vec<String>) {
        if let Some(t) = dom.root.node_type.get_text().into_option() {
            out.push(t.as_str().to_string());
        }
        for child in dom.children.as_slice() {
            texts(child, out);
        }
    }

    /// The File pages stand inside the frame: no title strip of their own, the window title not drawn a second time, and every page
    /// is a row of the list (Options among them).
    #[test]
    fn the_file_pages_have_no_title_of_their_own_and_list_every_page() {
        let _words = crate::l10n::in_english();
        let s = AppState::new(PathBuf::from("/tmp/azsheets-test"));
        let mut shown = Vec::new();
        texts(&backstage(&s, &RefAny::new(()), false), &mut shown);
        assert!(!shown.iter().any(|t| t.ends_with(" - AzSheets")), "the window title shows in the File pages: {shown:?}");
        for name in ["Info", "New", "Open", "Export", "Close"] {
            assert!(shown.iter().any(|t| t == name), "{name} is a row: {shown:?}");
        }
        assert!(!backstage_shown(&s), "a new window shows the grid");
        assert_eq!(backstage_row(&s), 0);
    }

    #[test]
    fn replace_with_a_cell_in_edit_replaces_in_the_edit() {
        let _words = crate::l10n::in_english();
        let mut s = AppState::new(PathBuf::from("/tmp/azsheets-test"));
        let opts = ops::FindOptions::default();
        s.view.edit_mode = CellGridEditMode::Edit;
        s.view.edit_text = AzString::from("Total cost");
        assert!(replace_in_edit(&mut s, "cost", "price", opts));
        assert_eq!(s.view.edit_text.as_str(), "Total price", "the edit holds the replacement");
        assert_eq!(s.view.edit_cursor, 11, "the caret after it");
        assert_eq!(s.view.edit_mode, CellGridEditMode::Edit, "the edit stays open");
        assert!(!replace_in_edit(&mut s, "nothing", "x", opts), "no match: the edit is unchanged");
        assert_eq!(s.view.edit_text.as_str(), "Total price");
        s.view.edit_mode = CellGridEditMode::None;
        assert!(!replace_in_edit(&mut s, "Total", "Sum", opts), "no edit: the engine replaces");
    }

    #[test]
    fn grid_cells_and_engine_addresses_convert_both_ways() {
        let at = to_addr(2, cell(6, 1));
        assert_eq!(at, CellAddr::new(2, 7, 2), "0-based grid, 1-based engine");
        assert_eq!(to_cell(at), cell(6, 1));
        let area = to_area(0, CellGridRange { first: cell(2, 1), last: cell(5, 3) });
        assert_eq!(area, CellArea::spanning(0, 3, 2, 6, 4));
    }

    #[test]
    fn a1_names_come_from_the_grid_widget() {
        assert_eq!(a1(CellAddr::new(0, 7, 2)), "B7");
        assert_eq!(a1_area(CellArea::spanning(0, 3, 2, 6, 2)), "B3:B6");
        assert_eq!(a1_area(CellArea::cell(CellAddr::new(0, 1, 1))), "A1");
        assert_eq!(absolute(CellArea::spanning(0, 3, 2, 6, 4)), "$B$3:$D$6");
    }

    #[test]
    fn the_name_box_reads_cells_ranges_and_sheet_references() {
        let book = sheets(&["Summary", "Data"]);
        assert_eq!(
            parse_reference("B7", &book, 0),
            Some((0, CellGridRange { first: cell(6, 1), last: cell(6, 1) }))
        );
        assert_eq!(
            parse_reference("data!C3:a1", &book, 0),
            Some((1, CellGridRange { first: cell(0, 0), last: cell(2, 2) })),
            "the sheet by name in any case, the corners in any order"
        );
        assert_eq!(parse_reference("Other!A1", &book, 0), None);
        assert_eq!(parse_reference("A1:", &book, 0), None);
        assert_eq!(parse_reference("Total", &book, 0), None, "a name, not a reference");
        assert!(is_name("Total") && is_name("_x.y") && !is_name("1st") && !is_name("a b"));
    }

    fn snapshot_with(cells: Vec<CellView>, styles: Vec<CellStyle>) -> Snapshot {
        Snapshot {
            cells,
            styles,
            ..Snapshot::default()
        }
    }

    fn view(row: i32, column: i32, shown: &str, input: &str, kind: ValueKind, style: u32) -> CellView {
        CellView {
            row,
            column,
            formatted: shown.to_string(),
            input: input.to_string(),
            kind,
            style,
        }
    }

    #[test]
    fn the_view_cache_indexes_the_snapshot_and_maps_its_styles_to_the_grid() {
        let bold_yellow = CellStyle {
            bold: true,
            fill: Some(String::from("#FFFF00")),
            h_align: HAlign::Right,
            ..CellStyle::default()
        };
        let cache = ViewCache::of(snapshot_with(
            vec![
                view(2, 3, "1,250.00", "1250", ValueKind::Number, 1),
                view(4, 1, "9", "=SUM(A1:A3)", ValueKind::Number, 0),
            ],
            vec![CellStyle::default(), bold_yellow],
        ));
        assert_eq!(cache.shown(2, 3), "1,250.00");
        assert_eq!(cache.input(4, 1), "=SUM(A1:A3)");
        assert_eq!(cache.input(9, 9), "", "not fetched: empty");
        let style = &cache.styles[1];
        assert!(style.bold);
        assert_eq!(style.align, CellGridHorizontalAlign::Right);
        match &style.fill {
            OptionColorU::Some(c) => assert_eq!((c.r, c.g, c.b), (255, 255, 0)),
            OptionColorU::None => panic!("the fill is mapped"),
        }
        assert!(matches!(cache.styles[0].fill, OptionColorU::None));
    }

    #[test]
    fn the_current_region_grows_over_touching_filled_cells() {
        let cache = ViewCache::of(snapshot_with(
            vec![
                view(2, 1, "Category", "Category", ValueKind::Text, 0),
                view(2, 2, "Jan", "Jan", ValueKind::Text, 0),
                view(3, 1, "Rent", "Rent", ValueKind::Text, 0),
                view(3, 2, "1250", "1250", ValueKind::Number, 0),
                view(4, 2, "400", "400", ValueKind::Number, 0),
                view(9, 9, "far", "far", ValueKind::Text, 0),
            ],
            vec![CellStyle::default()],
        ));
        assert_eq!(
            current_region(&cache, CellAddr::new(0, 3, 2)),
            CellArea::spanning(0, 2, 1, 4, 2),
            "the block, not the far cell"
        );
    }

    #[test]
    fn a_new_state_asks_for_its_window_and_selection() {
        let _words = crate::l10n::in_english();
        let s = AppState::new(PathBuf::from("/tmp/azsheets-test"));
        let request = s.view_request();
        assert_eq!(request.sheet, 0);
        assert_eq!(request.rows.first().map(|r| r.0), Some(1));
        assert_eq!(request.selection, vec![CellArea::cell(CellAddr::new(0, 1, 1))]);
        assert!(!s.window_fetched(), "nothing fetched yet");
    }

    #[test]
    fn the_grid_shows_what_the_engine_answered_for_the_window() {
        let _words = crate::l10n::in_english();
        let mut engine = FakeEngine::new();
        engine.set_cell_input(CellAddr::new(0, 1, 1), "4").unwrap();
        engine.set_cell_input(CellAddr::new(0, 2, 1), "5").unwrap();
        engine.set_cell_input(CellAddr::new(0, 3, 1), "=SUM(A1:A2)").unwrap();
        engine
            .update_style(CellArea::cell(CellAddr::new(0, 3, 1)), &StylePatch::Bold(true))
            .unwrap();
        let s = AppState::new(PathBuf::from("/tmp/azsheets-test"));
        let (tx, _rx) = channel();
        let reply = handle(
            &mut engine,
            &EngineMsg {
                seq: 1,
                command: Command::Fetch,
                view: s.view_request(),
                reply: tx,
            },
        );
        let cache = Arc::new(ViewCache::of(reply.snapshot));
        assert_eq!(cache.shown(3, 1), "9");
        let source = RefAny::new(GridSource {
            cache: Arc::clone(&cache),
        });
        let shown = cell_data(source.clone(), cell(2, 0));
        assert_eq!(shown.text.as_str(), "9");
        assert_eq!(shown.kind, CellGridCellKind::Number);
        assert!(cell_look(source.clone(), cell(2, 0)).bold, "the total is bold");
        let empty = cell_data(source, cell(40, 40));
        assert_eq!(empty.kind, CellGridCellKind::Empty);
    }
}
