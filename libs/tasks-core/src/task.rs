//! A task: its fields, what each of them can be, and its history.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use serde::{Deserialize, Serialize};

use crate::{
    ids::{BadId, Far, Uid},
    rank::Place,
    sheet::{Cell, Change, Person, Sheet},
    stamp::Stamp,
};

/// The longest title, in characters.
pub const TITLE: usize = 500;
/// The longest description and the longest comment, in characters: what Jira takes.
pub const TEXT: usize = 32_767;
/// The longest label, in characters.
pub const LABEL: usize = 255;
/// The most labels of a task.
pub const LABELS: usize = 100;
/// The most links of a task to others.
pub const TIES: usize = 200;
/// The most comments of a task.
pub const COMMENTS: usize = 2_000;
/// The most fields of another program that a task carries along.
pub const FOREIGN: usize = 200;

/// What kind of task it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Something to do.
    #[default]
    Task,
    /// Something is broken.
    Bug,
    /// What somebody wants to be able to do.
    Story,
    /// A large piece of work with tasks of its own.
    Epic,
}

/// How important it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// Before everything else.
    Highest,
    /// Soon.
    High,
    /// As usual.
    #[default]
    Medium,
    /// When there is time.
    Low,
    /// Some day.
    Lowest,
}

/// Whether the work can go on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hold {
    /// It can.
    #[default]
    Free,
    /// Somebody marked it as blocked.
    Blocked,
}

/// How a task belongs to another one. The other way round, "blocks", is not stored: it follows from the other task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TieKind {
    /// It has to wait for the other one.
    BlockedBy,
    /// The two belong together.
    With,
}

/// Whether a label or a link is there or was taken away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    /// It is there.
    There,
    /// It was taken away.
    Gone,
}

/// The text of a comment.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Words {
    /// What it says.
    Said(String),
    /// It was deleted, and its text is kept nowhere.
    Deleted,
}

/// What became of the task.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    /// It is here.
    Here,
    /// It was deleted. Its number stays its own, and it can be brought back.
    Deleted,
    /// It is in another project now, with another id. This one still leads to it.
    Moved(Far),
}

/// A day: `2026-12-24`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Day(String);

impl Day {
    /// Reads a day.
    ///
    /// # Errors
    ///
    /// There is no such day, or it is written in another way.
    pub fn read(text: &str) -> Result<Day, BadId> {
        let number = |from: usize, to: usize| {
            let digits = text.get(from..to).filter(|digits| digits.bytes().all(|b| b.is_ascii_digit()));
            digits.and_then(|digits| digits.parse::<u32>().ok()).ok_or(BadId)
        };
        if text.len() != 10 || text.get(4..5) != Some("-") || text.get(7..8) != Some("-") {
            return Err(BadId);
        }
        let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
        let is_leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if is_leap => 29,
            2 => 28,
            _ => return Err(BadId),
        };
        if year == 0 || day == 0 || day > days { Err(BadId) } else { Ok(Day(text.to_owned())) }
    }

    /// The day as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<Day> for String {
    fn from(day: Day) -> String {
        day.0
    }
}

impl TryFrom<String> for Day {
    type Error = BadId;

    fn try_from(text: String) -> Result<Day, BadId> {
        Day::read(&text)
    }
}

/// A field of a task with its value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskCell {
    /// What it is called.
    Title(String),
    /// The description.
    Text(String),
    /// What kind of task it is.
    Kind(Kind),
    /// The column of the board: the state of the work.
    Column(Uid),
    /// Who does it.
    Assignee(Option<Person>),
    /// Who asked for it.
    Reporter(Option<Person>),
    /// How important it is.
    Priority(Priority),
    /// How large it is, in hundredths of what the project counts in.
    Estimate(Option<u32>),
    /// The sprint. `None`: the backlog.
    Sprint(Option<Uid>),
    /// Where it stands among the others.
    Place(Place),
    /// The epic or the task that it is a part of.
    Parent(Option<Uid>),
    /// When it has to be done.
    Due(Option<Day>),
    /// Whether the work can go on.
    Hold(Hold),
    /// A label.
    Label {
        /// The label.
        name: String,
        /// Whether the task has it.
        is: Is,
    },
    /// A link to another task.
    Tie {
        /// How the two belong together.
        kind: TieKind,
        /// The other task.
        to: Uid,
        /// Where it was when the link was made, for somebody who cannot open that project.
        at: Far,
        /// Whether the link is there.
        is: Is,
    },
    /// A comment.
    Comment {
        /// Which one.
        id: Uid,
        /// Who wrote it.
        by: Person,
        /// When it was written first.
        made: Stamp,
        /// What it says now.
        words: Words,
    },
    /// What became of the task.
    Fate(Fate),
    /// Where it came from, when it was moved here.
    From(Far),
    /// A field of another program that AzTasks does not know: it is carried along, and shown, but not edited.
    Foreign {
        /// Its name.
        name: String,
        /// Its value, as the other program wrote it.
        value: String,
    },
}

/// Which field of a task.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(missing_docs)] // as in TaskCell
pub enum TaskField {
    Title,
    Text,
    Kind,
    Column,
    Assignee,
    Reporter,
    Priority,
    Estimate,
    Sprint,
    Place,
    Parent,
    Due,
    Hold,
    Label(String),
    Tie(TieKind, Uid),
    Comment(Uid),
    Fate,
    From,
    Foreign(String),
}

/// Whether a field means the same in every project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// It goes along when the task is moved.
    Everywhere,
    /// It belongs to the project: the columns and the sprints of another one are others.
    ThisProject,
}

impl TaskField {
    /// Whether it goes along to another project.
    #[must_use]
    pub fn reach(&self) -> Reach {
        match self {
            TaskField::Column | TaskField::Sprint | TaskField::Place | TaskField::Parent | TaskField::Fate | TaskField::From => {
                Reach::ThisProject
            }
            TaskField::Title
            | TaskField::Text
            | TaskField::Kind
            | TaskField::Assignee
            | TaskField::Reporter
            | TaskField::Priority
            | TaskField::Estimate
            | TaskField::Due
            | TaskField::Hold
            | TaskField::Label(_)
            | TaskField::Tie(..)
            | TaskField::Comment(_)
            | TaskField::Foreign(_) => Reach::Everywhere,
        }
    }
}

impl Cell for TaskCell {
    type Field = TaskField;

    fn field(&self) -> TaskField {
        match self {
            TaskCell::Title(_) => TaskField::Title,
            TaskCell::Text(_) => TaskField::Text,
            TaskCell::Kind(_) => TaskField::Kind,
            TaskCell::Column(_) => TaskField::Column,
            TaskCell::Assignee(_) => TaskField::Assignee,
            TaskCell::Reporter(_) => TaskField::Reporter,
            TaskCell::Priority(_) => TaskField::Priority,
            TaskCell::Estimate(_) => TaskField::Estimate,
            TaskCell::Sprint(_) => TaskField::Sprint,
            TaskCell::Place(_) => TaskField::Place,
            TaskCell::Parent(_) => TaskField::Parent,
            TaskCell::Due(_) => TaskField::Due,
            TaskCell::Hold(_) => TaskField::Hold,
            TaskCell::Label { name, .. } => TaskField::Label(name.clone()),
            TaskCell::Tie { kind, to, .. } => TaskField::Tie(*kind, *to),
            TaskCell::Comment { id, .. } => TaskField::Comment(*id),
            TaskCell::Fate(_) => TaskField::Fate,
            TaskCell::From(_) => TaskField::From,
            TaskCell::Foreign { name, .. } => TaskField::Foreign(name.clone()),
        }
    }

    fn keep(field: &TaskField) -> usize {
        match field {
            // The state is what a report over the sprint reads.
            TaskField::Column => 200,
            TaskField::Text => 10,
            TaskField::Comment(_) => 5,
            // Nobody reads who dragged what where.
            TaskField::Place | TaskField::Foreign(_) => 2,
            TaskField::Title
            | TaskField::Kind
            | TaskField::Assignee
            | TaskField::Reporter
            | TaskField::Priority
            | TaskField::Estimate
            | TaskField::Sprint
            | TaskField::Parent
            | TaskField::Due
            | TaskField::Hold
            | TaskField::Label(_)
            | TaskField::Tie(..)
            | TaskField::Fate
            | TaskField::From => 50,
        }
    }

    fn is_last_word(&self) -> bool {
        matches!(self, TaskCell::Comment { words: Words::Deleted, .. })
    }
}

/// How the task began. It never changes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Born {
    /// When.
    pub at: Stamp,
    /// Who made it.
    pub by: Person,
}

/// A task as it lies in its file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    /// Which one it is, for life.
    pub uid: Uid,
    /// How it began.
    pub born: Born,
    /// Everything else.
    pub sheet: Sheet<TaskCell>,
}

/// A comment as it is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Comment {
    /// Which one.
    pub id: Uid,
    /// Who wrote it.
    pub by: Person,
    /// When it was written first.
    pub made: Stamp,
    /// When it was changed last, if it was: milliseconds since 1970.
    pub changed: Option<u64>,
    /// What it says.
    pub text: String,
}

/// The fields of a task as they are now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// What it is called.
    pub title: String,
    /// The description.
    pub text: String,
    /// What kind of task it is.
    pub kind: Kind,
    /// The column of the board, if the task has one.
    pub column: Option<Uid>,
    /// When it came into that column, by the clock of whoever moved it: milliseconds since 1970.
    pub moved: Option<u64>,
    /// Who does it.
    pub assignee: Option<Person>,
    /// Who asked for it.
    pub reporter: Option<Person>,
    /// How important it is.
    pub priority: Priority,
    /// How large it is, in hundredths.
    pub estimate: Option<u32>,
    /// The sprint. `None`: the backlog.
    pub sprint: Option<Uid>,
    /// Where it stands. A task without a place stands at the end.
    pub place: Option<Place>,
    /// What it is a part of.
    pub parent: Option<Uid>,
    /// When it has to be done.
    pub due: Option<Day>,
    /// Whether the work can go on.
    pub hold: Hold,
    /// The labels.
    pub labels: BTreeSet<String>,
    /// The links that are stored with this task.
    pub ties: BTreeMap<(TieKind, Uid), Far>,
    /// The comments, the oldest first.
    pub comments: Vec<Comment>,
    /// What became of it.
    pub fate: Fate,
    /// Where it came from.
    pub from: Option<Far>,
    /// The fields of another program.
    pub foreign: BTreeMap<String, String>,
    /// When something of it was changed last: milliseconds since 1970.
    pub changed: u64,
}

impl Task {
    /// The fields as they are now.
    #[must_use]
    pub fn facts(&self) -> Facts {
        let mut facts = Facts {
            title: String::new(),
            text: String::new(),
            kind: Kind::default(),
            column: None,
            moved: None,
            assignee: None,
            reporter: None,
            priority: Priority::default(),
            estimate: None,
            sprint: None,
            place: None,
            parent: None,
            due: None,
            hold: Hold::default(),
            labels: BTreeSet::new(),
            ties: BTreeMap::new(),
            comments: Vec::new(),
            fate: Fate::Here,
            from: None,
            foreign: BTreeMap::new(),
            changed: self.born.at.ms,
        };
        let mut comments: BTreeMap<Uid, Comment> = BTreeMap::new();
        for change in self.sheet.changes() {
            facts.changed = facts.changed.max(change.at.ms);
            match change.set.clone() {
                TaskCell::Title(title) => facts.title = title,
                TaskCell::Text(text) => facts.text = text,
                TaskCell::Kind(kind) => facts.kind = kind,
                TaskCell::Column(column) => {
                    facts.column = Some(column);
                    facts.moved = Some(change.when());
                }
                TaskCell::Assignee(person) => facts.assignee = person,
                TaskCell::Reporter(person) => facts.reporter = person,
                TaskCell::Priority(priority) => facts.priority = priority,
                TaskCell::Estimate(estimate) => facts.estimate = estimate,
                TaskCell::Sprint(sprint) => facts.sprint = sprint,
                TaskCell::Place(place) => facts.place = Some(place),
                TaskCell::Parent(parent) => facts.parent = parent,
                TaskCell::Due(due) => facts.due = due,
                TaskCell::Hold(hold) => facts.hold = hold,
                TaskCell::Label { name, is: Is::There } => {
                    facts.labels.insert(name);
                }
                TaskCell::Label { name, is: Is::Gone } => {
                    facts.labels.remove(&name);
                }
                TaskCell::Tie { kind, to, at, is: Is::There } => {
                    facts.ties.insert((kind, to), at);
                }
                TaskCell::Tie { kind, to, at: _, is: Is::Gone } => {
                    facts.ties.remove(&(kind, to));
                }
                TaskCell::Comment { id, by, made, words: Words::Said(text) } => {
                    let changed = (change.at != made).then(|| change.when());
                    comments.insert(id, Comment { id, by, made, changed, text });
                }
                TaskCell::Comment { id, words: Words::Deleted, .. } => {
                    comments.remove(&id);
                }
                TaskCell::Fate(fate) => facts.fate = fate,
                TaskCell::From(far) => facts.from = Some(far),
                TaskCell::Foreign { name, value } => {
                    facts.foreign.insert(name, value);
                }
            }
        }
        facts.comments = comments.into_values().collect();
        facts.comments.sort_by_key(|comment| (comment.made, comment.id));
        facts
    }

    /// Who changed what, the newest first. The order of the tasks is left out: nobody reads it.
    #[must_use]
    pub fn history(&self) -> Vec<Entry<'_>> {
        let mut before: BTreeMap<TaskField, &Change<TaskCell>> = BTreeMap::new();
        let mut entries: Vec<Entry<'_>> = Vec::new();
        for change in self.sheet.changes() {
            let field = change.set.field();
            let was = before.insert(field.clone(), change);
            if matches!(field, TaskField::Place) || was.is_some_and(|was| was.set == change.set) {
                continue;
            }
            let knew = if was.is_some_and(|was| change.over != Some(was.at)) { Knew::Not } else { Knew::Yes };
            entries.push(Entry { change, was: was.map(|was| &was.set), knew });
        }
        entries.reverse();
        entries
    }
}

/// Whether somebody who changed a field had seen the value that he replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Knew {
    /// He had.
    Yes,
    /// Two people changed the field at the same time, or older changes are no longer kept.
    Not,
}

/// A line of the history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry<'a> {
    /// The change.
    pub change: &'a Change<TaskCell>,
    /// What the field was before. `None`: this is the oldest change of it that is kept.
    pub was: Option<&'a TaskCell>,
    /// Whether whoever made the change had seen that.
    pub knew: Knew,
}

#[cfg(test)]
#[path = "task_test.rs"]
mod tests;
