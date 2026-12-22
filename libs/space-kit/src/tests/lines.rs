//! Whose lines of a log count: the state each one names, and what its member could do in it.

use super::*;
use crate::log::{
    log_test::{forge, forge_as_of},
    Line,
};

/// An owner with a space, and Anna, who writes in it.
fn two(dir: &TempDir) -> (Service, Space, Service) {
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    (owner, space, anna)
}

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

fn folder_of(space: &Space) -> String {
    let last = azul_storage::ops::list_all(space.bucket.as_ref(), "l/").unwrap().last().unwrap().key.clone();
    last.rsplit_once('/').unwrap().0.trim_start_matches("l/").to_string()
}

#[test]
fn a_line_names_its_writer_by_an_id_that_is_never_given_again() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let hers = anna.space("books", false).unwrap();
    hers.log("web").unwrap().append("of the first anna").unwrap();
    let first = owner.members().unwrap().into_iter().find(|member| member.name == "anna").unwrap();
    owner.remove_member("anna", false).unwrap();
    let again = Computer::new(dir.path(), "other-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    space.grant("anna", Role::Manager).unwrap();
    again.space("books", false).unwrap().log("web").unwrap().append("of the second anna").unwrap();
    let lines = space.log("web").unwrap().read(1, 10).unwrap();
    assert_eq!((lines[0].by.as_str(), lines[1].by.as_str()), ("anna", "anna"));
    assert_eq!((lines[0].member.as_str(), lines[0].role, &lines[0].device), (first.id.as_str(), Some(Role::Editor), &first.devices[0]));
    let second = space.members().unwrap().into_iter().find(|member| member.name == "anna").unwrap();
    assert_eq!((lines[1].member.as_str(), lines[1].role), (second.id.as_str(), Some(Role::Manager)));
    assert_ne!(first.id, second.id);
}

/// She has the key of the space, because she reads. A changed program signs a line all the same.
#[test]
fn a_line_of_somebody_who_only_reads_does_not_count() {
    let dir = folder();
    let (_owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    space.grant("anna", Role::Viewer).unwrap();
    forge(&mine, &anna, 1, &folder_of(&space));
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"]);
    assert_eq!(mine.append("two").unwrap(), 3, "its number stays empty");
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two"]);
    assert_eq!(texts(&mine.read(2, 10).unwrap()), ["two"], "read from the middle");
}

/// The role ended, and the key did not change: she goes on reading. She signs a line as of before. It is taken for one from before until the log
/// has a line from after it.
#[test]
fn a_line_as_of_before_counts_until_the_log_has_one_from_after() {
    let dir = folder();
    let (_owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    assert!(mine.is_settled().unwrap());
    let before = space.moment().unwrap();
    space.grant("anna", Role::Viewer).unwrap();
    assert!(!mine.is_settled().unwrap());
    forge_as_of(&mine, &anna, 1, &before);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "hostile"], "nobody can tell it from one that was late");
    mine.append("seen").unwrap();
    assert!(mine.is_settled().unwrap());
    forge_as_of(&mine, &anna, 1, &before);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "hostile", "seen"]);
    assert_eq!(texts(&mine.read(4, 10).unwrap()), Vec::<&str>::new());
}

/// Whoever is removed from the account, or whose device is.
#[test]
fn a_removed_device_signs_nothing_that_counts_after_the_next_line() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let before = space.moment().unwrap();
    owner.remove_member("anna", false).unwrap();
    assert!(!mine.is_settled().unwrap());
    mine.append("seen").unwrap();
    assert!(mine.is_settled().unwrap());
    let now = space.moment().unwrap();
    for (epoch, as_of) in [(1, before), (2, now), (2, crate::space::Moment { people: before.people, people_head: before.people_head, ..now })] {
        forge_as_of(&mine, &anna, epoch, &as_of);
    }
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "seen"]);
}

/// Wrong hashes and numbers that no log has. Every reader passes over such a line, now and later.
#[test]
fn a_line_that_names_a_state_that_never_was_does_not_count_and_holds_nobody_up() {
    let dir = folder();
    let (_owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let now = space.moment().unwrap();
    let wrong = [
        crate::space::Moment { chain_head: now.people_head, ..now },
        crate::space::Moment { people_head: now.chain_head, ..now },
        crate::space::Moment { chain: 0, people: 0, ..now },
        crate::space::Moment { chain: u64::MAX, people: u64::MAX, ..now },
    ];
    for as_of in wrong {
        forge_as_of(&mine, &anna, 1, &as_of);
    }
    mine.append("two").unwrap();
    // The chain grows past what she named: her lines are no better for it.
    for role in [Role::Manager, Role::Editor, Role::Manager, Role::Editor] {
        space.grant("anna", role).unwrap();
    }
    anna.space("books", false).unwrap().log("web").unwrap().append("three").unwrap();
    assert_eq!(texts(&mine.read(1, 20).unwrap()), ["one", "two", "three"]);
    assert_eq!(texts(&mine.read(6, 20).unwrap()), ["two", "three"]);
}

/// She signs the next entry of the people log, keeps it back, and names it in a line: nobody else knows its hash. If the others read over that line it
/// would count later, for some. So nobody does, and the next line of a manager takes its place.
#[test]
fn a_line_that_names_a_state_to_come_stops_the_readers_until_a_manager_writes() {
    let dir = folder();
    let (_owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let now = space.moment().unwrap();
    let people = anna.inner.people().unwrap().clone();
    // her entry, as it will be on the drive one day: nobody looks while it is there now
    let drive = ServiceFolder::new(dir.path());
    let own = hex_of(&anna);
    let what = crate::people::PeopleOp::Invite { invite: crate::keys::SecretKeys::generate().unwrap().public, member: own, name: None, until: crate::util::now() + 60, with_keys: false };
    crate::people::people_test::append_at(&drive, &people, &anna.inner.me.keys, crate::util::now(), what);
    let key = format!("people/{:012}.json", people.next);
    let entry = Drive::get(&drive, &key).unwrap();
    let mut after = people.clone();
    after.refresh(&drive).unwrap();
    Drive::delete(&drive, &key).unwrap();
    let to_come = crate::space::Moment { people: after.next, people_head: after.head, ..now };
    forge_as_of(&mine, &anna, 1, &to_come);
    assert!(matches!(mine.read(1, 10), Err(DriveError::Corrupt { .. })));
    assert!(matches!(anna.space("books", false).unwrap().log("web").unwrap().append("mine"), Err(DriveError::Corrupt { .. })), "no manager");
    assert_eq!(mine.append("two").unwrap(), 2, "it takes the place of her line");
    mine.append("three").unwrap();
    Drive::put(&drive, &key, &entry).unwrap();
    mine.append("four").unwrap();
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two", "three", "four"]);
}

/// The id of the member that `service` is.
fn hex_of(service: &Service) -> String {
    crate::util::hex(service.inner.me.member.as_bytes())
}

/// She is out and names the state of today: the line itself does not count, and from then on neither do lines as of before. For a reader from the
/// first line as for one that begins in the middle and for one that starts fresh.
#[test]
fn a_removed_member_that_names_today_closes_the_log_for_herself() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let before = space.moment().unwrap();
    owner.remove_member("anna", false).unwrap();
    let now = space.moment().unwrap();
    forge_as_of(&mine, &anna, 1, &now);
    assert!(mine.is_settled().unwrap());
    for _ in 0..3 {
        forge_as_of(&mine, &anna, 1, &before);
    }
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"]);
    assert!(mine.read(3, 10).unwrap().is_empty());
    let ben = Computer::new(dir.path(), "ben-pc").join(&owner.invite_member("ben").unwrap()).unwrap();
    space.grant("ben", Role::Editor).unwrap();
    let his = ben.space("books", false).unwrap();
    assert!(his.log("web").unwrap().read(4, 10).unwrap().is_empty());
    assert_eq!(his.log("web").unwrap().append("two").unwrap(), 6);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two"]);
}

/// Whoever may write loses no line because another line names more than he knew.
#[test]
fn a_line_that_names_an_older_state_counts_while_its_writer_may_write() {
    let dir = folder();
    let (_owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let before = space.moment().unwrap();
    for role in [Role::Manager, Role::Editor] {
        space.grant("anna", role).unwrap();
    }
    mine.append("two").unwrap();
    forge_as_of(&mine, &anna, 1, &before);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two", "hostile"]);
}

/// Anybody who can write into the folder, also without a key.
#[test]
fn bytes_that_nobody_signed_are_passed_over_wherever_they_lie() {
    let dir = folder();
    let (_owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    for text in ["one", "two", "three"] {
        mine.append(text).unwrap();
    }
    let line = |number: u64| format!("l/{}/{number:012}.rec", folder_of(&space));
    let first = space.bucket.get(&line(1)).unwrap();
    space.bucket.put(&line(4), b"no line").unwrap();
    // a line of this log at another number, and far behind the end
    space.bucket.put(&line(7), &first).unwrap();
    space.bucket.put(&line(4_096), b"{}").unwrap();
    assert_eq!(texts(&mine.read(1, 20).unwrap()), ["one", "two", "three"]);
    let hers = anna.space("books", false).unwrap();
    for (number, text) in [(5, "four"), (6, "five"), (8, "six")] {
        assert_eq!(hers.log("web").unwrap().append(text).unwrap(), number);
    }
    assert_eq!(texts(&mine.read(1, 20).unwrap()), ["one", "two", "three", "four", "five", "six"]);
    assert_eq!(texts(&mine.read(6, 20).unwrap()), ["five", "six"]);
}

/// The service, or anybody who can write into the folder, takes the last lines away, one from the middle, or puts another one in its place.
#[test]
fn a_log_that_lost_a_line_is_refused_by_whoever_saw_it() {
    for what in ["the last", "the middle", "another in its place"] {
        let dir = folder();
        let (_owner, space, _anna) = two(&dir);
        let mine = space.log("web").unwrap();
        for text in ["one", "two", "three", "four"] {
            mine.append(text).unwrap();
        }
        assert_eq!(mine.read(1, 10).unwrap().len(), 4);
        let line = |number: u64| format!("l/{}/{number:012}.rec", folder_of(&space));
        match what {
            "the last" => space.bucket.delete(&line(4)).unwrap(),
            "the middle" => space.bucket.delete(&line(2)).unwrap(),
            _ => space.bucket.put(&line(4), &space.bucket.get(&line(3)).unwrap()).unwrap(),
        }
        if what == "the middle" {
            assert!(mine.append("five").is_err(), "{what}");
            assert!(mine.read(1, 10).is_err(), "{what}");
        } else {
            assert!(mine.read(1, 10).is_err() && mine.append("five").is_err() && mine.is_settled().is_err(), "{what}");
        }
    }
}
