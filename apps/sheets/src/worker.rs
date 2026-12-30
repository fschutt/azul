//! The engine thread.
//!
//! IronCalc recalculates the whole workbook on every edit and evaluates
//! RECURSIVELY: a dependency chain of ~3,000 cells evaluated from its far end
//! overflows an 8 MB stack and aborts the process (ironcalc-performance.md).
//! So the engine lives on its own thread with a 256 MB stack
//! ([`ENGINE_STACK_BYTES`]) and the UI never calls it: it sends an
//! [`EngineMsg`] (a [`Command`] plus the [`ViewRequest`] it shows) and gets a
//! [`Reply`] with a fresh [`Snapshot`] of that view. Messages run in the order
//! they were sent.
//!
//! A workbook is opened in two phases. [`Command::Load`] builds the workbook on a thread of its own ([`Builder`]: unpack, parse,
//! calculate, minutes for the worst files) while the engine thread goes on answering. The view messages (`Fetch`) are answered from
//! the first picture, the saved values of the sheet that is shown (`crate::easy`). Every other message waits in the order it
//! came, and runs on the finished workbook as soon as it is there: an edit made while the workbook calculates is not lost, it
//! is applied after the load, before anything sent later. When the UI drops the sender (the person cancelled and the workbook was
//! closed), the loader thread runs to its end by itself and its result is dropped.
//!
//! A command that makes the engine panic is answered with an error and is not done; the window and the other workbooks go on. The engine
//! runs behind a wall (`azlin_contain`), and a new one does again what the old one did since the last save (`crate::desk`).

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    sync::{
        mpsc::{RecvTimeoutError, Sender, TryRecvError},
        Arc,
    },
    time::{Duration, Instant},
};

use azlin_contain::Fault;
use azoffice::xlsx_peek::Peek;
use azul_appkit::job::Token;

use crate::{
    desk::{AfterPanic, Desk, Failed},
    engine::{
        CellAddr, CellArea, CellStyle, CellValue, CondLook, CondRule, ConditionalFormat, DefinedName, EngineError,
        FillTo, SheetEngine,
        SheetInfo, StylePatch, LAST_COLUMN, LAST_ROW,
    },
    lossless::Origin,
    ops::{self, SelectionStats},
};

/// The engine thread's stack: IronCalc needs ~3 KB per dependency level, and
/// 256 MB runs the 50,000-cell chain of the engine study.
pub const ENGINE_STACK_BYTES: usize = 256 * 1024 * 1024;

/// What the UI asks the engine to do.
#[derive(Clone, Debug)]
pub enum Command {
    /// Nothing: just the snapshot (the view moved).
    Fetch,
    New {
        name: String,
    },
    /// Replaces the workbook with an `.xlsx` file's. On the engine thread the load runs in the background (see the module's docs):
    /// `peek` is the first picture that answers `Fetch` until it is done, `token` the job that reports its progress and is cancelled
    /// by the person.
    Load {
        bytes: Arc<Vec<u8>>,
        name: String,
        peek: Option<Arc<Peek>>,
        token: Option<Token>,
    },
    /// A new workbook with the "Budget 2027" sample (`crate::sample`), in `language` (a tag): the worker has no words of its own.
    Sample { language: String },
    /// `Reply::saved` = the workbook as `.xlsx`.
    Save,
    /// `Reply::csv` = the sheet's used range as CSV.
    ExportCsv {
        sheet: u32,
    },
    SetInput {
        at: CellAddr,
        input: String,
    },
    Paste {
        at: CellAddr,
        tsv: String,
    },
    /// The cells of `source` copied (or moved) to the area whose top left cell is `to`: formulas move their references, looks go along
    /// ([`SheetEngine::copy_cells`]).
    CopyCells {
        source: CellArea,
        to: CellAddr,
        cut: bool,
    },
    /// The cells of the area are taken for a paste ([`SheetEngine::take_cells`]); `Reply::csv` = the displayed cells as tab-separated
    /// text, for the clipboard of the system.
    CopyText {
        area: CellArea,
    },
    /// Something done to the table around a cell, whose edges only the engine knows ([`ops::table_around`]).
    OnTable {
        at: CellAddr,
        what: TableOp,
    },
    Clear {
        areas: Vec<CellArea>,
    },
    ClearFormats {
        areas: Vec<CellArea>,
    },
    /// Style changes of the areas, ONE undo step per area (a ribbon
    /// button's one change, Format Cells' OK's several).
    Styles {
        areas: Vec<CellArea>,
        patches: Vec<StylePatch>,
    },
    Fill {
        source: CellArea,
        to: FillTo,
    },
    InsertRows {
        sheet: u32,
        row: i32,
        count: i32,
    },
    DeleteRows {
        sheet: u32,
        row: i32,
        count: i32,
    },
    InsertColumns {
        sheet: u32,
        column: i32,
        count: i32,
    },
    DeleteColumns {
        sheet: u32,
        column: i32,
        count: i32,
    },
    ColumnWidth {
        sheet: u32,
        first: i32,
        last: i32,
        px: f64,
    },
    RowHeight {
        sheet: u32,
        first: i32,
        last: i32,
        px: f64,
    },
    Freeze {
        sheet: u32,
        rows: i32,
        columns: i32,
    },
    GridLines {
        sheet: u32,
        show: bool,
    },
    Sort {
        area: CellArea,
        key_column: i32,
        descending: bool,
        has_header: bool,
    },
    /// `Reply::count` = the rows removed.
    RemoveDuplicates {
        area: CellArea,
        has_header: bool,
    },
    /// `Reply::count` = the rows hidden; `keep: None` clears the filter.
    Filter {
        area: CellArea,
        column: i32,
        keep: Option<String>,
    },
    /// `Reply::found` = the next match after `from`.
    Find {
        from: CellAddr,
        needle: String,
        opts: ops::FindOptions,
    },
    /// Replace: the match in `at` (if it holds one) is replaced, then the
    /// next match is `Reply::found`.
    Replace {
        at: CellAddr,
        needle: String,
        replacement: String,
        opts: ops::FindOptions,
    },
    /// Replace All on `sheet` as one undo step: `Reply::count` cells changed.
    ReplaceAll {
        sheet: u32,
        needle: String,
        replacement: String,
        opts: ops::FindOptions,
    },
    /// AutoSum: `Reply::area` = the run of numbers above `at` (else to its
    /// left) the `=SUM(..)` should add up; nothing is written.
    SumRange {
        at: CellAddr,
    },
    /// Merge & Center the area (the top-left input stays).
    MergeCenter {
        area: CellArea,
    },
    /// Removes the merges overlapping the area.
    Unmerge {
        area: CellArea,
    },
    /// A conditional format over the area.
    AddConditional {
        area: CellArea,
        rule: CondRule,
        look: CondLook,
    },
    /// Removes the conditional formats overlapping the area.
    ClearConditional {
        area: CellArea,
    },
    AddSheet,
    RenameSheet {
        sheet: u32,
        name: String,
    },
    DeleteSheet {
        sheet: u32,
    },
    /// A copy of the sheet as the last sheet ([`ops::duplicate_sheet`]).
    DuplicateSheet {
        sheet: u32,
    },
    MoveSheet {
        sheet: u32,
        to: u32,
    },
    SheetColor {
        sheet: u32,
        color: Option<String>,
    },
    DefineName {
        name: String,
        scope: Option<u32>,
        formula: String,
    },
    DeleteName {
        name: String,
        scope: Option<u32>,
    },
    Undo,
    Redo,
    Evaluate,
}

/// What is done to a whole table ([`Command::OnTable`]); the column is the one of the cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TableOp {
    Sort { descending: bool },
    /// Shows the rows with the value of the cell.
    Filter,
    ClearFilter,
    RemoveDuplicates,
}

/// The command as it runs: the table of a [`Command::OnTable`] is found and named, every other command is what it is.
fn concrete<'a>(engine: &dyn SheetEngine, command: &'a Command) -> Cow<'a, Command> {
    let Command::OnTable { at, what } = command else {
        return Cow::Borrowed(command);
    };
    let (area, has_header) = ops::table_around(engine, *at);
    Cow::Owned(match what {
        TableOp::Sort { descending } => Command::Sort { area, key_column: at.column, descending: *descending, has_header },
        TableOp::Filter => Command::Filter { area, column: at.column, keep: Some(engine.cell_formatted(*at)) },
        TableOp::ClearFilter => Command::Filter { area, column: at.column, keep: None },
        TableOp::RemoveDuplicates => Command::RemoveDuplicates { area, has_header },
    })
}

/// What the UI shows: the sheet and the cell window it wants back with every
/// reply.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ViewRequest {
    pub sheet: u32,
    /// Inclusive row spans: the frozen rows and the window.
    pub rows: Vec<(i32, i32)>,
    /// Inclusive column spans.
    pub columns: Vec<(i32, i32)>,
    /// The selection, for the status bar's statistics.
    pub selection: Vec<CellArea>,
}

/// The kind of a cell's value (the grid aligns numbers right).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ValueKind {
    #[default]
    Empty,
    Number,
    Text,
    Boolean,
    Error,
}

impl ValueKind {
    /// The kind of `value`.
    #[must_use]
    pub fn of(value: &CellValue) -> Self {
        match value {
            CellValue::Empty => Self::Empty,
            CellValue::Number(_) => Self::Number,
            CellValue::Text(_) => Self::Text,
            CellValue::Boolean(_) => Self::Boolean,
            CellValue::Error(_) => Self::Error,
        }
    }
}

/// One cell of the view.
#[derive(Clone, Debug, PartialEq)]
pub struct CellView {
    pub row: i32,
    pub column: i32,
    /// The displayed text.
    pub formatted: String,
    /// The formula or the typed text (the formula bar shows it).
    pub input: String,
    pub kind: ValueKind,
    /// Index into [`Snapshot::styles`].
    pub style: u32,
}

/// Everything the UI draws from, for one [`ViewRequest`].
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Snapshot {
    /// The sheet shown (the request's, clamped to the sheets that exist).
    pub sheet: u32,
    pub sheets: Vec<SheetInfo>,
    /// The spans fetched (the request's, clamped to the sheet).
    pub rows: Vec<(i32, i32)>,
    pub columns: Vec<(i32, i32)>,
    /// The cells with an input, a value or a non-default style.
    pub cells: Vec<CellView>,
    /// The styles the cells use; `styles[0]` is `CellStyle::default()`.
    pub styles: Vec<CellStyle>,
    /// Every fetched column's width, px.
    pub column_widths: Vec<(i32, f64)>,
    /// Every fetched row's height, px (0 = hidden).
    pub row_heights: Vec<(i32, f64)>,
    /// The frozen panes: (rows, columns).
    pub frozen: (i32, i32),
    /// The merged areas of the sheet.
    pub merges: Vec<CellArea>,
    /// The sheet's conditional formats.
    pub conditional: Vec<ConditionalFormat>,
    pub grid_lines: bool,
    /// (max_row, max_column) of the sheet's data.
    pub extent: (i32, i32),
    pub stats: SelectionStats,
    pub names: Vec<DefinedName>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub workbook_name: String,
    /// The texts of the cells have a decimal comma ([`SheetEngine::decimal_comma`]).
    pub decimal_comma: bool,
}

/// The engine's answer to one message.
#[derive(Debug)]
pub struct Reply {
    pub seq: u64,
    /// The command's outcome; an `Err` is a sentence for the user.
    pub result: Result<(), EngineError>,
    /// The view after the command.
    pub snapshot: Snapshot,
    /// `Command::Save`.
    pub saved: Option<Vec<u8>>,
    /// `Command::Save`: why the file is not the one the workbook came from with the changes put in (sentence keys of
    /// [`crate::lossless`]); empty when nothing is lost.
    pub lossy: Vec<&'static str>,
    /// `Command::ExportCsv`.
    pub csv: Option<String>,
    /// `Command::Find` (`None`: no match).
    pub found: Option<CellAddr>,
    /// `Command::RemoveDuplicates` / `Command::Filter`.
    pub count: Option<usize>,
    /// `Command::SumRange` (`None`: no numbers next to the cell).
    pub area: Option<CellArea>,
    /// The steps the command pushed to the engine's undo stack, as Undo takes them back (a group is one). A refused command can have
    /// pushed some before it was refused.
    pub steps: usize,
    /// The command and the snapshot on the engine thread, ms.
    pub elapsed_ms: f64,
    /// A view answered from the first picture while the workbook was still being built. The answer to the load is the workbook: this
    /// one is out of date when it arrives after it.
    pub provisional: bool,
}

/// One message to the engine thread.
pub struct EngineMsg {
    pub seq: u64,
    pub command: Command,
    pub view: ViewRequest,
    /// Where the [`Reply`] goes.
    pub reply: Sender<Reply>,
}

/// The extra answers a command can have.
#[derive(Default)]
struct Extras {
    saved: Option<Vec<u8>>,
    lossy: Vec<&'static str>,
    csv: Option<String>,
    found: Option<CellAddr>,
    count: Option<usize>,
    area: Option<CellArea>,
}

/// Inclusive spans clamped to `1..=limit`, empty ones dropped.
pub(crate) fn clamp_spans(spans: &[(i32, i32)], limit: i32) -> Vec<(i32, i32)> {
    spans
        .iter()
        .filter_map(|&(a, b)| {
            let (lo, hi) = (a.min(b).max(1), a.max(b).min(limit));
            (lo <= hi).then_some((lo, hi))
        })
        .collect()
}

/// Every line of `spans`, once, in order.
pub(crate) fn lines(spans: &[(i32, i32)]) -> BTreeSet<i32> {
    spans.iter().flat_map(|&(lo, hi)| lo..=hi).collect()
}

/// The view `view` of `engine`'s workbook.
#[must_use]
pub fn snapshot(engine: &dyn SheetEngine, view: &ViewRequest) -> Snapshot {
    let sheets = engine.sheets();
    let sheet = view.sheet.min(sheets.len().saturating_sub(1) as u32);
    let rows = clamp_spans(&view.rows, LAST_ROW);
    let columns = clamp_spans(&view.columns, LAST_COLUMN);
    let row_lines = lines(&rows);
    let column_lines = lines(&columns);

    let default_style = CellStyle::default();
    let mut styles = vec![default_style.clone()];
    let mut style_index: HashMap<CellStyle, u32> = HashMap::new();
    style_index.insert(default_style.clone(), 0);
    let mut cells = Vec::new();
    for &row in &row_lines {
        for &column in &column_lines {
            let at = CellAddr::new(sheet, row, column);
            let input = engine.cell_input(at);
            let value = engine.cell_value(at);
            let style = engine.cell_style(at);
            if input.is_empty() && value == CellValue::Empty && style == default_style {
                continue;
            }
            let index = match style_index.get(&style) {
                Some(i) => *i,
                None => {
                    let i = styles.len() as u32;
                    style_index.insert(style.clone(), i);
                    styles.push(style);
                    i
                }
            };
            cells.push(CellView {
                row,
                column,
                formatted: engine.cell_formatted(at),
                input,
                kind: ValueKind::of(&value),
                style: index,
            });
        }
    }

    Snapshot {
        sheet,
        column_widths: column_lines
            .iter()
            .map(|&c| (c, engine.column_width(sheet, c)))
            .collect(),
        row_heights: row_lines
            .iter()
            .map(|&r| (r, engine.row_height(sheet, r)))
            .collect(),
        sheets,
        rows,
        columns,
        cells,
        styles,
        frozen: engine.frozen(sheet),
        merges: engine.merges(sheet),
        conditional: engine.conditional_formats(sheet),
        grid_lines: engine.show_grid_lines(sheet),
        extent: engine.extent(sheet),
        stats: ops::selection_stats(engine, &view.selection),
        names: engine.defined_names(),
        can_undo: engine.can_undo(),
        can_redo: engine.can_redo(),
        workbook_name: engine.workbook_name(),
        decimal_comma: engine.decimal_comma(),
    }
}

/// Runs `command`, filling `extras` with what it answers.
fn run(
    engine: &mut dyn SheetEngine,
    command: &Command,
    extras: &mut Extras,
    origin: &Origin,
) -> Result<(), EngineError> {
    // a change that is no filter pushes undo steps of its own, which the groups of the filters below it do not know
    if !matches!(
        command,
        Command::Fetch
            | Command::Save
            | Command::ExportCsv { .. }
            | Command::CopyText { .. }
            | Command::Find { .. }
            | Command::Evaluate
            | Command::Undo
            | Command::Redo
            | Command::Filter { .. }
            | Command::OnTable { .. }
    ) {
        engine.end_undo_groups();
    }
    match command {
        Command::Fetch => Ok(()),
        Command::New { name } => engine.new_workbook(name),
        Command::Load { bytes, name, .. } => engine.load_xlsx(bytes, name),
        Command::Sample { language } => {
            engine.new_workbook(&crate::sample::name(language))?;
            crate::sample::budget_in(engine, language)
        }
        Command::Save => {
            let saved = origin.save(engine)?;
            extras.saved = Some(saved.bytes);
            extras.lossy = saved.lossy;
            Ok(())
        }
        Command::ExportCsv { sheet } => {
            extras.csv = Some(ops::export_csv(engine, *sheet));
            Ok(())
        }
        Command::SetInput { at, input } => engine.set_cell_input(*at, input),
        Command::Paste { at, tsv } => engine.paste_tsv(*at, tsv),
        Command::CopyCells { source, to, cut } => engine.copy_cells(*source, *to, *cut),
        Command::CopyText { area } => {
            engine.take_cells(*area)?;
            extras.csv = Some(ops::copied_text(engine, *area));
            Ok(())
        }
        Command::OnTable { .. } => {
            let command = concrete(engine, command).into_owned();
            run(engine, &command, extras, origin)
        }
        Command::Clear { areas } => areas.iter().try_for_each(|a| engine.clear_contents(*a)),
        Command::ClearFormats { areas } => areas.iter().try_for_each(|a| engine.clear_formats(*a)),
        Command::Styles { areas, patches } => areas
            .iter()
            .try_for_each(|a| engine.update_styles(*a, patches)),
        Command::Fill { source, to } => engine.auto_fill(*source, *to),
        Command::InsertRows { sheet, row, count } => engine.insert_rows(*sheet, *row, *count),
        Command::DeleteRows { sheet, row, count } => engine.delete_rows(*sheet, *row, *count),
        Command::InsertColumns {
            sheet,
            column,
            count,
        } => engine.insert_columns(*sheet, *column, *count),
        Command::DeleteColumns {
            sheet,
            column,
            count,
        } => engine.delete_columns(*sheet, *column, *count),
        Command::ColumnWidth {
            sheet,
            first,
            last,
            px,
        } => engine.set_column_width(*sheet, *first, *last, *px),
        Command::RowHeight {
            sheet,
            first,
            last,
            px,
        } => engine.set_row_height(*sheet, *first, *last, *px),
        Command::Freeze {
            sheet,
            rows,
            columns,
        } => engine.set_frozen(*sheet, *rows, *columns),
        Command::GridLines { sheet, show } => engine.set_show_grid_lines(*sheet, *show),
        Command::Sort {
            area,
            key_column,
            descending,
            has_header,
        } => ops::sort_area(engine, *area, *key_column, *descending, *has_header),
        Command::RemoveDuplicates { area, has_header } => {
            extras.count = Some(ops::remove_duplicates(engine, *area, *has_header)?);
            Ok(())
        }
        Command::Filter { area, column, keep } => {
            extras.count = Some(ops::filter_rows(engine, *area, *column, keep.as_deref())?);
            Ok(())
        }
        Command::Find { from, needle, opts } => {
            extras.found = ops::find_match(engine, *from, needle, *opts);
            Ok(())
        }
        Command::Replace {
            at,
            needle,
            replacement,
            opts,
        } => {
            let input = engine.cell_input(*at);
            if let Some(new) = ops::replace_text(&input, needle, replacement, *opts) {
                engine.set_cell_input(*at, &new)?;
            }
            extras.found = ops::find_match(engine, *at, needle, *opts);
            Ok(())
        }
        Command::ReplaceAll {
            sheet,
            needle,
            replacement,
            opts,
        } => {
            extras.count = Some(ops::replace_all(engine, *sheet, needle, replacement, *opts)?);
            Ok(())
        }
        Command::SumRange { at } => {
            extras.area = ops::sum_range_above(engine, *at);
            Ok(())
        }
        Command::MergeCenter { area } => ops::merge_and_center(engine, *area),
        Command::Unmerge { area } => engine.unmerge(*area),
        Command::AddConditional { area, rule, look } => engine.add_conditional_format(*area, rule, *look),
        Command::ClearConditional { area } => engine.clear_conditional_formats(*area),
        Command::AddSheet => engine.add_sheet(),
        Command::RenameSheet { sheet, name } => engine.rename_sheet(*sheet, name),
        Command::DeleteSheet { sheet } => engine.delete_sheet(*sheet),
        Command::DuplicateSheet { sheet } => ops::duplicate_sheet(engine, *sheet),
        Command::MoveSheet { sheet, to } => engine.move_sheet(*sheet, *to),
        Command::SheetColor { sheet, color } => engine.set_sheet_color(*sheet, color.as_deref()),
        Command::DefineName {
            name,
            scope,
            formula,
        } => engine.add_defined_name(name, *scope, formula),
        Command::DeleteName { name, scope } => engine.delete_defined_name(name, *scope),
        Command::Undo => engine.undo(),
        Command::Redo => engine.redo(),
        Command::Evaluate => {
            engine.evaluate();
            Ok(())
        }
    }
}

/// Runs one message: the command, then the snapshot. A failing command answers an `Err` in `result` and the snapshot of the workbook as
/// it stands.
pub fn handle(engine: &mut dyn SheetEngine, msg: &EngineMsg) -> Reply {
    handle_with(engine, msg, &mut Origin::default())
}

/// [`handle`] with the file the workbook came from: a save keeps what the engine does not.
pub fn handle_with(engine: &mut dyn SheetEngine, msg: &EngineMsg, origin: &mut Origin) -> Reply {
    answer_to(engine, msg.seq, &msg.command, &msg.view, origin)
}

/// [`handle_with`] for a message whose way back is on the desk.
fn answer_to(engine: &mut dyn SheetEngine, seq: u64, asked: &Command, view: &ViewRequest, origin: &mut Origin) -> Reply {
    let started = Instant::now();
    let mut extras = Extras::default();
    let command = concrete(&*engine, asked);
    origin.before(&command, &*engine);
    let made = engine.undo_steps_made();
    let result = run(engine, &command, &mut extras, origin);
    // a workbook loaded from a file is remembered with the file; one made here has no file
    if result.is_ok() {
        match asked {
            Command::Load { bytes, .. } => *origin = Origin::loaded(bytes),
            Command::New { .. } | Command::Sample { .. } => *origin = Origin::default(),
            _ => {}
        }
    }
    let steps = usize::try_from(engine.undo_steps_made().saturating_sub(made)).unwrap_or(usize::MAX);
    reply_of(engine, seq, result, extras, view, started, steps)
}

/// The reply to message `seq`: its outcome and the view of the workbook as it stands.
fn reply_of(
    engine: &dyn SheetEngine,
    seq: u64,
    result: Result<(), EngineError>,
    extras: Extras,
    view: &ViewRequest,
    started: Instant,
    steps: usize,
) -> Reply {
    Reply {
        seq,
        result,
        snapshot: snapshot(engine, view),
        saved: extras.saved,
        lossy: extras.lossy,
        csv: extras.csv,
        found: extras.found,
        count: extras.count,
        area: extras.area,
        steps,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        provisional: false,
    }
}

/// Builds the workbook of an `.xlsx` file on the thread it is called on: the engine of the app (`IronCalcEngine::from_xlsx_bytes_with`)
/// or, in a test, a fake. `token` is asked between its steps and told how far it is.
pub type Builder = dyn Fn(&[u8], &str, &Token) -> Result<Box<dyn SheetEngine>, EngineError> + Send + Sync;

/// How long the engine thread waits for a message while a load runs, before it looks at the loader again.
const LOAD_POLL: Duration = Duration::from_millis(15);

/// The messages that only look at the workbook. While a load runs they are answered from the first picture.
const fn only_looks(command: &Command) -> bool {
    matches!(command, Command::Fetch)
}

/// What the engine thread needs to run a [`Command::Load`].
struct Load {
    seq: u64,
    bytes: Arc<Vec<u8>>,
    name: String,
    peek: Option<Arc<Peek>>,
    token: Option<Token>,
    view: ViewRequest,
}

/// The reply to a `Fetch` that arrives while the workbook loads: the first picture.
fn picture_reply(msg: &EngineMsg, peek: &Peek, name: &str, comma: bool) -> Reply {
    let started = Instant::now();
    Reply {
        seq: msg.seq,
        result: Ok(()),
        snapshot: crate::easy::snapshot(peek, name, &msg.view, comma),
        saved: None,
        lossy: Vec::new(),
        csv: None,
        found: None,
        count: None,
        area: None,
        steps: 0,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        provisional: true,
    }
}

/// Whether the workbook has a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Window {
    Open,
    Closed,
}

/// Runs a load: the workbook is built on a thread of its own while this one answers. The other messages that come meanwhile wait on the
/// desk.
fn run_load(engine: &mut Box<dyn SheetEngine>, origin: &mut Origin, desk: &Desk, build: &Arc<Builder>, load: Load) -> Window {
    let started = Instant::now();
    let Load { seq, bytes, name, peek, token, view } = load;
    let token = token.unwrap_or_else(Token::free);
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let spawned = {
        let (build, name, token, bytes) = (Arc::clone(build), name.clone(), token.clone(), Arc::clone(&bytes));
        std::thread::Builder::new().name(String::from("azsheets_load")).stack_size(ENGINE_STACK_BYTES).spawn(move || {
            // A file that makes the engine panic is a file that does not open: without the wall it would end the program, and the
            // workbooks in its other windows with it.
            let work = move |_: &azlin_contain::Parts<'_, ()>| build(&bytes, &name, &token);
            let built = azlin_contain::run_with_stack(ENGINE_STACK_BYTES, work, |()| true)
                .unwrap_or_else(|fault| Err(crate::engine::keyed_error("azsheets-read-workbook-failed", &fault.to_string())));
            // drop: the receiver may be gone (the workbook was closed), and the result goes with the thread
            let _ = done_tx.send(built);
        })
    };
    let built = match spawned {
        Err(e) => Err(crate::engine::keyed_error("azsheets-engine-failed", &e.to_string())),
        Ok(_) => loop {
            match done_rx.try_recv() {
                Ok(result) => break result,
                Err(TryRecvError::Disconnected) => break Err(crate::engine::keyed_error("azsheets-engine-failed", "the loader ended")),
                Err(TryRecvError::Empty) => {}
            }
            match desk.next_within(LOAD_POLL) {
                // A view is answered from the first picture. A workbook with none (a small one, or one the picture could not be made of)
                // answers it after the load: the blank workbook it would show instead is not what the person asked for.
                Ok(msg) if only_looks(&msg.command) && peek.is_some() => {
                    if let Some(peek) = peek.as_deref() {
                        // the UI may have stopped listening: not an error
                        let _ = msg.reply.send(picture_reply(&msg, peek, &name, engine.decimal_comma()));
                    }
                }
                Ok(msg) => desk.wait(msg),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Window::Closed,
            }
        },
    };
    let result = match built {
        Ok(loaded) => {
            *engine = loaded;
            // the workbook is remembered with the file it came from: a save keeps what the engine does not
            *origin = Origin::loaded(&bytes);
            Ok(())
        }
        Err(e) => Err(e),
    };
    let answer = reply_of(engine.as_ref(), seq, result, Extras::default(), &view, started, 0);
    desk.did(Command::Load { bytes, name, peek: None, token: None }, &answer, String::new);
    desk.answer(answer);
    Window::Open
}

/// Why the engine thread has no more to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// Every sender is gone: the workbook was closed.
    Closed,
    /// The file the workbook began with was read before and is not read now.
    NotRestored,
}

/// How much memory an engine has for each byte of its file, about: XML that is packed to a tenth, and a cell takes more than its XML.
const HOLDS_PER_BYTE: u64 = 30;

/// The workbook that `past` makes ([`Desk::past`]).
///
/// # Errors
/// Its file is not read any more.
fn restored(mut engine: Box<dyn SheetEngine>, past: &[Command], build: &Arc<Builder>) -> Result<(Box<dyn SheetEngine>, Origin), EngineError> {
    let mut origin = Origin::default();
    for command in past {
        if let Command::Load { bytes, name, .. } = command {
            // drop: the memory is there or the wall says so at the next panic
            let _ = azlin_contain::will_hold((bytes.len() as u64).saturating_mul(HOLDS_PER_BYTE));
            engine = build(bytes, name, &Token::free())?;
            origin = Origin::loaded(bytes);
        } else {
            // drop: whoever sent it has the answer, also of one that was refused
            let _ = answer_to(engine.as_mut(), 0, command, &ViewRequest::default(), &mut origin);
        }
    }
    Ok((engine, origin))
}

/// The engine thread's work: every message in order, until every sender is gone. A load runs in the background and the messages that
/// come meanwhile wait for it (see the module's docs).
fn serve(engine: Box<dyn SheetEngine>, desk: &Desk, build: &Arc<Builder>) -> End {
    let Ok((mut engine, mut origin)) = restored(engine, &desk.past(), build) else {
        return End::NotRestored;
    };
    if let Some(Failed { seq, place, view }) = desk.failed() {
        let why = Err(crate::engine::keyed_error("azsheets-engine-failed", &place));
        desk.answer(reply_of(engine.as_ref(), seq, why, Extras::default(), &view, Instant::now(), 0));
    }
    while let Some(EngineMsg { seq, command, view, reply }) = desk.next() {
        desk.begin(seq, view.clone(), reply);
        if let Command::Load { bytes, name, peek, token } = command {
            match run_load(&mut engine, &mut origin, desk, build, Load { seq, bytes, name, peek, token, view }) {
                Window::Open => continue,
                Window::Closed => return End::Closed,
            }
        }
        let answer = answer_to(engine.as_mut(), seq, &command, &view, &mut origin);
        desk.did(command, &answer, || engine.workbook_name());
        desk.answer(answer);
    }
    End::Closed
}

/// The engine thread: [`serve`] behind the wall, with a new engine after each panic.
fn engine_thread<F>(make: F, desk: Desk, build: Arc<Builder>)
where
    F: Fn() -> Box<dyn SheetEngine> + Send + Sync + 'static,
{
    let (make, desk) = (Arc::new(make), Arc::new(desk));
    loop {
        let work = {
            let (make, desk, build) = (Arc::clone(&make), Arc::clone(&desk), Arc::clone(&build));
            move |_: &azlin_contain::Parts<'_, ()>| serve(make(), &desk, &build)
        };
        match azlin_contain::run_with_stack(ENGINE_STACK_BYTES, work, |()| true) {
            Ok(End::Closed | End::NotRestored) | Err(Fault::Declined | Fault::Full | Fault::NoThread) => break,
            Err(Fault::Panicked(place)) => match desk.panicked(place) {
                AfterPanic::Restore => {}
                AfterPanic::GiveUp => break,
            },
        }
    }
    // a thread that sleeps has the desk too: without this the window would wait for its answers for ever
    desk.close();
}

/// Starts the engine thread ("azsheets_engine", [`ENGINE_STACK_BYTES`] of
/// stack) and returns where to send it messages. `make` builds the engine ON
/// that thread (again after a panic), `build` the workbook of a [`Command::Load`] on a thread of its own. The thread ends when the last
/// sender is dropped.
///
/// # Errors
/// The operating system's, when the thread cannot start.
pub fn spawn_engine_with<F>(make: F, build: Arc<Builder>) -> std::io::Result<Sender<EngineMsg>>
where
    F: Fn() -> Box<dyn SheetEngine> + Send + Sync + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name(String::from("azsheets_engine"))
        .stack_size(ENGINE_STACK_BYTES)
        .spawn(move || engine_thread(make, Desk::new(rx), build))?;
    Ok(tx)
}

/// [`spawn_engine_with`] whose loads build a [`crate::fake_engine::FakeEngine`]: the engine of the tests.
///
/// # Errors
/// As [`spawn_engine_with`].
pub fn spawn_engine<F>(make: F) -> std::io::Result<Sender<EngineMsg>>
where
    F: Fn() -> Box<dyn SheetEngine> + Send + Sync + 'static,
{
    spawn_engine_with(make, fake_builder())
}

/// The builder of the tests: a [`crate::fake_engine::FakeEngine`] that loaded the bytes.
#[must_use]
pub fn fake_builder() -> Arc<Builder> {
    Arc::new(|bytes, name, _token| {
        let mut engine = crate::fake_engine::FakeEngine::new();
        engine.load_xlsx(bytes, name)?;
        Ok(Box::new(engine))
    })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;
    use crate::fake_engine::FakeEngine;

    fn at(row: i32, column: i32) -> CellAddr {
        CellAddr::new(0, row, column)
    }

    fn view(rows: (i32, i32), columns: (i32, i32)) -> ViewRequest {
        ViewRequest {
            sheet: 0,
            rows: vec![rows],
            columns: vec![columns],
            selection: Vec::new(),
        }
    }

    fn msg(seq: u64, command: Command, view: ViewRequest, reply: Sender<Reply>) -> EngineMsg {
        EngineMsg {
            seq,
            command,
            view,
            reply,
        }
    }

    #[test]
    fn a_snapshot_lists_only_the_cells_with_content_or_style_and_shares_their_styles() {
        let mut e = FakeEngine::new();
        e.set_inputs(
            at(1, 1),
            &[vec![
                String::from("x"),
                String::from("y"),
                String::from("z"),
            ]],
        )
        .unwrap();
        e.update_style(CellArea::spanning(0, 1, 1, 1, 2), &StylePatch::Bold(true))
            .unwrap();
        e.update_style(
            CellArea::cell(at(1, 4)),
            &StylePatch::Fill(Some("#FF0000".into())),
        )
        .unwrap();
        let s = snapshot(&e, &view((1, 3), (1, 6)));
        let placed: Vec<(i32, i32, u32)> =
            s.cells.iter().map(|c| (c.row, c.column, c.style)).collect();
        assert_eq!(placed, vec![(1, 1, 1), (1, 2, 1), (1, 3, 0), (1, 4, 2)]);
        assert_eq!(s.styles.len(), 3);
        assert_eq!(s.styles[0], CellStyle::default());
        assert!(s.styles[1].bold);
        assert_eq!(s.styles[2].fill.as_deref(), Some("#FF0000"));
        assert_eq!(s.cells[0].kind, ValueKind::Text);
        assert_eq!(s.column_widths.len(), 6);
        assert_eq!(s.row_heights.len(), 3);
    }

    #[test]
    fn a_snapshot_gives_a_hidden_row_no_height_and_clamps_the_spans() {
        let mut e = FakeEngine::new();
        e.set_rows_hidden(0, 2, 2, true).unwrap();
        let s = snapshot(&e, &view((0, 3), (16_380, 20_000)));
        assert_eq!(s.rows, vec![(1, 3)]);
        assert_eq!(s.columns, vec![(16_380, LAST_COLUMN)]);
        assert_eq!(s.row_heights[1], (2, 0.0));
        assert!(s.row_heights[0].1 > 0.0);
    }

    #[test]
    fn a_snapshot_carries_the_statistics_of_the_selection() {
        let mut e = FakeEngine::new();
        e.set_inputs(
            at(1, 1),
            &[vec![String::from("2")], vec![String::from("4")]],
        )
        .unwrap();
        let mut v = view((1, 2), (1, 1));
        v.selection = vec![CellArea::spanning(0, 1, 1, 2, 1)];
        let s = snapshot(&e, &v);
        assert_eq!(s.stats.sum, 6.0);
        assert_eq!(s.stats.average(), Some(3.0));
    }

    #[test]
    fn handling_a_message_runs_the_command_then_snapshots_the_view() {
        let mut e = FakeEngine::new();
        e.set_inputs(at(1, 2), &[vec![String::from("1"), String::from("2")]])
            .unwrap();
        let (tx, _rx) = channel();
        let reply = handle(
            &mut e,
            &msg(
                7,
                Command::SetInput {
                    at: at(1, 1),
                    input: "=SUM(B1:C1)".into(),
                },
                view((1, 1), (1, 3)),
                tx,
            ),
        );
        assert_eq!(reply.seq, 7);
        assert_eq!(reply.result, Ok(()));
        assert_eq!(reply.snapshot.cells[0].formatted, "3");
        assert_eq!(reply.snapshot.cells[0].input, "=SUM(B1:C1)");
        assert!(reply.snapshot.can_undo);
    }

    #[test]
    fn a_failing_command_answers_an_error_and_the_workbook_as_it_stands() {
        let mut e = FakeEngine::new();
        let (tx, _rx) = channel();
        let reply = handle(
            &mut e,
            &msg(
                1,
                Command::DeleteSheet { sheet: 0 },
                view((1, 1), (1, 1)),
                tx,
            ),
        );
        assert!(reply.result.is_err(), "the last sheet stays");
        assert_eq!(reply.snapshot.sheets.len(), 1);
    }

    #[test]
    fn save_and_find_answer_through_the_reply() {
        let mut e = FakeEngine::new();
        e.set_cell_input(at(3, 2), "needle").unwrap();
        let (tx, _rx) = channel();
        let saved = handle(
            &mut e,
            &msg(1, Command::Save, ViewRequest::default(), tx.clone()),
        );
        assert!(saved.saved.is_some_and(|b| !b.is_empty()));
        let found = handle(
            &mut e,
            &msg(
                2,
                Command::Find {
                    from: at(1, 1),
                    needle: "NEED".into(),
                    opts: ops::FindOptions::default(),
                },
                ViewRequest::default(),
                tx,
            ),
        );
        assert_eq!(found.found, Some(at(3, 2)));
    }

    #[test]
    fn autosum_asks_for_the_run_of_numbers_above_the_cell_and_writes_nothing() {
        let mut e = FakeEngine::new();
        for (row, v) in [(1, "4"), (2, "5"), (3, "6")] {
            e.set_cell_input(at(row, 2), v).unwrap();
        }
        let (tx, _rx) = channel();
        let reply = handle(
            &mut e,
            &msg(
                1,
                Command::SumRange { at: at(4, 2) },
                ViewRequest::default(),
                tx,
            ),
        );
        assert_eq!(reply.area, Some(CellArea::spanning(0, 1, 2, 3, 2)));
        assert_eq!(e.cell_input(at(4, 2)), "", "the UI proposes the formula, the engine writes nothing");
    }

    #[test]
    fn the_engine_thread_answers_messages_in_the_order_they_were_sent() {
        let engine = spawn_engine(|| Box::new(FakeEngine::new())).expect("thread");
        let (tx, rx) = channel();
        engine
            .send(msg(
                1,
                Command::SetInput {
                    at: at(1, 1),
                    input: "5".into(),
                },
                view((1, 1), (1, 2)),
                tx.clone(),
            ))
            .unwrap();
        engine
            .send(msg(
                2,
                Command::SetInput {
                    at: at(1, 2),
                    input: "=SUM(A1:A1)".into(),
                },
                view((1, 1), (1, 2)),
                tx,
            ))
            .unwrap();
        let first = rx.recv().unwrap();
        let second = rx.recv().unwrap();
        assert_eq!((first.seq, second.seq), (1, 2));
        assert_eq!(
            second.snapshot.cells[1].formatted, "5",
            "the second saw the first"
        );
    }

    #[test]
    fn the_engine_loop_ends_when_the_last_sender_is_dropped() {
        let (tx, rx) = channel::<EngineMsg>();
        let thread = std::thread::spawn(move || engine_thread(|| Box::new(FakeEngine::new()), Desk::new(rx), fake_builder()));
        drop(tx);
        thread.join().expect("the loop returned");
    }

    /// A builder that waits for the test to open its gate, then gives a workbook whose A1 says "from the file".
    fn gated_builder() -> (Sender<()>, Arc<Builder>) {
        let (open, gate) = channel::<()>();
        let gate = std::sync::Mutex::new(gate);
        let build: Arc<Builder> = Arc::new(move |_bytes, _name, _token| {
            let _ = gate.lock().expect("gate").recv();
            let mut engine = FakeEngine::new();
            engine.set_cell_input(at(1, 1), "from the file").unwrap();
            Ok(Box::new(engine))
        });
        (open, build)
    }

    /// The first picture of a workbook whose A1 says "first picture".
    fn first_picture() -> Arc<Peek> {
        let mut engine = crate::ironcalc_engine::IronCalcEngine::new_empty();
        engine.set_cell_input(at(1, 1), "first picture").unwrap();
        Arc::new(Peek::open(&engine.save_xlsx().unwrap(), None).unwrap())
    }

    fn load(seq: u64, peek: Option<Arc<Peek>>, token: Option<Token>, reply: Sender<Reply>) -> EngineMsg {
        msg(seq, Command::Load { bytes: Arc::new(b"x".to_vec()), name: "book".into(), peek, token }, view((1, 3), (1, 3)), reply)
    }

    #[test]
    fn a_load_runs_in_the_background_and_what_comes_meanwhile_waits_for_it() {
        let (open, build) = gated_builder();
        let tx = spawn_engine_with(|| Box::new(FakeEngine::new()), build).expect("thread");
        let (rtx, rrx) = channel();
        tx.send(load(1, Some(first_picture()), None, rtx.clone())).unwrap();
        tx.send(msg(2, Command::Fetch, view((1, 3), (1, 3)), rtx.clone())).unwrap();
        tx.send(msg(3, Command::SetInput { at: at(2, 1), input: "7".into() }, view((1, 3), (1, 3)), rtx.clone())).unwrap();
        tx.send(msg(4, Command::Fetch, view((1, 3), (1, 3)), rtx)).unwrap();
        let wait = std::time::Duration::from_secs(5);
        // the two views are answered from the first picture while the workbook is still being built
        let first = rrx.recv_timeout(wait).expect("a view");
        let second = rrx.recv_timeout(wait).expect("a view");
        assert_eq!((first.seq, second.seq), (2, 4));
        assert!(first.provisional && second.provisional, "a picture is out of date once the load is answered");
        assert_eq!(first.snapshot.cells[0].formatted, "first picture");
        assert!(rrx.try_recv().is_err(), "the load and the edit have not answered");
        open.send(()).unwrap();
        // the load answers, then the edit that waited, on the workbook that was built
        let loaded = rrx.recv_timeout(wait).expect("the load");
        let edited = rrx.recv_timeout(wait).expect("the edit");
        assert_eq!((loaded.seq, edited.seq), (1, 3));
        assert_eq!(loaded.result, Ok(()));
        assert_eq!(loaded.snapshot.cells[0].formatted, "from the file");
        let formatted: Vec<(i32, &str)> = edited.snapshot.cells.iter().map(|c| (c.row, c.formatted.as_str())).collect();
        assert_eq!(formatted, vec![(1, "from the file"), (2, "7")]);
    }

    #[test]
    fn a_fetch_during_a_load_without_a_picture_waits_and_shows_the_workbook_that_was_built() {
        let (open, build) = gated_builder();
        let tx = spawn_engine_with(|| Box::new(FakeEngine::new()), build).expect("thread");
        let (rtx, rrx) = channel();
        tx.send(load(1, None, None, rtx.clone())).unwrap();
        tx.send(msg(2, Command::Fetch, view((1, 3), (1, 3)), rtx)).unwrap();
        assert!(rrx.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "no picture to answer from, so nothing yet");
        open.send(()).unwrap();
        let wait = std::time::Duration::from_secs(5);
        let loaded = rrx.recv_timeout(wait).expect("the load");
        let fetched = rrx.recv_timeout(wait).expect("the view");
        assert_eq!((loaded.seq, fetched.seq), (1, 2));
        assert!(!loaded.provisional && !fetched.provisional);
        assert_eq!(fetched.snapshot.cells[0].formatted, "from the file");
    }

    #[test]
    fn a_load_that_fails_answers_its_error_and_the_old_workbook_stays() {
        let build: Arc<Builder> = Arc::new(|_, _, _| Err(crate::engine::keyed_error("azsheets-open-failed", "broken")));
        let tx = spawn_engine_with(|| Box::new(FakeEngine::new()), build).expect("thread");
        let (rtx, rrx) = channel();
        tx.send(msg(1, Command::SetInput { at: at(1, 1), input: "kept".into() }, view((1, 3), (1, 3)), rtx.clone())).unwrap();
        tx.send(load(2, None, None, rtx.clone())).unwrap();
        tx.send(msg(3, Command::Fetch, view((1, 3), (1, 3)), rtx)).unwrap();
        let wait = std::time::Duration::from_secs(5);
        let _edit = rrx.recv_timeout(wait).unwrap();
        let loaded = rrx.recv_timeout(wait).unwrap();
        assert_eq!(loaded.seq, 2);
        assert_eq!(loaded.result, Err(crate::engine::keyed_error("azsheets-open-failed", "broken")));
        assert_eq!(loaded.snapshot.cells[0].formatted, "kept");
    }

    #[test]
    fn a_file_that_makes_the_engine_panic_does_not_open_and_the_old_workbook_stays() {
        let build: Arc<Builder> = Arc::new(|bytes, _, _| {
            let sheet = bytes[bytes.len() + 5];
            Err(crate::engine::keyed_error("never", &sheet.to_string()))
        });
        let tx = spawn_engine_with(|| Box::new(FakeEngine::new()), build).expect("thread");
        let (rtx, rrx) = channel();
        tx.send(msg(1, Command::SetInput { at: at(1, 1), input: "kept".into() }, view((1, 3), (1, 3)), rtx.clone())).unwrap();
        tx.send(load(2, None, None, rtx)).unwrap();
        let wait = std::time::Duration::from_secs(5);
        let _edit = rrx.recv_timeout(wait).unwrap();
        let loaded = rrx.recv_timeout(wait).unwrap();
        // the place of the panic is named: only the wall knows it
        let said = loaded.result.expect_err("a panic");
        assert!(format!("{said:?}").contains("azsheets-read-workbook-failed") && format!("{said:?}").contains("worker.rs:"), "{said:?}");
        assert_eq!(loaded.snapshot.cells[0].formatted, "kept");
    }

    #[test]
    fn a_cancelled_load_stops_between_its_steps_and_says_so() {
        let board = azul_appkit::job::Board::default();
        let (id, token) = board.start("kit-job-opening", "book.xlsx", None);
        let build: Arc<Builder> = Arc::new(|_, _, token| {
            token.check().map_err(|stop| crate::engine::keyed_error(stop.key(), ""))?;
            Ok(Box::new(FakeEngine::new()))
        });
        let tx = spawn_engine_with(|| Box::new(FakeEngine::new()), build).expect("thread");
        board.cancel(id);
        let (rtx, rrx) = channel();
        tx.send(load(1, None, Some(token), rtx)).unwrap();
        let loaded = rrx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(loaded.result, Err(crate::engine::keyed_error("kit-job-cancelled", "")));
    }

    #[test]
    fn closing_the_workbook_during_a_load_ends_the_engine_thread_and_the_loader_finishes_alone() {
        let (open, build) = gated_builder();
        let (tx, rx) = channel::<EngineMsg>();
        let thread = std::thread::spawn(move || engine_thread(|| Box::new(FakeEngine::new()), Desk::new(rx), build));
        let (rtx, rrx) = channel();
        tx.send(load(1, None, None, rtx)).unwrap();
        drop(tx);
        thread.join().expect("the engine thread ended while the loader was still waiting");
        // the loader goes on to its end and finds nobody: no panic, no reply
        open.send(()).unwrap();
        assert!(rrx.recv_timeout(std::time::Duration::from_millis(300)).is_err());
    }
}
