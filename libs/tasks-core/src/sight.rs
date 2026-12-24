//! A project as a window shows it: the tasks with their ids and fields, in the order that the team gave them.
//!
//! The window keeps one [`Sight`] for each project and brings it up to date from the [`Book`]. Only what was changed since then is worked out
//! again, so that a project with thousands of tasks can be drawn at every key.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

use crate::{
    book::Book,
    ids::{Address, Dice, Key, Uid},
    project::{Column, ProjectFacts, Stage},
    rank::{self, Place},
    task::{Born, Facts, Fate, Hold, TieKind},
};

/// A task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Which one.
    pub uid: Uid,
    /// Its id. `None`: it gets one when the drive is reached.
    pub address: Option<Address>,
    /// How it began.
    pub born: Born,
    /// Its fields.
    pub facts: Facts,
    /// The column of the board that it is shown in. `None`: the board has no column.
    pub column: Option<Uid>,
    /// What that column means.
    pub stage: Stage,
}

/// Whether there is something new to see.
#[must_use]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fresh {
    /// Everything is as it was.
    Same,
    /// Something was changed.
    Changed,
}

/// A project as a window shows it.
#[derive(Debug, Clone, Default)]
pub struct Sight {
    mark: u64,
    project_mark: u64,
    /// What the ids begin with. `None`: the project has not arrived yet.
    pub key: Option<Key>,
    /// The project.
    pub project: ProjectFacts,
    rows: BTreeMap<Uid, (u64, Arc<Row>)>,
    /// The tasks that are here, in the order of the team.
    order: Vec<Uid>,
    /// The tasks that wait for a task.
    blocks: BTreeMap<Uid, BTreeSet<Uid>>,
    /// The parts of a task.
    parts: BTreeMap<Uid, BTreeSet<Uid>>,
}

impl Sight {
    /// Brings it up to date.
    pub fn refresh(&mut self, book: &Book) -> Fresh {
        if self.mark == book.mark() {
            return Fresh::Same;
        }
        self.mark = book.mark();
        let is_project_new = self.project_mark != book.project_mark();
        if is_project_new {
            self.project_mark = book.project_mark();
            self.key = book.project().map(|project| project.key.clone());
            self.project = book.project().map(crate::project::Project::facts).unwrap_or_default();
        }
        for task in book.tasks() {
            let mark = book.mark_of(task.uid);
            let known = self.rows.get(&task.uid).filter(|(known, _)| *known == mark).map(|(_, row)| row);
            let facts = match known {
                Some(_) if !is_project_new => continue,
                Some(row) => row.facts.clone(),
                None => task.facts(),
            };
            let column = self.project.column(facts.column);
            let stage = self.column(column).map(|column| column.stage).unwrap_or_default();
            let row = Row { uid: task.uid, address: book.address(task.uid), born: task.born.clone(), facts, column, stage };
            self.rows.insert(task.uid, (mark, Arc::new(row)));
        }
        let mut here: Vec<&Row> = self.rows.values().map(|(_, row)| row.as_ref()).filter(|row| row.facts.fate == Fate::Here).collect();
        // A task without a place comes after the others, the oldest first.
        here.sort_by_cached_key(|row| (row.facts.place.is_none(), row.facts.place.clone(), row.born.at, row.uid));
        self.blocks.clear();
        self.parts.clear();
        for row in &here {
            for (kind, to) in row.facts.ties.keys() {
                match kind {
                    TieKind::BlockedBy => {
                        self.blocks.entry(*to).or_default().insert(row.uid);
                    }
                    TieKind::With => {}
                }
            }
            if let Some(parent) = row.facts.parent {
                self.parts.entry(parent).or_default().insert(row.uid);
            }
        }
        self.order = here.into_iter().map(|row| row.uid).collect();
        Fresh::Changed
    }

    fn column(&self, id: Option<Uid>) -> Option<&Column> {
        self.project.columns.iter().find(|(column, _)| Some(*column) == id).map(|(_, column)| column)
    }

    /// A task, also one that was deleted or moved to another project.
    #[must_use]
    pub fn row(&self, uid: Uid) -> Option<&Row> {
        self.rows.get(&uid).map(|(_, row)| row.as_ref())
    }

    /// The tasks that are here, in the order of the team.
    pub fn here(&self) -> impl Iterator<Item = &Row> {
        self.order.iter().filter_map(|uid| self.row(*uid))
    }

    /// The columns of the board with their tasks. Tasks without a column stand in none: the board has none then.
    #[must_use]
    pub fn board(&self) -> Vec<(Uid, &Column, Vec<&Row>)> {
        let mut columns: Vec<(Uid, &Column, Vec<&Row>)> =
            self.project.columns.iter().map(|(id, column)| (*id, column, Vec::new())).collect();
        for row in self.here() {
            if let Some((_, _, rows)) = columns.iter_mut().find(|(id, _, _)| Some(*id) == row.column) {
                rows.push(row);
            }
        }
        columns
    }

    /// The tasks that wait for this one.
    #[must_use]
    pub fn blocks(&self, uid: Uid) -> Vec<&Row> {
        self.blocks.get(&uid).into_iter().flatten().filter_map(|uid| self.row(*uid)).collect()
    }

    /// The parts of this task.
    #[must_use]
    pub fn parts(&self, uid: Uid) -> Vec<&Row> {
        self.parts.get(&uid).into_iter().flatten().filter_map(|uid| self.row(*uid)).collect()
    }

    /// Whether a task waits: somebody said so, or a task that it waits for is not done.
    #[must_use]
    pub fn is_waiting(&self, row: &Row) -> bool {
        let is_open = |uid: Uid| self.row(uid).is_some_and(|row| row.facts.fate == Fate::Here && row.stage != Stage::Done);
        let is_told = match row.facts.hold {
            Hold::Blocked => true,
            Hold::Free => false,
        };
        is_told || row.facts.ties.keys().any(|(kind, to)| *kind == TieKind::BlockedBy && is_open(*to))
    }

    /// Whether `uid` may become a part of `parent`: not of itself, and not of one of its own parts, at any depth.
    #[must_use]
    pub fn can_be_part(&self, uid: Uid, parent: Uid) -> bool {
        let mut seen: BTreeSet<Uid> = BTreeSet::new();
        let mut above = Some(parent);
        while let Some(at) = above {
            if at == uid {
                return false;
            }
            if !seen.insert(at) {
                // Two people made two tasks parts of each other. That ring is not this change's.
                return true;
            }
            above = self.row(at).and_then(|row| row.facts.parent);
        }
        true
    }

    /// The tasks whose id, title, labels or description have all these words, in the order of the team.
    #[must_use]
    pub fn search(&self, words: &str) -> Vec<&Row> {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let has = |row: &&Row| {
            let id = row.address.as_ref().map(ToString::to_string).unwrap_or_default();
            let labels = row.facts.labels.iter().map(String::as_str).collect::<Vec<_>>().join(" ");
            let all = format!("{id} {} {labels} {}", row.facts.title, row.facts.text).to_lowercase();
            words.iter().all(|word| all.contains(word))
        };
        self.here().filter(has).collect()
    }

    /// The places that put `moving` before the task `before` (`None`: to the end). Most of the time these are the places of the moved tasks
    /// alone.
    pub fn put(&self, moving: &[Uid], before: Option<Uid>, dice: &mut dyn Dice) -> Vec<(Uid, Place)> {
        let order: Vec<(Uid, Place)> = self.here().filter_map(|row| Some((row.uid, row.facts.place.clone()?))).collect();
        rank::put(&order, moving, before, dice)
    }

    /// A place after everything else, for a new task.
    pub fn last(&self, dice: &mut dyn Dice) -> Place {
        let last = self.here().filter_map(|row| row.facts.place.as_ref()).last();
        Place::between(last, None, dice)
    }
}

#[cfg(test)]
#[path = "sight_test.rs"]
mod tests;
