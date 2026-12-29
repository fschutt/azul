//! Whose lines of a log count: the state each one names, and what its member could do in it. And a log that somebody damages.

use super::*;
use crate::{
    log::{
        log_test::{call_gone, forge, forge_as_of, forge_loose, key, put_line, put_line_of_another_history},
        Line,
    },
    space::Moment,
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

/// A device of the owner that has read nothing yet.
fn fresh(dir: &TempDir, owner: &Service) -> Space {
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    phone.space("books", false).unwrap()
}

fn damaged<T: std::fmt::Debug>(result: Result<T>) {
    assert!(matches!(result, Err(DriveError::Corrupt { .. })), "{result:?}");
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
    assert_eq!((lines[0].member.as_str(), lines[0].role, lines[0].rank, &lines[0].device), (first.id.as_str(), Some(Role::Editor), Some(Rank::Member), &first.devices[0]));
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
    forge(&mine, &anna, 1);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"]);
    mine.append("two").unwrap();
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two"]);
    assert_eq!(texts(&mine.read(2, 10).unwrap()), ["two"], "read from the middle");
}

/// Whoever ends a role, or takes a rank, a device or a member away, closes every log of the space: what is signed as of before does not count from then
/// on, for whoever has read the log and for whoever reads it for the first time.
#[test]
fn whoever_lost_a_right_signs_nothing_that_counts_as_of_before() {
    for what in ["role", "less of a role", "member", "device", "lockdown"] {
        let dir = folder();
        let (owner, space, anna) = two(&dir);
        let mine = space.log("web").unwrap();
        mine.append("one").unwrap();
        let phone = Computer::new(dir.path(), "anna-phone").join(&anna.invite_device().unwrap()).unwrap();
        let before = space.moment().unwrap();
        match what {
            "role" => assert!(!space.revoke("anna").unwrap()),
            "less of a role" => space.grant("anna", Role::Viewer).unwrap(),
            "member" => assert!(owner.remove_member("anna", false).unwrap().is_empty()),
            "device" => assert!(owner.remove_device(&anna.info().unwrap().device, false).unwrap().is_empty()),
            _ => {
                owner.set_recovery_code(&Service::new_recovery_code().unwrap(), None).unwrap();
                owner.lockdown().unwrap();
            }
        }
        assert!(mine.is_settled().unwrap(), "{what}");
        let now = space.moment().unwrap();
        for (epoch, as_of) in [(1, before), (1, now), (1, Moment { people: before.people, people_head: before.people_head, ..now })] {
            forge_as_of(&mine, &anna, epoch, &as_of);
        }
        assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"], "{what}");
        mine.append("two").unwrap();
        assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two"], "{what}");
        if what == "device" {
            let hers = phone.space("books", false).unwrap();
            hers.log("web").unwrap().append("three").unwrap();
            assert_eq!(texts(&hers.log("web").unwrap().read(1, 10).unwrap()), ["one", "two", "three"]);
        } else if what != "lockdown" {
            assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one", "two"], "{what}");
        }
    }
}

/// An administrator who is in no space removes a member who writes in one. Until a manager opens the space nobody can tell what was signed after the
/// removal. The manager closes the log by opening it, whatever he does there.
#[test]
fn the_next_manager_who_opens_a_space_closes_its_logs() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let carla = Computer::new(dir.path(), "carla-pc").join(&owner.invite_member("carla").unwrap()).unwrap();
    owner.set_rank("carla", Rank::Administrator).unwrap();
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let before = space.moment().unwrap();
    assert_eq!(carla.remove_member("anna", true).unwrap(), ["books"]);
    assert!(!mine.is_settled().unwrap());
    space.drive().unwrap();
    assert!(mine.is_settled().unwrap());
    forge_as_of(&mine, &anna, 1, &before);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"]);
}

/// A log that nobody has written in yet: whoever is out does not begin it.
#[test]
fn a_removed_member_begins_no_log() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    anna.space("books", false).unwrap().log("web").unwrap().append("one").unwrap();
    let before = space.moment().unwrap();
    owner.remove_member("anna", false).unwrap();
    let rules = space.log("rules").unwrap();
    forge_as_of(&rules, &anna, 1, &before);
    assert!(rules.read(1, 10).unwrap().is_empty());
    assert!(rules.is_settled().unwrap());
    rules.append("mine").unwrap();
    assert_eq!(texts(&rules.read(1, 10).unwrap()), ["mine"]);
    assert_eq!(texts(&fresh(&dir, &owner).log("rules").unwrap().read(1, 10).unwrap()), ["mine"]);
}

/// Numbers that no log has: every reader passes over such a line. Wrong hashes: they say nothing, and she may write here.
#[test]
fn a_line_that_names_a_state_that_never_was_moves_nothing_and_holds_nobody_up() {
    let dir = folder();
    let (_owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let now = space.moment().unwrap();
    for as_of in [Moment { chain: 0, people: 0, ..now }, Moment { chain: u64::MAX, people: u64::MAX, ..now }] {
        forge_as_of(&mine, &anna, 1, &as_of);
    }
    assert_eq!(texts(&mine.read(1, 20).unwrap()), ["one"]);
    mine.append("two").unwrap();
    for as_of in [Moment { chain_head: now.people_head, ..now }, Moment { people_head: now.chain_head, ..now }] {
        forge_as_of(&mine, &anna, 1, &as_of);
    }
    assert_eq!(texts(&mine.read(1, 20).unwrap()), ["one", "two", "hostile", "hostile"]);
    // From when she only reads nothing of that counts.
    space.grant("anna", Role::Viewer).unwrap();
    for as_of in [now, Moment { chain_head: now.people_head, ..now }, Moment { people_head: now.chain_head, ..now }] {
        forge_as_of(&mine, &anna, 1, &as_of);
    }
    assert_eq!(texts(&mine.read(1, 20).unwrap()), ["one", "two", "hostile", "hostile"]);
}

/// Anna signs entries of the people log that let a new computer of hers in, keeps them back, and signs a line with that computer. Nobody knows who
/// signed it. If the others read over that line it would count later, and take away what others wrote meanwhile. So the log ends before it, and the
/// next one who writes takes the place where her entries would have been.
#[test]
fn a_line_that_names_a_state_to_come_never_comes_to_life() {
    let dir = folder();
    let (annas_pc, owner_pc) = (Computer::new(dir.path(), "anna-pc"), Computer::new(dir.path(), "owner"));
    let owner = owner_pc.connect().unwrap();
    let space = owner.space("books", true).unwrap();
    annas_pc.join(&owner.invite_member("anna").unwrap()).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    // She does it in a copy of the folder.
    let elsewhere = folder();
    copy_tree(dir.path(), elsewhere.path());
    let code = annas_pc.at_copy(elsewhere.path()).connect().unwrap().invite_device().unwrap();
    let hidden = Computer { service: annas_pc.service.clone(), ..Computer::new(elsewhere.path(), "hidden") }.join(&code).unwrap();
    let people = owner.inner.people().unwrap().next;
    let after = hidden.inner.people().unwrap().clone();
    assert_eq!(after.next, people + 2);
    let to_come = Moment { people: after.next, people_head: after.head, ..space.moment().unwrap() };
    forge_as_of(&mine, &hidden, 1, &to_come);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"]);
    mine.append("two").unwrap();
    mine.append("three").unwrap();
    // Now she brings them out: the first place is taken, and she writes over it.
    let drive = ServiceFolder::new(dir.path());
    let at = |number: u64| format!("people/{number:012}.json");
    let from = |number: u64| std::fs::read(elsewhere.path().join(at(number))).unwrap();
    assert!(!crate::util::create(&drive, &at(people), &from(people)).unwrap());
    for number in [people, people + 1] {
        Drive::put(&drive, &at(number), &from(number)).unwrap();
    }
    mine.append("four").unwrap();
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two", "three", "four"]);
    // The owner's computer puts the right list back, and the others take it, whatever they have read meanwhile.
    owner_pc.connect().unwrap();
    for space in [annas_pc.connect().unwrap().space("books", false).unwrap(), fresh(&dir, &owner)] {
        assert_eq!(texts(&space.log("web").unwrap().read(1, 10).unwrap()), ["one", "two", "three", "four"]);
    }
}

/// The same with her own computer, which everybody knows. Perhaps the list was cut, and the entry that is gone put somebody out: nobody decides that
/// by himself. The one who pretends it is removed, and the log goes on.
#[test]
fn a_line_of_somebody_known_that_names_what_is_not_there_waits_until_that_is_clear() {
    for what in ["people", "chain"] {
        let dir = folder();
        let (owner, space, anna) = two(&dir);
        let mine = space.log("web").unwrap();
        mine.append("one").unwrap();
        let now = space.moment().unwrap();
        let wrong = if what == "people" { Moment { people: now.people + 1, ..now } } else { Moment { chain: now.chain + 1, ..now } };
        forge_as_of(&mine, &anna, 1, &wrong);
        damaged(mine.read(1, 10));
        damaged(mine.append("two"));
        assert!(space.drive().unwrap().put("a.txt", b"x").is_ok(), "the space goes on");
        owner.remove_member("anna", true).unwrap();
        mine.append("two").unwrap();
        // She could write when she signed it, and the state that it names says nothing.
        assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "hostile", "two"], "{what}");
        assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one", "hostile", "two"], "{what}");
    }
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
    let (owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    for text in ["one", "two", "three"] {
        mine.append(text).unwrap();
    }
    let first = space.bucket.get(&key(&mine, 1)).unwrap();
    space.bucket.put(&key(&mine, 4), b"no line").unwrap();
    // a file that nobody reads whole, a line of this log at another number, one far behind the end, and names that are no number of a line
    space.bucket.put(&key(&mine, 5), &vec![b' '; 300 << 10]).unwrap();
    space.bucket.put(&key(&mine, 8), &first).unwrap();
    space.bucket.put(&key(&mine, 4_096), b"{}").unwrap();
    let folder = key(&mine, 1).rsplit_once('/').unwrap().0.to_string();
    for name in ["6.rec", "+6.rec", "0006.rec", "6", "x.rec"] {
        space.bucket.put(&format!("{folder}/{name}"), &first).unwrap();
    }
    assert_eq!(texts(&mine.read(1, 20).unwrap()), ["one", "two", "three"]);
    let hers = anna.space("books", false).unwrap();
    for (number, text) in [(6, "four"), (7, "five"), (9, "six")] {
        assert_eq!(hers.log("web").unwrap().append(text).unwrap(), number);
    }
    for space in [&space, &hers, &fresh(&dir, &owner)] {
        let log = space.log("web").unwrap();
        assert_eq!(texts(&log.read(1, 20).unwrap()), ["one", "two", "three", "four", "five", "six"]);
        assert_eq!(texts(&log.read(7, 20).unwrap()), ["five", "six"]);
        assert_eq!(log.mark(9).unwrap(), mine.mark(9).unwrap());
    }
}

/// Bytes that nobody signed name nothing before them. The line behind them does, so whoever takes out what lies before them is seen, and mended.
#[test]
fn nobody_cuts_a_log_at_a_place_that_nobody_signed() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let before = space.moment().unwrap();
    mine.append("ben is out").unwrap();
    space.bucket.put(&key(&mine, 3), b"x").unwrap();
    mine.append("three").unwrap();
    let real = space.bucket.get(&key(&mine, 2)).unwrap();
    let prev = mine.mark(1).unwrap().unwrap();
    for what in ["bytes", "a line of hers"] {
        if what == "bytes" {
            space.bucket.put(&key(&mine, 2), b"y").unwrap();
        } else {
            put_line(&mine, &anna, 1, &before, 2, &prev, "hers");
        }
        damaged(fresh(&dir, &owner).log("web").unwrap().read(1, 10));
        // This device has read the line. It looks over the log once in each run.
        assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "ben is out", "three"], "{what}");
        let again = owner.space("books", false).unwrap();
        assert_eq!(texts(&again.log("web").unwrap().read(1, 10).unwrap()), ["one", "ben is out", "three"], "{what}");
        assert_eq!(space.bucket.get(&key(&mine, 2)).unwrap(), real, "{what}");
        assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one", "ben is out", "three"], "{what}");
    }
}

/// The service, or anybody who can write into the folder, takes lines away. Whoever has read them puts them back; whoever has not is not told that the
/// log ends there while a later line is left.
#[test]
fn lines_that_are_gone_are_put_back_by_whoever_has_read_them() {
    for gone in [&[4][..], &[2], &[2, 3], &[3, 4], &[1], &[1, 2, 3, 4]] {
        let dir = folder();
        let (owner, space, anna) = two(&dir);
        let mine = space.log("web").unwrap();
        for text in ["one", "two", "three", "four"] {
            mine.append(text).unwrap();
        }
        gone.iter().for_each(|number| space.bucket.delete(&key(&mine, *number)).unwrap());
        if !gone.contains(&4) {
            let hers = anna.space("books", false).unwrap();
            let log = hers.log("web").unwrap();
            damaged(log.read(1, 10));
            damaged(log.append("five"));
            damaged(log.is_settled());
        }
        let again = owner.space("books", false).unwrap();
        assert_eq!(texts(&again.log("web").unwrap().read(1, 10).unwrap()), ["one", "two", "three", "four"], "{gone:?}");
        assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one", "two", "three", "four"], "{gone:?}");
        assert_eq!(anna.space("books", false).unwrap().log("web").unwrap().append("five").unwrap(), 5, "{gone:?}");
    }
}

/// Whoever is out puts a line of before in the place of the last one, the one that closed the log for him. Those who have read the log put it right.
#[test]
fn whoever_is_out_does_not_open_a_log_again() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let (before, prev) = (space.moment().unwrap(), mine.mark(1).unwrap().unwrap());
    owner.remove_member("anna", false).unwrap();
    assert_eq!(mine.end().unwrap(), 2);
    let real = space.bucket.get(&key(&mine, 2)).unwrap();
    put_line(&mine, &anna, 1, &before, 2, &prev, "hers");
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"]);
    assert_eq!(space.bucket.get(&key(&mine, 2)).unwrap(), real);
    assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one"]);
}

/// A program that only writes remembers its lines, too.
#[test]
fn a_device_that_only_writes_puts_back_what_it_wrote() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let space = pc.connect().unwrap().space("books", true).unwrap();
    let mine = space.log("web").unwrap();
    for text in ["one", "two"] {
        mine.append(text).unwrap();
    }
    space.bucket.delete(&key(&mine, 2)).unwrap();
    let again = pc.connect().unwrap().space("books", false).unwrap();
    assert_eq!(again.log("web").unwrap().append("three").unwrap(), 3);
    assert_eq!(texts(&again.log("web").unwrap().read(1, 10).unwrap()), ["one", "two", "three"]);
}

/// A line is gone from the drive. An owner lets the log go on without it, for everybody, and the audit names it. The computer that wrote it still has it, and
/// writes it once more.
#[test]
fn an_owner_lets_a_log_go_on_that_has_lost_a_line_for_good() {
    let dir = folder();
    let owner_pc = Computer::new(dir.path(), "owner");
    let owner = owner_pc.connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    space.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    for text in ["one", "two", "three", "four"] {
        hers.log("web").unwrap().append(text).unwrap();
    }
    let log = space.log("web").unwrap();
    space.bucket.delete(&key(&log, 2)).unwrap();
    damaged(log.read(1, 10));
    denied(hers.log("web").unwrap().accept());
    assert_eq!(log.accept().unwrap(), 4);
    assert_eq!(texts(&log.read(1, 10).unwrap()), ["one", "three", "four"]);
    assert_eq!(log.append("five").unwrap(), 5);
    let audit = space.audit().unwrap();
    assert!(audit.iter().any(|line| line.text == "let a log go on up to the line 4, without these lines: 2"), "{audit:?}");
    assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one", "three", "four", "five"]);
    let all = ["one", "three", "four", "five", "two"];
    for _ in 0..2 {
        assert_eq!(texts(&anna.space("books", false).unwrap().log("web").unwrap().read(1, 10).unwrap()), all, "once, and not again");
    }
    // Whatever comes to lie there later does not count, and stops nobody.
    space.bucket.put(&key(&log, 2), b"x").unwrap();
    assert_eq!(texts(&fresh_named(&dir, &owner, "tablet").log("web").unwrap().read(1, 10).unwrap()), all);
}

/// A changed program of an owner says that a line is gone which lies there and which everybody has read. The audit names the line, and its writer says it again.
#[test]
fn a_line_that_an_owner_calls_gone_is_named_and_written_again() {
    let dir = folder();
    let (_, space, anna) = two(&dir);
    let (mine, books) = (space.log("web").unwrap(), anna.space("books", false).unwrap());
    let hers = books.log("web").unwrap();
    mine.append("one").unwrap();
    for text in ["two", "three"] {
        hers.append(text).unwrap();
    }
    mine.append("four").unwrap();
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "two", "three", "four"]);
    call_gone(&mine, (2, 3));
    assert!(space.audit().unwrap().iter().any(|line| line.text == "let a log go on up to the line 4, without these lines: 2 to 3"));
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "four"]);
    assert_eq!(texts(&hers.read(1, 10).unwrap()), ["one", "four", "two", "three"]);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "four", "two", "three"]);
}

fn fresh_named(dir: &TempDir, owner: &Service, name: &'static str) -> Space {
    Computer::new(dir.path(), name).join(&owner.invite_device().unwrap()).unwrap().space("books", false).unwrap()
}

/// Lines that do not follow what lies before them, of somebody who writes here: one that has read the log knows that nothing was exchanged. Another one
/// cannot know it until a line follows, or whoever signed them is out.
#[test]
fn whoever_signs_lines_that_do_not_follow_is_taken_out_and_the_log_goes_on() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    forge_loose(&mine, &anna, 1);
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one"]);
    assert_eq!(mine.append("two").unwrap(), 3);
    let lines = mine.read(1, 10).unwrap();
    assert!(lines.iter().all(|line| mine.mark(line.number).unwrap() == Some(line.mark.clone())));
    assert_eq!(mine.held_up_by().unwrap(), None);
    assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one", "two"]);
    forge_loose(&mine, &anna, 1);
    forge_loose(&mine, &anna, 1);
    damaged(mine.read(1, 10));
    damaged(mine.append("three"));
    let her_id = owner.members().unwrap().into_iter().find(|one| one.name == "anna").map(|one| one.id);
    assert_eq!(mine.held_up_by().unwrap(), her_id);
    space.revoke("anna").unwrap();
    // The program did not get to close the log when the role ended: it does when the space is opened next.
    let again = owner.space("books", false).unwrap();
    let log = again.log("web").unwrap();
    log.append("three").unwrap();
    assert_eq!(texts(&log.read(1, 10).unwrap()), ["one", "two", "three"]);
    assert_eq!(texts(&fresh(&dir, &owner).log("web").unwrap().read(1, 10).unwrap()), ["one", "two", "three"]);
}

/// Anna wrote a line in a history of the space that gave way to another one, and the key of then has the same number as a key of now. The line is not passed
/// over: the log ends before it, and it is said whose line it is. When the key is there everybody reads the line. A line whose key never comes stops the
/// others only as long as its writer writes here.
#[test]
fn a_line_whose_key_is_missing_is_not_taken_for_no_text() {
    let dir = folder();
    let (owner, space, anna) = two(&dir);
    let mine = space.log("web").unwrap();
    mine.append("one").unwrap();
    let key = azul_storage::crypto::DriveKey::from_bytes([9; 32]);
    put_line_of_another_history(&mine, &anna, &key, "by Anna");
    let her_id = owner.members().unwrap().into_iter().find(|one| one.name == "anna").map(|one| one.id);
    for log in [&mine, &fresh(&dir, &owner).log("web").unwrap()] {
        assert!(matches!(log.read(1, 10), Err(DriveError::NotArrived { .. })));
        assert_eq!(log.held_up_by().unwrap(), her_id);
    }
    // Her own computer has the key, and looks into the log.
    anna.space("books", false).unwrap().share_stray(&key).unwrap();
    assert_eq!(texts(&mine.read(1, 10).unwrap()), ["one", "by Anna"]);
    assert_eq!(texts(&fresh_named(&dir, &owner, "tablet").log("web").unwrap().read(1, 10).unwrap()), ["one", "by Anna"]);
    assert_eq!(mine.append("two").unwrap(), 3);
    put_line_of_another_history(&mine, &anna, &azul_storage::crypto::DriveKey::from_bytes([8; 32]), "under a key of nobody");
    assert!(mine.read(1, 10).is_err());
    space.revoke("anna").unwrap();
    let again = owner.space("books", false).unwrap();
    assert_eq!(texts(&again.log("web").unwrap().read(1, 10).unwrap()), ["one", "by Anna", "two"]);
}

/// Anna and Ben are managers, and neither has a network. Anna puts Cleo out, Ben puts Dora out, and each computer makes a new key with the number 2 and writes
/// a line under it. When the folders come together one of the two keys is given up. Nobody's line is lost with it.
fn two_change_the_key_at_the_same_time(is_ben_first: bool) {
    let dir = folder();
    let (annas, bens) = (Computer::new(dir.path(), "Anna"), Computer::new(dir.path(), "Ben"));
    let anna = annas.connect().unwrap();
    let space = anna.space("books", true).unwrap();
    drop(bens.join(&anna.invite_member("Ben").unwrap()).unwrap());
    space.grant("Ben", Role::Manager).unwrap();
    for name in ["Cleo", "Dora"] {
        drop(Computer::new(dir.path(), name).join(&anna.invite_member(name).unwrap()).unwrap());
        space.grant(name, Role::Editor).unwrap();
    }
    let logs = ["a", "b"];
    let look = |computer: &Computer| {
        let space = computer.connect().unwrap().space("books", false).unwrap();
        logs.map(|log| space.log(log).and_then(|log| log.read(1, 9)).map(|lines| lines.into_iter().map(|line| line.text).collect::<Vec<_>>()))
    };
    for log in logs {
        space.log(log).unwrap().append("one").unwrap();
    }
    assert!(look(&bens).iter().all(Result::is_ok));
    let copy = TempDir::new("space-kit-copy");
    copy_tree(dir.path(), copy.path());
    let bens = bens.at_copy(copy.path());
    let his = bens.connect().unwrap().space("books", false).unwrap();
    his.revoke("Dora").unwrap();
    his.log("b").unwrap().append("by Ben").unwrap();
    space.revoke("Cleo").unwrap();
    space.log("a").unwrap().append("by Anna").unwrap();

    come_together(copy.path(), dir.path(), is_ben_first);
    let computers = [annas.at_copy(dir.path()), bens.at_copy(dir.path())];
    // Each of them looks some times, as programs do that are open. What waits for the other computer is an error until then.
    for _ in 0..4 {
        computers.iter().for_each(|computer| drop(look(computer)));
    }
    for (computer, name) in computers.iter().zip(["Anna", "Ben"]) {
        let [a, b] = look(computer).map(|lines| lines.unwrap_or_else(|why| panic!("{name}, Ben first: {is_ben_first}: {why}")));
        assert_eq!((a, b), (vec!["one".to_string(), "by Anna".into()], vec!["one".to_string(), "by Ben".into()]), "{name}, Ben first: {is_ben_first}");
    }
}

#[test]
fn a_line_under_a_key_that_was_given_up_is_not_lost() {
    two_change_the_key_at_the_same_time(false);
}

#[test]
fn a_line_under_a_key_that_was_given_up_is_not_lost_when_the_other_one_arrives_first() {
    two_change_the_key_at_the_same_time(true);
}
