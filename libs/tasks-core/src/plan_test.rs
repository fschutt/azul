use super::*;
use crate::{
    book::{Book, Edit, Made, Opened},
    fakes_test::Roll,
    ids::{Key, ProjectId},
    memory::Memory,
    project::{ColumnCell, ProjectCell, SprintCell},
    task::{Day as Date, Hold, TaskCell},
};

const NOW: u64 = 1_766_500_000_000;
const OPEN: Uid = Uid(1);
const DOING: Uid = Uid(2);
const DONE: Uid = Uid(3);

fn person(name: &str) -> Person {
    Person::Member(name.to_owned())
}

struct Desk {
    book: Book,
    shelf: Memory,
    dice: Roll,
}

impl Desk {
    fn new() -> Desk {
        let shelf = Memory::default();
        let Ok(Opened::Book(mut book, _)) = Book::open(ProjectId(1), person("anna"), &shelf, &mut Roll(1)) else { panic!() };
        let stages = [(OPEN, Stage::Open), (DOING, Stage::Doing), (DONE, Stage::Done)];
        let cells = stages.map(|(id, stage)| ProjectCell::Column { id, set: ColumnCell::Stage(stage) });
        assert_eq!(book.begin(Key::read("WEB").unwrap(), cells.to_vec(), NOW), Edit::Done);
        Desk { book: *book, shelf, dice: Roll(2) }
    }

    fn sprint(&mut self, id: u128, from: Option<&str>, stage: SprintStage) -> Uid {
        let from = from.map(|day| Date::read(day).unwrap());
        for set in [SprintCell::Name(format!("Sprint {id}")), SprintCell::From(from), SprintCell::Stage(stage)] {
            assert_ne!(self.book.set_project(ProjectCell::Sprint { id: Uid(id), set }, NOW), Edit::NotThere);
        }
        Uid(id)
    }

    fn task(&mut self, title: &str, now: u64, cells: Vec<TaskCell>) -> Uid {
        let all = [vec![TaskCell::Title(title.to_owned())], cells].concat();
        let Made::Task { uid, .. } = self.book.make(all, now, &self.shelf, &mut self.dice) else { panic!() };
        uid
    }

    fn sight(&self) -> Sight {
        let mut sight = Sight::default();
        assert_eq!(sight.refresh(&self.book), crate::sight::Fresh::Changed);
        sight
    }
}

fn titles(rows: &[&Row]) -> String {
    let mut titles: Vec<&str> = rows.iter().map(|row| row.facts.title.as_str()).collect();
    titles.sort_unstable();
    titles.join(" ")
}

#[test]
fn the_backlog_has_the_running_sprint_first_and_no_done_task_without_one() {
    let mut desk = Desk::new();
    let later = desk.sprint(11, None, SprintStage::Planned);
    let soon = desk.sprint(12, Some("2026-12-28"), SprintStage::Planned);
    let now = desk.sprint(13, Some("2026-12-14"), SprintStage::Running);
    let closed = desk.sprint(14, Some("2026-12-01"), SprintStage::Closed);
    desk.task("a", NOW, vec![TaskCell::Sprint(Some(now)), TaskCell::Estimate(Some(3)), TaskCell::Column(DONE)]);
    desk.task("b", NOW, vec![TaskCell::Sprint(Some(now)), TaskCell::Estimate(Some(5))]);
    desk.task("c", NOW, vec![TaskCell::Sprint(Some(closed))]);
    desk.task("d", NOW, vec![TaskCell::Column(DONE)]);
    desk.task("e", NOW, vec![]);
    let sight = desk.sight();
    let backlog = backlog(&sight);
    assert_eq!(backlog.sprints.iter().map(|part| part.id).collect::<Vec<_>>(), [now, soon, later]);
    assert_eq!(titles(&backlog.sprints[0].rows), "a b");
    assert_eq!(titles(&backlog.rest), "c e", "what was left in a closed sprint is to be planned again");
    assert_eq!((running(&sight.project), planned(&sight.project)), (Some(now), Some(soon)));
    let load = Load::of(tasks_of(&sight, now));
    assert_eq!(load, Load { tasks: 2, done: 1, points: 8, points_done: 3 });
    assert_eq!((load.percent(), Load::default().percent()), (37, 0));
}

#[test]
fn the_day_of_a_team_says_what_was_done_since_yesterday_and_what_waits() {
    let mut desk = Desk::new();
    let sprint = desk.sprint(11, None, SprintStage::Running);
    let of = |who: &str, column: Uid| vec![TaskCell::Sprint(Some(sprint)), TaskCell::Assignee(Some(person(who))), TaskCell::Column(column)];
    let hour = 3_600_000;
    desk.task("old", NOW, of("anna", DONE));
    desk.task("new", NOW + 30 * hour, of("anna", DONE));
    let doing = desk.task("doing", NOW, of("anna", DOING));
    desk.task("next", NOW, of("anna", OPEN));
    let stuck = desk.task("stuck", NOW, of("zoe", DOING));
    desk.task("elsewhere", NOW, vec![TaskCell::Assignee(Some(person("anna")))]);
    desk.task("free", NOW, vec![TaskCell::Sprint(Some(sprint))]);
    let team = [person("anna"), person("ben")];
    let since = NOW + 24 * hour;
    assert_eq!(desk.book.set(stuck, TaskCell::Hold(Hold::Blocked), NOW), Edit::Done);
    let sight = desk.sight();
    let days = daily(&sight, Some(sprint), since, &team);
    let who: Vec<Option<&Person>> = days.iter().map(|day| day.person).collect();
    assert_eq!(who, [Some(&person("anna")), Some(&person("ben")), Some(&person("zoe")), None]);
    let anna = &days[0];
    assert_eq!([titles(&anna.done), titles(&anna.doing), titles(&anna.waiting), titles(&anna.next)], ["new", "doing", "", "next"]);
    assert_eq!(titles(&days[2].waiting), "stuck");
    assert_eq!(titles(&days[3].next), "free");
    // One that waits for a task waits as long as that one is open.
    let to = crate::ids::Far { project: ProjectId(1), address: desk.book.address(doing).unwrap_or(crate::ids::Address { key: Key::read("WEB").unwrap(), number: 1 }) };
    let next = desk.task("behind", NOW, of("ben", DOING));
    let tie = TaskCell::Tie { kind: crate::task::TieKind::BlockedBy, to: doing, at: to, is: crate::task::Is::There };
    assert_eq!(desk.book.set(next, tie, NOW), Edit::Done);
    assert_eq!(titles(&daily(&desk.sight(), Some(sprint), since, &team)[1].waiting), "behind");
    assert_eq!(desk.book.set(doing, TaskCell::Column(DONE), NOW), Edit::Done);
    assert_eq!(titles(&daily(&desk.sight(), Some(sprint), since, &team)[1].doing), "behind");
}
