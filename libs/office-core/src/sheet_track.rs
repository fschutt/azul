//! Which sheet of an Excel file each sheet of the open workbook is.
//!
//! The cells of a sheet are compared with the cells it had when the file was read. After a sheet was added, deleted or moved, the place
//! of a sheet in the workbook no longer says which sheet of the file it is. [`SheetTrack`] follows the commands that change the sheets and
//! says, for each sheet now, the place it had in the file, or that it is new.
//!
//! It follows the commands, it does not see the engine. At the save the names of the sheets the engine has are held against what the track
//! expects ([`SheetTrack::plan`]): a command that failed, an undo that took a sheet back, an engine that names things differently, all show
//! as a difference, and then there is no plan. The caller saves a copy from the engine then; it never guesses.

use crate::xlsx_structure::SheetPlan;

#[derive(Debug, Clone)]
struct Tracked {
    /// The same for the life of the sheet, whatever its place is.
    id: usize,
    /// The place in the file; `None` for a new sheet.
    from: Option<usize>,
    /// The name the sheet must have now; `None` for a new sheet, which gets its name from the engine.
    name: Option<String>,
}

/// The sheets of a workbook, one for each, in the order they have now.
#[derive(Debug, Clone, Default)]
pub struct SheetTrack {
    original: Vec<String>,
    now: Vec<Tracked>,
    next_id: usize,
    /// A command named a sheet that is not there.
    broken: bool,
}

impl SheetTrack {
    /// The sheets of the file, in order.
    #[must_use]
    pub fn new(names: &[String]) -> Self {
        Self { original: names.to_vec(), now: names.iter().enumerate().map(|(id, name)| Tracked { id, from: Some(id), name: Some(name.clone()) }).collect(), next_id: names.len(), broken: false }
    }

    /// The names the sheets had in the file.
    #[must_use]
    pub fn original(&self) -> &[String] {
        &self.original
    }

    /// A sheet was added: the engine puts it last and gives it a name.
    pub fn add(&mut self) {
        self.now.push(Tracked { id: self.next_id, from: None, name: None });
        self.next_id += 1;
    }

    pub fn rename(&mut self, sheet: usize, name: &str) {
        match self.now.get_mut(sheet) {
            Some(tracked) => tracked.name = Some(name.to_string()),
            None => self.broken = true,
        }
    }

    pub fn delete(&mut self, sheet: usize) {
        if sheet < self.now.len() {
            self.now.remove(sheet);
        } else {
            self.broken = true;
        }
    }

    /// The sheet at `sheet` is taken out and put in again at `to`.
    pub fn move_to(&mut self, sheet: usize, to: usize) {
        if sheet < self.now.len() && to < self.now.len() {
            let tracked = self.now.remove(sheet);
            self.now.insert(to, tracked);
        } else {
            self.broken = true;
        }
    }

    /// The identity of the sheet at `place` now: the same number as long as the sheet is there.
    #[must_use]
    pub fn id_at(&self, place: usize) -> Option<usize> {
        self.now.get(place).map(|t| t.id)
    }

    /// The place the sheet with the identity `id` has now; `None` when it was deleted.
    #[must_use]
    pub fn index_of(&self, id: usize) -> Option<usize> {
        self.now.iter().position(|t| t.id == id)
    }

    /// The sheets as they are now, when `names` (the names of the sheets of the engine) are the ones that were expected: for each sheet the
    /// name it has and the place it had in the file. `None` when anything differs.
    #[must_use]
    pub fn plan(&self, names: &[String]) -> Option<Vec<SheetPlan>> {
        if self.broken || names.len() != self.now.len() {
            return None;
        }
        let mut seen: Vec<String> = Vec::with_capacity(names.len());
        let mut plan = Vec::with_capacity(names.len());
        for (name, tracked) in names.iter().zip(&self.now) {
            let lower = name.to_lowercase();
            if seen.contains(&lower) {
                return None;
            }
            seen.push(lower);
            match &tracked.name {
                Some(expected) if expected != name => return None,
                // a new sheet is called what no sheet of the file is called: a name of the file at a place that is none of its sheets is an undo
                None if self.original.iter().any(|o| o.eq_ignore_ascii_case(name)) => return None,
                _ => {}
            }
            plan.push(SheetPlan { name: name.clone(), from: tracked.from });
        }
        Some(plan)
    }
}

#[cfg(test)]
#[path = "sheet_track_test.rs"]
mod sheet_track_test;
