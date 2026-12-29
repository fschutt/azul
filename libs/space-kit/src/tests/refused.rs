//! What the drive, or this computer, does not take: nobody goes on believing that it has happened. It is told, it is kept as open work, and it is done as
//! soon as it can be.

use super::{removal::end_member_entry, *};
use crate::{
    chain::{chain_test::forge, ChainOp},
    log::log_test::{key, lose, lost},
    people::{people_test::append_at, PeopleOp, Rank},
    service::entry_of,
    util::{hex, now},
};

type Refused = Arc<Mutex<Option<Box<dyn Fn(&str) -> Answer + Send>>>>;

/// What the drive does with a write.
#[derive(Clone, Copy)]
enum Answer {
    Takes,
    /// Nothing is written, and the program is told so.
    Denies,
    /// Nothing is written, and the program does not learn whether it is.
    Fails,
    /// It is written, and the program does not learn it.
    LosesTheAnswer,
}

struct Moody {
    below: ServiceFolder,
    refused: Refused,
}

impl azul_storage::DriveDelegate for Moody {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        let answer = self.refused.lock().unwrap().as_ref().map_or(Answer::Takes, |answer| answer(key));
        match answer {
            Answer::Takes => self.below().put_if(key, bytes, condition),
            Answer::Denies => Err(DriveError::Denied { message: String::from("read only") }),
            Answer::Fails => Err(DriveError::Transport(String::from("the line dropped"))),
            Answer::LosesTheAnswer => self.below().put_if(key, bytes, condition).and(Err(DriveError::Transport(String::from("the line dropped")))),
        }
    }
}

azul_storage::delegate_drive!(Moody);

/// The computer `pc` on a drive that refuses what `refused` says.
fn moody(pc: &Computer, root: &Path) -> (Host, Refused) {
    let refused = Refused::default();
    let drive = Moody { below: ServiceFolder::new(root), refused: Arc::clone(&refused) };
    (Host { drive: Arc::new(drive), ..pc.host() }, refused)
}

fn works(service: &Service) -> Vec<Work> {
    service.unfinished().into_iter().map(|left| left.work).collect()
}

/// The files of a folder, by their names.
fn files(folder: &Path) -> Vec<std::path::PathBuf> {
    let mut out: Vec<_> = std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.is_file()).collect();
    out.sort();
    out
}

/// The folder `name` of the copies that the computer keeps.
fn copies(at: &Path, name: &str) -> Option<std::path::PathBuf> {
    let folders: Vec<_> = std::fs::read_dir(at).unwrap().map(|entry| entry.unwrap().path()).filter(|path| path.is_dir()).collect();
    folders.iter().find(|path| path.ends_with(name)).cloned().or_else(|| folders.iter().find_map(|path| copies(path, name)))
}

/// Ben was removed, and the entry that says so was cut from the drive. The drive does not take it back. The owner's computer knows that Ben is out, tells
/// that the others do not, and adds nothing behind the hole. When the drive takes it, all is as it was.
#[test]
fn a_removal_that_the_drive_does_not_take_back_is_told() {
    for which in ["people", "chain"] {
        let dir = folder();
        let pc = Computer::new(dir.path(), "owner");
        let owner = pc.connect().unwrap();
        let ben = Computer::new(dir.path(), "ben").join(&owner.invite_member("ben").unwrap()).unwrap();
        let space = owner.space("books", true).unwrap();
        space.grant("ben", Role::Editor).unwrap();
        let id = hex(space.id.as_bytes());
        let (folder, work) = if which == "people" {
            owner.remove_member("ben", false).unwrap();
            (dir.path().join("people"), Work::MendMembers)
        } else {
            space.revoke("ben").unwrap();
            (dir.path().join(format!("s/{id}/c")), Work::MendSpace { space: id })
        };
        let last = files(&folder).pop().unwrap();
        let entry = std::fs::read(&last).unwrap();
        std::fs::remove_file(&last).unwrap();

        let (host, refused) = moody(&pc, dir.path());
        let cut = last.file_name().unwrap().to_str().unwrap().to_string();
        let part = if which == "people" { "people/" } else { "/c/" };
        *refused.lock().unwrap() = Some(Box::new(move |key: &str| if key.contains(part) && key.ends_with(&cut) { Answer::Denies } else { Answer::Takes }));
        let owner = Service::connect(host, "owner").unwrap();
        let space = owner.space("books", false).unwrap();
        assert!(space.members().unwrap().iter().all(|member| member.name != "ben"), "{which}");
        assert!(works(&owner).contains(&work), "{which}: {:?}", owner.unfinished());
        let added = if which == "people" { owner.invite_member("carla").map(drop) } else { space.log("new").unwrap().append("x").map(drop) };
        assert!(matches!(added, Err(DriveError::Corrupt { .. })), "{which}: {added:?}");
        assert!(!last.exists(), "{which}: nothing was added behind the hole, either");

        *refused.lock().unwrap() = None;
        if which == "people" {
            owner.invite_member("carla").map(drop).unwrap();
        } else {
            space.log("new").unwrap().append("x").unwrap();
        }
        assert_eq!(std::fs::read(&last).unwrap(), entry, "{which}");
        owner.space("books", false).unwrap();
        assert!(!works(&owner).contains(&work), "{which}: {:?}", owner.unfinished());
        assert!(ben.space("books", false).is_err(), "{which}");
    }
}

/// The same with a line of a log that somebody took away.
#[test]
fn a_line_that_the_drive_does_not_take_back_is_told() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let space = pc.connect().unwrap().space("books", true).unwrap();
    let log = space.log("web").unwrap();
    for text in ["one", "two", "three"] {
        log.append(text).unwrap();
    }
    let gone = key(&log, 3);
    space.bucket.delete(&gone).unwrap();
    let (host, refused) = moody(&pc, dir.path());
    let at = gone.clone();
    *refused.lock().unwrap() = Some(Box::new(move |key: &str| if key.ends_with(&at) { Answer::Fails } else { Answer::Takes }));
    let owner = Service::connect(host, "owner").unwrap();
    let space = owner.space("books", false).unwrap();
    let log = space.log("web").unwrap();
    assert_eq!(log.read(1, 10).unwrap().len(), 3, "it goes on with what it has read");
    assert!(works(&owner).iter().any(|work| matches!(work, Work::MendLog { .. })), "{:?}", owner.unfinished());
    assert!(matches!(log.add("four", None), Written::Refused(DriveError::Corrupt { .. })));
    *refused.lock().unwrap() = None;
    assert_eq!(log.add("four", None), Written::Done(4));
    assert!(space.bucket.get(&gone).is_ok());
    assert!(works(&owner).is_empty(), "{:?}", owner.unfinished());
}

/// Anna's line "one" was lost when two histories of the log met, and her computer writes it again. At first the space waits for a new key, because
/// somebody went. Then the drive is full. The line stays on her computer until it is written. When she is a viewer, her computer forgets the next one:
/// she writes no lines any more.
#[test]
fn a_lost_line_stays_until_it_is_written() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let pc = Computer::new(dir.path(), "anna");
    pc.join(&owner.invite_member("anna").unwrap()).unwrap();
    let books = owner.space("books", true).unwrap();
    books.grant("anna", Role::Editor).unwrap();
    let (host, refused) = moody(&pc, dir.path());
    let anna = Service::connect(host, "anna").unwrap();
    let space = anna.space("books", false).unwrap();
    let log = space.log("web").unwrap();
    log.append("one").unwrap();
    let texts = || -> Vec<String> { log.read(1, 10).unwrap().into_iter().map(|line| line.text).collect() };
    let is_told = || works(&anna).iter().any(|work| matches!(work, Work::SayAgainLog { .. }));

    end_member_entry(&owner);
    lose(&log, 1);
    assert_eq!((texts().len(), lost(&log), is_told()), (1, 1, true), "the space waits for its key");
    books.ready().unwrap();
    assert_eq!((texts().len(), lost(&log), is_told()), (2, 0, false), "it has its key");

    *refused.lock().unwrap() = Some(Box::new(|key: &str| if key.contains("/l/") { Answer::Denies } else { Answer::Takes }));
    lose(&log, 1);
    assert_eq!((texts().len(), lost(&log), is_told()), (2, 1, true), "the drive is full");
    *refused.lock().unwrap() = None;
    assert_eq!((texts(), lost(&log), is_told()), (vec![String::from("one"); 3], 0, false), "the drive has room");

    books.grant("anna", Role::Viewer).unwrap();
    lose(&log, 1);
    assert_eq!((texts().len(), lost(&log), is_told()), (3, 0, false), "a viewer");
}

/// The owner took Ben out, and the entry that says so was lost when two histories met. The computer of the owner adds it again. The drive is full then, so
/// the entry stays on the computer, and Ben is out as soon as there is room.
#[test]
fn a_lost_removal_stays_until_the_drive_takes_it() {
    for which in ["people", "chain"] {
        let dir = folder();
        let pc = Computer::new(dir.path(), "owner");
        let owner = pc.connect().unwrap();
        Computer::new(dir.path(), "ben").join(&owner.invite_member("ben").unwrap()).unwrap();
        let space = owner.space("books", true).unwrap();
        space.grant("ben", Role::Editor).unwrap();
        let id = hex(space.id.as_bytes());
        let ben = space.members().unwrap().into_iter().find(|member| member.name == "ben").unwrap().id;

        let other_history = folder();
        let (drive, keys) = (ServiceFolder::new(other_history.path()), &owner.inner.me.keys);
        let (lost_as, part, work) = if which == "people" {
            let people = owner.inner.people().unwrap().clone();
            append_at(&drive, &people, keys, now(), PeopleOp::RemoveMember { member: ben });
            (String::from("people"), "people/", Work::SayAgainMembers)
        } else {
            space.with_chain(|chain, people| Ok(forge(&drive, chain, keys, people.next, ChainOp::Revoke { member: ben }))).unwrap();
            (id.clone(), "/c/", Work::SayAgainSpace { space: id.clone() })
        };
        let at = other_history.path().join(if which == "people" { String::from("people") } else { format!("s/{id}/c") });
        let kept = space.kept();
        kept.lose(&lost_as, 1, &std::fs::read(files(&at).pop().unwrap()).unwrap()).unwrap();

        let (host, refused) = moody(&pc, dir.path());
        *refused.lock().unwrap() = Some(Box::new(move |key: &str| if key.contains(part) { Answer::Denies } else { Answer::Takes }));
        let owner = Service::connect(host, "owner").unwrap();
        let is_in = || owner.space("books", false).unwrap().members().unwrap().iter().any(|member| member.name == "ben");
        assert_eq!((is_in(), kept.lost(&lost_as).len()), (true, 1), "{which}: the drive is full");
        assert!(works(&owner).contains(&work), "{which}: {:?}", owner.unfinished());

        *refused.lock().unwrap() = None;
        let owner = pc.connect().unwrap();
        let is_in = || owner.space("books", false).unwrap().members().unwrap().iter().any(|member| member.name == "ben");
        assert_eq!((is_in(), kept.lost(&lost_as).len()), (false, 0), "{which}: the drive has room");
        assert!(!works(&owner).contains(&work), "{which}: {:?}", owner.unfinished());
    }
}

/// Anna joins with a code while the drive is full. Her computer keeps the keys that it has made for this code, and the code works when there is room.
#[test]
fn who_joins_while_the_drive_is_full_joins_later_with_the_same_code() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let code = owner.invite_member("anna").unwrap();
    let pc = Computer::new(dir.path(), "anna");
    let (host, refused) = moody(&pc, dir.path());
    *refused.lock().unwrap() = Some(Box::new(|key: &str| if key.starts_with("people/") { Answer::Denies } else { Answer::Takes }));
    assert_eq!(denied(Service::join(host.clone(), &code).map(drop)), "read only");
    let keys = || pc.keyring.get(&entry_of(&pc.service)).unwrap();
    assert!(keys().is_some());
    // (Anna is a member since the owner invited her. She is in when a device of hers is.)
    let devices = |service: &Service| service.members().unwrap().iter().map(|member| member.devices.len()).sum::<usize>();
    assert_eq!(devices(&owner), 1);
    *refused.lock().unwrap() = None;
    let anna = Service::join(host, &code).unwrap();
    assert_eq!((devices(&anna), devices(&owner)), (2, 2));
}

/// The owner makes the space "books" while the drive takes no entry in the list of the account. A slow drive can answer in the same way and show the entry a
/// minute later, so the folder of the space stays. "books" can be made again when the drive takes entries.
#[test]
fn the_folder_of_a_space_stays_when_the_drive_refuses_its_entry() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let (host, refused) = moody(&pc, dir.path());
    let owner = Service::connect(host, "owner").unwrap();
    let folders = || std::fs::read_dir(dir.path().join("s")).unwrap().count();
    *refused.lock().unwrap() = Some(Box::new(|key: &str| if key.starts_with("people/") { Answer::Denies } else { Answer::Takes }));
    assert_eq!(denied(owner.space("books", true).map(drop)), "read only");
    assert_eq!(folders(), 1);
    *refused.lock().unwrap() = None;
    let space = owner.space("books", true).unwrap();
    space.drive().unwrap().put("a.txt", b"one").unwrap();
    assert_eq!((owner.space_names().unwrap().len(), folders()), (1, 2));
}

/// How a write ended, one answer for each end.
#[test]
fn a_line_says_whether_it_was_written() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let (host, refused) = moody(&pc, dir.path());
    let owner = Service::connect(host, "owner").unwrap();
    let space = owner.space("books", true).unwrap();
    let log = space.log("web").unwrap();
    assert_eq!(log.add("one", None), Written::Done(1));
    let answers = |answer: Answer| *refused.lock().unwrap() = Some(Box::new(move |key: &str| if key.contains("/l/") { answer } else { Answer::Takes }));
    answers(Answer::Fails);
    assert!(matches!(log.add("two", None), Written::Unsure { number: 2, .. }));
    answers(Answer::Denies);
    assert!(matches!(log.add("two", None), Written::Refused(DriveError::Denied { .. })));
    assert_eq!(log.end().unwrap(), 1);
    answers(Answer::LosesTheAnswer);
    assert_eq!(log.add("two", None), Written::Done(2), "the drive has it");
    *refused.lock().unwrap() = None;
    // For a line that is right only while nobody else has written one.
    assert_eq!(log.add("three", Some(1)), Written::Theirs);
    assert_eq!(log.end().unwrap(), 2);
    assert_eq!(log.add("three", Some(2)), Written::Done(3));
    assert!(matches!(log.add(&"x".repeat(70_000), None), Written::Refused(DriveError::InvalidConfig(_))));
    assert!(matches!(space.log("audit").unwrap().add("x", None), Written::Refused(DriveError::Denied { .. })));
}

/// Until the logs have a line from after a removal, whoever is out can sign one as of before. That this line is not there yet is told, and it comes later.
#[test]
fn logs_that_could_not_be_closed_after_a_removal_are_told_and_closed_later() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let (host, refused) = moody(&pc, dir.path());
    let owner = Service::connect(host, "owner").unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&owner.invite_member("anna").unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    anna.space("books", false).unwrap().log("web").unwrap().append("one").unwrap();
    space.log("web").unwrap().read(1, 10).unwrap();
    *refused.lock().unwrap() = Some(Box::new(|key: &str| if key.contains("/l/") { Answer::Fails } else { Answer::Takes }));
    assert!(owner.remove_member("anna", false).is_err(), "not everything of it is done");
    let id = hex(space.id.as_bytes());
    assert!(works(&owner).contains(&Work::CloseLogs { space: id.clone() }), "{:?}", owner.unfinished());
    assert!(works(&owner).contains(&Work::NewKeys));
    assert!(anna.members().is_err(), "she is out all the same");
    *refused.lock().unwrap() = None;
    space.log("web").unwrap().read(1, 10).unwrap();
    assert!(!works(&owner).contains(&Work::CloseLogs { space: id }), "{:?}", owner.unfinished());
    assert!(space.log("web").unwrap().is_settled().unwrap());
    owner.remove_member("anna", false).unwrap();
    assert!(works(&owner).is_empty(), "{:?}", owner.unfinished());
}

/// This computer cannot keep a copy of what it has read. Then it does not note it as seen, either: else nobody would find out later that the end of the
/// list was cut.
#[test]
fn what_this_computer_cannot_keep_is_not_noted_as_seen() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let owner = pc.connect().unwrap();
    Computer::new(dir.path(), "ben").join(&owner.invite_member("ben").unwrap()).unwrap();
    owner.set_rank("ben", Rank::Administrator).unwrap();
    let count = files(&dir.path().join("people")).len();
    let kept = copies(pc.state.path(), "people").unwrap();
    // Something is in the way of the next copy.
    let blocked = kept.join(format!("{count:012}.json"));
    std::fs::create_dir_all(blocked.join("x")).unwrap();
    assert!(owner.remove_member("ben", true).is_err());
    let seen = crate::service::load_seen(&pc.host()).unwrap().people.unwrap();
    assert!(seen.0 < count as u64, "{seen:?} of {count}");
    std::fs::remove_dir_all(&blocked).unwrap();
    let owner = pc.connect().unwrap();
    assert_eq!(owner.members().unwrap().len(), 1, "the drive has the entry");
    let last = files(&dir.path().join("people")).pop().unwrap();
    let entry = std::fs::read(&last).unwrap();
    std::fs::remove_file(&last).unwrap();
    assert_eq!(pc.connect().unwrap().members().unwrap().len(), 1);
    assert_eq!(std::fs::read(&last).unwrap(), entry, "and now it is put back");
}
