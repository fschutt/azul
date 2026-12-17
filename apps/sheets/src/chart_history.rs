//! Undo and Redo for the charts of a workbook.
//!
//! The engine keeps the undo stack of the cells; the charts are the app's own, so a step that moved a chart (rows inserted above its
//! anchor, a sheet deleted) or changed one (its type, its place on the page, deleted) is not in the engine's stack. This is the app's
//! list of the same steps in the same order: one entry for each step of the engine, and one for each change of the charts alone. An
//! entry that changed the charts holds the charts as they were and as they became, so Undo puts the first back and Redo the second.
//! Undo asks the history first: an entry of the charts alone is taken back here, an entry of the engine is taken back by the engine
//! (and, when it moved the charts, here as well).

use crate::charts::ChartSpec;

/// The most entries kept in each direction; the oldest go first.
pub const MAX_ENTRIES: usize = 500;

/// One step.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The number of the message to the engine that made the step; zero for a change of the charts alone.
    pub seq: u64,
    /// The engine has a step of its own for it.
    pub engine: bool,
    /// The charts before and after, when the step changed them.
    pub charts: Option<(Vec<ChartSpec>, Vec<ChartSpec>)>,
}

/// What an Undo or a Redo has to do.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Turn {
    /// The engine takes its step back (or does it again).
    pub engine: bool,
    /// The charts to show now, when the step changed them.
    pub charts: Option<Vec<ChartSpec>>,
}

/// The steps that can be taken back, and the ones taken back that can be done again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

fn keep(list: &mut Vec<Entry>, entry: Entry) {
    list.push(entry);
    if list.len() > MAX_ENTRIES {
        list.remove(0);
    }
}

impl History {
    /// The engine made `steps` steps for message `seq` (a command of several areas makes one for each). The charts went from `before`
    /// to `after`: a command that moves charts makes one step, and that one carries them.
    pub fn engine_steps(&mut self, seq: u64, steps: usize, before: &[ChartSpec], after: &[ChartSpec]) {
        if steps == 0 {
            return;
        }
        self.redo.clear();
        let moved = before != after;
        for n in 0..steps {
            let charts = if moved && n == 0 { Some((before.to_vec(), after.to_vec())) } else { None };
            keep(&mut self.undo, Entry { seq, engine: true, charts });
        }
    }

    /// The charts alone changed from `before` to `after`. The engine holds no step to take back for it, and the steps it took back
    /// before stay as they are.
    pub fn charts_step(&mut self, before: Vec<ChartSpec>, after: Vec<ChartSpec>) {
        if before == after {
            return;
        }
        // the engine's redo stack stays what it is: its steps are done again one by one, in their order, and they leave the charts as
        // this change made them
        self.redo.retain(|entry| entry.engine);
        for entry in &mut self.redo {
            entry.charts = None;
        }
        keep(&mut self.undo, Entry { seq: 0, engine: false, charts: Some((before, after)) });
    }

    /// The next Undo: which side takes the step back. A step the history has no entry for is the engine's own: `engine_can` says the engine
    /// has one to take back, and then the other side learns of it (the Redo that does it again). With no step in the engine, the Undo
    /// takes no step back and writes no entry down, so a Redo never finds a step the engine lacks.
    pub fn undo(&mut self, engine_can: bool) -> Turn {
        match self.undo.pop() {
            Some(entry) => {
                let turn = Turn { engine: entry.engine, charts: entry.charts.as_ref().map(|(before, _)| before.clone()) };
                keep(&mut self.redo, entry);
                turn
            }
            None => {
                if engine_can {
                    keep(&mut self.redo, Entry { seq: 0, engine: true, charts: None });
                }
                Turn { engine: true, charts: None }
            }
        }
    }

    /// The next Redo: which side does the step again; `engine_can` is the same for the engine's redo stack.
    pub fn redo(&mut self, engine_can: bool) -> Turn {
        match self.redo.pop() {
            Some(entry) => {
                let turn = Turn { engine: entry.engine, charts: entry.charts.as_ref().map(|(_, after)| after.clone()) };
                keep(&mut self.undo, entry);
                turn
            }
            None => {
                if engine_can {
                    keep(&mut self.undo, Entry { seq: 0, engine: true, charts: None });
                }
                Turn { engine: true, charts: None }
            }
        }
    }

    /// The engine answered message `seq`, which was written down as one step ([`History::engine_steps`] with one) before it was
    /// answered: it made `steps` steps. With none (it refused the message, or it changed no cell) the entry goes, and the charts it
    /// moved come back when they are still as it left them (`current`). With several, the entries after the first one are added
    /// (the first holds the charts, so Undo puts them back with the last step it takes). A refused message that made some steps
    /// keeps exactly those.
    pub fn settled(&mut self, seq: u64, steps: usize, current: &[ChartSpec]) -> Option<Vec<ChartSpec>> {
        if seq == 0 {
            return None;
        }
        if steps == 0 {
            return self.dropped(seq, current);
        }
        let have = self.undo.iter().chain(self.redo.iter()).filter(|entry| entry.seq == seq).count();
        let more = steps.saturating_sub(have);
        if more == 0 {
            return None;
        }
        let extra = Entry { seq, engine: true, charts: None };
        if let Some(at) = self.undo.iter().rposition(|entry| entry.seq == seq) {
            // made after the first one, so Undo takes them first
            for _ in 0..more {
                self.undo.insert(at + 1, extra.clone());
            }
            self.undo.drain(..self.undo.len().saturating_sub(MAX_ENTRIES));
        } else if let Some(at) = self.redo.iter().position(|entry| entry.seq == seq) {
            // taken back already: Redo does the first one again before these
            for _ in 0..more {
                self.redo.insert(at, extra.clone());
            }
            self.redo.drain(..self.redo.len().saturating_sub(MAX_ENTRIES));
        }
        None
    }

    /// The entries of message `seq` go; the charts it moved come back when they are still `current`.
    fn dropped(&mut self, seq: u64, current: &[ChartSpec]) -> Option<Vec<ChartSpec>> {
        let mut back = None;
        for list in [&mut self.undo, &mut self.redo] {
            list.retain(|entry| {
                if entry.seq != seq {
                    return true;
                }
                if let Some((before, after)) = &entry.charts {
                    if after.as_slice() == current {
                        back = Some(before.clone());
                    }
                }
                false
            });
        }
        back
    }

    /// No step can be taken back any more (another workbook was made in this one's place).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// How many steps can be taken back, and how many done again.
    #[must_use]
    pub fn depth(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }
}

#[cfg(test)]
#[path = "chart_history_test.rs"]
mod chart_history_test;
