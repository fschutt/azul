//! The sprints of a team: what lies in them, how far they are, and what everybody did since yesterday.

use std::collections::BTreeMap;

use crate::{
    ids::Uid,
    project::{ProjectFacts, Sprint, SprintStage, Stage},
    sheet::Person,
    sight::{Row, Sight},
};

/// How much there is to do, and how much of it is done.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Load {
    /// The tasks.
    pub tasks: usize,
    /// Those that are done.
    pub done: usize,
    /// The sum of the estimates.
    pub points: u64,
    /// The estimates of those that are done.
    pub points_done: u64,
}

impl Load {
    /// The load of some tasks.
    #[must_use]
    pub fn of<'a>(rows: impl IntoIterator<Item = &'a Row>) -> Load {
        let mut load = Load::default();
        for row in rows {
            let points = u64::from(row.facts.estimate.unwrap_or(0));
            load.tasks += 1;
            load.points += points;
            if row.stage == Stage::Done {
                load.done += 1;
                load.points_done += points;
            }
        }
        load
    }

    /// How much is done, in hundredths: of the estimates, or of the tasks while nobody has estimated one.
    #[must_use]
    pub fn percent(&self) -> u8 {
        let (done, all) = if self.points > 0 {
            (self.points_done, self.points)
        } else {
            (u64::try_from(self.done).unwrap_or(u64::MAX), u64::try_from(self.tasks).unwrap_or(u64::MAX))
        };
        let share = done.saturating_mul(100).checked_div(all).unwrap_or(0);
        u8::try_from(share.min(100)).unwrap_or(100)
    }
}

/// A sprint that is not closed, with its tasks in the order of the team.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part<'a> {
    /// Which one.
    pub id: Uid,
    /// The sprint.
    pub sprint: &'a Sprint,
    /// Its tasks.
    pub rows: Vec<&'a Row>,
}

/// The open sprints, and everything that is in none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backlog<'a> {
    /// The running ones first, then the planned ones.
    pub sprints: Vec<Part<'a>>,
    /// The tasks that are in no open sprint and are not done.
    pub rest: Vec<&'a Row>,
}

/// The sprints that are not closed: the running ones first, then by their first day, those without one last.
#[must_use]
pub fn open_sprints(project: &ProjectFacts) -> Vec<(Uid, &Sprint)> {
    let is_open = |sprint: &Sprint| match sprint.stage {
        SprintStage::Planned | SprintStage::Running => true,
        SprintStage::Closed => false,
    };
    let mut open: Vec<(Uid, &Sprint)> =
        project.sprints.iter().filter(|(_, sprint)| is_open(sprint)).map(|(id, sprint)| (*id, sprint)).collect();
    open.sort_by_key(|(id, sprint)| (sprint.stage != SprintStage::Running, sprint.from.is_none(), sprint.from.clone(), sprint.name.clone(), *id));
    open
}

/// The sprint that runs. Of several the one that began first.
#[must_use]
pub fn running(project: &ProjectFacts) -> Option<Uid> {
    open_sprints(project).into_iter().find(|(_, sprint)| sprint.stage == SprintStage::Running).map(|(id, _)| id)
}

/// The next sprint that is planned.
#[must_use]
pub fn planned(project: &ProjectFacts) -> Option<Uid> {
    open_sprints(project).into_iter().find(|(_, sprint)| sprint.stage == SprintStage::Planned).map(|(id, _)| id)
}

/// The backlog of a project.
#[must_use]
pub fn backlog(sight: &Sight) -> Backlog<'_> {
    let mut sprints: Vec<Part<'_>> =
        open_sprints(&sight.project).into_iter().map(|(id, sprint)| Part { id, sprint, rows: Vec::new() }).collect();
    let mut rest = Vec::new();
    for row in sight.here() {
        match sprints.iter_mut().find(|part| Some(part.id) == row.facts.sprint) {
            Some(part) => part.rows.push(row),
            None if row.stage == Stage::Done => {}
            None => rest.push(row),
        }
    }
    Backlog { sprints, rest }
}

/// The tasks of a sprint, in the order of the team.
#[must_use]
pub fn tasks_of(sight: &Sight, sprint: Uid) -> Vec<&Row> {
    sight.here().filter(|row| row.facts.sprint == Some(sprint)).collect()
}

/// What one person did and does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day<'a> {
    /// Who. `None`: the tasks that nobody has.
    pub person: Option<&'a Person>,
    /// Done since then.
    pub done: Vec<&'a Row>,
    /// Being done.
    pub doing: Vec<&'a Row>,
    /// They wait for something else.
    pub waiting: Vec<&'a Row>,
    /// Not begun.
    pub next: Vec<&'a Row>,
}

/// The day of everybody in `team`, in this order, then of others who have a task, and at the end what nobody has. `sprint`: only its tasks.
/// `since`: what was done before (milliseconds since 1970) is left out.
#[must_use]
pub fn daily<'a>(sight: &'a Sight, sprint: Option<Uid>, since: u64, team: &'a [Person]) -> Vec<Day<'a>> {
    let empty = |person| Day { person, done: Vec::new(), doing: Vec::new(), waiting: Vec::new(), next: Vec::new() };
    let mut days: Vec<Day<'a>> = team.iter().map(|person| empty(Some(person))).collect();
    let mut others: BTreeMap<&'a Person, Day<'a>> = BTreeMap::new();
    let mut nobody = empty(None);
    for row in sight.here().filter(|row| sprint.is_none() || row.facts.sprint == sprint) {
        let day = match row.facts.assignee.as_ref() {
            None => &mut nobody,
            Some(person) => match days.iter_mut().find(|day| day.person == Some(person)) {
                Some(day) => day,
                None => others.entry(person).or_insert_with(|| empty(Some(person))),
            },
        };
        let part = match row.stage {
            Stage::Done if row.facts.moved.is_some_and(|moved| moved >= since) => &mut day.done,
            Stage::Done => continue,
            Stage::Open | Stage::Doing if sight.is_waiting(row) => &mut day.waiting,
            Stage::Doing => &mut day.doing,
            Stage::Open => &mut day.next,
        };
        part.push(row);
    }
    days.extend(others.into_values());
    let is_empty = [&nobody.done, &nobody.doing, &nobody.waiting, &nobody.next].iter().all(|rows| rows.is_empty());
    if !is_empty {
        days.push(nobody);
    }
    days
}

#[cfg(test)]
#[path = "plan_test.rs"]
mod tests;
