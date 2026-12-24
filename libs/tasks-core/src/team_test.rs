use super::*;
use crate::{
    book::{Edit, Event, Made},
    fakes_test::{fine, Bucket, Disk, Link as Way, Roll},
    exchange::Ended,
    ids::Far,
    numbers::Given,
    task::{TaskCell, Words},
};

const NOW: u64 = 1_766_500_000_000;

fn group() -> GroupId {
    GroupId("shop".into())
}

fn person(id: &str) -> Person {
    Person::Member(id.to_owned())
}

/// A person at a computer.
struct Desk {
    me: Person,
    disk: Disk,
    holding: Holding,
    dice: Roll,
}

impl Desk {
    fn new(who: &str) -> Desk {
        Desk { me: person(who), disk: Disk::default(), holding: Holding::new(), dice: Roll(who.len() as u64 * 7919) }
    }

    fn create(&mut self, key: &str) -> ProjectId {
        let columns = vec![("To do".to_owned(), Stage::Open), ("Done".to_owned(), Stage::Done)];
        let new = New { group: group(), key: Key::read(key).unwrap(), name: format!("Project {key}"), columns };
        let (id, held) = create(&new, &self.me, NOW, &self.disk, &mut self.dice).unwrap();
        self.holding.insert(id, held);
        id
    }

    fn round(&mut self, bucket: &Mutex<Bucket>) {
        let ground = Way { bucket, way: &fine };
        let round = round(&group(), &self.holding, &ground, &self.disk, &self.me, 1, NOW, &mut self.dice);
        assert_eq!((&round.unread, &round.trouble), (&Vec::new(), &None));
        for exchanged in round.exchanged.values() {
            assert_eq!((&exchanged.ended, &exchanged.unsaved), (&Ended::Settled, &None));
        }
        self.holding.extend(round.new);
    }

    fn make(&mut self, project: ProjectId, title: &str) -> Uid {
        let mut book = lock(&self.holding[&project].book);
        match book.make(vec![TaskCell::Title(title.into())], NOW, &self.disk, &mut self.dice) {
            Made::Task { uid, .. } => uid,
            Made::Refused(why) => panic!("{why:?}"),
        }
    }

    fn address(&self, project: ProjectId, uid: Uid) -> Address {
        lock(&self.holding[&project].book).address(uid).unwrap()
    }
}

#[test]
fn a_project_that_one_makes_is_found_by_the_other_and_after_a_restart() {
    let bucket = Mutex::new(Bucket::default());
    let (mut anna, mut bernd) = (Desk::new("anna"), Desk::new("bernd"));
    let web = anna.create("WEB");
    let first = anna.make(web, "first");
    anna.round(&bucket);
    bernd.round(&bucket);
    let address = bernd.address(web, first);
    assert_eq!(address.to_string(), "WEB-1");
    assert_eq!(lock(&bernd.holding[&web].book).project().unwrap().facts().columns.len(), 2);
    let (again, unread) = open_all(&bernd.me, &bernd.disk, &mut bernd.dice);
    assert_eq!(unread, []);
    assert_eq!(again.keys().collect::<Vec<_>>(), [&web]);
    assert_eq!(again[&web].group, group());
    assert_eq!(find(&address, &again), Leads::Task(web, first));
}

#[test]
fn an_id_that_two_projects_have_leads_to_both_and_a_link_to_one() {
    let bucket = Mutex::new(Bucket::default());
    let mut anna = Desk::new("anna");
    let (one, two) = (anna.create("WEB"), anna.create("WEB"));
    let (a, b) = (anna.make(one, "a"), anna.make(two, "b"));
    anna.round(&bucket);
    let mut both = vec![(one, a), (two, b)];
    both.sort_unstable();
    assert_eq!(lead(" web-1 ", &anna.holding), Some(Leads::Several(both)));
    let link = Link { to: Far { project: two, address: anna.address(two, b) }, tag: Some(b.tag()) };
    assert_eq!(lead(&link.to_string(), &anna.holding), Some(Leads::Task(two, b)));
    let other = Link { tag: Some(Tag(b.tag().0 ^ 1)), ..link };
    assert_eq!(follow(&other, &anna.holding), Leads::NotThatOne(vec![(two, b)]));
    assert_eq!(lead("WEB-99", &anna.holding), Some(Leads::NotKnown));
    assert_eq!(lead("wash the car", &anna.holding), None);
    let away = Link { to: Far { project: ProjectId(5), address: Address::read("X1-1").unwrap() }, tag: None };
    assert_eq!(follow(&away, &anna.holding), Leads::NoProject(ProjectId(5)));
}

#[test]
fn the_old_id_of_a_task_that_was_moved_leads_to_where_it_is_now() {
    let bucket = Mutex::new(Bucket::default());
    let (mut anna, mut bernd) = (Desk::new("anna"), Desk::new("bernd"));
    let (web, app) = (anna.create("WEB"), anna.create("APP"));
    let task = anna.make(web, "a");
    anna.round(&bucket);
    let old = anna.address(web, task);
    {
        let (from, to) = (&anna.holding[&web].book, &anna.holding[&app].book);
        let moved = moving::relocate((&mut lock(from), &mut lock(to)), task, Vec::new(), NOW, &anna.disk, &mut Roll(3));
        assert!(matches!(moved, moving::Moved::To(_)), "{moved:?}");
    }
    assert_eq!(find(&old, &anna.holding), Leads::Task(app, task));
    anna.round(&bucket);
    bernd.round(&bucket);
    assert_eq!(find(&old, &bernd.holding), Leads::Task(app, task));
}

#[test]
fn whoever_gets_a_task_or_is_named_in_a_comment_is_told_once() {
    let bucket = Mutex::new(Bucket::default());
    let (mut anna, mut bernd) = (Desk::new("anna"), Desk::new("bernd"));
    let web = anna.create("WEB");
    let task = anna.make(web, "a");
    let say = |desk: &mut Desk, text: &str| {
        let edit = lock(&desk.holding[&web].book).say(task, text.into(), NOW + 1, &mut desk.dice);
        assert_eq!(edit, Edit::Done);
    };
    say(&mut anna, "before bernd was here, @{bernd}");
    anna.round(&bucket);
    bernd.round(&bucket);
    let events = |desk: &Desk| lock(&desk.holding[&web].book).take_events();
    assert_eq!(events(&bernd), [], "what happened before he came is no news");
    assert_eq!(lock(&anna.holding[&web].book).set(task, TaskCell::Assignee(Some(person("bernd"))), NOW + 2), Edit::Done);
    say(&mut anna, "please look, @{bernd}");
    say(&mut anna, "nobody is named here");
    anna.round(&bucket);
    bernd.round(&bucket);
    let told = events(&bernd);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[0], Event::Assigned { task, by: person("anna") });
    let Event::Mentioned { comment, .. } = &told[1] else { panic!("{told:?}") };
    let text = lock(&bernd.holding[&web].book).task(task).unwrap().facts().comments;
    assert_eq!(text.iter().find(|one| one.id == *comment).unwrap().text, "please look, @{bernd}");
    // Nobody is told of what he did himself, and nobody twice.
    say(&mut bernd, "I am on it, @{bernd}");
    bernd.round(&bucket);
    anna.round(&bucket);
    bernd.round(&bucket);
    assert_eq!((events(&anna), events(&bernd)), (Vec::new(), Vec::new()));
    let deleted = TaskCell::Comment { id: *comment, by: person("anna"), made: lock(&anna.holding[&web].book).task(task).unwrap().born.at, words: Words::Deleted };
    assert_eq!(lock(&anna.holding[&web].book).set(task, deleted, NOW + 3), Edit::Done);
}

#[test]
fn a_task_of_a_new_project_has_no_number_before_the_drive_was_reached() {
    let mut anna = Desk::new("anna");
    let web = anna.create("WEB");
    let made = lock(&anna.holding[&web].book).make(Vec::new(), NOW, &anna.disk, &mut Roll(9));
    assert!(matches!(made, Made::Task { number: Given::NoneLeft, .. }), "{made:?}");
}
