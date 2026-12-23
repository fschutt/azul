//! What a third reviewer did, on 23 December 2026: somebody who is out shows an honest computer that was off an older history, and it goes on with
//! that. Each of these broke something then.

use azul_storage::ops::list_all;

use super::*;
use crate::{
    log::log_test::{forge_as_of, key},
    people::{people_test::append_at, People, PeopleOp, Rank},
    places::Kept,
    util::{hex, now},
};

struct Lab {
    dir: TempDir,
    owner_pc: Computer,
    anna_pc: Computer,
    ben_pc: Computer,
    carl_pc: Computer,
    owner: Service,
    anna: Service,
    ben: Service,
    books: Space,
}

/// The owner makes "books". Anna, Ben and Carl have joined and have no role yet.
fn lab() -> Lab {
    let dir = folder();
    let pc = |name| Computer::new(dir.path(), name);
    let (owner_pc, anna_pc, ben_pc, carl_pc) = (pc("owner"), pc("anna"), pc("ben"), pc("carl"));
    let owner = owner_pc.connect().unwrap();
    let anna = anna_pc.join(&owner.invite_member("anna").unwrap()).unwrap();
    let ben = ben_pc.join(&owner.invite_member("ben").unwrap()).unwrap();
    carl_pc.join(&owner.invite_member("carl").unwrap()).unwrap();
    let books = owner.space("books", true).unwrap();
    books.drive().unwrap().put("a.txt", b"one").unwrap();
    Lab { dir, owner_pc, anna_pc, ben_pc, carl_pc, owner, anna, ben, books }
}

fn at(seq: u64) -> String {
    format!("people/{seq:012}.json")
}

impl Lab {
    fn drive(&self) -> ServiceFolder {
        ServiceFolder::new(self.dir.path())
    }
    fn people(&self) -> People {
        self.owner.inner.people_now().unwrap().clone()
    }
    fn on_drive(&self) -> People {
        People::load(&self.drive(), Kept::default()).unwrap().unwrap()
    }
    fn cut_people(&self, from: u64) {
        let drive = self.drive();
        for object in list_all(&drive, "people/").unwrap().into_iter().filter(|o| o.key >= at(from)) {
            Drive::delete(&drive, &object.key).unwrap();
        }
    }
    /// The files under `prefix` as they are in `from`, and no others.
    fn take_from(&self, from: &TempDir, prefix: &str) {
        let (drive, other) = (self.drive(), ServiceFolder::new(from.path()));
        for object in list_all(&drive, prefix).unwrap() {
            Drive::delete(&drive, &object.key).unwrap();
        }
        for object in list_all(&other, prefix).unwrap() {
            Drive::put(&drive, &object.key, &Drive::get(&other, &object.key).unwrap()).unwrap();
        }
    }
}

fn names_of(service: &Result<Service>) -> String {
    match service.as_ref().map(Service::members) {
        Ok(Ok(members)) => members.into_iter().map(|m| format!("{} {:?}", m.name, m.rank)).collect::<Vec<_>>().join(", "),
        Ok(Err(e)) => format!("ERROR {e}"),
        Err(e) => format!("ERROR {e}"),
    }
}

fn roles_of(pc: &Computer) -> String {
    let members = pc.connect().and_then(|s| s.space("books", false)).and_then(|space| space.members());
    format!("{}: {:?}", pc.name, members.map(|m| m.into_iter().map(|m| (m.name, m.role)).collect::<Vec<_>>()).map_err(|e| e.to_string()))
}

fn lines_of(pc: &Computer) -> String {
    let lines = pc.connect().and_then(|s| s.space("books", false)?.log("web")?.read(1, 99));
    format!("{}: {:?}", pc.name, lines.map(|l| l.into_iter().map(|l| (l.number, l.by, l.text)).collect::<Vec<_>>()).map_err(|e| e.to_string()))
}

/// Anna manages the space and is no owner. She ends Ben's role (or takes him out of the account), her program closes the log.
fn a_line_from_after(removes: bool) {
    let lab = lab();
    lab.books.grant("anna", Role::Manager).unwrap();
    for name in ["ben", "carl"] {
        lab.books.grant(name, Role::Editor).unwrap();
    }
    if removes {
        lab.owner.set_rank("anna", Rank::Administrator).unwrap();
    }
    let web = |pc: &Computer, text: &str| pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().append(text).unwrap();
    web(&lab.ben_pc, "of ben, before");
    web(&lab.carl_pc, "of carl, before");
    let old = lab.ben.space("books", false).unwrap().moment().unwrap();
    let anna = lab.anna_pc.connect().unwrap();
    if removes {
        println!("waits: {:?}", anna.remove_member("ben", true).unwrap());
    } else {
        anna.space("books", false).unwrap().revoke("ben").unwrap();
    }
    let annas = lab.anna_pc.connect().unwrap().space("books", false).unwrap();
    annas.drive().unwrap();
    assert!(annas.log("web").unwrap().is_settled().unwrap(), "the log is closed");
    web(&lab.carl_pc, "of carl, after");
    let first: Vec<_> = [&lab.owner_pc, &lab.anna_pc, &lab.carl_pc].iter().map(|pc| lines_of(pc)).collect();
    // Ben: deletes everything behind the line 2, and signs one as of before.
    let books = lab.owner_pc.connect().unwrap().space("books", false).unwrap();
    let log = books.log("web").unwrap();
    for number in 3..=log.end().unwrap() {
        books.bucket.delete(&key(&log, number)).unwrap();
    }
    forge_as_of(&log, &lab.ben, 1, &old);
    let seen: Vec<_> = [&lab.anna_pc, &lab.owner_pc, &lab.carl_pc, &lab.anna_pc, &lab.owner_pc].iter().map(|pc| lines_of(pc)).collect();
    let books = lab.owner_pc.connect().unwrap().space("books", false).unwrap();
    println!("settled at the end: {:?}", books.log("web").unwrap().is_settled());
    assert!(!seen.iter().any(|s| s.contains("hostile")), "before: {first:#?}\nafter: {seen:#?}");
}

#[test]
fn a_line_that_ben_signs_after_his_role_ended_does_not_count() {
    a_line_from_after(false);
}

#[test]
fn a_line_that_ben_signs_after_he_was_removed_does_not_count() {
    a_line_from_after(true);
}

/// Three managers. Anna ends Ben's role. On a copy from before Ben ends hers. Carl's computer was off.
#[test]
fn a_manager_who_is_out_stays_out_whoever_goes_on_with_his_history() {
    let lab = lab();
    for name in ["anna", "ben", "carl"] {
        lab.books.grant(name, Role::Manager).unwrap();
    }
    for pc in [&lab.anna_pc, &lab.ben_pc, &lab.carl_pc] {
        pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
    }
    let before = folder();
    copy_tree(lab.dir.path(), before.path());
    let bens_copy = lab.ben_pc.at_copy(before.path());
    lab.anna_pc.connect().unwrap().space("books", false).unwrap().revoke("ben").unwrap();
    let first: Vec<_> = [&lab.anna_pc, &lab.owner_pc, &lab.ben_pc].iter().map(|pc| roles_of(pc)).collect();
    bens_copy.connect().unwrap().space("books", false).unwrap().revoke("anna").unwrap();
    lab.take_from(&before, "s/");
    let carls = lab.carl_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive().map(|_| s));
    let carls = carls.map(|_| ()).map_err(|e| e.to_string());
    let auto = roles_of(&lab.owner_pc);
    lab.owner.invite_member("dora").unwrap();
    let said = lab.carl_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.grant("dora", Role::Viewer)).map(|_| ()).map_err(|e| e.to_string());
    let seen: Vec<_> = [&lab.owner_pc, &lab.anna_pc, &lab.carl_pc, &lab.ben_pc, &lab.owner_pc].iter().map(|pc| roles_of(pc)).collect();
    let put = lab.owner_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive()).and_then(|d| d.put("new.txt", b"after all that"));
    let his = lab.ben_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive()).and_then(|d| d.get("new.txt"));
    assert!(his.is_err(), "first {first:#?}\ncarl starts {carls:?}, the owner then {auto}\ncarl grants {said:?}\n{seen:#?}\nput {:?}", put.map(|_| ()));
}

/// Anna ends Ben's role, and gets a new computer later: her old one is taken out of the account.
#[test]
fn a_role_stays_ended_when_the_computer_that_ended_it_is_gone() {
    let lab = lab();
    for name in ["anna", "ben", "carl"] {
        lab.books.grant(name, Role::Manager).unwrap();
    }
    for pc in [&lab.anna_pc, &lab.ben_pc, &lab.carl_pc] {
        pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
    }
    let before = folder();
    copy_tree(lab.dir.path(), before.path());
    let bens_copy = lab.ben_pc.at_copy(before.path());
    let anna = lab.anna_pc.connect().unwrap();
    anna.space("books", false).unwrap().revoke("ben").unwrap();
    let new_pc = Computer::new(lab.dir.path(), "annas new one");
    let new = new_pc.join(&anna.invite_device().unwrap()).unwrap();
    new.space("books", false).unwrap().drive().unwrap();
    new.remove_device(&anna.info().unwrap().device, true).unwrap();
    let first: Vec<_> = [&new_pc, &lab.owner_pc, &lab.ben_pc].iter().map(|pc| roles_of(pc)).collect();
    // Ben, with an unchanged program on the copy: more keys than the others have had.
    let his = bens_copy.connect().unwrap().space("books", false).unwrap();
    for _ in 0..4 {
        his.grant("carl", Role::Editor).unwrap();
        his.revoke("carl").unwrap();
    }
    his.grant("carl", Role::Manager).unwrap();
    lab.take_from(&before, "s/");
    let carls = lab.carl_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive().map(|_| s));
    let carls = carls.map(|_| ()).map_err(|e| e.to_string());
    let auto = roles_of(&lab.owner_pc);
    lab.owner.invite_member("dora").unwrap();
    let said = lab.carl_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.grant("dora", Role::Viewer)).map(|_| ()).map_err(|e| e.to_string());
    let seen: Vec<_> = [&lab.owner_pc, &new_pc, &lab.carl_pc, &lab.ben_pc, &lab.owner_pc].iter().map(|pc| roles_of(pc)).collect();
    let put = lab.owner_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive()).and_then(|d| d.put("new.txt", b"after all that"));
    let his = lab.ben_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive()).and_then(|d| d.get("new.txt"));
    assert!(his.is_err(), "first {first:#?}\ncarl starts {carls:?}, the owner then {auto}\ncarl grants {said:?}\n{seen:#?}\nput {:?}", put.map(|_| ()));
}

/// Three owners. The owner takes Ben out. On a copy from before Ben takes the owner out. Anna's computer was off, and she lets somebody in.
#[test]
fn a_removed_owner_stays_out_whoever_goes_on_with_his_history() {
    let lab = lab();
    for name in ["anna", "ben"] {
        lab.owner.set_rank(name, Rank::Owner).unwrap();
    }
    for pc in [&lab.anna_pc, &lab.ben_pc, &lab.carl_pc] {
        pc.connect().unwrap();
    }
    let before = folder();
    copy_tree(lab.dir.path(), before.path());
    let bens_copy = lab.ben_pc.at_copy(before.path());
    lab.owner.remove_member("ben", true).unwrap();
    let first: Vec<_> = [&lab.owner_pc, &lab.carl_pc, &lab.ben_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    bens_copy.connect().unwrap().remove_member("owner", true).unwrap();
    lab.take_from(&before, "people/");
    let said = lab.anna_pc.connect().and_then(|s| s.invite_member("dora")).map(|_| ()).map_err(|e| e.to_string());
    let seen: Vec<_> = [&lab.owner_pc, &lab.carl_pc, &lab.anna_pc, &lab.ben_pc, &lab.owner_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(!seen[1].contains("ben"), "first {first:#?}\nanna {said:?}\n{seen:#?}");
}

/// Writes `what` at the next place until the hash there is lower than `than`.
fn lower(lab: &Lab, by: &Service, than: azlin_seams::Hash32, what: &PeopleOp) -> u64 {
    let people = lab.on_drive();
    (1..).find(|back| {
        append_at(&lab.drive(), &people, &by.inner.me.keys, now() - back, what.clone());
        lab.on_drive().head.as_bytes() < than.as_bytes()
    }).unwrap()
}

/// Anna, an administrator, took Ben out, and left later. Dora, an owner, was on holiday.
#[test]
fn a_member_stays_out_when_the_administrator_who_did_it_is_gone() {
    let lab = lab();
    let dora_pc = Computer::new(lab.dir.path(), "dora");
    dora_pc.join(&lab.owner.invite_member("dora").unwrap()).unwrap();
    lab.owner.set_rank("dora", Rank::Owner).unwrap();
    lab.owner.set_rank("anna", Rank::Administrator).unwrap();
    let second = Computer::new(lab.dir.path(), "ben2").join(&lab.ben.invite_device().unwrap()).unwrap();
    dora_pc.connect().unwrap();
    let n = lab.people().next;
    lab.anna_pc.connect().unwrap().remove_member("ben", true).unwrap();
    lab.owner_pc.connect().unwrap().remove_member("anna", true).unwrap();
    let first: Vec<_> = [&lab.owner_pc, &lab.carl_pc, &lab.ben_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    let right = lab.on_drive().head_as_of(n + 1).unwrap();
    lab.cut_people(n);
    let tries = lower(&lab, &lab.ben, right, &PeopleOp::RemoveDevice { device: hex(second.inner.me.keys.id.as_bytes()) });
    let said = dora_pc.connect().and_then(|s| s.invite_member("emil")).map(|_| ()).map_err(|e| e.to_string());
    let seen: Vec<_> = [&lab.owner_pc, &lab.carl_pc, &dora_pc, &lab.anna_pc, &lab.ben_pc, &lab.owner_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(!seen[5].contains("ben"), "{tries} tries, first {first:#?}\ndora {said:?}\n{seen:#?}");
}

/// Ben's phone is stolen. He joins with a new one, and the owner takes the old one out. Somebody deletes these entries, and Anna, an owner whose
/// computer was off, takes Carl out. (Which one wins is the lower hash: half of the time it is hers.)
#[test]
fn the_removal_of_a_stolen_phone_waits_for_the_next_one() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    lab.anna_pc.connect().unwrap();
    let phone = lab.ben.inner.me.keys.id;
    let n = lab.people().next;
    let new_pc = Computer::new(lab.dir.path(), "bens new one");
    new_pc.join(&lab.ben.invite_device().unwrap()).unwrap();
    lab.owner_pc.connect().unwrap().remove_device(&hex(phone.as_bytes()), true).unwrap();
    assert!(!lab.on_drive().is_active(&phone, u64::MAX >> 1));
    let right = lab.on_drive().head_as_of(n + 1).unwrap();
    lab.cut_people(n);
    let tries = lower(&lab, &lab.anna, right, &PeopleOp::RemoveMember { member: hex(lab.on_drive().members.iter().find(|(id, _)| **id == lab.carl_pc.connect().map_or(**id, |s| s.inner.me.member)).unwrap().0.as_bytes()) });
    let seen: Vec<_> = [&lab.owner_pc, &lab.anna_pc, &new_pc, &lab.owner_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    let waits = lab.owner_pc.connect().unwrap().inner.people().unwrap().kept.lost("people").len();
    // Later there is a second device of Ben again: is the removal said then?
    let code = lab.ben_pc.connect().and_then(|s| s.invite_device()).unwrap();
    Computer::new(lab.dir.path(), "bens third one").join(&code).unwrap();
    lab.owner_pc.connect().unwrap();
    assert!(!lab.on_drive().is_active(&phone, u64::MAX >> 1), "{tries} tries, waiting to be said: {waits}\n{seen:#?}");
}

/// The first recovery code, of an owner whose history was not the right one.
#[test]
fn a_first_recovery_code_is_not_lost() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    lab.anna_pc.connect().unwrap();
    let n = lab.people().next;
    lab.owner.set_recovery_code(&Service::new_recovery_code().unwrap(), None).unwrap();
    lab.cut_people(n);
    lab.anna_pc.connect().unwrap().remove_member("carl", true).unwrap();
    let owner = lab.owner_pc.connect();
    assert!(lab.on_drive().recovery.is_some(), "the owner sees {}", names_of(&owner));
}

/// A drive that takes no more writes: it is full.
struct Full(ServiceFolder);

impl azul_storage::DriveDelegate for Full {
    fn below(&self) -> &dyn Drive {
        &self.0
    }
    fn put_if(&self, _: &str, _: &[u8], _: &Precondition) -> Result<Option<String>> {
        Err(DriveError::Denied { message: String::from("the drive is full") })
    }
}

azul_storage::delegate_drive!(Full);

/// Two histories of a log, each with a line that nobody can write again. The owner opens the log while the drive is full.
#[test]
fn an_owner_opens_a_log_with_two_histories_on_a_full_drive() {
    let lab = lab();
    lab.books.grant("carl", Role::Manager).unwrap();
    for name in ["ben", "anna"] {
        lab.books.grant(name, Role::Editor).unwrap();
    }
    let web = |pc: &Computer, text: &str| pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().append(text).unwrap();
    web(&lab.carl_pc, "of carl");
    let old = lab.anna.space("books", false).unwrap().moment().unwrap();
    web(&lab.ben_pc, "of ben");
    for name in ["ben", "anna"] {
        lab.carl_pc.connect().unwrap().space("books", false).unwrap().revoke(name).unwrap();
    }
    lab.carl_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
    println!("{}", lines_of(&lab.owner_pc));
    let books = lab.owner_pc.connect().unwrap().space("books", false).unwrap();
    let log = books.log("web").unwrap();
    for number in 2..=log.end().unwrap() {
        books.bucket.delete(&key(&log, number)).unwrap();
    }
    forge_as_of(&log, &lab.anna, 1, &old);
    println!("carl: {}", lines_of(&lab.carl_pc));
    let host = Host { drive: Arc::new(Full(ServiceFolder::new(lab.dir.path()))), ..lab.owner_pc.host() };
    let service = Service::connect(host, "owner").unwrap();
    let space = service.space("books", false).unwrap();
    assert!(!space.log("web").unwrap().read(1, 9).unwrap().is_empty());
}
