//! A project: its key, the columns of its board, its sprints.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{
    ids::{Key, ProjectId, Uid},
    rank::Place,
    sheet::{Cell, Sheet},
    task::{Born, Day, Is},
};

/// The longest name of a project, a column or a sprint, in characters.
pub const NAME: usize = 120;
/// The most columns of a board.
pub const COLUMNS: usize = 50;
/// The most sprints of a project, the closed ones too: one for each week of twenty years.
pub const SPRINTS: usize = 1_000;

/// What a column means for the work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Nobody has begun.
    #[default]
    Open,
    /// Somebody is at it.
    Doing,
    /// It is done.
    Done,
}

/// Where a sprint stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SprintStage {
    /// It is being planned.
    #[default]
    Planned,
    /// The team works on it.
    Running,
    /// It is over.
    Closed,
}

/// What the estimates count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    /// Points: how large a task is, compared with others.
    #[default]
    Points,
    /// Hours of work.
    Hours,
}

/// Whether the project is in use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectFate {
    /// It is.
    #[default]
    Open,
    /// It was put away. Its ids still lead to its tasks.
    Closed,
}

/// A field of a column with its value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnCell {
    /// What the team calls it.
    Name(String),
    /// What it means.
    Stage(Stage),
    /// Where it stands.
    Place(Place),
    /// Whether the board has it. Tasks in a column that was taken away are shown in the first one of the same stage.
    Is(Is),
}

/// A field of a sprint with its value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SprintCell {
    /// What it is called.
    Name(String),
    /// What the team wants to reach in it.
    Goal(String),
    /// Its first day.
    From(Option<Day>),
    /// Its last day.
    To(Option<Day>),
    /// Where it stands.
    Stage(SprintStage),
}

/// A field of a project with its value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectCell {
    /// What it is called.
    Name(String),
    /// What it is about.
    Text(String),
    /// What the estimates count.
    Unit(Unit),
    /// Whether it is in use.
    Fate(ProjectFate),
    /// A column.
    Column {
        /// Which one.
        id: Uid,
        /// Its field.
        set: ColumnCell,
    },
    /// A sprint.
    Sprint {
        /// Which one.
        id: Uid,
        /// Its field.
        set: SprintCell,
    },
}

/// Which field of a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(missing_docs)] // as in ProjectCell
pub enum ProjectField {
    Name,
    Text,
    Unit,
    Fate,
    ColumnName(Uid),
    ColumnStage(Uid),
    ColumnPlace(Uid),
    ColumnIs(Uid),
    SprintName(Uid),
    SprintGoal(Uid),
    SprintFrom(Uid),
    SprintTo(Uid),
    SprintStage(Uid),
}

impl Cell for ProjectCell {
    type Field = ProjectField;

    fn field(&self) -> ProjectField {
        match self {
            ProjectCell::Name(_) => ProjectField::Name,
            ProjectCell::Text(_) => ProjectField::Text,
            ProjectCell::Unit(_) => ProjectField::Unit,
            ProjectCell::Fate(_) => ProjectField::Fate,
            ProjectCell::Column { id, set } => match set {
                ColumnCell::Name(_) => ProjectField::ColumnName(*id),
                ColumnCell::Stage(_) => ProjectField::ColumnStage(*id),
                ColumnCell::Place(_) => ProjectField::ColumnPlace(*id),
                ColumnCell::Is(_) => ProjectField::ColumnIs(*id),
            },
            ProjectCell::Sprint { id, set } => match set {
                SprintCell::Name(_) => ProjectField::SprintName(*id),
                SprintCell::Goal(_) => ProjectField::SprintGoal(*id),
                SprintCell::From(_) => ProjectField::SprintFrom(*id),
                SprintCell::To(_) => ProjectField::SprintTo(*id),
                SprintCell::Stage(_) => ProjectField::SprintStage(*id),
            },
        }
    }

    fn keep(_field: &ProjectField) -> usize {
        5
    }

    fn is_last_word(&self) -> bool {
        false
    }
}

/// A project as it lies in its file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Which one it is.
    pub id: ProjectId,
    /// What the ids of its tasks begin with. It never changes: the ids would.
    pub key: Key,
    /// How it began.
    pub born: Born,
    /// Everything else.
    pub sheet: Sheet<ProjectCell>,
}

/// A column as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Column {
    /// What the team calls it.
    pub name: String,
    /// What it means.
    pub stage: Stage,
    /// Where it stands.
    pub place: Option<Place>,
}

/// A sprint as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sprint {
    /// What it is called.
    pub name: String,
    /// What the team wants to reach in it.
    pub goal: String,
    /// Its first day.
    pub from: Option<Day>,
    /// Its last day.
    pub to: Option<Day>,
    /// Where it stands.
    pub stage: SprintStage,
}

/// The fields of a project as they are now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectFacts {
    /// What it is called.
    pub name: String,
    /// What it is about.
    pub text: String,
    /// What the estimates count.
    pub unit: Unit,
    /// Whether it is in use.
    pub fate: ProjectFate,
    /// The columns of the board, from left to right.
    pub columns: Vec<(Uid, Column)>,
    /// The columns that were taken away: a task can still be in one.
    pub old_columns: BTreeMap<Uid, Column>,
    /// The sprints.
    pub sprints: BTreeMap<Uid, Sprint>,
}

impl Project {
    /// The fields as they are now.
    #[must_use]
    pub fn facts(&self) -> ProjectFacts {
        let mut facts = ProjectFacts::default();
        let mut columns: BTreeMap<Uid, (Column, Option<Is>)> = BTreeMap::new();
        for change in self.sheet.changes() {
            match change.set.clone() {
                ProjectCell::Name(name) => facts.name = name,
                ProjectCell::Text(text) => facts.text = text,
                ProjectCell::Unit(unit) => facts.unit = unit,
                ProjectCell::Fate(fate) => facts.fate = fate,
                ProjectCell::Column { id, set } => {
                    let (column, is) = columns.entry(id).or_default();
                    match set {
                        ColumnCell::Name(name) => column.name = name,
                        ColumnCell::Stage(stage) => column.stage = stage,
                        ColumnCell::Place(place) => column.place = Some(place),
                        ColumnCell::Is(set) => *is = Some(set),
                    }
                }
                ProjectCell::Sprint { id, set } => {
                    let sprint = facts.sprints.entry(id).or_default();
                    match set {
                        SprintCell::Name(name) => sprint.name = name,
                        SprintCell::Goal(goal) => sprint.goal = goal,
                        SprintCell::From(day) => sprint.from = day,
                        SprintCell::To(day) => sprint.to = day,
                        SprintCell::Stage(stage) => sprint.stage = stage,
                    }
                }
            }
        }
        for (id, (column, is)) in columns {
            match is {
                Some(Is::There) | None => facts.columns.push((id, column)),
                Some(Is::Gone) => {
                    facts.old_columns.insert(id, column);
                }
            }
        }
        facts.columns.sort_by(|(a, x), (b, y)| (&x.place, a).cmp(&(&y.place, b)));
        facts
    }
}

impl ProjectFacts {
    /// The column of the board that a task is shown in: its own; else the first one that means the same; else the first one. `None` only when
    /// the board has no column at all.
    #[must_use]
    pub fn column(&self, of: Option<Uid>) -> Option<Uid> {
        let is_there = |uid: &Uid| self.columns.iter().any(|(id, _)| id == uid);
        if let Some(uid) = of.filter(is_there) {
            return Some(uid);
        }
        let stage = of.and_then(|uid| self.old_columns.get(&uid)).map(|column| column.stage).unwrap_or_default();
        let same = self.columns.iter().find(|(_, column)| column.stage == stage);
        same.or(self.columns.first()).map(|(id, _)| *id)
    }
}

#[cfg(test)]
#[path = "project_test.rs"]
mod tests;
