//! Undo steps that belong together.
//!
//! An engine takes in one change as one undo step. A filter hides rows in runs, one call for each run, so it makes several steps, and one
//! Undo would take back only the last run. The command says how many steps it made ([`UndoGroups::group`]). Undo and Redo then move that
//! many raw steps at once.
//!
//! What is known is the top of the undo stack. A change that is not a group may push any number of steps, so it ends the groups
//! ([`UndoGroups::clear`]): Undo goes back to one step at a time for what lies below, as it was before.
//!
//! The groups also count the steps made, as Undo takes them back ([`UndoGroups::made`]): the app reads the number before and after a
//! command and knows how many entries the command adds to its own history of the charts.

/// The groups at the top of an engine's undo stack and the groups on its redo stack. A step that is not named here is one raw step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoGroups {
    /// The sizes of the last steps of the undo stack, the top last.
    undo: Vec<usize>,
    /// The sizes of the steps on the redo stack, the top last: all of them.
    redo: Vec<usize>,
    /// The steps pushed so far, a group counted as one. Undo and Redo leave it as it is.
    made: u64,
}

impl UndoGroups {
    /// The last `steps` raw steps are one step for Undo and Redo. Called right after the change that made them.
    pub fn group(&mut self, steps: usize) {
        if steps > 0 {
            self.undo.push(steps);
            self.made = self.made.saturating_sub(steps as u64 - 1);
        }
    }

    /// The engine pushed `steps` raw steps to its undo stack.
    pub fn pushed(&mut self, steps: u64) {
        self.made += steps;
    }

    /// The engine took back `steps` of the steps it pushed itself, within the command that pushed them.
    pub fn retracted(&mut self, steps: u64) {
        self.made = self.made.saturating_sub(steps);
    }

    /// The steps made so far, as Undo takes them back: the difference over a command is how many steps it made.
    #[must_use]
    pub const fn made(&self) -> u64 {
        self.made
    }

    /// A change was made that is no group: what is known of the undo stack is no longer its top, and the redo stack is gone.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// How many raw steps the next Undo takes. `available`: the engine has a step to undo; none, none.
    pub fn undo_steps(&mut self, available: bool) -> usize {
        if !available {
            return 0;
        }
        let steps = self.undo.pop().unwrap_or(1);
        self.redo.push(steps);
        steps
    }

    /// How many raw steps the next Redo takes. `available`: the engine has a step to redo; none, none.
    pub fn redo_steps(&mut self, available: bool) -> usize {
        if !available {
            return 0;
        }
        let steps = self.redo.pop().unwrap_or(1);
        self.undo.push(steps);
        steps
    }
}

#[cfg(test)]
#[path = "undo_groups_test.rs"]
mod undo_groups_test;
