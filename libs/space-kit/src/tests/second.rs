//! What a second reviewer did, on 22 December 2026, with the choice between two histories (`places`), and with what is said again and taken away after
//! it. Each of these broke something then, or stopped somebody.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use azlin_seams::hash32;
use azul_storage::{ops::list_all, Limit, ListPage, ObjectInfo};

use super::*;
use crate::{
    log::log_test::{key, put_line},
    people::{people_test::{append_at, write}, People, PeopleOp, Rank},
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

/// Ben was an owner and set the recovery code (or knows the one that is there). He is removed, and everybody has read that.
#[test]
fn a_removed_owner_who_knows_the_code_does_not_take_the_account() {
    let mut all = Vec::new();
    for his_code in [true, false] {
        let lab = lab();
        lab.owner.set_rank("ben", Rank::Owner).unwrap();
        let code = Service::new_recovery_code().unwrap();
        (if his_code { &lab.ben } else { &lab.owner }).set_recovery_code(&code, None).unwrap();
        let n = lab.people().next;
        lab.owner.remove_member("ben", true).unwrap();
        lab.owner.invite_member("dora").unwrap();
        lab.anna_pc.connect().unwrap();
        lab.carl_pc.connect().unwrap();
        assert!(lab.ben_pc.connect().and_then(|ben| ben.members()).is_err(), "ben is out");
        // Ben's changed program, from his removal on.
        lab.cut_people(n);
        let (drive, ben, code) = (lab.drive(), &lab.ben.inner.me.keys, crate::service::recovery_keys(&code).unwrap());
        append_at(&drive, &lab.on_drive(), ben, now(), PeopleOp::Lockdown);
        append_at(&drive, &lab.on_drive(), ben, now(), PeopleOp::RemoveMember { member: hex(lab.owner.inner.me.member.as_bytes()) });
        append_at(&drive, &lab.on_drive(), &code, now(), PeopleOp::LockdownCancel { device: String::new() });
        // Everybody starts, the owner first and last.
        let seen: Vec<_> = [&lab.owner_pc, &lab.anna_pc, &lab.carl_pc, &lab.ben_pc, &lab.owner_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
        all.push((his_code, seen));
    }
    assert!(all.iter().all(|(_, seen)| !seen[1].contains("ben") && !seen[0].contains("ERROR")), "he set the code, who sees what: {all:#?}");
}

/// The owner's laptop is stolen, and taken out with the phone. Whoever has the laptop has a copy of the folder from before, and an unchanged program.
#[test]
fn a_stolen_device_that_was_taken_out_does_not_come_back() {
    let lab = lab();
    let laptop_pc = Computer::new(lab.dir.path(), "laptop");
    let laptop = laptop_pc.join(&lab.owner.invite_device().unwrap()).unwrap();
    let stolen = laptop.info().unwrap().device;
    let before = folder();
    copy_tree(lab.dir.path(), before.path());
    let thief = laptop_pc.at_copy(before.path());
    // The owner takes it out, at once. Everybody reads that.
    let n = lab.people().next;
    lab.owner.remove_device(&stolen, true).unwrap();
    lab.anna_pc.connect().unwrap();
    assert!(laptop_pc.connect().and_then(|s| s.members()).is_err(), "the laptop is out");
    // On the copy: a new device, and out with the owner's.
    let service = thief.connect().unwrap();
    let new_pc = Computer { service: laptop_pc.service.clone(), ..Computer::new(before.path(), "new") };
    let new = new_pc.join(&service.invite_device().unwrap()).unwrap();
    new.remove_device(&lab.owner.info().unwrap().device, true).unwrap();
    lab.take_from(&before, "people/");
    let real = new_pc.at_copy(lab.dir.path());
    // Both devices are of an owner, and each history puts the other one out. Nobody can tell which one was stolen: so nobody changes his mind.
    let seen: Vec<_> = [&lab.owner_pc, &lab.anna_pc, &real, &lab.owner_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(!seen[0].contains("ERROR") && !seen[1].contains("ERROR"), "{seen:#?}");
    let new_id = new.inner.device_id();
    for pc in [&lab.owner_pc, &lab.anna_pc] {
        assert!(!pc.connect().unwrap().inner.people().unwrap().is_active(&new_id, u64::MAX >> 1), "{} let the new device in", pc.name);
    }
    // The work goes on, and the thief reads nothing of it.
    lab.owner_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap().put("new.txt", b"after the theft").unwrap();
    let his = real.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive()).and_then(|d| d.get("new.txt"));
    assert!(his.is_err(), "the thief reads {his:?}");
    // Only the list of members stands still, and the message says what to do: somebody deletes the file.
    let owner = lab.owner_pc.connect().unwrap();
    let refused = owner.invite_member("dora").map(|_| ()).unwrap_err().to_string();
    assert!(refused.contains("delete the file") && refused.contains(&at(n)), "{refused}");
    Drive::delete(&lab.drive(), &at(n)).unwrap();
    let owner = lab.owner_pc.connect().unwrap();
    owner.invite_member("dora").unwrap();
    assert!(!lab.on_drive().is_active(&new_id, u64::MAX >> 1) && lab.anna_pc.connect().unwrap().members().is_ok());
}

/// Ben is a plain member with two devices. An entry of him that everybody refuses, and that says `lockdown_cancel`, weighs like one of an owner.
#[test]
fn a_plain_member_does_not_write_the_list_anew() {
    let lab = lab();
    let bens_second = Computer::new(lab.dir.path(), "ben2").join(&lab.ben.invite_device().unwrap()).unwrap();
    let n = lab.people().next;
    // What the owner does from there on: a member with a device, a rank, a recovery code. Then he puts Ben out.
    let dora_pc = Computer::new(lab.dir.path(), "dora");
    dora_pc.join(&lab.owner.invite_member("dora").unwrap()).unwrap();
    lab.owner.set_rank("anna", Rank::Administrator).unwrap();
    lab.owner.set_recovery_code(&Service::new_recovery_code().unwrap(), None).unwrap();
    lab.owner.remove_member("ben", true).unwrap();
    for pc in [&lab.owner_pc, &lab.anna_pc, &lab.carl_pc, &dora_pc] {
        pc.connect().unwrap();
    }
    let right = lab.people().head_as_of(n + 1).unwrap();
    lab.cut_people(n);
    let (drive, ben, base) = (lab.drive(), &lab.ben.inner.me.keys, lab.on_drive());
    let second = PeopleOp::RemoveDevice { device: hex(bens_second.inner.device_id().as_bytes()) };
    // The lower hash wins: he tries until his is.
    let tries = (0u64..).find(|back| {
        append_at(&drive, &base, ben, now() - back, second.clone());
        lab.on_drive().head.as_bytes() < right.as_bytes()
    });
    let after = lab.on_drive();
    write(&drive, &after, ben, 0, now(), &hex(after.head.as_bytes()), &PeopleOp::LockdownCancel { device: String::new() });
    let seen: Vec<_> = [&lab.anna_pc, &lab.carl_pc, &dora_pc, &lab.ben_pc, &lab.owner_pc, &dora_pc, &lab.owner_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    let code = lab.owner_pc.connect().and_then(|s| s.info()).map(|info| info.recovery);
    assert!(seen[0].contains("dora") && !seen[0].contains("ben"), "after {tries:?} tries; the account has a recovery code: {code:?}; {seen:#?}");
}

/// Ben, a manager, is removed. He gives his friend Carl a role as of before, on a cut chain. Anna, a manager whose computer was off, goes on behind it.
#[test]
fn whoever_is_out_gives_his_friend_no_role_with_the_help_of_an_honest_manager() {
    let lab = lab();
    for name in ["anna", "ben"] {
        lab.books.grant(name, Role::Manager).unwrap();
    }
    lab.anna.space("books", false).unwrap().drive().unwrap();
    lab.ben.space("books", false).unwrap().drive().unwrap();
    let before = folder();
    copy_tree(lab.dir.path(), before.path());
    let bens_copy = lab.ben_pc.at_copy(before.path());
    lab.owner.remove_member("ben", true).unwrap();
    let owners = lab.owner_pc.connect().unwrap().space("books", false).unwrap();
    owners.drive().unwrap();
    let key_before = owners.stamp().unwrap().epoch;
    // On his copy, with an unchanged program.
    let his = bens_copy.connect().unwrap().space("books", false).unwrap();
    his.grant("carl", Role::Editor).unwrap();
    his.revoke("carl").unwrap();
    his.grant("carl", Role::Manager).unwrap();
    lab.take_from(&before, "s/");
    let annas = lab.anna_pc.connect().unwrap().space("books", false).and_then(|space| space.drive().map(|_| space));
    let mut seen = Vec::new();
    for pc in [&lab.owner_pc, &lab.anna_pc, &lab.carl_pc, &lab.owner_pc] {
        let space = pc.connect().and_then(|s| s.space("books", false));
        seen.push(format!("{}: {:?}", pc.name, space.and_then(|space| space.members()).map(|m| m.into_iter().map(|m| (m.name, m.role)).collect::<Vec<_>>())));
    }
    let carl = lab.carl_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive()).and_then(|d| d.get("a.txt"));
    assert!(carl.is_err(), "carl reads the space: {carl:?}; anna's start: {:?}; the owner's key before {key_before}; {seen:#?}", annas.map(|_| ()));
}

/// Anna gives Carl a role and shuts her computer. The file is gone. Later the owner gives him one, and takes it. Anna's computer starts.
#[test]
fn a_role_that_was_taken_since_is_not_said_again() {
    let lab = lab();
    lab.books.grant("anna", Role::Manager).unwrap();
    let id = hex(lab.books.id.as_bytes());
    let c = lab.books.with_chain(|chain, _| Ok(chain.next)).unwrap();
    lab.anna.space("books", false).unwrap().grant("carl", Role::Editor).unwrap();
    for object in list_all(&lab.drive(), &format!("s/{id}/c/")).unwrap().into_iter().filter(|o| o.key >= format!("s/{id}/c/{c:012}.json")) {
        Drive::delete(&lab.drive(), &object.key).unwrap();
    }
    lab.books.grant("carl", Role::Viewer).unwrap();
    lab.books.revoke("carl").unwrap();
    let has = |space: &Space| space.members().unwrap().into_iter().any(|m| m.name == "carl");
    assert!(!has(&lab.books));
    let annas = lab.anna_pc.connect().unwrap().space("books", false).unwrap();
    let _ = annas.drive();
    lab.books.drive().unwrap().put("new.txt", b"after the owner took his role").unwrap();
    let reads = lab.carl_pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.drive()).and_then(|d| d.get("new.txt"));
    assert!(!has(&lab.books) && reads.is_err(), "carl has a role: {}, and reads {:?}", has(&lab.books), reads.map(|b| String::from_utf8(b).unwrap()));
}

/// The same with a rank.
#[test]
fn a_rank_that_was_taken_since_is_not_said_again() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    let n = lab.people().next;
    lab.anna_pc.connect().unwrap().set_rank("carl", Rank::Owner).unwrap();
    lab.cut_people(n);
    // The owner's computer has not read it.
    lab.owner.set_rank("carl", Rank::Administrator).unwrap();
    lab.owner.set_rank("carl", Rank::Member).unwrap();
    let mut seen = Vec::new();
    for pc in [&lab.anna_pc, &lab.owner_pc, &lab.carl_pc] {
        seen.push(format!("{}: {}", pc.name, names_of(&pc.connect())));
    }
    assert!(seen[1].contains("carl Member"), "{seen:#?}");
}

/// A server that does not show yet what was written at some places. Its writes know everything.
struct Late {
    below: ServiceFolder,
    from: String,
    on: AtomicBool,
}

impl Late {
    fn hides(&self, key: &str) -> bool {
        self.on.load(Ordering::SeqCst) && key.starts_with("people/") && *key >= *self.from
    }
}

impl azul_storage::DriveDelegate for Late {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>> {
        if self.hides(key) { Err(crate::util::missing(key)) } else { self.below().get_limited(key, limit) }
    }
    fn head(&self, key: &str) -> Result<ObjectInfo> {
        if self.hides(key) { Err(crate::util::missing(key)) } else { self.below().head(key) }
    }
    fn list(&self, request: &ListRequest) -> Result<ListPage> {
        let mut page = self.below().list(request)?;
        page.objects.retain(|o| !self.hides(&o.key));
        Ok(page)
    }
}

azul_storage::delegate_drive!(Late);

/// Anna, an administrator, puts Ben out. Ben deletes that. The owner goes on. Anna's computer starts, and the server shows the newest entry late.
#[test]
fn a_removal_is_not_forgotten_because_the_server_is_late() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Administrator).unwrap();
    let n = lab.people().next;
    lab.anna_pc.connect().unwrap().remove_member("ben", true).unwrap();
    lab.cut_people(n);
    lab.owner.invite_member("dora").unwrap();
    lab.owner.invite_member("emil").unwrap();
    let late = Late { below: lab.drive(), from: at(n + 1), on: AtomicBool::new(true) };
    let started = Service::connect(Host { drive: Arc::new(late), ..lab.anna_pc.host() }, "anna").map(|_| ());
    // From then on the server shows everything.
    let seen: Vec<_> = [&lab.anna_pc, &lab.owner_pc, &lab.anna_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(!seen[2].contains("ben"), "anna started: {started:?}; {seen:#?}");
}

/// A folder where one read fails, or where from one write on nothing is written.
struct Shaky {
    below: ServiceFolder,
    reads: AtomicI64,
    writes: AtomicI64,
    broken: AtomicBool,
}

impl Shaky {
    fn read<T>(&self, read: impl FnOnce(&dyn Drive) -> Result<T>) -> Result<T> {
        if self.reads.fetch_sub(1, Ordering::SeqCst) == 0 {
            self.broken.store(true, Ordering::SeqCst);
            return Err(DriveError::Transport("no answer".into()));
        }
        read(&self.below)
    }
}

impl azul_storage::DriveDelegate for Shaky {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn conditional_writes(&self) -> bool {
        true
    }
    fn get(&self, key: &str) -> Result<Vec<u8>> {
        self.read(|d| d.get(key))
    }
    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>> {
        self.read(|d| d.get_limited(key, limit))
    }
    fn head(&self, key: &str) -> Result<ObjectInfo> {
        self.read(|d| d.head(key))
    }
    fn list(&self, request: &ListRequest) -> Result<ListPage> {
        self.read(|d| d.list(request))
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        if self.writes.fetch_sub(1, Ordering::SeqCst) <= 0 {
            self.broken.store(true, Ordering::SeqCst);
            return Err(DriveError::Transport("no answer".into()));
        }
        self.below().put_if(key, bytes, condition)
    }
}

azul_storage::delegate_drive!(Shaky);

/// Anna's line is lost with a history that was not the right one. While her program says it again one read fails, or the program stops at a write.
#[test]
fn a_line_that_was_lost_is_said_again_whatever_fails() {
    let lab = lab();
    lab.books.grant("anna", Role::Editor).unwrap();
    let log = lab.books.log("web").unwrap();
    log.append("one").unwrap();
    let annas = lab.anna_pc.connect().unwrap().space("books", false).unwrap();
    annas.log("web").unwrap().read(1, 9).unwrap();
    let last = log.append("two").unwrap();
    lab.books.bucket.put(&key(&log, last), b"rubbish").unwrap();
    annas.log("web").unwrap().append("three").unwrap();
    log.append("four").unwrap();
    // The owner's computer puts "two" back.
    lab.owner_pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().read(1, 9).unwrap();
    let (mut lost, mut twice, mut cases) = (Vec::new(), Vec::new(), 0);
    for at_read in [true, false] {
        for n in 0i64..400 {
            let dir = folder();
            copy_tree(lab.dir.path(), dir.path());
            let pc = lab.anna_pc.at_copy(dir.path());
            let (reads, writes) = if at_read { (n, i64::MAX) } else { (i64::MAX, n) };
            let shaky = Arc::new(Shaky { below: ServiceFolder::new(dir.path()), reads: AtomicI64::new(reads), writes: AtomicI64::new(writes), broken: AtomicBool::new(false) });
            let first = Service::connect(Host { drive: shaky.clone(), ..pc.host() }, "anna").and_then(|s| s.space("books", false)).and_then(|s| s.log("web").and_then(|log| log.read(1, 9)));
            let first = first.map(|lines| lines.len());
            if !shaky.broken.load(Ordering::SeqCst) {
                break;
            }
            cases += 1;
            let mut lines = Vec::new();
            for _ in 0..2 {
                let read = pc.connect().and_then(|s| s.space("books", false)).and_then(|s| s.log("web").and_then(|log| log.read(1, 9)));
                lines = read.unwrap().into_iter().map(|line| line.text).collect::<Vec<_>>();
            }
            match lines.iter().filter(|line| *line == "three").count() {
                0 => lost.push((at_read, n, format!("{first:?}"), lines)),
                1 => {}
                _ => twice.push((at_read, n)),
            }
        }
    }
    assert!(lost.is_empty() && twice.is_empty(), "{cases} cases; lost for good (a read, its number, what the program said, the lines): {lost:#?}; twice: {twice:?}");
}

/// Three owners. Each has another one put out, on three histories. They start one after the other, always in the same order.
#[test]
fn three_owners_in_a_ring_do_not_agree_and_nothing_is_shut() {
    let lab = lab();
    for name in ["anna", "ben"] {
        lab.owner.set_rank(name, Rank::Owner).unwrap();
    }
    for pc in [&lab.owner_pc, &lab.anna_pc, &lab.ben_pc] {
        pc.connect().unwrap();
    }
    let mut pcs = Vec::new();
    let mut first = None;
    for (pc, out) in [(&lab.owner_pc, "anna"), (&lab.anna_pc, "ben"), (&lab.ben_pc, "owner")] {
        let dir = folder();
        copy_tree(lab.dir.path(), dir.path());
        let pc = pc.at_copy(dir.path());
        pc.connect().unwrap().remove_member(out, true).unwrap();
        pcs.push(pc.at_copy(lab.dir.path()));
        first.get_or_insert(dir);
    }
    lab.take_from(&first.unwrap(), "people/");
    let n = lab.on_drive().next;
    let mut seen = Vec::new();
    for _ in 0..5 {
        for pc in [&pcs[2], &pcs[1], &pcs[0]] {
            let it = names_of(&pc.connect());
            seen.push(format!("{}: {it}; on the drive {}", pc.name, People::load(&lab.drive(), Kept::default()).map(|p| hex(&p.unwrap().head.as_bytes()[..4])).unwrap_or_else(|e| e.to_string())));
        }
    }
    // Each one's word counts by the list of the next one. It stays so until they talk to each other; nobody is shut out of what he has.
    assert!(seen.iter().all(|line| !line.contains("ERROR")), "{n}: {seen:#?}");
}

/// The owner has replaced the code. His other device has not read that, and goes on behind a list that was cut.
#[test]
fn a_replaced_recovery_code_stays_replaced() {
    let lab = lab();
    let phone_pc = Computer::new(lab.dir.path(), "phone");
    let phone = phone_pc.join(&lab.owner.invite_device().unwrap()).unwrap();
    let (old, new) = (Service::new_recovery_code().unwrap(), Service::new_recovery_code().unwrap());
    lab.owner.set_recovery_code(&old, None).unwrap();
    phone.members().unwrap();
    let n = lab.people().next;
    lab.owner.set_recovery_code(&new, Some(&old)).unwrap();
    lab.cut_people(n);
    phone.remove_member("ben", true).unwrap();
    let mut seen = Vec::new();
    for pc in [&lab.owner_pc, &phone_pc, &lab.owner_pc] {
        let service = pc.connect().unwrap();
        let has = service.inner.people_now().unwrap().recovery.clone();
        let is = |code: &str| has.as_ref() == Some(&crate::service::recovery_keys(code).unwrap().public);
        seen.push((pc.name, is(&old), is(&new)));
    }
    assert!(seen[2].2, "who, the old code is right, the new one is: {seen:?}");
}

/// A member that joined is lost with a history that was not the right one. She had written in the chain of a space, and the owner after her.
#[test]
fn a_space_goes_on_when_a_join_was_lost() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    lab.books.grant("anna", Role::Manager).unwrap();
    lab.anna_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
    let n = lab.people().next;
    // Anna's computer is off. Dora comes, manages the space, and writes there. So does the owner.
    let dora_pc = Computer::new(lab.dir.path(), "dora");
    let dora = dora_pc.join(&lab.owner.invite_member("dora").unwrap()).unwrap();
    lab.books.grant("dora", Role::Manager).unwrap();
    dora.space("books", false).unwrap().grant("carl", Role::Viewer).unwrap();
    lab.books.grant("carl", Role::Editor).unwrap();
    lab.owner_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
    // The files are gone. Anna's computer goes on: it puts Ben out and lets some in.
    lab.cut_people(n);
    let anna = lab.anna_pc.connect().unwrap();
    anna.remove_member("ben", true).map(|_| ()).unwrap_or_else(|e| eprintln!("anna: {e}"));
    for n in 0..6 {
        anna.invite_member(&format!("guest {n}")).unwrap();
    }
    let mut seen = Vec::new();
    for round in 0..3 {
        for pc in [&lab.owner_pc, &lab.anna_pc] {
            let space = pc.connect().and_then(|s| s.space("books", false));
            let act = space.as_ref().map(|space| space.grant("carl", if round % 2 == 0 { Role::Viewer } else { Role::Editor }).map_err(|e| e.to_string())).map_err(|e| e.to_string());
            seen.push((round, pc.name, act.clone().and_then(|act| act)));
        }
    }
    let new = Computer::new(lab.dir.path(), "new").join(&lab.owner_pc.connect().unwrap().invite_device().unwrap()).and_then(|s| s.space("books", false)).map(|_| ()).map_err(|e| e.to_string());
    assert!(seen.iter().skip(2).all(|(_, _, act)| act.is_ok()) && new.is_ok(), "a new device: {new:?}; {seen:#?}");
}

/// A manager with a changed program writes a log anew from its first line on. Dora, whose lines were first, has left.
#[test]
fn a_manager_does_not_write_a_log_anew() {
    let lab = lab();
    for name in ["anna", "ben"] {
        lab.books.grant(name, Role::Editor).unwrap();
    }
    lab.books.grant("carl", Role::Manager).unwrap();
    let web = |s: &Service, text: &str| s.space("books", false).unwrap().log("web").unwrap().append(text).unwrap();
    let carl = lab.carl_pc.connect().unwrap();
    web(&lab.ben, "of ben, who leaves");
    web(&lab.owner, "of the owner");
    web(&lab.anna, "of anna");
    lab.owner.remove_member("ben", true).unwrap();
    for pc in [&lab.owner_pc, &lab.anna_pc, &lab.carl_pc] {
        assert_eq!(pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().read(1, 9).unwrap().len(), 3);
    }
    let log = lab.books.log("web").unwrap();
    let bucket = &lab.books.bucket;
    let hash = |bytes: &[u8]| hash32("azlin-space-kit place of a log v2", &[bytes]);
    let right = hash(&bucket.get(&key(&log, 1)).unwrap());
    for number in 1..=log.end().unwrap() {
        bucket.delete(&key(&log, number)).unwrap();
    }
    let (moment, epoch) = (lab.books.moment().unwrap(), lab.books.stamp().unwrap().epoch);
    let tries = (1..).find(|_| {
        put_line(&log, &carl, epoch, &moment, 1, &"00".repeat(32), "of carl alone");
        hash(&bucket.get(&key(&log, 1)).unwrap()).as_bytes() < right.as_bytes()
    });
    let mut seen = Vec::new();
    for pc in [&lab.owner_pc, &lab.anna_pc, &lab.owner_pc] {
        let lines = pc.connect().unwrap().space("books", false).unwrap().log("web").unwrap().read(1, 9).map(|lines| lines.into_iter().map(|line| line.text).collect::<Vec<_>>());
        seen.push((pc.name, lines.map_err(|e| e.to_string())));
    }
    assert!(seen.iter().all(|(_, lines)| lines.as_ref().is_ok_and(|lines| lines.iter().any(|l| l.contains("ben")))), "after {tries:?} tries: {seen:#?}");
}

/// As above, with nobody who joined: the owner's entries in the chain name a longer list than there is now. Then the way out.
#[test]
fn a_space_goes_on_when_the_list_is_shorter_now() {
    let mut all = Vec::new();
    for guests in [0, 8] {
        let lab = lab();
        lab.owner.set_rank("anna", Rank::Owner).unwrap();
        lab.books.grant("anna", Role::Manager).unwrap();
        lab.anna_pc.connect().unwrap().space("books", false).unwrap().drive().unwrap();
        let n = lab.people().next;
        for guest in ["x", "y", "z"] {
            lab.owner.invite_member(guest).unwrap();
        }
        lab.books.grant("carl", Role::Editor).unwrap();
        lab.cut_people(n);
        let anna = lab.anna_pc.connect().unwrap();
        let _ = anna.remove_member("ben", true);
        for n in 0..guests {
            anna.invite_member(&format!("guest {n}")).unwrap();
        }
        let mut seen = Vec::new();
        for round in 0..3 {
            for pc in [&lab.owner_pc, &lab.anna_pc] {
                let space = pc.connect().and_then(|s| s.space("books", false));
                let act = space.and_then(|space| space.grant("carl", if round % 2 == 0 { Role::Viewer } else { Role::Editor })).map_err(|e| e.to_string());
                seen.push((round, pc.name, act));
            }
        }
        all.push((guests, lab.people().next, seen));
    }
    assert!(all.iter().all(|(_, _, seen)| seen.iter().skip(2).all(|(_, _, act)| act.is_ok())), "{all:#?}");
}

/// As in `a_space_goes_on_when_a_join_was_lost`, and the owner takes his own computer out.
#[test]
fn the_owner_takes_his_old_computer_out_after_a_join_was_lost() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    lab.anna_pc.connect().unwrap();
    let n = lab.people().next;
    let dora = Computer::new(lab.dir.path(), "dora").join(&lab.owner.invite_member("dora").unwrap()).unwrap();
    lab.books.grant("dora", Role::Manager).unwrap();
    dora.space("books", false).unwrap().grant("carl", Role::Viewer).unwrap();
    lab.books.grant("carl", Role::Editor).unwrap();
    lab.cut_people(n);
    let anna = lab.anna_pc.connect().unwrap();
    let _ = anna.remove_member("ben", true);
    for n in 0..6 {
        anna.invite_member(&format!("guest {n}")).unwrap();
    }
    let owner = lab.owner_pc.connect().unwrap();
    let (old, new_pc) = (owner.info().unwrap().device, Computer::new(lab.dir.path(), "new"));
    let new = new_pc.join(&owner.invite_device().unwrap()).unwrap();
    let removed = new.remove_device(&old, true).map_err(|e| e.to_string());
    let opened = new_pc.connect().unwrap().space("books", false).and_then(|space| space.drive()?.get("a.txt")).map_err(|e| e.to_string());
    assert!(removed.is_ok() && opened.is_ok(), "the old one is out: {removed:?}; the new one reads the space: {opened:?}");
}

/// Two windows of one computer. One finds out that the drive is right. The other one goes on with what it had read.
#[test]
fn a_removal_in_the_second_window_counts() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    let anna = lab.anna_pc.connect().unwrap();
    let n = lab.people().next;
    lab.owner.invite_member("dora").unwrap();
    lab.cut_people(n);
    anna.remove_member("ben", true).unwrap();
    // The second window opens. The first one, which has been open all the time, takes Carl out, who has lost his computer.
    lab.owner_pc.connect().unwrap();
    let removed = lab.owner.remove_member("carl", true).map_err(|e| e.to_string());
    let window = names_of(&Ok(lab.owner.clone()));
    let seen: Vec<_> = [&lab.anna_pc, &lab.owner_pc, &lab.carl_pc, &lab.owner_pc, &lab.anna_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(removed.is_err() || !seen[4].contains("carl"), "carl is out: {removed:?}; the window says {window}; {seen:#?}");
}

/// A lockdown that was cancelled is over, also when both are lost.
#[test]
fn a_lockdown_that_is_over_is_not_said_again() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    let code = Service::new_recovery_code().unwrap();
    lab.owner.set_recovery_code(&code, None).unwrap();
    lab.anna_pc.connect().unwrap();
    let n = lab.people().next;
    lab.owner.lockdown().unwrap();
    lab.owner.lockdown_cancel(&code).unwrap();
    let mine = lab.people().head_as_of(n + 1).unwrap();
    lab.cut_people(n);
    // Anna's computer had not read that. It puts Ben out: here with the lower hash.
    let base = lab.on_drive();
    (0u64..).find(|back| {
        append_at(&lab.drive(), &base, &lab.anna.inner.me.keys, now() - back, PeopleOp::RemoveMember { member: hex(lab.ben.inner.me.member.as_bytes()) });
        lab.on_drive().head.as_bytes() < mine.as_bytes()
    });
    let seen: Vec<_> = [&lab.owner_pc, &lab.anna_pc, &lab.carl_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(!seen[1].contains("ERROR"), "{seen:#?}");
}

/// with the code that the owner set, and an unchanged program on a copy of the folder from before.
#[test]
fn a_removed_owner_who_knows_the_owners_code_does_not_take_the_account() {
    let lab = lab();
    lab.owner.set_rank("ben", Rank::Owner).unwrap();
    let code = Service::new_recovery_code().unwrap();
    lab.owner.set_recovery_code(&code, None).unwrap();
    let before = folder();
    copy_tree(lab.dir.path(), before.path());
    let bens_copy = lab.ben_pc.at_copy(before.path());
    lab.owner.remove_member("ben", true).unwrap();
    // The owner has replaced the code since, as he should.
    lab.owner.set_recovery_code(&Service::new_recovery_code().unwrap(), Some(&code)).unwrap();
    lab.anna_pc.connect().unwrap();
    let his = bens_copy.connect().unwrap();
    let own = Service::new_recovery_code().unwrap();
    let done = (his.set_recovery_code(&own, Some(&code)).is_ok(), his.lockdown().is_ok(), his.remove_member("owner", true).is_ok(), his.lockdown_cancel(&own).is_ok());
    lab.take_from(&before, "people/");
    let seen: Vec<_> = [&lab.owner_pc, &lab.anna_pc, &lab.ben_pc, &lab.owner_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(!seen[1].contains("ben"), "{done:?} {seen:#?}");
}

/// The two windows again: the right history is longer than the one that the first window has read.
#[test]
fn a_removal_in_the_second_window_counts_behind_a_longer_list() {
    let lab = lab();
    lab.owner.set_rank("anna", Rank::Owner).unwrap();
    let anna = lab.anna_pc.connect().unwrap();
    let n = lab.people().next;
    lab.owner.invite_member("dora").unwrap();
    lab.cut_people(n);
    anna.remove_member("ben", true).unwrap();
    anna.invite_member("emil").unwrap();
    anna.invite_member("fred").unwrap();
    lab.owner_pc.connect().unwrap();
    let removed = lab.owner.remove_member("carl", true).map_err(|e| e.to_string());
    let seen: Vec<_> = [&lab.anna_pc, &lab.owner_pc, &lab.anna_pc].iter().map(|pc| format!("{}: {}", pc.name, names_of(&pc.connect()))).collect();
    assert!(removed.is_err() || !seen[2].contains("carl"), "carl is out: {removed:?}; {seen:#?}");
}
