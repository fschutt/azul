use super::*;
use crate::{
    book::{Edit, Made, Opened},
    fakes_test::{Disk, Roll},
    ids::ProjectId,
    project::{ColumnCell, ProjectCell},
    sheet::Person,
    task::{Is, TaskCell},
};

const NOW: u64 = 1_766_500_000_000;

fn column(id: u128, set: ColumnCell) -> ProjectCell {
    ProjectCell::Column { id: Uid(id), set }
}

/// A project with two columns, on a disk of its own.
fn book() -> (Book, Disk) {
    let disk = Disk::default();
    let Ok(Opened::Book(mut book, _)) = Book::open(ProjectId(1), Person::Member("anna".into()), &disk, &mut Roll(1)) else { panic!() };
    let mut dice = Roll(2);
    let places = Place::spread(None, None, 2, &mut dice);
    let cells = vec![
        column(1, ColumnCell::Stage(Stage::Open)),
        column(1, ColumnCell::Place(places[0].clone())),
        column(2, ColumnCell::Stage(Stage::Done)),
        column(2, ColumnCell::Place(places[1].clone())),
    ];
    assert_eq!(book.begin(Key::read("WEB").unwrap(), cells, NOW), Edit::Done);
    (*book, disk)
}

fn make(book: &mut Book, disk: &Disk, sight: &Sight, title: &str, seed: u64) -> Uid {
    let mut dice = Roll(seed);
    let cells = vec![TaskCell::Title(title.into()), TaskCell::Place(sight.last(&mut dice))];
    let Made::Task { uid, .. } = book.make(cells, NOW + seed, disk, &mut dice) else { panic!() };
    uid
}

fn titles<'a>(rows: impl Iterator<Item = &'a Row>) -> String {
    rows.map(|row| row.facts.title.as_str()).collect::<Vec<_>>().join(" ")
}

#[test]
fn the_window_sees_what_was_changed_and_works_out_nothing_twice() {
    let (mut book, disk) = book();
    let mut sight = Sight::default();
    assert_eq!(sight.refresh(&book), Fresh::Changed);
    assert_eq!(sight.refresh(&book), Fresh::Same);
    let mut uids = Vec::new();
    for (title, seed) in [("a", 10), ("b", 11), ("c", 12)] {
        uids.push(make(&mut book, &disk, &sight, title, seed));
        assert_eq!(sight.refresh(&book), Fresh::Changed);
    }
    assert_eq!(titles(sight.here()), "a b c");
    let before = Arc::clone(&sight.rows[&uids[1]].1);
    // c goes before a, and a is done.
    for (uid, place) in sight.put(&[uids[2]], Some(uids[0]), &mut Roll(20)) {
        assert_eq!(book.set(uid, TaskCell::Place(place), NOW + 100), Edit::Done);
    }
    assert_eq!(book.set(uids[0], TaskCell::Column(Uid(2)), NOW + 101), Edit::Done);
    assert_eq!(sight.refresh(&book), Fresh::Changed);
    assert_eq!(titles(sight.here()), "c a b");
    let board = sight.board();
    assert_eq!(board.iter().map(|(_, _, rows)| titles(rows.iter().copied())).collect::<Vec<_>>(), ["c b", "a"]);
    assert_eq!(sight.row(uids[0]).unwrap().stage, Stage::Done);
    assert!(Arc::ptr_eq(&before, &sight.rows[&uids[1]].1), "b was not touched");
    // A column that goes away moves its tasks, although nobody changed them.
    assert_eq!(book.set_project(column(2, ColumnCell::Is(Is::Gone)), NOW + 102), Edit::Done);
    assert_eq!(sight.refresh(&book), Fresh::Changed);
    assert_eq!(sight.board().len(), 1);
    assert_eq!(titles(sight.board()[0].2.iter().copied()), "c a b");
}

#[test]
fn a_deleted_task_is_not_shown_and_is_still_found() {
    let (mut book, disk) = book();
    let mut sight = Sight::default();
    let a = make(&mut book, &disk, &sight, "a", 10);
    assert_eq!(book.set(a, TaskCell::Fate(Fate::Deleted), NOW + 50), Edit::Done);
    assert_eq!(sight.refresh(&book), Fresh::Changed);
    assert_eq!(sight.here().count(), 0);
    assert_eq!(sight.row(a).unwrap().facts.title, "a");
}

#[test]
fn a_task_knows_its_parts_and_what_waits_for_it() {
    let (mut book, disk) = book();
    let mut sight = Sight::default();
    let uids: Vec<Uid> = (0..3).map(|n| make(&mut book, &disk, &sight, &n.to_string(), 10 + n)).collect();
    let at = crate::ids::Far { project: ProjectId(1), address: Address::read("WEB-1").unwrap() };
    let tie = TaskCell::Tie { kind: TieKind::BlockedBy, to: uids[0], at, is: Is::There };
    assert_eq!(book.set(uids[1], tie, NOW + 20), Edit::Done);
    assert_eq!(book.set(uids[1], TaskCell::Parent(Some(uids[0])), NOW + 21), Edit::Done);
    assert_eq!(book.set(uids[2], TaskCell::Parent(Some(uids[1])), NOW + 22), Edit::Done);
    assert_eq!(sight.refresh(&book), Fresh::Changed);
    assert_eq!(titles(sight.blocks(uids[0]).into_iter()), "1");
    assert_eq!(titles(sight.parts(uids[0]).into_iter()), "1");
    assert!(!sight.can_be_part(uids[0], uids[2]), "0 is above 2");
    assert!(!sight.can_be_part(uids[0], uids[0]));
    assert!(sight.can_be_part(uids[2], uids[0]));
}

#[test]
fn a_search_finds_ids_and_words() {
    let (mut book, disk) = book();
    let mut sight = Sight::default();
    let a = make(&mut book, &disk, &sight, "Fix the Übersicht", 10);
    assert_eq!(sight.refresh(&book), Fresh::Changed);
    assert_eq!(sight.search("übersicht FIX").len(), 1);
    assert!(sight.search("  ").is_empty());
    let id = sight.row(a).unwrap().address.clone();
    if let Some(id) = id {
        assert_eq!(sight.search(&id.to_string().to_lowercase()).len(), 1);
    }
}
