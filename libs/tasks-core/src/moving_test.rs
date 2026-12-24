use std::sync::Mutex;

use super::*;
use crate::{
    book::{Found, Made, Opened},
    exchange::exchange,
    fakes_test::{fine, Bucket, Disk, Link, Roll},
    ids::{Key, ProjectId},
    sheet::Person,
};

const NOW: u64 = 1_766_500_000_000;

fn book(id: u64, key: &str, disk: &Disk, bucket: &Mutex<Bucket>) -> Book {
    let me = Person::Member("anna".into());
    let Opened::Book(mut book, _) = Book::open(ProjectId(id), me, disk, &mut Roll(id)).unwrap() else { panic!() };
    assert_eq!(book.begin(Key::read(key).unwrap(), Vec::new(), NOW), Edit::Done);
    let book = Mutex::new(*book);
    let done = exchange(&book, &Link { bucket, way: &fine }, disk, 1, &mut Roll(id + 10));
    assert_eq!(done.wrote, 1);
    book.into_inner().unwrap()
}

#[test]
fn a_moved_task_has_a_new_id_and_the_old_one_finds_it() {
    let (disk, bucket) = (Disk::default(), Mutex::new(Bucket::default()));
    let (mut web, mut app) = (book(1, "WEB", &disk, &bucket), book(2, "APP", &disk, &bucket));
    let made = web.make(vec![TaskCell::Title("t".into()), TaskCell::Column(Uid(7))], NOW, &disk, &mut Roll(5));
    let Made::Task { uid, .. } = made else { panic!() };
    let Moved::To(far) = relocate((&mut web, &mut app), uid, Vec::new(), NOW + 1, &disk, &mut Roll(6)) else { panic!() };
    assert_eq!(far.address.to_string(), "APP-1");
    assert_eq!(web.find(1, None), Found::Task(uid));
    assert_eq!(web.task(uid).unwrap().facts().fate, Fate::Moved(far));
    let there = app.task(uid).unwrap().facts();
    assert_eq!((there.title.as_str(), there.fate, there.column), ("t", Fate::Here, None));
    assert_eq!(there.from.unwrap().address.to_string(), "WEB-1");
    // Somebody still has the old one open.
    assert_eq!(web.set(uid, TaskCell::Title("changed".into()), NOW + 2), Edit::Done);
    assert_eq!(carry(&mut web, &mut app, NOW + 3), 1);
    assert_eq!(app.task(uid).unwrap().facts().title, "changed");
    assert_eq!(carry(&mut web, &mut app, NOW + 3), 0);
    // It comes back to its first number.
    let Moved::To(back) = relocate((&mut app, &mut web), uid, Vec::new(), NOW + 4, &disk, &mut Roll(7)) else { panic!() };
    assert_eq!(back.address.to_string(), "WEB-1");
    assert_eq!(web.task(uid).unwrap().facts().fate, Fate::Here);
    assert_eq!(app.task(uid).unwrap().facts().fate, Fate::Moved(back));
    assert_eq!(carry(&mut app, &mut web, NOW + 5), 0);
}

#[test]
fn a_move_that_was_cut_in_the_middle_is_finished() {
    let (disk, bucket) = (Disk::default(), Mutex::new(Bucket::default()));
    let (mut web, mut app) = (book(1, "WEB", &disk, &bucket), book(2, "APP", &disk, &bucket));
    let Made::Task { uid, .. } = web.make(vec![TaskCell::Title("t".into())], NOW, &disk, &mut Roll(5)) else { panic!() };
    let mut before = web.clone();
    let Moved::To(far) = relocate((&mut web, &mut app), uid, Vec::new(), NOW + 1, &disk, &mut Roll(6)) else { panic!() };
    // The old project did not get to the disk.
    assert_eq!(before.task(uid).unwrap().facts().fate, Fate::Here);
    assert_eq!(carry(&mut app, &mut before, NOW + 2), 1);
    assert_eq!(before.task(uid).unwrap().facts().fate, Fate::Moved(far));
    assert_eq!(app.task(uid).unwrap().facts().fate, Fate::Here);
}

#[test]
fn without_a_number_nothing_is_moved() {
    let (disk, bucket) = (Disk::default(), Mutex::new(Bucket::default()));
    let mut web = book(1, "WEB", &disk, &bucket);
    let Opened::Book(mut app, _) = Book::open(ProjectId(2), Person::Member("anna".into()), &disk, &mut Roll(3)).unwrap() else { panic!() };
    let Made::Task { uid, .. } = web.make(vec![TaskCell::Title("t".into())], NOW, &disk, &mut Roll(5)) else { panic!() };
    assert_eq!(relocate((&mut web, &mut app), uid, Vec::new(), NOW, &disk, &mut Roll(6)), Moved::NotThere);
    assert_eq!(app.begin(Key::read("APP").unwrap(), Vec::new(), NOW), Edit::Done);
    assert_eq!(relocate((&mut web, &mut app), uid, Vec::new(), NOW, &disk, &mut Roll(6)), Moved::NoNumber(Given::NoneLeft));
    assert_eq!((app.tasks().count(), web.task(uid).unwrap().facts().fate), (0, Fate::Here));
}
