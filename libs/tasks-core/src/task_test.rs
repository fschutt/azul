use super::*;
use crate::ids::DeviceTag;

fn stamp(ms: u64) -> Stamp {
    Stamp { ms, count: 0, device: DeviceTag(1) }
}

fn anna() -> Person {
    Person::Member("anna".into())
}

fn change(ms: u64, over: Option<u64>, set: TaskCell) -> Change<TaskCell> {
    Change { at: stamp(ms), set, by: anna(), clock: None, over: over.map(stamp) }
}

fn task(changes: Vec<Change<TaskCell>>) -> Task {
    let mut task = Task { uid: Uid(1), born: Born { at: stamp(1), by: anna() }, sheet: Sheet::default() };
    changes.into_iter().for_each(|change| task.sheet.add(change));
    task
}

#[test]
fn only_days_that_exist_are_days() {
    for good in ["2026-12-24", "2024-02-29", "2000-02-29"] {
        assert_eq!(Day::read(good).unwrap().as_str(), good);
    }
    for bad in ["2026-02-29", "1900-02-29", "2026-13-01", "2026-00-10", "2026-04-31", "2026-1-1", "24.12.2026", "0000-01-01", "2026-12-2ä", "+026-12-24"] {
        assert_eq!(Day::read(bad), Err(BadId), "{bad}");
    }
}

#[test]
fn a_task_is_the_newest_value_of_each_field() {
    let label = |ms, name: &str, is| change(ms, None, TaskCell::Label { name: name.into(), is });
    let comment = |ms, id, made, words| change(ms, None, TaskCell::Comment { id: Uid(id), by: anna(), made: stamp(made), words });
    let facts = task(vec![
        change(2, None, TaskCell::Title("one".into())),
        change(9, Some(2), TaskCell::Title("two".into())),
        label(3, "red", Is::There),
        label(4, "blue", Is::There),
        label(5, "red", Is::Gone),
        comment(6, 1, 6, Words::Said("first".into())),
        comment(7, 2, 7, Words::Said("second".into())),
        comment(8, 1, 6, Words::Said("first, better".into())),
        comment(10, 3, 5, Words::Said("gone".into())),
        comment(11, 3, 5, Words::Deleted),
    ])
    .facts();
    assert_eq!(facts.title, "two");
    assert_eq!(facts.labels, BTreeSet::from(["blue".to_owned()]));
    let comments: Vec<(&str, Option<u64>)> = facts.comments.iter().map(|c| (c.text.as_str(), c.changed)).collect();
    assert_eq!(comments, [("first, better", Some(8)), ("second", None)]);
    assert_eq!(facts.changed, 11);
    assert_eq!((facts.kind, facts.priority, facts.fate), (Kind::Task, Priority::Medium, Fate::Here));
}

#[test]
fn the_history_shows_what_two_people_did_at_the_same_time() {
    let task = task(vec![
        change(2, None, TaskCell::Priority(Priority::Low)),
        // Both had seen Low.
        change(5, Some(2), TaskCell::Priority(Priority::High)),
        change(6, Some(2), TaskCell::Priority(Priority::Highest)),
        change(7, None, TaskCell::Place(Place::try_from("V".to_owned()).unwrap())),
    ]);
    let history: Vec<_> = task.history().into_iter().map(|entry| (entry.change.set.clone(), entry.was.cloned(), entry.knew)).collect();
    let is = TaskCell::Priority;
    assert_eq!(
        history,
        [
            (is(Priority::Highest), Some(is(Priority::High)), Knew::Not),
            (is(Priority::High), Some(is(Priority::Low)), Knew::Yes),
            (is(Priority::Low), None, Knew::Yes),
        ]
    );
}
