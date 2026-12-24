use std::sync::Mutex;

use super::*;
use crate::{
    exchange::{exchange, Ended, Exchanged},
    fakes_test::{fine, locked, Bucket, Disk, Link, Roll},
    task::Priority,
};

const WEB: ProjectId = ProjectId(0xa);
const NOW: u64 = 1_766_500_000_000;

/// A computer with the project open.
struct Computer {
    disk: Disk,
    book: Mutex<Book>,
}

fn opened(disk: &Disk, who: &str) -> Book {
    match Book::open(WEB, Person::Member(who.to_owned()), disk, &mut Roll(who.len() as u64)).unwrap() {
        Opened::Book(book, damaged) => {
            assert_eq!(damaged, Vec::<String>::new());
            *book
        }
        Opened::Newer(version) => panic!("{version}"),
    }
}

impl Computer {
    fn new(who: &str) -> Computer {
        let disk = Disk::default();
        let book = Mutex::new(opened(&disk, who));
        Computer { disk, book }
    }

    fn exchange(&self, bucket: &Mutex<Bucket>, at_once: usize, seed: u64) -> Exchanged {
        exchange(&self.book, &Link { bucket, way: &fine }, &self.disk, at_once, &mut Roll(seed))
    }

    fn make(&self, title: &str, seed: u64) -> (Uid, u64) {
        let mut book = locked(&self.book);
        match book.make(vec![TaskCell::Title(title.to_owned())], NOW, &self.disk, &mut Roll(seed)) {
            Made::Task { uid, number: Given::Number(number) } => (uid, number),
            other => panic!("{other:?}"),
        }
    }
}

fn begin(computer: &Computer) {
    let mut book = locked(&computer.book);
    assert_eq!(book.begin(Key::read("WEB").unwrap(), vec![ProjectCell::Name("Website".into())], NOW), Edit::Done);
}

#[test]
fn two_people_change_two_fields_and_both_stay() {
    let bucket = Mutex::new(Bucket::default());
    let (anna, ben) = (Computer::new("anna"), Computer::new("ben"));
    begin(&anna);
    assert_eq!(anna.exchange(&bucket, 1, 1).ended, Ended::Settled);
    let (uid, number) = anna.make("a title", 2);
    assert_eq!(locked(&anna.book).address(uid).unwrap().to_string(), "WEB-1");
    assert_eq!(anna.exchange(&bucket, 1, 3).ended, Ended::Settled);
    assert_eq!(ben.exchange(&bucket, 1, 4).ended, Ended::Settled);
    assert_eq!(locked(&anna.book).set(uid, TaskCell::Priority(Priority::High), NOW), Edit::Done);
    assert_eq!(locked(&ben.book).set(uid, TaskCell::Title("a better title".into()), NOW), Edit::Done);
    assert_eq!(locked(&ben.book).set(uid, TaskCell::Title("a better title".into()), NOW), Edit::Same);
    for (seed, computer) in (5..).zip([&anna, &ben, &anna]) {
        assert_eq!(computer.exchange(&bucket, 1, seed).ended, Ended::Settled);
    }
    for computer in [&anna, &ben] {
        let book = locked(&computer.book);
        let facts = book.task(uid).unwrap().facts();
        assert_eq!((facts.title.as_str(), facts.priority), ("a better title", Priority::High));
        assert_eq!((book.waiting(), book.find(number, None)), (0, Found::Task(uid)));
    }
    let quiet = anna.exchange(&bucket, 1, 9);
    assert_eq!((quiet.read, quiet.wrote), (0, 0));
}

/// Two tasks with one number can only be made by setting something back; here by hand.
#[test]
fn a_number_that_was_given_twice_leads_to_both_tasks() {
    let bucket = Mutex::new(Bucket::default());
    let (anna, ben) = (Computer::new("anna"), Computer::new("ben"));
    begin(&anna);
    assert_eq!(anna.exchange(&bucket, 1, 1).ended, Ended::Settled);
    let before = locked(&bucket).clone();
    let (first, number) = anna.make("of anna", 2);
    assert_eq!(anna.exchange(&bucket, 1, 3).ended, Ended::Settled);
    // The bucket is set back, and Ben comes first: he gets the numbers that Anna had.
    *locked(&bucket) = Bucket { logs: Default::default(), next: 1_000, ..before };
    assert_eq!(ben.exchange(&bucket, 1, 4).ended, Ended::Settled);
    let (second, same) = ben.make("of ben", 5);
    assert_eq!(number, same);
    assert_eq!(ben.exchange(&bucket, 1, 6).ended, Ended::Settled);
    assert_eq!(anna.exchange(&bucket, 1, 7).ended, Ended::Settled);
    assert_eq!(ben.exchange(&bucket, 1, 8).ended, Ended::Settled);
    for computer in [&anna, &ben] {
        let book = locked(&computer.book);
        assert_eq!(book.number(second), Some(number), "the one that the drive has keeps it");
        assert_ne!(book.number(first), Some(number));
        assert_eq!(book.find(number, None), Found::Several(vec![second, first]));
        assert_eq!(book.find(number, Some(first.tag())), Found::Task(first));
        assert_eq!(book.find(number, Some(second.tag())), Found::Task(second));
        assert_eq!(book.find(number, Some(Tag(0))), Found::NotThatOne(vec![second, first]));
        assert_eq!(book.find(999, None), Found::NotKnown);
    }
    let to = locked(&anna.book).number(first).unwrap();
    assert_eq!(locked(&anna.book).take_events(), [Event::Renumbered { task: first, from: number, to }]);
    assert_eq!(locked(&ben.book).take_events(), []);
}

#[test]
fn many_files_are_read_at_the_same_time() {
    let bucket = Mutex::new(Bucket::default());
    let anna = Computer::new("anna");
    begin(&anna);
    for n in 0..60 {
        let mut book = locked(&anna.book);
        assert!(matches!(book.make(vec![TaskCell::Title(format!("{n}"))], NOW, &anna.disk, &mut Roll(n)), Made::Task { .. }));
    }
    assert_eq!(locked(&anna.book).waiting(), 61);
    assert_eq!(anna.exchange(&bucket, 1, 100).ended, Ended::Settled);
    assert_eq!(locked(&anna.book).waiting(), 0);
    let ben = Computer::new("ben");
    // The stand-in drive wants one caller at a time, so its lock is waited for here.
    struct Patient<'a>(Mutex<Link<'a>>);
    impl crate::ground::Ground for Patient<'_> {
        fn right(&self) -> crate::ground::Right {
            self.0.lock().unwrap().right()
        }
        fn list(&self, below: &str) -> Result<Vec<(String, Etag)>, crate::ground::Trouble> {
            self.0.lock().unwrap().list(below)
        }
        fn read(&self, name: &str) -> Result<Option<(Vec<u8>, Etag)>, crate::ground::Trouble> {
            self.0.lock().unwrap().read(name)
        }
        fn write(&self, name: &str, bytes: &[u8], when: &When) -> Result<crate::ground::Put, crate::ground::Trouble> {
            self.0.lock().unwrap().write(name, bytes, when)
        }
        fn note(&self, log: &str, text: &str) -> crate::ground::Noted {
            self.0.lock().unwrap().note(log, text)
        }
        fn lines(&self, log: &str, from: u64) -> Result<crate::ground::Page, crate::ground::Trouble> {
            self.0.lock().unwrap().lines(log, from)
        }
    }
    let patient = Patient(Mutex::new(Link { bucket: &bucket, way: &fine }));
    let done = exchange(&ben.book, &patient, &ben.disk, 8, &mut Roll(101));
    assert_eq!((done.ended, done.read), (Ended::Settled, 61));
    assert_eq!(locked(&ben.book).slots(), locked(&anna.book).slots());
}

#[test]
fn a_file_of_a_newer_version_is_left_alone() {
    let bucket = Mutex::new(Bucket::default());
    let anna = Computer::new("anna");
    begin(&anna);
    assert_eq!(anna.exchange(&bucket, 1, 1).ended, Ended::Settled);
    let (uid, number) = anna.make("a title", 2);
    assert_eq!(anna.exchange(&bucket, 1, 3).ended, Ended::Settled);
    let name = file::slot_name(WEB, number);
    let newer = String::from_utf8(locked(&bucket).files[&name].0.clone()).unwrap().replacen("\"version\":1", "\"version\":9", 1);
    locked(&bucket).files.insert(name.clone(), (newer.clone().into_bytes(), 5_000));
    assert_eq!(locked(&anna.book).set(uid, TaskCell::Title("mine".into()), NOW), Edit::Done);
    assert_eq!(anna.exchange(&bucket, 1, 4).ended, Ended::Settled);
    assert_eq!(locked(&bucket).files[&name].0, newer.into_bytes());
    assert_eq!(locked(&anna.book).left().collect::<Vec<_>>(), [(number, &Left::Newer(9))]);
    assert_eq!(locked(&anna.book).task(uid).unwrap().facts().title, "mine");
}

#[test]
fn a_task_of_a_folder_that_another_process_has_open_keeps_both_changes() {
    let bucket = Mutex::new(Bucket::default());
    let anna = Computer::new("anna");
    begin(&anna);
    assert_eq!(anna.exchange(&bucket, 1, 1).ended, Ended::Settled);
    let (uid, _) = anna.make("a title", 2);
    locked(&anna.book).save(&anna.disk).unwrap();
    let mut other = opened(&anna.disk, "anna");
    assert_eq!(other.set(uid, TaskCell::Priority(Priority::Low), NOW + 5), Edit::Done);
    other.save(&anna.disk).unwrap();
    assert_eq!(locked(&anna.book).set(uid, TaskCell::Text("text".into()), NOW + 6), Edit::Done);
    locked(&anna.book).save(&anna.disk).unwrap();
    let facts = locked(&anna.book).task(uid).unwrap().facts();
    assert_eq!((facts.priority, facts.text.as_str()), (Priority::Low, "text"));
    assert_eq!(opened(&anna.disk, "anna").task(uid).unwrap().facts(), facts);
}

/// The task is made without a connection, and changed by another process before this one gives it a number.
#[test]
fn a_change_of_another_process_to_a_task_without_a_number_stays() {
    let bucket = Mutex::new(Bucket::default());
    let anna = Computer::new("anna");
    begin(&anna);
    let made = locked(&anna.book).make(vec![TaskCell::Title("a title".into())], NOW, &anna.disk, &mut Roll(2));
    let Made::Task { uid, number: Given::NoneLeft } = made else { panic!("{made:?}") };
    locked(&anna.book).save(&anna.disk).unwrap();
    let mut other = opened(&anna.disk, "anna");
    assert_eq!(other.set(uid, TaskCell::Priority(Priority::Low), NOW + 5), Edit::Done);
    other.save(&anna.disk).unwrap();
    assert_eq!(anna.exchange(&bucket, 1, 3).ended, Ended::Settled);
    assert_eq!(anna.disk.names(&format!("{WEB}/loose/")), Ok(vec![]));
    assert_eq!(opened(&anna.disk, "anna").task(uid).unwrap().facts().priority, Priority::Low);
    assert_eq!(anna.exchange(&bucket, 1, 4).ended, Ended::Settled);
    let ben = Computer::new("ben");
    assert_eq!(ben.exchange(&bucket, 1, 5).ended, Ended::Settled);
    assert_eq!(locked(&ben.book).task(uid).unwrap().facts().priority, Priority::Low);
}

/// The bucket was set back, and this process did not know the task that another one had made under the number.
#[test]
fn a_task_that_only_another_process_knew_gets_a_new_number() {
    let bucket = Mutex::new(Bucket::default());
    let (anna, ben) = (Computer::new("anna"), Computer::new("ben"));
    begin(&anna);
    assert_eq!(anna.exchange(&bucket, 1, 1).ended, Ended::Settled);
    let before = locked(&bucket).clone();
    let mut other = opened(&anna.disk, "anna");
    let made = other.make(vec![TaskCell::Title("of anna".into())], NOW, &anna.disk, &mut Roll(2));
    let Made::Task { uid: first, number: Given::Number(number) } = made else { panic!("{made:?}") };
    other.save(&anna.disk).unwrap();
    *locked(&bucket) = Bucket { logs: Default::default(), next: 1_000, ..before };
    assert_eq!(ben.exchange(&bucket, 1, 4).ended, Ended::Settled);
    let (second, same) = ben.make("of ben", 5);
    assert_eq!(number, same);
    assert_eq!(ben.exchange(&bucket, 1, 6).ended, Ended::Settled);
    assert_eq!(anna.exchange(&bucket, 1, 7).ended, Ended::Settled);
    assert_eq!(anna.exchange(&bucket, 1, 8).ended, Ended::Settled);
    assert_eq!(ben.exchange(&bucket, 1, 9).ended, Ended::Settled);
    for book in [&*locked(&anna.book), &*locked(&ben.book), &opened(&anna.disk, "anna")] {
        assert_eq!(book.task(first).unwrap().facts().title, "of anna");
        assert!(book.number(first).is_some_and(|now| now != number));
        assert_eq!(book.find(number, None), Found::Several(vec![second, first]));
    }
}

/// The only file of a task goes when the one of its number is there, and not when it is on its way.
#[test]
fn a_file_counts_as_saved_when_it_is_written() {
    let bucket = Mutex::new(Bucket::default());
    let anna = Computer::new("anna");
    begin(&anna);
    locked(&anna.book).save(&anna.disk).unwrap();
    let other = Mutex::new(opened(&anna.disk, "anna"));
    let mut book = locked(&anna.book);
    let made = book.make(vec![TaskCell::Title("a title".into())], NOW, &anna.disk, &mut Roll(2));
    let Made::Task { uid, number: Given::NoneLeft } = made else { panic!("{made:?}") };
    book.save(&anna.disk).unwrap();
    // The other process fetches the numbers.
    assert_eq!(exchange(&other, &Link { bucket: &bucket, way: &fine }, &anna.disk, 1, &mut Roll(3)).ended, Ended::Settled);
    let Given::Number(number) = book.give(uid, &anna.disk, &mut Roll(4)) else { panic!("no number") };
    assert!(matches!(book.errand(), Some(Errand::Number { number: written, .. }) if written == number));
    assert!(!book.is_saved());
    assert!(matches!(book.save(&anna.disk), Err(ShelfTrouble::Other(_))));
    assert_eq!(anna.disk.names(&format!("{WEB}/loose/")).unwrap().len(), 1);
    book.undone();
    book.save(&anna.disk).unwrap();
    assert!(book.is_saved());
    assert_eq!(anna.disk.names(&format!("{WEB}/loose/")), Ok(vec![]));
    assert_eq!(opened(&anna.disk, "anna").number(uid), Some(number));
}

#[test]
fn a_file_of_the_folder_from_a_newer_version_is_not_written_over() {
    let bucket = Mutex::new(Bucket::default());
    let anna = Computer::new("anna");
    begin(&anna);
    assert_eq!(anna.exchange(&bucket, 1, 1).ended, Ended::Settled);
    let (uid, number) = anna.make("a title", 2);
    let mut book = locked(&anna.book);
    book.save(&anna.disk).unwrap();
    let name = format!("{WEB}/n/{number}.json");
    let newer = String::from_utf8(anna.disk.load(&name).unwrap().unwrap()).unwrap().replacen("\"version\":1", "\"version\":9", 1);
    locked(&anna.disk.0).files.insert(name.clone(), newer.clone().into_bytes());
    assert_eq!(book.set(uid, TaskCell::Title("mine".into()), NOW), Edit::Done);
    assert!(matches!(book.save(&anna.disk), Err(ShelfTrouble::Other(_))));
    assert!(!book.is_saved());
    assert_eq!(anna.disk.load(&name), Ok(Some(newer.into_bytes())));
}

#[test]
fn a_full_disk_loses_nothing() {
    let anna = Computer::new("anna");
    begin(&anna);
    locked(&anna.disk.0).is_full = true;
    let mut book = locked(&anna.book);
    let made = book.make(vec![TaskCell::Title("a title".into())], NOW, &anna.disk, &mut Roll(1));
    assert!(matches!(made, Made::Task { number: Given::NotSaved(ShelfTrouble::Full), .. }), "{made:?}");
    assert_eq!(book.save(&anna.disk), Err(ShelfTrouble::Full));
    assert!(!book.is_saved());
    locked(&anna.disk.0).is_full = false;
    assert_eq!(book.save(&anna.disk), Ok(()));
    assert_eq!(opened(&anna.disk, "anna").tasks().count(), 1);
}

#[test]
fn what_is_too_long_or_too_much_is_refused() {
    let anna = Computer::new("anna");
    begin(&anna);
    let mut book = locked(&anna.book);
    let long = "ä".repeat(TITLE + 1);
    let made = book.make(vec![TaskCell::Title(long.clone())], NOW, &anna.disk, &mut Roll(1));
    assert_eq!(made, Made::Refused(Edit::TooLong(TITLE)));
    assert_eq!(book.tasks().count(), 0);
    let Made::Task { uid, .. } = book.make(vec![TaskCell::Title("t".into())], NOW, &anna.disk, &mut Roll(1)) else { panic!() };
    assert_eq!(book.set(uid, TaskCell::Title(long[2..].to_owned()), NOW), Edit::Done);
    let label = |n: usize, is| TaskCell::Label { name: format!("{n}"), is };
    for n in 0..LABELS {
        assert_eq!(book.set(uid, label(n, Is::There), NOW), Edit::Done);
    }
    assert_eq!(book.set(uid, label(LABELS, Is::There), NOW), Edit::TooMany(LABELS));
    assert_eq!(book.set(uid, label(0, Is::Gone), NOW), Edit::Done);
    assert_eq!(book.set(uid, label(LABELS, Is::There), NOW), Edit::Done);
    assert_eq!(book.set(Uid(1), TaskCell::Title("t".into()), NOW), Edit::NotThere);
}

#[test]
fn a_board_has_only_so_many_columns() {
    let anna = Computer::new("anna");
    begin(&anna);
    let mut book = locked(&anna.book);
    let column = |n: usize, set| ProjectCell::Column { id: Uid(n as u128 + 1), set };
    for n in 0..COLUMNS {
        assert_eq!(book.set_project(column(n, ColumnCell::Name(format!("{n}"))), NOW), Edit::Done);
    }
    assert_eq!(book.set_project(column(COLUMNS, ColumnCell::Name("x".into())), NOW), Edit::TooMany(COLUMNS));
    // One that is there can be changed all the same, and one that goes away makes room.
    assert_eq!(book.set_project(column(0, ColumnCell::Name("first".into())), NOW), Edit::Done);
    assert_eq!(book.set_project(column(0, ColumnCell::Is(Is::Gone)), NOW), Edit::Done);
    assert_eq!(book.set_project(column(COLUMNS, ColumnCell::Name("x".into())), NOW), Edit::Done);
    let sprint = |n: usize| ProjectCell::Sprint { id: Uid(n as u128), set: SprintCell::Name(format!("{n}")) };
    for n in 0..SPRINTS {
        book.put_project(sprint(n), NOW);
    }
    assert_eq!(book.set_project(sprint(SPRINTS), NOW), Edit::TooMany(SPRINTS));
}

#[test]
fn a_project_with_a_name_that_is_too_long_is_not_begun() {
    let anna = Computer::new("anna");
    let mut book = locked(&anna.book);
    let long = ProjectCell::Name("ä".repeat(NAME + 1));
    assert_eq!(book.begin(Key::read("WEB").unwrap(), vec![long], NOW), Edit::TooLong(NAME));
    assert!(book.project().is_none());
}
