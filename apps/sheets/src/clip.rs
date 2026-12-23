//! What Copy and Cut hold of a workbook, beside the text on the clipboard of the system.
//!
//! The clipboard of the system has what the cells SHOW, for every other app. A paste inside AzSheets takes the cells themselves: their
//! formulas, with the references moved, and their looks (`SheetEngine::copy_cells`). Which of the two a paste is, is asked when it comes:
//! when the text on the clipboard is not the one this copy put there, somebody copied something else since, and that text is pasted.

use crate::{
    engine::{CellAddr, CellArea},
    worker::Command,
    ViewCache,
};

/// The cells a Copy or Cut took.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    /// The workbook they are in: cells of another workbook are pasted as text.
    pub book: String,
    pub area: CellArea,
    /// The cells move when they are pasted, once.
    pub cut: bool,
    /// The text that is on the clipboard of the system for them.
    pub text: String,
}

/// What a paste does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pasted {
    /// The cells that were copied here.
    Cells(Clip),
    /// The text of another app, or of another workbook.
    Text(String),
    /// There is nothing to paste.
    Nothing,
}

/// The characters of a clipboard text without the ones a system, or the quoting of a cell, may change on the way.
fn letters(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|c| !matches!(c, '\r' | '\n' | '\t' | '"' | ' '))
}

/// What a paste into the workbook `book` does with the `text` on the clipboard of the system (`None`: it has none, or cannot be read) and
/// the cells copied last.
#[must_use]
pub fn pasted(clip: Option<&Clip>, book: &str, text: Option<&str>) -> Pasted {
    match (clip, text) {
        (Some(clip), None) if clip.book == book => Pasted::Cells(clip.clone()),
        (Some(clip), Some(text)) if clip.book == book && letters(&clip.text).eq(letters(text)) => Pasted::Cells(clip.clone()),
        (_, Some(text)) if !text.is_empty() => Pasted::Text(text.to_string()),
        _ => Pasted::Nothing,
    }
}

/// The cells of `area` as the snapshot shows them, tab-separated: the text the grid puts on the clipboard. Cells that are not in the
/// snapshot are empty in it ([`is_whole`]).
#[must_use]
pub fn shown_text(cache: &ViewCache, area: CellArea) -> String {
    let held = area.held_by(cache.snapshot.extent);
    let rows: Vec<Vec<String>> = (held.row..=held.last_row())
        .map(|row| (held.column..=held.last_column()).map(|column| cache.shown(row, column)).collect())
        .collect();
    crate::model::tsv_of(&rows)
}

/// Whether the snapshot holds every cell of `area` that has something in it: else the engine is asked for the text.
#[must_use]
pub fn is_whole(cache: &ViewCache, area: CellArea) -> bool {
    let held = area.held_by(cache.snapshot.extent);
    crate::model::covers(&cache.snapshot.rows, &[(held.row, held.last_row())])
        && crate::model::covers(&cache.snapshot.columns, &[(held.column, held.last_column())])
}

/// Whether `command` ends `clip`: a paste is the text on the clipboard from then on. A copy has its cells from the moment it was made
/// (`SheetEngine::take_cells`) and ends only with its sheet or its workbook. Cells that were cut move as they are when they are pasted: the
/// first change of any cell ends a cut.
#[must_use]
pub const fn ends(clip: &Clip, command: &Command) -> bool {
    match command {
        Command::New { .. } | Command::Load { .. } | Command::Sample { .. } | Command::DeleteSheet { .. } | Command::MoveSheet { .. } => true,
        Command::Fetch
        | Command::Save
        | Command::ExportCsv { .. }
        | Command::CopyText { .. }
        | Command::CopyCells { .. }
        | Command::Find { .. }
        | Command::SumRange { .. }
        | Command::Evaluate
        | Command::ClearFormats { .. }
        | Command::Styles { .. }
        | Command::ColumnWidth { .. }
        | Command::RowHeight { .. }
        | Command::Freeze { .. }
        | Command::GridLines { .. }
        | Command::Filter { .. }
        | Command::AddConditional { .. }
        | Command::ClearConditional { .. }
        | Command::AddSheet
        | Command::RenameSheet { .. }
        | Command::SheetColor { .. }
        | Command::DefineName { .. }
        | Command::DeleteName { .. } => false,
        _ => clip.cut,
    }
}

/// Whether pasting `clip` at `to` leaves every cell where it is: a cut pasted on itself.
#[must_use]
pub const fn stays(clip: &Clip, to: CellAddr) -> bool {
    clip.cut && clip.area.sheet == to.sheet && clip.area.row == to.row && clip.area.column == to.column
}

#[cfg(test)]
#[path = "clip_test.rs"]
mod clip_test;
