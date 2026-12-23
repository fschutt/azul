//! Saving a workbook that came from a file without losing what the engine does not keep.
//!
//! IronCalc writes a new `.xlsx` from its own model. Tables, validation, filters, charts, pictures, pivot tables, notes and the macro
//! project have no place in that model, so the new file would not have them. The worker keeps the file the workbook was loaded from and
//! what it looked like before the first change. A save then has three ways, and takes the first that fits:
//!
//! 1. Nothing changed: the file as it was.
//! 2. Only the contents of cells changed: the cells that differ are written into the sheet parts of the original, and every other part is
//!    copied byte for byte (`azoffice::xlsx_patch`).
//! 3. The widths of columns, the heights of rows, the rows a filter hides, the merged cells, the frozen panes, the grid lines and the colours
//!    of the tabs: the state the engine has for the sheets that were touched is written into the sheet parts (`azoffice::xlsx_layout`), next
//!    to the cells. A sheet that stores the conditions of a filter does not take rows that are shown or hidden.
//! 4. Sheets that were added, deleted, renamed or moved, and defined names: the structure of the workbook is written into `xl/workbook.xml`
//!    (`azoffice::xlsx_structure`) before the cells go in, by the names the sheets have now. `azoffice::sheet_track` follows which sheet of
//!    the file each sheet is.
//! 5. Rows that were inserted or deleted: the cells of the sheet that moved are written again, which is all there is to move when the sheet
//!    has nothing else that holds rows (`azoffice::xlsx_structure::check_row_shift`).
//! 6. Anything else (formats it cannot write, inserted columns, a formula the patch cannot write, a sheet that other parts name): the engine
//!    writes the file, and [`Saved::lossy`] names why. The caller does not write such a file over the original.

use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, HashSet},
    hash::{Hash, Hasher},
};

use azoffice::{
    sheet_track::SheetTrack,
    xlsx_layout::{ColumnSize, Layout, Merge, RowHidden, RowSize},
    xlsx_patch::{self, Cell, Edit, Restyle, Unpatchable, Value},
    xlsx_structure::{self, NameDrop, NameSet, SheetPlan, Structure},
    xlsx_style::Look,
};

use crate::{
    engine::{CellAddr, CellStyle, CellValue, DefinedName, EngineError, HAlign, SheetEngine, VAlign, COLUMN_PX_PER_UNIT, LAST_COLUMN, LAST_ROW, ROW_PX_PER_POINT},
    worker::Command,
};

/// The most cells compared on a save, over all sheets. A workbook that holds more is written by the engine.
const MAX_CELLS: usize = 4_000_000;

/// The most rows whose heights a patch writes: a height set over more rows is a setting of the whole sheet that no row element holds.
const MAX_ROWS_TOUCHED: usize = 10_000;

/// What a command changes of a sheet itself, as far as the sheet part has a place for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Touch {
    Columns { sheet: u32, first: i32, last: i32 },
    Rows { sheet: u32, first: i32, last: i32 },
    /// The rows a filter shows or hides.
    Filter { sheet: u32, first: i32, last: i32 },
    Merges { sheet: u32 },
    Panes { sheet: u32 },
    Grid { sheet: u32 },
    Color { sheet: u32 },
}

/// What a command does to the workbook, as far as a patch of cells is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// It does not change the workbook.
    Reads,
    /// It changes the contents of cells, which a patch writes.
    Contents,
    /// It changes the size of columns or rows, the merged cells, the panes or the grid lines of a sheet (and what a merge does to its cells),
    /// which a patch writes from the state the engine has at the save.
    Layout(Touch),
    /// It adds, deletes, renames or moves a sheet.
    Sheets,
    /// It defines or deletes a name.
    Names,
    /// It inserts or deletes rows of a sheet: the cells below move.
    RowShift(u32),
    /// It changes something a patch cannot write: the name of the sentence that says what.
    Other(&'static str),
}

fn classify(command: &Command) -> Class {
    match command {
        Command::Fetch
        | Command::New { .. }
        | Command::Load { .. }
        | Command::Sample { .. }
        | Command::Save
        | Command::ExportCsv { .. }
        | Command::Find { .. }
        | Command::CopyText { .. }
        | Command::Evaluate => Class::Reads,
        Command::SetInput { .. }
        | Command::Paste { .. }
        // the merges and the conditional formats that go along: `Origin::before`
        | Command::CopyCells { .. }
        // it is the command `worker::concrete` makes of it by the time it runs
        | Command::OnTable { .. }
        | Command::Clear { .. }
        | Command::Fill { .. }
        | Command::Sort { .. }
        | Command::RemoveDuplicates { .. }
        | Command::Replace { .. }
        | Command::ReplaceAll { .. }
        | Command::SumRange { .. }
        | Command::Undo
        | Command::Redo => Class::Contents,
        // a look of single cells is read back from the engine; a whole row or column keeps its look as one setting of the sheet, which no cell shows
        Command::ClearFormats { .. } => Class::Other("azsheets-lossy-formats"),
        Command::Styles { areas, .. } if areas.iter().any(|a| a.height >= LAST_ROW || a.width >= LAST_COLUMN) => Class::Other("azsheets-lossy-formats"),
        Command::Styles { .. } => Class::Contents,
        Command::InsertRows { sheet, .. } | Command::DeleteRows { sheet, .. } => Class::RowShift(*sheet),
        Command::InsertColumns { .. } | Command::DeleteColumns { .. } => Class::Other("azsheets-lossy-rows"),
        Command::ColumnWidth { sheet, first, last, .. } => Class::Layout(Touch::Columns { sheet: *sheet, first: *first, last: *last }),
        Command::RowHeight { sheet, first, last, .. } => Class::Layout(Touch::Rows { sheet: *sheet, first: *first, last: *last }),
        Command::Freeze { sheet, .. } => Class::Layout(Touch::Panes { sheet: *sheet }),
        Command::GridLines { sheet, .. } => Class::Layout(Touch::Grid { sheet: *sheet }),
        // the header row (the first row of the area) stays; the rows below it are shown or hidden
        Command::Filter { area, .. } => Class::Layout(Touch::Filter { sheet: area.sheet, first: area.row.saturating_add(1), last: area.last_row() }),
        Command::MergeCenter { area } | Command::Unmerge { area } => Class::Layout(Touch::Merges { sheet: area.sheet }),
        Command::AddConditional { .. } | Command::ClearConditional { .. } => Class::Other("azsheets-lossy-conditional"),
        Command::AddSheet | Command::RenameSheet { .. } | Command::DeleteSheet { .. } | Command::MoveSheet { .. } => Class::Sheets,
        // the copy's cells, looks and sizes are not in the file: it is written whole
        Command::DuplicateSheet { .. } => Class::Other("azsheets-lossy-sheets"),
        Command::SheetColor { sheet, .. } => Class::Layout(Touch::Color { sheet: *sheet }),
        Command::DefineName { .. } | Command::DeleteName { .. } => Class::Names,
    }
}

/// What a cell was: a hash of its input and its value, and a hash of its look.
type Mark = (u64, u64);

struct Snapshot {
    /// The defined names the workbook had.
    names: Vec<DefinedName>,
    /// For each sheet, the cells that hold something or look another way than an untouched cell, by (row, column).
    cells: Vec<HashMap<(i32, i32), Mark>>,
    /// The looks of those cells by their hash: what a cell looked like before, to tell what changed.
    looks: HashMap<u64, CellStyle>,
}

/// What of the layout of the sheets was touched since the file was loaded: the save writes the state the engine has for exactly these. A sheet
/// is named by its identity in the [`SheetTrack`], which stays the same when the sheets are moved.
#[derive(Default)]
struct Touched {
    /// (sheet, column), 1-based columns.
    columns: BTreeSet<(u32, i32)>,
    /// (sheet, row), 1-based rows.
    rows: BTreeSet<(u32, i32)>,
    /// The rows a filter showed or hid, by (sheet, row).
    hidden: BTreeSet<(u32, i32)>,
    merges: BTreeSet<u32>,
    panes: BTreeSet<u32>,
    grid: BTreeSet<u32>,
    colors: BTreeSet<u32>,
}

impl Touched {
    fn is_empty(&self) -> bool {
        self.columns.is_empty() && self.rows.is_empty() && self.hidden.is_empty() && self.merges.is_empty() && self.panes.is_empty() && self.grid.is_empty() && self.colors.is_empty()
    }

    fn sheets(&self) -> BTreeSet<u32> {
        let from_columns = self.columns.iter().map(|&(sheet, _)| sheet);
        let from_rows = self.rows.iter().chain(&self.hidden).map(|&(sheet, _)| sheet);
        let others = self.merges.iter().chain(&self.panes).chain(&self.grid).chain(&self.colors).copied();
        from_columns.chain(from_rows).chain(others).collect()
    }
}

/// The file a workbook was loaded from, and what is known of the changes since.
#[derive(Default)]
pub struct Origin {
    /// The package the workbook was loaded from; `None` for a workbook made here.
    bytes: Option<Vec<u8>>,
    /// The cells before the first change; taken when that change is about to be made.
    snapshot: Option<Snapshot>,
    /// What changed that a patch cannot write.
    other: BTreeSet<&'static str>,
    /// The compared area was too big.
    too_big: bool,
    /// The sheets whose sizes, merges, panes, grid lines or tab colours were changed.
    touched: Touched,
    /// Which sheet of the file each sheet is; made with the picture of the cells.
    track: Option<SheetTrack>,
    /// The sheets (by identity) that had rows inserted or deleted.
    shifted: BTreeSet<u32>,
}

/// A save.
pub struct Saved {
    pub bytes: Vec<u8>,
    /// Why the bytes are not the original with the changes put in: sentence keys, empty when nothing is lost.
    pub lossy: Vec<&'static str>,
}

fn hash_of(value: &impl Hash) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn value_hash(value: &CellValue) -> u64 {
    match value {
        CellValue::Empty => 0,
        CellValue::Number(n) => hash_of(&(1u8, n.to_bits())),
        CellValue::Text(t) => hash_of(&(2u8, t)),
        CellValue::Boolean(b) => hash_of(&(3u8, *b)),
        CellValue::Error(e) => hash_of(&(4u8, e)),
    }
}

/// The cells of a sheet worth looking at: the ones the engine holds, else every cell up to its extent. `None` when that is more than `room`.
fn cells_of(engine: &dyn SheetEngine, sheet: u32, room: usize) -> Option<Vec<(i32, i32)>> {
    let cells = match engine.occupied(sheet) {
        Some(cells) => cells,
        None => {
            let (rows, columns) = engine.extent(sheet);
            match usize::try_from(i64::from(rows) * i64::from(columns)) {
                Ok(n) if n <= room => {}
                _ => return None,
            }
            (1..=rows).flat_map(|r| (1..=columns).map(move |c| (r, c))).collect()
        }
    };
    (cells.len() <= room).then_some(cells)
}

/// The look of a cell nothing was ever written to: the cell in the far corner of the sheet.
fn plain_style(engine: &dyn SheetEngine, sheet: u32) -> CellStyle {
    engine.cell_own_style(CellAddr::new(sheet, crate::engine::LAST_ROW, crate::engine::LAST_COLUMN))
}

/// The mark of a cell and its look, `None` for a cell with no input and no look of its own.
fn mark(engine: &dyn SheetEngine, at: CellAddr, plain: u64) -> Option<(Mark, CellStyle)> {
    let input = engine.cell_input(at);
    let style = engine.cell_own_style(at);
    let look = hash_of(&style);
    if input.is_empty() && look == plain {
        return None;
    }
    Some(((hash_of(&(input, value_hash(&engine.cell_value(at)))), look), style))
}

/// What changed from the look `before` to the look `now`, as a change of the cell format. Borders are not written: `None` then.
fn look_of(before: &CellStyle, now: &CellStyle) -> Option<Look> {
    if before.borders != now.borders {
        return None;
    }
    let mut look = Look::default();
    if before.bold != now.bold {
        look.bold = Some(now.bold);
    }
    if before.italic != now.italic {
        look.italic = Some(now.italic);
    }
    if before.underline != now.underline {
        look.underline = Some(now.underline);
    }
    if before.strike != now.strike {
        look.strike = Some(now.strike);
    }
    if before.font_size != now.font_size {
        look.font_size = Some(now.font_size);
    }
    if before.font_color != now.font_color {
        look.font_color = Some(now.font_color.clone());
    }
    if before.fill != now.fill {
        look.fill = Some(now.fill.clone());
    }
    if before.h_align != now.h_align {
        look.h_align = Some(
            match now.h_align {
                HAlign::General => "general",
                HAlign::Left => "left",
                HAlign::Center => "center",
                HAlign::Right => "right",
            }
            .to_string(),
        );
    }
    if before.v_align != now.v_align {
        look.v_align = Some(
            match now.v_align {
                VAlign::Bottom => "bottom",
                VAlign::Center => "center",
                VAlign::Top => "top",
            }
            .to_string(),
        );
    }
    if before.wrap != now.wrap {
        look.wrap = Some(now.wrap);
    }
    if before.num_fmt != now.num_fmt {
        look.num_fmt = Some(now.num_fmt.clone());
    }
    Some(look)
}

impl Origin {
    /// The file a workbook was loaded from.
    pub fn loaded(bytes: &[u8]) -> Self {
        Self { bytes: Some(bytes.to_vec()), ..Self::default() }
    }

    /// Called before a command runs: takes the picture of the cells before the first change, and notes a change a patch cannot write.
    pub fn before(&mut self, command: &Command, engine: &dyn SheetEngine) {
        if self.bytes.is_none() {
            return;
        }
        match classify(command) {
            Class::Reads => {}
            Class::Other(what) => {
                self.other.insert(what);
            }
            Class::Contents | Class::Names => {
                if self.snapshot.is_none() {
                    self.snapshot = self.take(engine);
                }
                if let Command::CopyCells { source, to, .. } = command {
                    // the cells take their merges with them, and a cut takes them away
                    self.touch(Touch::Merges { sheet: source.sheet }, engine);
                    self.touch(Touch::Merges { sheet: to.sheet }, engine);
                    if engine.conditional_formats(source.sheet).iter().any(|format| format.area.overlaps(source)) {
                        self.other.insert("azsheets-lossy-conditional");
                    }
                }
            }
            Class::Layout(touch) => {
                // a merge changes cells as well: the picture of the cells is taken before the first change of any kind
                if self.snapshot.is_none() {
                    self.snapshot = self.take(engine);
                }
                self.touch(touch, engine);
            }
            Class::RowShift(sheet) => {
                if self.snapshot.is_none() {
                    self.snapshot = self.take(engine);
                }
                let id = self.track.as_ref().and_then(|track| track.id_at(usize::try_from(sheet).unwrap_or(usize::MAX))).and_then(|id| u32::try_from(id).ok());
                if let Some(id) = id {
                    // the heights that were set and the rows that were hidden belong to rows that are other rows now
                    let in_sheet = |rows: &BTreeSet<(u32, i32)>| rows.range((id, i32::MIN)..=(id, i32::MAX)).next().is_some();
                    if in_sheet(&self.touched.rows) || in_sheet(&self.touched.hidden) {
                        self.other.insert("azsheets-lossy-rows");
                    }
                    self.shifted.insert(id);
                    // the engine moves the merged cells with the rows: they are written from it
                    self.touched.merges.insert(id);
                }
            }
            Class::Sheets => {
                if self.snapshot.is_none() {
                    self.snapshot = self.take(engine);
                }
                if let Some(track) = self.track.as_mut() {
                    let place = |sheet: &u32| usize::try_from(*sheet).unwrap_or(usize::MAX);
                    match command {
                        Command::AddSheet => track.add(),
                        Command::RenameSheet { sheet, name } => track.rename(place(sheet), name),
                        Command::DeleteSheet { sheet } => track.delete(place(sheet)),
                        Command::MoveSheet { sheet, to } => track.move_to(place(sheet), place(to)),
                        _ => {}
                    }
                }
            }
        }
    }

    fn touch(&mut self, touch: Touch, engine: &dyn SheetEngine) {
        // the sheet of the command is a place among the sheets now; what is kept is the identity of the sheet
        let Some(track) = self.track.as_ref() else { return };
        let identity = |sheet: u32| track.id_at(usize::try_from(sheet).unwrap_or(usize::MAX)).and_then(|id| u32::try_from(id).ok());
        match touch {
            Touch::Columns { sheet, first, last } => {
                let (first, last) = (first.max(1), last.min(LAST_COLUMN));
                if let Some(id) = identity(sheet) {
                    self.touched.columns.extend((first..=last).map(|column| (id, column)));
                }
            }
            Touch::Rows { sheet, first, last } => {
                let (first, last) = (first.max(1), last.min(LAST_ROW));
                let count = usize::try_from(i64::from(last) - i64::from(first) + 1).unwrap_or(0);
                if count > MAX_ROWS_TOUCHED || self.touched.rows.len() + count > MAX_ROWS_TOUCHED {
                    self.other.insert("azsheets-lossy-sizes");
                } else if let Some(id) = identity(sheet) {
                    self.touched.rows.extend((first..=last).map(|row| (id, row)));
                }
            }
            Touch::Filter { sheet, first, last } => {
                // rows below the last one that holds something are not hidden by a filter
                let (first, last) = (first.max(1), last.min(LAST_ROW).min(engine.extent(sheet).0));
                let count = usize::try_from(i64::from(last) - i64::from(first) + 1).unwrap_or(0);
                if count > MAX_ROWS_TOUCHED || self.touched.hidden.len() + count > MAX_ROWS_TOUCHED {
                    self.other.insert("azsheets-lossy-filter");
                } else if let Some(id) = identity(sheet) {
                    self.touched.hidden.extend((first..=last).map(|row| (id, row)));
                }
            }
            Touch::Merges { sheet } => self.touched.merges.extend(identity(sheet)),
            Touch::Panes { sheet } => self.touched.panes.extend(identity(sheet)),
            Touch::Grid { sheet } => self.touched.grid.extend(identity(sheet)),
            Touch::Color { sheet } => self.touched.colors.extend(identity(sheet)),
        }
    }

    /// The sheets that were touched, each with the state the engine has now. `sheets` are the names the sheets have now.
    fn layouts(&self, engine: &dyn SheetEngine, sheets: &[String]) -> Vec<Layout> {
        let touched = &self.touched;
        let Some(track) = self.track.as_ref() else { return Vec::new() };
        let positive = |n: i32| u32::try_from(n).unwrap_or(0);
        touched
            .sheets()
            .into_iter()
            .filter_map(|id| {
                // a sheet that was deleted since is not written
                let sheet = u32::try_from(track.index_of(usize::try_from(id).ok()?)?).ok()?;
                let name = sheets.get(usize::try_from(sheet).ok()?)?.clone();
                let mut layout = Layout { sheet: name, ..Layout::default() };
                for &(_, column) in touched.columns.range((id, i32::MIN)..=(id, i32::MAX)) {
                    // a column the engine holds hidden keeps the setting the file has
                    let px = engine.column_width(sheet, column);
                    if px > 0.0 {
                        layout.columns.push(ColumnSize { col: positive(column), width: px / COLUMN_PX_PER_UNIT });
                    }
                }
                for &(_, row) in touched.rows.range((id, i32::MIN)..=(id, i32::MAX)) {
                    // a hidden row has no height to read: it keeps the one the file has
                    let px = engine.row_height(sheet, row);
                    if px > 0.0 {
                        layout.rows.push(RowSize { row: positive(row), height: px / ROW_PX_PER_POINT });
                    }
                }
                for &(_, row) in touched.hidden.range((id, i32::MIN)..=(id, i32::MAX)) {
                    layout.hidden_rows.push(RowHidden { row: positive(row), hidden: engine.row_hidden(sheet, row) });
                }
                if touched.merges.contains(&id) {
                    let areas = engine.merges(sheet);
                    layout.merges = Some(areas.iter().map(|a| Merge { row: positive(a.row), col: positive(a.column), last_row: positive(a.row + a.height - 1), last_col: positive(a.column + a.width - 1) }).collect());
                }
                if touched.panes.contains(&id) {
                    let (rows, columns) = engine.frozen(sheet);
                    layout.frozen = Some((positive(rows), positive(columns)));
                }
                if touched.grid.contains(&id) {
                    layout.grid_lines = Some(engine.show_grid_lines(sheet));
                }
                if touched.colors.contains(&id) {
                    let color = engine.sheets().into_iter().nth(usize::try_from(sheet).ok()?).and_then(|info| info.color);
                    layout.tab_color = Some(color);
                }
                Some(layout)
            })
            .collect()
    }

    fn take(&mut self, engine: &dyn SheetEngine) -> Option<Snapshot> {
        let sheets: Vec<String> = engine.sheets().into_iter().map(|s| s.name).collect();
        let mut cells = Vec::with_capacity(sheets.len());
        let mut looks = HashMap::new();
        let mut room = MAX_CELLS;
        for sheet in 0..u32::try_from(sheets.len()).unwrap_or(0) {
            let plain = hash_of(&plain_style(engine, sheet));
            let Some(list) = cells_of(engine, sheet, room) else {
                self.too_big = true;
                return None;
            };
            room -= list.len();
            let mut marks = HashMap::new();
            for (row, column) in list {
                if let Some((m, style)) = mark(engine, CellAddr::new(sheet, row, column), plain) {
                    looks.entry(m.1).or_insert(style);
                    marks.insert((row, column), m);
                }
            }
            cells.push(marks);
        }
        self.track = Some(SheetTrack::new(&sheets));
        Some(Snapshot { names: engine.defined_names(), cells, looks })
    }

    /// The cells that differ from the picture, as edits of their contents and changes of their look; `Err` names what a patch cannot write.
    /// `plan` says for each sheet now which sheet of the file it is: a new sheet has no cells in the picture.
    fn edits(&self, engine: &dyn SheetEngine, snapshot: &Snapshot, plan: &[SheetPlan]) -> Result<(Vec<Edit>, Vec<Restyle>), &'static str> {
        let nothing: HashMap<(i32, i32), Mark> = HashMap::new();
        let mut edits = Vec::new();
        let mut restyles = Vec::new();
        let mut room = MAX_CELLS;
        for (index, planned) in plan.iter().enumerate() {
            let name = &planned.name;
            let sheet = u32::try_from(index).unwrap_or(0);
            let plain_style = plain_style(engine, sheet);
            let plain = hash_of(&plain_style);
            let before_marks = match planned.from {
                Some(from) => snapshot.cells.get(from).ok_or("azsheets-lossy-sheets")?,
                None => &nothing,
            };
            // the cells that are there now and the cells that were there before: a cleared cell is one of the second kind
            let Some(now_cells) = cells_of(engine, sheet, room) else { return Err("azsheets-lossy-size") };
            room -= now_cells.len();
            let all: BTreeSet<(i32, i32)> = now_cells.into_iter().chain(before_marks.keys().copied()).collect();
            for (row, column) in all {
                let at = CellAddr::new(sheet, row, column);
                let now = mark(engine, at, plain);
                let now_mark = now.as_ref().map(|(m, _)| *m);
                let before = before_marks.get(&(row, column)).copied();
                if now_mark == before {
                    continue;
                }
                let (now_look, before_look) = (now_mark.map_or(plain, |m| m.1), before.map_or(plain, |m| m.1));
                if now_look != before_look {
                    // a cell that looks another way gets a cell format of its own in the style sheet
                    let before_style = if before_look == plain { Some(&plain_style) } else { snapshot.looks.get(&before_look) };
                    let now_style = now.as_ref().map_or(&plain_style, |(_, style)| style);
                    let look = before_style.and_then(|b| look_of(b, now_style)).ok_or("azsheets-lossy-formats")?;
                    restyles.push(Restyle { sheet: name.clone(), row: u32::try_from(row).unwrap_or(1), col: u32::try_from(column).unwrap_or(1), look });
                }
                if now_mark.map(|m| m.0) != before.map(|m| m.0) {
                    edits.push(edit_of(engine, name, at, now.is_some()));
                }
            }
        }
        Ok((edits, restyles))
    }

    /// The workbook as a file. `engine` writes it when the original cannot be patched.
    ///
    /// # Errors
    /// The engine's own error, when it has to write the file and cannot.
    pub fn save(&self, engine: &dyn SheetEngine) -> Result<Saved, EngineError> {
        let Some(original) = &self.bytes else {
            return Ok(Saved { bytes: engine.save_xlsx()?, lossy: Vec::new() });
        };
        let lossy = |why: Vec<&'static str>| -> Result<Saved, EngineError> { Ok(Saved { bytes: engine.save_xlsx()?, lossy: why }) };
        if !self.other.is_empty() {
            return lossy(self.other.iter().copied().collect());
        }
        if self.too_big {
            return lossy(vec!["azsheets-lossy-size"]);
        }
        let Some(snapshot) = &self.snapshot else {
            // nothing was changed: the file as it was
            return Ok(Saved { bytes: original.clone(), lossy: Vec::new() });
        };
        // which sheet of the file each sheet is; the engine must have the sheets the commands led to
        let names: Vec<String> = engine.sheets().into_iter().map(|s| s.name).collect();
        let Some(plan) = self.track.as_ref().and_then(|track| track.plan(&names)) else { return lossy(vec!["azsheets-lossy-sheets"]) };
        let Some((set, drop)) = name_changes(&snapshot.names, &engine.defined_names(), &plan, engine.decimal_comma()) else { return lossy(vec!["azsheets-lossy-names"]) };
        let original_names = self.track.as_ref().map(|track| track.original().to_vec()).unwrap_or_default();
        let structure = Structure { original: original_names, sheets: plan.clone(), set, drop };
        // the rows that moved: the file must hold nothing else that would have to move with them
        let moved: Vec<String> = self
            .shifted
            .iter()
            .filter_map(|&id| usize::try_from(id).ok())
            .filter(|&id| self.track.as_ref().is_some_and(|track| track.index_of(id).is_some()))
            .filter_map(|id| structure.original.get(id).cloned())
            .collect();
        let moved: Vec<&str> = moved.iter().map(String::as_str).collect();
        if xlsx_structure::check_row_shift(original, &structure, &moved).is_err() {
            return lossy(vec!["azsheets-lossy-rows"]);
        }
        let base: Cow<[u8]> = if structure.is_unchanged() {
            Cow::Borrowed(original.as_slice())
        } else {
            match xlsx_structure::apply(original, &structure) {
                Ok(bytes) => Cow::Owned(bytes),
                Err(_) => return lossy(vec![if structure.keeps_sheets() { "azsheets-lossy-names" } else { "azsheets-lossy-sheets" }]),
            }
        };
        let (edits, restyles) = match self.edits(engine, snapshot, &plan) {
            Ok(changes) => changes,
            Err(why) => return lossy(vec![why]),
        };
        let layouts = if self.touched.is_empty() { Vec::new() } else { self.layouts(engine, &names) };
        match xlsx_patch::patch_all(&base, &edits, &restyles, &layouts) {
            Ok(bytes) => Ok(Saved { bytes, lossy: Vec::new() }),
            Err(Unpatchable::SharedFormula { .. }) => lossy(vec!["azsheets-lossy-shared"]),
            Err(Unpatchable::ArrayFormula { .. }) => lossy(vec!["azsheets-lossy-array"]),
            Err(Unpatchable::FilterConditions(_)) => lossy(vec!["azsheets-lossy-filter"]),
            Err(_) => lossy(vec!["azsheets-lossy-layout"]),
        }
    }
}

/// Where a defined name lives, for telling the names before and now apart: the workbook, a sheet of the file, or a sheet that is new.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Scope {
    Workbook,
    File(usize),
    New(usize),
}

/// The defined names now against the names the file had: those that are new or have another formula, and those that are gone. `None` when a
/// name belongs to a sheet that is not there. `comma`: see [`in_the_file`].
fn name_changes(before: &[DefinedName], now: &[DefinedName], plan: &[SheetPlan], comma: bool) -> Option<(Vec<NameSet>, Vec<NameDrop>)> {
    let place = |scope: u32| usize::try_from(scope).ok();
    let key_before = |name: &DefinedName| (name.name.to_lowercase(), name.scope.and_then(place).map_or(Scope::Workbook, Scope::File));
    let by_key: HashMap<(String, Scope), &DefinedName> = before.iter().map(|name| (key_before(name), name)).collect();
    let mut keys_now: HashSet<(String, Scope)> = HashSet::new();
    let mut set = Vec::new();
    for name in now {
        let scope = match name.scope {
            None => Scope::Workbook,
            Some(sheet) => {
                let sheet = place(sheet)?;
                plan.get(sheet)?.from.map_or(Scope::New(sheet), Scope::File)
            }
        };
        let key = (name.name.to_lowercase(), scope);
        let formula = name.formula.trim_start_matches('=');
        let same = by_key.get(&key).is_some_and(|old| old.formula.trim_start_matches('=') == formula);
        let formula = in_the_file(formula, comma);
        keys_now.insert(key);
        if !same {
            set.push(NameSet { name: name.name.clone(), scope: name.scope.and_then(place), formula });
        }
    }
    let drop = before.iter().filter(|name| !keys_now.contains(&key_before(name))).map(|name| NameDrop { name: name.name.clone(), scope: name.scope.and_then(place) }).collect();
    Some((set, drop))
}

/// A formula as a file has it, from the formula as the engine shows it: with a decimal comma (`comma`) the engine writes `ROUND(A1*1,5;2)`
/// and the rows of an array with `/`, where every file has `ROUND(A1*1.5,2)` and `;`. What stands in quotes (a text, a sheet's name) stays.
#[must_use]
pub(crate) fn in_the_file(formula: &str, comma: bool) -> String {
    if !comma {
        return formula.to_string();
    }
    let mut out = String::with_capacity(formula.len());
    let mut quote: Option<char> = None;
    let mut in_array = false;
    for c in formula.chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            out.push(c);
            continue;
        }
        out.push(match c {
            '"' | '\'' => {
                quote = Some(c);
                c
            }
            '{' | '}' => {
                in_array = c == '{';
                c
            }
            ',' => '.',
            ';' => ',',
            '/' | '\\' if in_array => ';',
            other => other,
        });
    }
    out
}

/// The other way round: the formula of a file as an engine with a decimal comma shows it and reads it.
#[must_use]
pub(crate) fn in_the_window(formula: &str, comma: bool) -> String {
    if !comma {
        return formula.to_string();
    }
    let mut out = String::with_capacity(formula.len());
    let mut quote: Option<char> = None;
    let mut in_array = false;
    let mut before = ' ';
    let mut chars = formula.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        out.push(match (quote, c) {
            (Some(q), _) => {
                if c == q {
                    quote = None;
                }
                c
            }
            (None, '"' | '\'') => {
                quote = Some(c);
                c
            }
            (None, '{' | '}') => {
                in_array = c == '{';
                c
            }
            // the point of a number, not the one in NORM.S.DIST
            (None, '.') if next.is_some_and(|n| n.is_ascii_digit()) && !before.is_alphabetic() => ',',
            (None, ',') => ';',
            (None, ';') if in_array => '\\',
            _ => c,
        });
        before = c;
    }
    out
}

/// What the cell at `at` is now, as an edit.
fn edit_of(engine: &dyn SheetEngine, sheet: &str, at: CellAddr, present: bool) -> Edit {
    let (row, col) = (u32::try_from(at.row).unwrap_or(1), u32::try_from(at.column).unwrap_or(1));
    if !present {
        return Edit { sheet: sheet.to_string(), row, col, cell: None };
    }
    let input = engine.cell_input(at);
    let value = match engine.cell_value(at) {
        CellValue::Empty => Value::Empty,
        CellValue::Number(n) => Value::Number(n),
        CellValue::Text(t) => Value::Text(t),
        CellValue::Boolean(b) => Value::Bool(b),
        CellValue::Error(e) => Value::Error(e),
    };
    let formula = input.strip_prefix('=').map(|formula| in_the_file(formula, engine.decimal_comma()));
    Edit { sheet: sheet.to_string(), row, col, cell: Some(Cell { value, formula, style: None }) }
}

#[cfg(test)]
#[path = "lossless_test.rs"]
mod lossless_test;

#[cfg(test)]
#[path = "layout_save_test.rs"]
mod layout_save_test;

#[cfg(test)]
#[path = "sheets_save_test.rs"]
mod sheets_save_test;

#[cfg(test)]
#[path = "filter_save_test.rs"]
mod filter_save_test;

#[cfg(test)]
#[path = "filter_undo_test.rs"]
mod filter_undo_test;

#[cfg(test)]
#[path = "undo_steps_test.rs"]
mod undo_steps_test;
