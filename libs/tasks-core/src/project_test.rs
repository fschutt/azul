use super::*;
use crate::{
    ids::DeviceTag,
    sheet::{Change, Person},
    stamp::Stamp,
};

fn project(cells: Vec<ProjectCell>) -> Project {
    let by = Person::Member("anna".into());
    let at = |ms| Stamp { ms, count: 0, device: DeviceTag(1) };
    let mut project =
        Project { id: ProjectId(1), key: Key::read("WEB").unwrap(), born: Born { at: at(0), by: by.clone() }, sheet: Sheet::default() };
    for (ms, set) in (1..).zip(cells) {
        project.sheet.add(Change { at: at(ms), set, by: by.clone(), clock: None, over: None });
    }
    project
}

fn column(id: u128, name: &str, stage: Stage, place: &str) -> Vec<ProjectCell> {
    let place = Place::try_from(place.to_owned()).unwrap();
    let cells = [ColumnCell::Name(name.into()), ColumnCell::Stage(stage), ColumnCell::Place(place)];
    cells.into_iter().map(|set| ProjectCell::Column { id: Uid(id), set }).collect()
}

#[test]
fn a_task_in_a_column_that_was_taken_away_is_shown_where_it_means_the_same() {
    let mut cells = column(1, "To do", Stage::Open, "b");
    cells.extend(column(2, "Work", Stage::Doing, "d"));
    cells.extend(column(3, "Test", Stage::Doing, "f"));
    cells.extend(column(4, "Ideas", Stage::Open, "a1"));
    cells.push(ProjectCell::Column { id: Uid(3), set: ColumnCell::Is(Is::Gone) });
    let facts = project(cells).facts();
    let names: Vec<&str> = facts.columns.iter().map(|(_, column)| column.name.as_str()).collect();
    assert_eq!(names, ["Ideas", "To do", "Work"]);
    assert_eq!(facts.column(Some(Uid(2))), Some(Uid(2)));
    assert_eq!(facts.column(Some(Uid(3))), Some(Uid(2)));
    assert_eq!(facts.column(None), Some(Uid(4)));
    assert_eq!(facts.column(Some(Uid(99))), Some(Uid(4)));
    assert_eq!(project(Vec::new()).facts().column(None), None);
}

#[test]
fn a_sprint_has_the_newest_of_each_field() {
    let set = |set| ProjectCell::Sprint { id: Uid(1), set };
    let day = |day: &str| Some(Day::read(day).unwrap());
    let facts = project(vec![
        set(SprintCell::Name("Sprint 1".into())),
        set(SprintCell::From(day("2026-12-21"))),
        set(SprintCell::To(day("2027-01-03"))),
        set(SprintCell::Stage(SprintStage::Running)),
        set(SprintCell::To(day("2027-01-08"))),
    ])
    .facts();
    let sprint = &facts.sprints[&Uid(1)];
    assert_eq!((sprint.name.as_str(), sprint.to.clone(), sprint.stage), ("Sprint 1", day("2027-01-08"), SprintStage::Running));
}
