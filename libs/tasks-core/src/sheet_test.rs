use super::*;
use crate::{
    fakes_test::Roll,
    ids::{DeviceTag, Uid},
    task::{TaskCell, TaskField, Words},
};

fn change(ms: u64, set: TaskCell) -> Change<TaskCell> {
    Change { at: Stamp { ms, count: 0, device: DeviceTag(ms % 3) }, set, by: Person::Member("a".into()), clock: None, over: None }
}

fn sheet(changes: impl IntoIterator<Item = Change<TaskCell>>) -> Sheet<TaskCell> {
    let mut sheet = Sheet::default();
    changes.into_iter().for_each(|change| sheet.add(change));
    sheet
}

fn said(ms: u64, words: Words) -> Change<TaskCell> {
    change(ms, TaskCell::Comment { id: Uid(1), by: Person::Member("a".into()), made: Stamp { ms: 1, count: 0, device: DeviceTag(1) }, words })
}

/// Any split of the changes, joined in any order and more than once, is the same sheet, also where only the newest ones are kept.
#[test]
fn it_does_not_matter_how_copies_are_joined() {
    for seed in 0..300 {
        let mut dice = Roll(seed);
        let changes: Vec<Change<TaskCell>> = (0..60)
            .map(|_| {
                let ms = 1 + dice.below(80) as u64;
                match dice.below(5) {
                    0 => change(ms, TaskCell::Title(format!("{}", dice.below(4)))),
                    1 | 2 => change(ms, TaskCell::Text(format!("{}", dice.below(4)))),
                    3 => said(ms, Words::Said(format!("{}", dice.below(4)))),
                    _ => said(ms, Words::Deleted),
                }
            })
            .collect();
        let whole = sheet(changes.clone());
        let mut parts = vec![Sheet::default(); 4];
        for change in changes {
            parts[dice.below(4)].add(change.clone());
            parts[dice.below(4)].add(change);
        }
        while parts.len() > 1 {
            let part = parts.remove(dice.below(parts.len()));
            let into = dice.below(parts.len());
            let before = parts[into].clone();
            let merged = parts[into].merge(&part);
            assert_eq!(merged.got, parts[into] != before);
            assert_eq!(merged.lacks, parts[into] != part);
        }
        assert_eq!(parts[0], whole, "seed {seed}");
    }
}

#[test]
fn the_text_of_a_deleted_comment_is_kept_nowhere() {
    let mut mine = sheet([said(1, Words::Said("the password is 1234".into())), said(2, Words::Said("the password is 12345".into()))]);
    let copy = mine.clone();
    mine.add(said(3, Words::Deleted));
    assert_eq!(mine.changes().len(), 1);
    let merged = mine.merge(&copy);
    assert_eq!(merged, Merged { got: false, lacks: true });
    assert!(!serde_json::to_string(&mine).unwrap().contains("password"));
}

#[test]
fn the_later_value_counts_and_the_other_one_stays() {
    let mut mine = sheet([change(5, TaskCell::Title("late".into()))]);
    let theirs = sheet([change(4, TaskCell::Title("early".into()))]);
    assert_eq!(mine.merge(&theirs), Merged { got: true, lacks: true });
    assert_eq!(mine.newest(&TaskField::Title).unwrap().set, TaskCell::Title("late".into()));
    assert_eq!(mine.changes().len(), 2);
}
