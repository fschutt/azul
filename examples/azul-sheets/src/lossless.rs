//! Saving a workbook that came from a file without losing what the engine does not keep.
//!
//! IronCalc writes a new `.xlsx` from its own model. Tables, validation, filters, charts, pictures, pivot tables, notes and the macro
//! project have no place in that model, so the new file would not have them. The worker keeps the file the workbook was loaded from and
//! what it looked like before the first change. A save then has three ways, and takes the first that fits:
//!
//! 1. Nothing changed: the file as it was.
//! 2. Only the contents of cells changed: the cells that differ are written into the sheet parts of the original, and every other part is
//!    copied byte for byte (`azoffice::xlsx_patch`).
//! 3. Anything else (formats, widths, merged cells, sheets, names, inserted rows, a formula the patch cannot write): the engine writes the
//!    file, and [`Saved::lossy`] names why. The caller does not write such a file over the original.

use std::{
    collections::{BTreeSet, HashMap},
    hash::{Hash, Hasher},
};

use azoffice::{
    xlsx_patch::{self, Cell, Edit, Restyle, Unpatchable, Value},
    xlsx_style::Look,
};

use crate::{
    engine::{CellAddr, CellStyle, CellValue, EngineError, HAlign, SheetEngine, VAlign, LAST_COLUMN, LAST_ROW},
    worker::Command,
};

/// The most cells compared on a save, over all sheets. A workbook that holds more is written by the engine.
const MAX_CELLS: usize = 4_000_000;

/// What a command does to the workbook, as far as a patch of cells is concerned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// It does not change the workbook.
    Reads,
    /// It changes the contents of cells, which a patch writes.
    Contents,
    /// It changes something a patch cannot write: the name of the sentence that says what.
    Other(&'static str),
}

fn classify(command: &Command) -> Class {
    match command {
        Command::Fetch
        | Command::New { .. }
        | Command::Load { .. }
        | Command::Sample
        | Command::Save
        | Command::ExportCsv { .. }
        | Command::Find { .. }
        | Command::Evaluate => Class::Reads,
        Command::SetInput { .. }
        | Command::Paste { .. }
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
        Command::InsertRows { .. } | Command::DeleteRows { .. } | Command::InsertColumns { .. } | Command::DeleteColumns { .. } => Class::Other("azsheets-lossy-rows"),
        Command::ColumnWidth { .. } | Command::RowHeight { .. } => Class::Other("azsheets-lossy-sizes"),
        Command::Freeze { .. } | Command::GridLines { .. } => Class::Other("azsheets-lossy-view"),
        Command::Filter { .. } => Class::Other("azsheets-lossy-filter"),
        Command::MergeCenter { .. } | Command::Unmerge { .. } => Class::Other("azsheets-lossy-merges"),
        Command::AddConditional { .. } | Command::ClearConditional { .. } => Class::Other("azsheets-lossy-conditional"),
        Command::AddSheet | Command::RenameSheet { .. } | Command::DeleteSheet { .. } | Command::MoveSheet { .. } | Command::SheetColor { .. } => Class::Other("azsheets-lossy-sheets"),
        Command::DefineName { .. } | Command::DeleteName { .. } => Class::Other("azsheets-lossy-names"),
    }
}

/// What a cell was: a hash of its input and its value, and a hash of its look.
type Mark = (u64, u64);

struct Snapshot {
    sheets: Vec<String>,
    /// For each sheet, the cells that hold something or look another way than an untouched cell, by (row, column).
    cells: Vec<HashMap<(i32, i32), Mark>>,
    /// The looks of those cells by their hash: what a cell looked like before, to tell what changed.
    looks: HashMap<u64, CellStyle>,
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
            Class::Contents => {
                if self.snapshot.is_none() {
                    self.snapshot = self.take(engine);
                }
            }
        }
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
        Some(Snapshot { sheets, cells, looks })
    }

    /// The cells that differ from the picture, as edits of their contents and changes of their look; `Err` names what a patch cannot write.
    fn edits(&self, engine: &dyn SheetEngine, snapshot: &Snapshot) -> Result<(Vec<Edit>, Vec<Restyle>), &'static str> {
        let sheets: Vec<String> = engine.sheets().into_iter().map(|s| s.name).collect();
        if sheets != snapshot.sheets {
            return Err("azsheets-lossy-sheets");
        }
        let mut edits = Vec::new();
        let mut restyles = Vec::new();
        let mut room = MAX_CELLS;
        for (index, name) in sheets.iter().enumerate() {
            let sheet = u32::try_from(index).unwrap_or(0);
            let plain_style = plain_style(engine, sheet);
            let plain = hash_of(&plain_style);
            let before_marks = &snapshot.cells[index];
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
        let (edits, restyles) = match self.edits(engine, snapshot) {
            Ok(changes) => changes,
            Err(why) => return lossy(vec![why]),
        };
        match xlsx_patch::patch_with(original, &edits, &restyles) {
            Ok(bytes) => Ok(Saved { bytes, lossy: Vec::new() }),
            Err(Unpatchable::SharedFormula { .. }) => lossy(vec!["azsheets-lossy-shared"]),
            Err(Unpatchable::ArrayFormula { .. }) => lossy(vec!["azsheets-lossy-array"]),
            Err(_) => lossy(vec!["azsheets-lossy-layout"]),
        }
    }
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
    let formula = input.strip_prefix('=').map(str::to_string);
    Edit { sheet: sheet.to_string(), row, col, cell: Some(Cell { value, formula, style: None }) }
}

#[cfg(test)]
#[path = "lossless_test.rs"]
mod lossless_test;
