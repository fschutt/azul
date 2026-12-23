//! What a reviewer did to this library, on 22 December 2026, as a member with a changed program, as somebody who is out, and as an owner without luck.
//! Each of these broke something then.

use super::*;
use crate::{
    chain::{chain_test, ChainOp},
    log::log_test::{forge_as_of, key, put_line, put_old_line},
    people::{people_test, People, PeopleOp, Rank},
    places::{Kept, Places as _},
    space::Moment,
    util::{hex, now},
};

/// The owner, Anna (an editor of "books") and Ben, each at a computer. All have read everything.
struct Lab {
    dir: TempDir,
    owner_pc: Computer,
    anna_pc: Computer,
    ben_pc: Computer,
    owner: Service,
    anna: Service,
    ben: Service,
    books: Space,
    id: String,
}

fn lab(ben_role: Option<Role>) -> Lab {
    let dir = folder();
    let (owner_pc, anna_pc, ben_pc) = (Computer::new(dir.path(), "owner"), Computer::new(dir.path(), "anna"), Computer::new(dir.path(), "ben"));
    let owner = owner_pc.connect().unwrap();
    let anna = anna_pc.join(&owner.invite_member("anna").unwrap()).unwrap();
    let ben = ben_pc.join(&owner.invite_member("ben").unwrap()).unwrap();
    let books = owner.space("books", true).unwrap();
    books.drive().unwrap().put("a.txt", b"one").unwrap();
    books.grant("anna", Role::Editor).unwrap();
    if let Some(role) = ben_role {
        books.grant("ben", role).unwrap();
    }
    anna.space("books", false).unwrap().drive().unwrap();
    let id = hex(books.id.as_bytes());
    Lab { dir, owner_pc, anna_pc, ben_pc, owner, anna, ben, books, id }
}

impl Lab {
    fn drive(&self) -> ServiceFolder {
        ServiceFolder::new(self.dir.path())
    }
    fn people(&self) -> People {
        self.owner.inner.people_now().unwrap().clone()
    }
    fn chain_next(&self) -> u64 {
        self.books.with_chain(|chain, _| Ok(chain.next)).unwrap()
    }
    fn chain_at(&self, seq: u64) -> String {
        format!("s/{}/c/{seq:012}.json", self.id)
    }
}

fn at(seq: u64) -> String {
    format!("people/{seq:012}.json")
}

fn texts(space: &Space) -> Vec<String> {
    space.log("web").unwrap().read(1, 50).unwrap().into_iter().map(|line| line.text).collect()
}

fn in_account(service: &Service, name: &str) -> bool {
    service.members().unwrap().iter().any(|member| member.name == name)
}

#[test]
fn one_entry_behind_a_gap_and_nobody_removes_him_or_locks_the_account() {
    let lab = lab(None);
    lab.owner.set_recovery_code(&Service::new_recovery_code().unwrap(), None).unwrap();
    let mut people = lab.people();
    people.pass_over(b"x");
    people_test::write(&lab.drive(), &people, &lab.ben.inner.me.keys, 1, now(), &"ab".repeat(32), &PeopleOp::Expire);
    let (lockdown, removal) = (lab.owner.lockdown(), lab.owner.remove_member("ben", true));
    assert!(removal.is_ok(), "he stays in: {removal:?}; {lockdown:?}");
}

#[test]
fn a_viewer_does_the_same_to_a_space() {
    for role in [Role::Viewer, Role::Uploader] {
        let lab = lab(Some(role));
        let phone = Computer::new(lab.dir.path(), "phone").join(&lab.owner.invite_device().unwrap()).unwrap();
        let (mut chain, len) = lab.books.with_chain(|chain, people| Ok((chain.clone(), people.next))).unwrap();
        chain.pass_over(b"x");
        chain_test::write(&lab.drive(), &chain, &lab.ben.inner.me.keys, len, now(), &"ab".repeat(32), &ChainOp::Seen);
        let (opened, revoked) = (phone.space("books", false).map(|_| ()), lab.books.revoke("ben"));
        assert!(revoked.is_ok() && opened.is_ok(), "{role:?}: {revoked:?}; {opened:?}");
    }
}

#[test]
fn two_members_sign_what_does_not_follow_and_neither_is_removed() {
    let lab = lab(None);
    for who in [&lab.anna, &lab.anna, &lab.ben] {
        people_test::write(&lab.drive(), &lab.people(), &who.inner.me.keys, 1, now(), &"ab".repeat(32), &PeopleOp::Expire);
    }
    let removed = lab.owner.remove_member("ben", true).and_then(|_| lab.owner.remove_member("anna", true));
    let other = lab.owner.remove_member("anna", true);
    assert!(removed.is_ok() || other.is_ok(), "{removed:?}; {other:?}");
}

#[test]
fn the_old_recovery_code_opens_the_space_again() {
    let lab = lab(None);
    let (old, new) = (Service::new_recovery_code().unwrap(), Service::new_recovery_code().unwrap());
    lab.owner.set_recovery_code(&old, None).unwrap();
    let n = lab.people().next;
    lab.owner.set_recovery_code(&new, Some(&old)).unwrap();
    let real = Drive::get(&lab.drive(), &at(n)).unwrap();
    let mut entry: serde_json::Value = serde_json::from_slice(&real).unwrap();
    entry.as_object_mut().unwrap().remove("second").unwrap();
    Drive::put(&lab.drive(), &at(n), &serde_json::to_vec(&entry).unwrap()).unwrap();
    // The owner gets a new phone, and takes Anna out with it: the space gets a new key.
    let phone_pc = Computer::new(lab.dir.path(), "phone");
    let phone = phone_pc.join(&lab.owner.invite_device().unwrap()).unwrap();
    phone.space("books", false).unwrap().drive().unwrap();
    phone.remove_member("anna", true).unwrap();
    let space = phone.space("books", false).unwrap();
    let epoch = space.stamp().unwrap().epoch;
    let boxes = azul_storage::ops::list_all(space.bucket.as_ref(), &format!("k/{epoch:08}-")).unwrap();
    let sealed = space.bucket.get(&boxes.iter().find(|o| o.key.ends_with("/recovery.box")).unwrap().key).unwrap();
    let context = format!("space/{}/epoch/{epoch}/for/recovery", lab.id);
    let opens = |code: &str| crate::service::recovery_keys(code).unwrap().open("a space key", context.as_bytes(), &sealed).is_ok();
    // And the two computers of the owner write over each other's file, at each start.
    lab.owner_pc.connect().unwrap();
    let is_right = Drive::get(&lab.drive(), &at(n)).unwrap() == real;
    phone_pc.connect().unwrap();
    let stays = Drive::get(&lab.drive(), &at(n)).unwrap() == real;
    let same = lab.people().head == phone.inner.people_now().unwrap().head;
    assert!(
        !opens(&old) && opens(&new) && stays,
        "key {epoch}: opens with the old code {}, with the new one {}; the owner's computer mends the file {is_right}, it stays so {stays}; both have the same hash {same}",
        opens(&old),
        opens(&new)
    );
}

#[test]
fn the_first_entry_of_another_account_shuts_everybody_out() {
    let lab = lab(None);
    lab.owner.remove_member("ben", true).unwrap();
    let elsewhere = folder();
    Computer::new(elsewhere.path(), "x").connect().unwrap();
    Drive::put(&lab.drive(), &at(0), &std::fs::read(elsewhere.path().join(at(0))).unwrap()).unwrap();
    let owner = lab.owner_pc.connect().map(|_| ());
    assert!(owner.is_ok() && lab.anna_pc.connect().is_ok(), "{owner:?}");
}

#[test]
fn a_former_owner_says_that_a_newer_program_is_needed() {
    let lab = lab(None);
    lab.owner.set_rank("ben", Rank::Owner).unwrap();
    let people = lab.people();
    lab.owner.remove_member("ben", true).unwrap();
    lab.owner.invite_member("carla").unwrap();
    lab.anna_pc.connect().unwrap();
    for seq in people.next..lab.people().next {
        Drive::delete(&lab.drive(), &at(seq)).unwrap();
    }
    people_test::write(&lab.drive(), &people, &lab.ben.inner.me.keys, 99, now(), &hex(people.head.as_bytes()), &PeopleOp::Withdraw { invite: String::new() });
    let owner = lab.owner_pc.connect().map(|_| ());
    assert!(owner.is_ok() && lab.anna_pc.connect().is_ok(), "{owner:?}");
}

/// Ben is out, the owner's program has said so. He deletes one file, and puts the index of before back.
#[test]
fn whoever_was_removed_is_in_again_because_an_honest_device_signed_it() {
    let lab = lab(Some(Role::Editor));
    lab.books.grant("anna", Role::Manager).unwrap();
    let annas = lab.anna.space("books", false).unwrap();
    annas.drive().unwrap();
    lab.ben.space("books", false).unwrap().drive().unwrap();
    let index = lab.dir.path().join(format!("s/{}/.azlin", lab.id));
    let his_copy = folder();
    copy_tree(&index, his_copy.path());
    let n = lab.people().next;
    assert!(lab.owner.remove_member("ben", false).unwrap().is_empty());
    Drive::delete(&lab.drive(), &at(n)).unwrap();
    std::fs::remove_dir_all(&index).unwrap();
    copy_tree(his_copy.path(), &index);
    // Anna's computer has not read the removal yet, and she changes something in the space. The entries of the owner's computer name a list that is
    // not there: her program says so, and does not sign that it never was.
    assert!(matches!(annas.grant("owner", Role::Manager), Err(DriveError::Corrupt { .. })));
    // The owner's computer, which has read it, starts again. So does everybody.
    let owners = lab.owner_pc.connect().unwrap();
    let _ = owners.space("books", false).and_then(|space| space.drive().map(|_| ()));
    let annas = lab.anna_pc.connect().unwrap().space("books", false).unwrap();
    // The index that Ben put back opens for nobody who knows that he is out.
    let _ = annas.drive().and_then(|drive| drive.put("secret.txt", b"written after he was out"));
    let bens = lab.ben_pc.connect().and_then(|ben| ben.space("books", false)).and_then(|space| space.drive()).and_then(|drive| drive.get("secret.txt"));
    let again = owners.remove_member("ben", true);
    assert!(bens.is_err(), "ben, with an unchanged program, reads {:?}; the owner removes him again: {again:?}", String::from_utf8(bens.unwrap()));
}

#[test]
fn the_end_of_a_role_is_undone_by_a_line_of_somebody_honest() {
    let lab = lab(Some(Role::Editor));
    lab.books.log("web").unwrap().append("one").unwrap();
    let annas = lab.anna.space("books", false).unwrap();
    let bens = lab.ben.space("books", false).unwrap();
    bens.drive().unwrap();
    texts(&annas);
    let c = lab.chain_next();
    lab.books.revoke("ben").unwrap();
    for seq in c..lab.chain_next() {
        Drive::delete(&lab.drive(), &lab.chain_at(seq)).unwrap();
    }
    let hers = annas.log("web").unwrap().append("from anna");
    let owners = lab.owner_pc.connect().unwrap().space("books", false).unwrap();
    let his = bens.log("web").and_then(|log| log.append("from ben, who is out"));
    let read = annas.log("web").and_then(|log| log.read(1, 50)).map(|lines| lines.into_iter().map(|line| line.text).collect::<Vec<_>>());
    let changes = owners.grant("anna", Role::Viewer);
    assert!(his.is_err(), "anna's line {hers:?}, ben's line {his:?}, anna reads {read:?}, the owner's next change {changes:?}");
}

#[test]
fn two_honest_computers_write_over_each_other_for_ever() {
    let lab = lab(None);
    let n = lab.people().next;
    lab.owner.remove_member("ben", true).unwrap();
    let real = Drive::get(&lab.drive(), &at(n)).unwrap();
    Drive::put(&lab.drive(), &at(n), b"rubbish").unwrap();
    // Anna's computer has not read the removal yet, and adds something.
    lab.anna.invite_device().unwrap();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let owners = lab.owner_pc.connect().unwrap();
        seen.push(("owner", Drive::get(&lab.drive(), &at(n)).unwrap() == real, in_account(&owners, "ben")));
        let annas = lab.anna_pc.connect().unwrap();
        seen.push(("anna", Drive::get(&lab.drive(), &at(n)).unwrap() == real, in_account(&annas, "ben")));
    }
    assert!(seen.iter().all(|(_, right, ben)| *right && !ben), "who started, the removal is on the drive, ben is a member: {seen:?}");
}

#[test]
fn two_honest_writers_of_a_log_never_agree_again() {
    let lab = lab(None);
    let log = lab.books.log("web").unwrap();
    log.append("one").unwrap();
    let annas = lab.anna.space("books", false).unwrap();
    texts(&annas);
    let last = log.append("two").unwrap();
    lab.books.bucket.put(&key(&log, last), b"rubbish").unwrap();
    annas.log("web").unwrap().append("three").unwrap();
    log.append("four").unwrap();
    let read = |pc: &Computer| texts(&pc.connect().unwrap().space("books", false).unwrap());
    // Anna's computer finds out that "two" was there, and writes its own line once more behind "four".
    read(&lab.owner_pc);
    read(&lab.anna_pc);
    for pc in [&lab.owner_pc, &lab.anna_pc] {
        assert_eq!(read(pc), ["one", "two", "four", "three"]);
    }
}

#[test]
fn a_log_that_was_damaged_for_a_moment_is_never_closed() {
    let lab = lab(Some(Role::Editor));
    let annas = lab.anna.space("books", false).unwrap();
    let hers = annas.log("web").unwrap();
    for text in ["one", "two", "three", "four"] {
        hers.append(text).unwrap();
    }
    let before = lab.books.moment().unwrap();
    let line = lab.books.bucket.get(&key(&hers, 2)).unwrap();
    lab.books.bucket.delete(&key(&hers, 2)).unwrap();
    assert!(lab.owner.remove_member("ben", false).unwrap().is_empty());
    lab.books.bucket.put(&key(&hers, 2), &line).unwrap();
    lab.owner_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
    forge_as_of(&hers, &lab.ben, 1, &before);
    assert_eq!(texts(&annas), ["one", "two", "three", "four"]);
}

#[test]
fn one_file_and_an_owner_never_gets_a_log_to_go_on() {
    let lab = lab(None);
    let log = lab.books.log("web").unwrap();
    log.append("one").unwrap();
    lab.books.bucket.put(&key(&log, 999_999_999_999), b"x").unwrap();
    let (tell, told) = std::sync::mpsc::channel();
    let owner = lab.owner_pc.connect().unwrap();
    std::thread::spawn(move || tell.send(owner.space("books", false).unwrap().log("web").unwrap().accept()));
    assert!(told.recv_timeout(Duration::from_secs(20)).is_ok(), "accept still runs after 20 seconds");
}

#[test]
fn a_line_that_was_changed_in_place_is_never_put_right() {
    let lab = lab(None);
    let log = lab.books.log("web").unwrap();
    for text in ["one", "two", "three", "four"] {
        log.append(text).unwrap();
    }
    let mut bytes = lab.books.bucket.get(&key(&log, 2)).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] = if bytes[middle] == b'A' { b'B' } else { b'A' };
    lab.books.bucket.put(&key(&log, 2), &bytes).unwrap();
    assert_eq!(texts(&lab.owner_pc.connect().unwrap().space("books", false).unwrap()).len(), 4);
    let hers = lab.anna_pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().read(1, 10).map(|lines| lines.len());
    assert!(hers.is_ok(), "{hers:?}");
}

#[test]
fn a_byte_in_the_hole_of_an_accepted_log_shuts_it() {
    let lab = lab(None);
    let annas = lab.anna.space("books", false).unwrap();
    for text in ["one", "two", "three", "four"] {
        annas.log("web").unwrap().append(text).unwrap();
    }
    let log = lab.books.log("web").unwrap();
    lab.books.bucket.delete(&key(&log, 2)).unwrap();
    log.accept().unwrap();
    assert_eq!(texts(&lab.books), ["one", "three", "four"]);
    lab.books.bucket.put(&key(&log, 2), b"x").unwrap();
    let again = lab.owner_pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().read(1, 10).map(|lines| lines.len());
    assert!(again.is_ok(), "{again:?}");
}

#[test]
fn a_line_that_everybody_has_read_dies() {
    let lab = lab(None);
    lab.owner.set_rank("ben", Rank::Administrator).unwrap();
    let second = Computer::new(lab.dir.path(), "ben2").join(&lab.ben.invite_device().unwrap()).unwrap();
    lab.ben.remove_device(&second.info().unwrap().device, true).unwrap();
    let log = lab.books.log("web").unwrap();
    log.append("one").unwrap();
    // Ben signs the removal of Anna and keeps it back. His second device, which is out, names it in a line.
    let (people, drive) = (lab.people(), lab.drive());
    people_test::append_at(&drive, &people, &lab.ben.inner.me.keys, now(), PeopleOp::RemoveMember { member: hex(lab.anna.inner.me.member.as_bytes()) });
    let entry = Drive::get(&drive, &at(people.next)).unwrap();
    let after = People::load(&drive, Kept::default()).unwrap().unwrap();
    Drive::delete(&drive, &at(people.next)).unwrap();
    let to_come = Moment { people: after.next, people_head: after.head, ..lab.books.moment().unwrap() };
    let end = log.end().unwrap();
    put_line(&log, &second, 1, &to_come, end + 1, &log.mark(end).unwrap().unwrap(), "x");
    lab.anna.space("books", false).unwrap().log("web").unwrap().append("from anna").unwrap();
    let before = texts(&lab.books);
    assert!(crate::util::create(&drive, &at(people.next), &entry).unwrap());
    assert_eq!((before, texts(&lab.books)), (vec!["one".to_string(), "from anna".into()], vec!["one".to_string(), "from anna".into()]));
}

#[test]
fn lines_that_nobody_signed_use_up_what_a_member_may_do() {
    let lab = lab(Some(Role::Editor));
    lab.owner.remove_member("ben", false).unwrap();
    let annas = lab.anna.space("books", false).unwrap();
    let log = annas.log("web").unwrap();
    log.append("one").unwrap();
    for round in 0..20 {
        let number = log.end().unwrap() + 1;
        let folder = key(&log, 1).split('/').nth(1).unwrap().to_string();
        let body = serde_json::json!({ "v": 2, "space": lab.id, "log": folder, "number": number, "prev": "", "at": 0, "by": "11".repeat(16),
            "chain": 1, "chain_head": "", "people": u64::MAX, "people_head": "" });
        let entry = serde_json::json!({ "body": crate::util::b64(&serde_json::to_vec(&body).unwrap()), "sig": "" });
        annas.bucket.put(&key(&log, number), &serde_json::to_vec(&entry).unwrap()).unwrap();
        let line = log.append("more");
        let device = lab.anna.invite_device().map(|_| ());
        assert!(line.is_ok(), "after {round} files: her line {line:?}; a new device of hers {device:?}");
    }
}

#[test]
fn an_entry_goes_into_a_gap_at_the_end_of_a_block() {
    let lab = lab(None);
    let annas = lab.anna.space("books", false).unwrap();
    for seq in lab.chain_next()..998 {
        Drive::put(&lab.drive(), &lab.chain_at(seq), b"x").unwrap();
    }
    lab.books.grant("anna", Role::Manager).unwrap();
    assert_eq!(lab.chain_next(), 999);
    annas.role().unwrap();
    lab.books.grant("ben", Role::Viewer).unwrap();
    lab.books.grant("ben", Role::Editor).unwrap();
    Drive::delete(&lab.drive(), &lab.chain_at(999)).unwrap();
    let hers = annas.grant("owner", Role::Manager);
    lab.owner_pc.connect().unwrap().space("books", false).unwrap();
    assert!(hers.is_err(), "the entry 1000 lies there, and she wrote 999: {hers:?}");
}

/// A folder in which the entry that raises the version of the account is refused while `on` is set: as if no owner had opened it yet.
struct NoRaise {
    below: ServiceFolder,
    on: Arc<std::sync::atomic::AtomicBool>,
}

impl azul_storage::DriveDelegate for NoRaise {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        if self.on.load(std::sync::atomic::Ordering::SeqCst) && key.starts_with("people/") {
            let entry: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let raw = crate::util::unb64("", entry["body"].as_str().unwrap()).unwrap();
            if serde_json::from_slice::<serde_json::Value>(&raw).unwrap()["v"] == 2 {
                return Err(crate::util::denied("not yet"));
            }
        }
        self.below().put_if(key, bytes, condition)
    }
}

azul_storage::delegate_drive!(NoRaise);

#[test]
fn two_honest_readers_disagree_about_an_entry_from_before_the_raise() {
    let dir = folder();
    let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let pc = Computer::new(dir.path(), "owner");
    let owner = Service::connect(Host { drive: Arc::new(NoRaise { below: ServiceFolder::new(dir.path()), on: Arc::clone(&on) }), ..pc.host() }, "owner").unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&owner.invite_member("anna").unwrap()).unwrap();
    let carla_pc = Computer::new(dir.path(), "carla");
    let carla = carla_pc.join(&owner.invite_member("carla").unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    space.drive().unwrap().put("a.txt", b"one").unwrap();
    space.grant("anna", Role::Editor).unwrap();
    space.grant("carla", Role::Manager).unwrap();
    // Two logs, as version 1 wrote them.
    put_old_line(&space.log("web").unwrap(), &anna, 1);
    put_old_line(&space.log("rules").unwrap(), &carla, 1);
    let carlas = carla.space("books", false).unwrap();
    carlas.drive().unwrap();
    // Anna's changed program notes one of them, which nobody may do yet. Carla's program reads that, and runs on.
    let web = key(&space.log("web").unwrap(), 1).split('/').nth(1).unwrap().to_string();
    let (chain, len) = space.with_chain(|chain, people| Ok((chain.clone(), people.next))).unwrap();
    chain_test::forge(&ServiceFolder::new(dir.path()), &chain, &anna.inner.me.keys, len, ChainOp::Logs { folders: vec![web] });
    carlas.role().unwrap();
    on.store(false, std::sync::atomic::Ordering::SeqCst);
    let owner = pc.connect().unwrap();
    carlas.drive().unwrap();
    let rules = |space: Space| space.log("rules").unwrap().read(1, 5).unwrap().len();
    let read = (rules(carlas), rules(owner.space("books", false).unwrap()), rules(carla_pc.connect().unwrap().space("books", false).unwrap()));
    assert_eq!(read, (1, 1, 1), "the lines of the log \"rules\" for carla, for the owner, and for carla started again");
}

#[test]
fn a_member_from_the_time_of_version_1_shuts_the_account() {
    let dir = folder();
    let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let pc = Computer::new(dir.path(), "owner");
    let owner = Service::connect(Host { drive: Arc::new(NoRaise { below: ServiceFolder::new(dir.path()), on: Arc::clone(&on) }), ..pc.host() }, "owner").unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&owner.invite_member("anna").unwrap()).unwrap();
    let people = owner.inner.people_now().unwrap().clone();
    on.store(false, std::sync::atomic::Ordering::SeqCst);
    let owner = pc.connect().unwrap();
    owner.remove_member("anna", true).unwrap();
    let drive = ServiceFolder::new(dir.path());
    for seq in people.next..owner.inner.people_now().unwrap().next {
        Drive::delete(&drive, &at(seq)).unwrap();
    }
    people_test::write(&drive, &people, &anna.inner.me.keys, 1, now(), &hex(people.head.as_bytes()), &serde_json::json!({ "op": "x" }));
    let again = pc.connect().map(|_| ());
    assert!(again.is_ok(), "{again:?}");
}

#[test]
fn a_viewer_writes_lines_of_version_1_after_the_raise() {
    let dir = folder();
    let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let pc = Computer::new(dir.path(), "owner");
    let owner = Service::connect(Host { drive: Arc::new(NoRaise { below: ServiceFolder::new(dir.path()), on: Arc::clone(&on) }), ..pc.host() }, "owner").unwrap();
    let vera = Computer::new(dir.path(), "vera").join(&owner.invite_member("vera").unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    space.drive().unwrap().put("a.txt", b"one").unwrap();
    space.grant("vera", Role::Viewer).unwrap();
    put_old_line(&space.log("web").unwrap(), &owner, 1);
    on.store(false, std::sync::atomic::Ordering::SeqCst);
    let space = pc.connect().unwrap().space("books", false).unwrap();
    space.drive().unwrap();
    put_old_line(&space.log("web").unwrap(), &vera, 1);
    let by: Vec<_> = space.log("web").unwrap().read(1, 9).unwrap().into_iter().map(|line| (line.by, line.role)).collect();
    assert_eq!(by, [("owner".to_string(), None)]);
}
