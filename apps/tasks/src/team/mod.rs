//! The projects of a team, in the window: tasks with ids such as `WEB-12`, the backlog, the sprint and the day of the team.
//!
//! A person's own to-dos know nothing of this: they stay files of `azul_pim` and are shown by the other modules. A project belongs to a group,
//! lies on the drive of that group, and everything that merges is `azlin_tasks_core`. Here is only the window:
//!
//! - this file: what the window knows ([`Team`]) and everything that can be asked of it ([`Act`]);
//! - `acts.rs`: what an act does; `jobs.rs`: the threads that read and write the folder and the drive;
//! - `page.rs`: the main view (the day, the board, the backlog, the list); `pane.rs`: the task in the Preview; `new.rs`: the page "New project"
//!   and the settings of a project;
//! - `words.rs`: the words for what the crate names; `sample.rs`: a project of three people, in memory.
//!
//! The window never waits: a change is made in memory, a thread writes it down, and another one brings it to the drive.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, TryLockError},
};

use azul::prelude::*;
use azul_appkit::commands::{CommandHost, Opened};
use azlin_tasks_core::{
    ground::Shelf,
    ids::{Dice, Key, ProjectId, Uid},
    project::ProjectCell,
    sheet::Person,
    sight::{Row, Sight},
    task::{TaskCell, TieKind},
    team::{Group, GroupId, Groups, Here, Holding, Leads, Mate, NotOpen, Standing, Work as DriveWork},
};

use crate::state::Tasks;

pub(crate) mod acts;
pub(crate) mod jobs;
pub(crate) mod new;
pub(crate) mod page;
pub(crate) mod pane;
pub(crate) mod sample;
pub(crate) mod words;

#[cfg(test)]
mod team_test;

/// The folder of the data root that keeps the projects of this computer. What begins with a dot is left alone by the sync of the root.
pub(crate) const SHELF: &str = ".azlin/team-tasks";

/// Random numbers for ids.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Chance;

impl Dice for Chance {
    fn roll(&mut self) -> u64 {
        azul_storage::ids::random_seed()
    }
}

/// A computer whose person is in no team.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NoTeam;

impl Groups for NoTeam {
    fn here(&self) -> Here {
        Here::Nobody
    }

    fn groups(&self) -> Vec<Group> {
        Vec::new()
    }

    fn mates(&self, _group: &GroupId) -> Vec<Mate> {
        Vec::new()
    }

    fn with_drive(&self, _group: &GroupId, _work: &mut DriveWork<'_>) -> Result<(), NotOpen> {
        Err(NotOpen::NoGroup)
    }
}

/// How a project is looked at.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    /// What everybody did since yesterday and does today.
    #[default]
    Daily,
    /// The columns, with the tasks of the running sprint.
    Board,
    /// The sprints that are to come, and everything that is in none.
    Backlog,
    /// Every task.
    List,
}

impl Tab {
    pub(crate) const ALL: [Tab; 4] = [Tab::Daily, Tab::Board, Tab::Backlog, Tab::List];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Tab::Daily => "aztasks-team-daily",
            Tab::Board => "aztasks-layout-board",
            Tab::Backlog => "aztasks-team-backlog",
            Tab::List => "aztasks-layout-list",
        }
    }

    /// The name for scripts.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Tab::Daily => "daily",
            Tab::Board => "board",
            Tab::Backlog => "backlog",
            Tab::List => "list",
        }
    }
}

/// Whose tasks are shown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Who {
    #[default]
    Everybody,
    Nobody,
    One(Person),
}

/// A line that is typed. What was typed stays in [`Team::typed`] until it is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Field {
    /// The title of a new task.
    Quick,
    Title,
    Text,
    Comment,
    Label,
    Estimate,
    Parent,
    /// The id of a task that this one is linked with.
    Link,
    NewName,
    NewKey,
    ProjectName,
    ColumnName(Uid),
    SprintName(Uid),
    SprintGoal(Uid),
}

/// What is copied of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Copied {
    Id,
    Link,
}

/// Where a task is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    /// On another task: before it, in the same sprint.
    Before(Uid),
    /// Into a sprint, or (`None`) into the backlog.
    Sprint(Option<Uid>),
    /// On a column of the board.
    Column(Uid),
}

/// What the Preview shows instead of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Editing {
    Project,
    Sprint(Uid),
}

/// Something that is asked before it is done.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Question {
    pub(crate) words: String,
    /// The key of the button that does it.
    pub(crate) button: &'static str,
    pub(crate) act: Act,
}

/// Everything that can be asked of the projects. Acts without a project mean the one that is shown.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Act {
    Show(ProjectId, Tab),
    Tab(Tab),
    Who(Who),
    /// Shows a task, in whatever project it is.
    Pick(ProjectId, Uid),
    /// Goes to a task: its project is shown, and it is picked.
    Go(ProjectId, Uid),
    /// Takes what was typed.
    Enter(Field),
    Copy(Copied, ProjectId, Uid),
    /// Changes a field of a task.
    Set(ProjectId, Uid, TaskCell),
    SetProject(ProjectCell),
    /// The keyboard goes to the line for a new task.
    Add,
    /// Drops the task that is dragged.
    Drop(Target),
    /// To the top of its sprint or of the backlog.
    Top(Uid),
    /// To the first column that means done, or back to the first one.
    Finish(Uid),
    Delete(ProjectId, Uid),
    /// Offers a person's name in the comment that is typed.
    Mention(String),
    DeleteComment(Uid),
    TieKind(TieKind),
    NewSprint,
    StartSprint(Uid),
    CloseSprint(Uid),
    RemoveSprint(Uid),
    NewColumn,
    MoveColumn(Uid, i32),
    Edit(Editing),
    EndEdit,
    /// The phone's board shows this column.
    Column(usize),
    NewProject,
    NewGroup(GroupId),
    Create,
    LeaveNew,
    /// AzWorkspace makes teams.
    OpenWorkspace,
    Ask(Box<Question>),
    /// The answer to the question.
    Answer(Answer),
}

/// The answer to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Yes,
    No,
}

/// How it stands with the drive of a group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Contact {
    /// It was not asked yet.
    #[default]
    NotYet,
    Reached,
    Trouble(String),
}

/// What was typed for a new project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NewProject {
    pub(crate) group: Option<GroupId>,
}

/// Everything that the window knows of the projects.
pub(crate) struct Team {
    pub(crate) groups: Arc<dyn Groups>,
    pub(crate) shelf: Arc<dyn Shelf>,
    /// Whoever works here. `None`: nobody who is in a team.
    pub(crate) me: Option<Person>,
    pub(crate) my_groups: Vec<Group>,
    pub(crate) mates: BTreeMap<GroupId, Vec<Mate>>,
    pub(crate) holding: Holding,
    sights: BTreeMap<ProjectId, Sight>,
    waits: BTreeMap<ProjectId, usize>,
    /// A thread had a project while the window looked at it: it is looked at again.
    pub(crate) is_stale: bool,
    pub(crate) contact: BTreeMap<GroupId, Contact>,
    /// The folder of this computer did not take something.
    pub(crate) unsaved: Option<String>,
    // ---- what is shown
    pub(crate) tab: Tab,
    pub(crate) who: Who,
    pub(crate) picked: Option<(ProjectId, Uid)>,
    pub(crate) editing: Option<Editing>,
    pub(crate) typed: BTreeMap<Field, String>,
    pub(crate) tie_kind: TieKind,
    pub(crate) column: usize,
    pub(crate) drag: Option<Uid>,
    pub(crate) question: Option<Question>,
    pub(crate) new: Option<NewProject>,
    /// What the id or the link in the search leads to.
    pub(crate) leads: Option<Leads>,
    pub(crate) opened: Option<Opened<Act>>,
    // ---- what is being done
    pub(crate) work: VecDeque<jobs::Work>,
    pub(crate) saves: BTreeSet<ProjectId>,
    pub(crate) is_working: bool,
    pub(crate) rounds: BTreeSet<GroupId>,
    pub(crate) due: BTreeSet<GroupId>,
    pub(crate) ticks: u32,
}

impl Team {
    pub(crate) fn new(groups: Arc<dyn Groups>, shelf: Arc<dyn Shelf>) -> Team {
        Team {
            groups,
            shelf,
            me: None,
            my_groups: Vec::new(),
            mates: BTreeMap::new(),
            holding: Holding::new(),
            sights: BTreeMap::new(),
            waits: BTreeMap::new(),
            is_stale: false,
            contact: BTreeMap::new(),
            unsaved: None,
            tab: Tab::default(),
            who: Who::default(),
            picked: None,
            editing: None,
            typed: BTreeMap::new(),
            tie_kind: TieKind::BlockedBy,
            column: 0,
            drag: None,
            question: None,
            new: None,
            leads: None,
            opened: None,
            work: VecDeque::new(),
            saves: BTreeSet::new(),
            is_working: false,
            rounds: BTreeSet::new(),
            due: BTreeSet::new(),
            ticks: 0,
        }
    }

    /// Brings what is shown up to date. A project that a thread has just now is looked at again later.
    pub(crate) fn refresh(&mut self) {
        self.is_stale = false;
        for (id, held) in &self.holding {
            let book = match held.book.try_lock() {
                Ok(book) => book,
                Err(TryLockError::Poisoned(book)) => book.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    self.is_stale = true;
                    continue;
                }
            };
            // drop: whether it was changed is of no interest here, the window is drawn anew in any case
            let _: azlin_tasks_core::sight::Fresh = self.sights.entry(*id).or_default().refresh(&book);
            self.waits.insert(*id, book.waiting());
        }
    }

    /// The projects, by their names. One that has not arrived yet is not among them.
    pub(crate) fn projects(&self) -> Vec<(ProjectId, &Sight)> {
        let mut projects: Vec<(ProjectId, &Sight)> =
            self.sights.iter().filter(|(_, sight)| sight.key.is_some()).map(|(id, sight)| (*id, sight)).collect();
        projects.sort_by_key(|(id, sight)| (sight.project.name.to_lowercase(), *id));
        projects
    }

    pub(crate) fn sight(&self, project: ProjectId) -> Option<&Sight> {
        self.sights.get(&project)
    }

    pub(crate) fn row(&self, project: ProjectId, uid: Uid) -> Option<&Row> {
        self.sight(project)?.row(uid)
    }

    /// The keys that are in use here.
    pub(crate) fn keys(&self) -> Vec<Key> {
        self.sights.values().filter_map(|sight| sight.key.clone()).collect()
    }

    pub(crate) fn group_of(&self, project: ProjectId) -> Option<&GroupId> {
        self.holding.get(&project).map(|held| &held.group)
    }

    /// The people of the group of a project, also those who left it.
    pub(crate) fn mates_of(&self, project: ProjectId) -> &[Mate] {
        self.group_of(project).and_then(|group| self.mates.get(group)).map_or(&[], Vec::as_slice)
    }

    /// The people who can be given a task.
    pub(crate) fn people_of(&self, project: ProjectId) -> Vec<Person> {
        let is_here = |mate: &&Mate| match mate.standing {
            Standing::In => true,
            Standing::Invited | Standing::Left => false,
        };
        self.mates_of(project).iter().filter(is_here).map(|mate| Person::Member(mate.id.clone())).collect()
    }

    /// The name of somebody. One that nobody knows any more is called by the id.
    pub(crate) fn name_of(&self, project: ProjectId, person: &Person) -> String {
        match person {
            Person::Member(id) => self.name_of_id(project, id).unwrap_or_else(|| id.clone()),
            Person::Outside(name) => name.clone(),
        }
    }

    pub(crate) fn name_of_id(&self, project: ProjectId, id: &str) -> Option<String> {
        self.mates_of(project).iter().find(|mate| mate.id == id).map(|mate| mate.name.clone())
    }

    /// Whether a task is shown to whoever looks only for somebody's tasks.
    pub(crate) fn shows(&self, row: &Row) -> bool {
        match &self.who {
            Who::Everybody => true,
            Who::Nobody => row.facts.assignee.is_none(),
            Who::One(person) => row.facts.assignee.as_ref() == Some(person),
        }
    }

    /// How many changes of a project the drive does not have yet.
    pub(crate) fn waiting(&self, project: ProjectId) -> usize {
        self.waits.get(&project).copied().unwrap_or(0)
    }

    /// The text of a line: what was typed, else `stored`.
    pub(crate) fn text_of<'a>(&'a self, field: Field, stored: &'a str) -> &'a str {
        self.typed.get(&field).map_or(stored, String::as_str)
    }

    /// Whether the folder of this computer lacks something. The window stays open until then.
    pub(crate) fn is_busy(&self) -> bool {
        self.is_working || !self.work.is_empty() || !self.saves.is_empty()
    }
}

impl CommandHost for Tasks {
    type Act = Act;

    fn phone(&self) -> bool {
        self.phone
    }

    fn opened(&self) -> Option<&Opened<Act>> {
        self.team.opened.as_ref()
    }

    fn set_opened(&mut self, opened: Option<Opened<Act>>) {
        self.team.opened = opened;
    }

    fn run(app: &mut RefAny, info: &mut CallbackInfo, act: Act) -> Update {
        crate::with_tasks(app, info, |info, app, s| acts::run(info, app, s, act))
    }
}

/// Now, in milliseconds since 1970.
pub(crate) fn now_ms() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

