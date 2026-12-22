//! The very moment somebody's right to send ends: a file that lands right before the end is written, after the
//! waiting ones were taken in. Its sender hears that it arrived, so it is in the space. What comes after the
//! end is not, whatever a program does that asks nobody.

use azul_storage::ops::list_all;

use super::*;
use crate::{
    chain::{chain_test::forge, ChainOp},
    links::links_test::leave_past_the_desk,
    uploads::uploads_test::{leave_as, put_box},
};

/// What ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Member,
    Device,
    Role,
    /// The role is another one, that sends nothing.
    Lowered,
}

/// The entry that ends it: one of the people log for a member and a device, one of the chain for a role.
fn of_the_people(key: &str, _: &Precondition) -> bool {
    key.starts_with("people/") && key.ends_with(".json")
}

fn of_a_chain(key: &str, _: &Precondition) -> bool {
    key.contains("/c/")
}

/// The owner, and Anna with two devices and a role in `books`.
struct Lab {
    dir: TempDir,
    pc: Computer,
    space: Space,
    annas_pc: Computer,
    anna: Service,
}

impl Lab {
    fn new(role: Role) -> Lab {
        let dir = folder();
        let pc = Computer::new(dir.path(), "owner");
        let owner = pc.connect().unwrap();
        let annas_pc = Computer::new(dir.path(), "anna");
        let anna = annas_pc.join(&owner.invite_member("anna").unwrap()).unwrap();
        Computer::new(dir.path(), "annas phone").join(&anna.invite_device().unwrap()).unwrap();
        let space = owner.space("books", true).unwrap();
        space.drive().unwrap().put("in/form.txt", b"form").unwrap();
        space.grant("anna", role).unwrap();
        space.drive().unwrap();
        Lab { dir, pc, space, annas_pc, anna }
    }

    /// Ends it, with `then` right before the end is written.
    fn end(&self, end: End, then: impl FnOnce() + Send + 'static) {
        let at = if matches!(end, End::Member | End::Device) { of_the_people } else { of_a_chain };
        let (drive, armed) = meanwhile(self.dir.path(), at);
        let owner = Service::connect(Host { drive, ..self.pc.host() }, "owner").unwrap();
        let space = owner.space("books", false).unwrap();
        *armed.lock().unwrap() = Some(Box::new(then));
        match end {
            End::Member => assert!(owner.remove_member("anna", false).unwrap().is_empty()),
            End::Device => assert!(owner.remove_device(&self.anna.info().unwrap().device, false).unwrap().is_empty()),
            End::Role => assert!(!space.revoke("anna").unwrap()),
            End::Lowered => space.grant("anna", Role::Viewer).unwrap(),
        }
        assert!(armed.lock().unwrap().is_none(), "{end:?}: nothing happened meanwhile");
    }

    /// The files, as another start of the owner's program finds them.
    fn files(&self) -> Vec<String> {
        names(self.pc.connect().unwrap().space("books", false).unwrap().drive().unwrap().as_ref())
    }

    fn boxes(&self) -> Vec<(String, Vec<u8>)> {
        let bucket = &self.space.bucket;
        list_all(bucket.as_ref(), "d/").unwrap().into_iter().map(|o| (o.key.clone(), bucket.get(&o.key).unwrap())).collect()
    }
}

type Said = Arc<Mutex<Option<Result<()>>>>;

fn heard(said: &Said) -> Result<()> {
    said.lock().unwrap().take().expect("nothing was sent")
}

/// A file that Anna sends lands while `end` happens to her: it is kept, and nothing she sends after it is.
fn a_member_sends(end: End) {
    let lab = Lab::new(Role::Uploader);
    let kept = lab.anna.space("books", false).unwrap().drive().unwrap();
    let (said, copy) = (Said::default(), Arc::new(Mutex::new(Vec::new())));
    let (tell, keep, program) = (Arc::clone(&said), Arc::clone(&copy), Arc::clone(&kept));
    let below = lab.space.bucket.clone();
    lab.end(end, move || {
        *tell.lock().unwrap() = Some(program.put("in/last.txt", b"last"));
        for object in list_all(below.as_ref(), "d/").unwrap() {
            keep.lock().unwrap().push((object.key.clone(), below.get(&object.key).unwrap()));
        }
    });
    heard(&said).unwrap();
    // After the end: her program, a program that asks nobody, and another file in the place of the one that
    // was taken.
    denied(kept.put("in/late.txt", b"late"));
    leave_as(&lab.space, &lab.anna, "in/late.txt", b"late");
    let [(at, sealed)] = &copy.lock().unwrap()[..] else { panic!("{end:?}: one file was sent") };
    put_box(&lab.space, &lab.anna, at, "in/late.txt", b"late");
    assert_eq!(lab.files(), ["in/form.txt", "in/last.txt"], "{end:?}");
    assert_eq!(lab.space.drive().unwrap().get("in/last.txt").unwrap(), b"last");

    // The very same box, put back after its file was deleted: it was taken once.
    lab.space.drive().unwrap().delete("in/last.txt").unwrap();
    lab.space.bucket.put(at, sealed).unwrap();
    assert_eq!(lab.files(), ["in/form.txt"], "{end:?}");
}

#[test]
fn a_file_that_lands_while_its_sender_is_removed_is_kept_and_nothing_after_it() {
    a_member_sends(End::Member);
}

#[test]
fn a_file_that_lands_while_the_device_that_sends_it_is_removed_is_kept_and_nothing_after_it() {
    a_member_sends(End::Device);
}

#[test]
fn a_file_that_lands_while_the_role_of_its_sender_ends_is_kept_and_nothing_after_it() {
    a_member_sends(End::Role);
}

#[test]
fn a_file_that_lands_while_its_sender_becomes_a_viewer_is_kept_and_nothing_after_it() {
    a_member_sends(End::Lowered);
}

/// The same for a file that a visitor sends through a link Anna made.
fn a_visitor_sends(end: End) {
    let lab = Lab::new(Role::Editor);
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = lab.anna.space("books", false).unwrap().create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let visit = || SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
    let (open, after) = (visit(), visit());
    let said = Said::default();
    let tell = Arc::clone(&said);
    lab.end(end, move || *tell.lock().unwrap() = Some(open.upload("last.txt", b"last")));
    heard(&said).unwrap();
    denied(after.upload("late.txt", b"late"));
    leave_past_the_desk(&after, b"late");
    assert_eq!(lab.files(), ["in/form.txt", "in/last.txt"], "{end:?}");
    assert_eq!(lab.space.drive().unwrap().get("in/last.txt").unwrap(), b"last");
}

#[test]
fn a_file_that_lands_through_a_link_while_its_maker_is_removed_is_kept_and_nothing_after_it() {
    a_visitor_sends(End::Member);
}

#[test]
fn a_file_that_lands_through_a_link_while_the_device_that_made_it_is_removed_is_kept_and_nothing_after_it() {
    a_visitor_sends(End::Device);
}

#[test]
fn a_file_that_lands_through_a_link_while_the_role_of_its_maker_ends_is_kept_and_nothing_after_it() {
    a_visitor_sends(End::Role);
}

#[test]
fn a_file_that_lands_through_a_link_while_its_maker_becomes_a_viewer_is_kept_and_nothing_after_it() {
    a_visitor_sends(End::Lowered);
}

/// The owner removes somebody from a space it cannot open. It notes what landed, and the next one who writes
/// there takes it in: that very file, not another one that was put in its place.
#[test]
fn what_an_owner_without_a_key_notes_is_taken_in_by_the_others() {
    for exchanged in [false, true] {
        let lab = Lab::new(Role::Manager);
        let hers = lab.anna.space("books", false).unwrap();
        hers.revoke("owner").unwrap();
        let owner = lab.pc.connect().unwrap();
        let ulla = Computer::new(lab.dir.path(), "ulla").join(&owner.invite_member("ulla").unwrap()).unwrap();
        hers.grant("ulla", Role::Uploader).unwrap();
        let kept = ulla.space("books", false).unwrap().drive().unwrap();

        let (drive, armed) = meanwhile(lab.dir.path(), of_the_people);
        let owner = Service::connect(Host { drive, ..lab.pc.host() }, "owner").unwrap();
        let said = Said::default();
        let tell = Arc::clone(&said);
        *armed.lock().unwrap() = Some(Box::new(move || *tell.lock().unwrap() = Some(kept.put("in/last.txt", b"last"))));
        owner.remove_member("ulla", false).unwrap();
        heard(&said).unwrap();
        let [(at, _)] = &lab.boxes()[..] else { panic!("the file waits for somebody who has the key") };
        if exchanged {
            put_box(&hers, &ulla, at, "in/last.txt", b"another one");
        }
        let there = names(hers.drive().unwrap().as_ref());
        assert_eq!(there.contains(&"in/last.txt".to_string()), !exchanged, "{there:?}");
        assert!(hers.with_chain(|chain, _| Ok(chain.noted().is_empty())).unwrap(), "a manager looked: the note is used up");
    }
}

/// The other order: the end is there first, and the file lands after it. Its sender hears so.
#[test]
fn a_file_that_lands_after_the_end_is_not_said_to_have_arrived() {
    fn of_a_box(key: &str, _: &Precondition) -> bool {
        key.contains("/d/")
    }
    for by_link in [false, true] {
        let lab = Lab::new(if by_link { Role::Editor } else { Role::Uploader });
        let (drive, armed) = meanwhile(lab.dir.path(), of_a_box);
        let owner = lab.pc.connect().unwrap();
        let removal: Box<dyn FnOnce() + Send> = Box::new(move || drop(owner.remove_member("anna", false).unwrap()));
        let answer = if by_link {
            let write = LinkSettings { write: true, ..LinkSettings::default() };
            let link = lab.anna.space("books", false).unwrap().create_link("in/", &write).unwrap();
            let visitor = Visitor { device: [1; 16], ..Visitor::default() };
            let open = SharedLink::open(LinkDesk::new(drive), &link.url, &visitor).unwrap();
            *armed.lock().unwrap() = Some(removal);
            open.upload("late.txt", b"late")
        } else {
            let anna = Service::connect(Host { drive, ..lab.annas_pc.host() }, "anna").unwrap();
            let kept = anna.space("books", false).unwrap().drive().unwrap();
            *armed.lock().unwrap() = Some(removal);
            kept.put("in/late.txt", b"late")
        };
        assert!(armed.lock().unwrap().is_none(), "nobody was removed meanwhile");
        denied(answer);
        assert!(lab.boxes().is_empty(), "the file was taken back");
        assert_eq!(lab.files(), ["in/form.txt"]);
    }
}

/// The note of one box.
fn arrived(whose: &str, at: &str, hash: &str, people: u64, before: u64) -> ChainOp {
    let whose = whose.to_string();
    ChainOp::Arrived { whose, boxes: [(at.to_string(), hash.to_string())].into(), people, before }
}

/// A manager puts the owner out of her space. He is still an owner of the account, and his devices act.
#[test]
fn an_owner_who_was_put_out_of_a_space_writes_no_note_that_lets_him_in() {
    let lab = Lab::new(Role::Manager);
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = lab.space.create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
    let hers = lab.anna.space("books", false).unwrap();
    hers.revoke("owner").unwrap();
    let owner = lab.pc.connect().unwrap();
    let id = |service: &Service| crate::util::hex(service.inner.me.member.as_bytes());
    let (me, anna) = (id(&owner), id(&lab.anna));
    let chain = || hers.with_chain(|chain, _| Ok(chain.clone())).unwrap();
    let revoked = chain().end_of(&owner.inner.me.member).unwrap();
    let drive = ServiceFolder::new(lab.dir.path());
    let now = || owner.inner.people().unwrap().next;

    // His own file, and one through the link he made: that one would replace what is there.
    let direct = format!("d/00000001-{}.box", "ab".repeat(16));
    put_box(&hers, &owner, &direct, "in/his.txt", b"his");
    leave_past_the_desk(&open, b"his");
    let boxes = lab.boxes();
    assert_eq!(boxes.len(), 2);
    let hash = |sealed: &[u8]| crate::util::hex(&azul_crypto::hash::blake3_256(sealed));
    let removed = {
        // A device of Anna's goes, and one of his own: entries that he may note something for.
        let phone = lab.anna.devices().unwrap().into_iter().find(|d| d.member == "anna" && !d.own).unwrap().id;
        let first = now();
        owner.remove_device(&phone, true).unwrap();
        let second = Computer::new(lab.dir.path(), "tablet").join(&owner.invite_device().unwrap()).unwrap();
        let own = now();
        owner.remove_device(&second.info().unwrap().device, true).unwrap();
        [first, own]
    };
    for (at, sealed) in &boxes {
        for people in [now(), removed[0], removed[1]] {
            for (whose, before) in [(&me, revoked), (&anna, revoked), (&me, 1), (&anna, 1)] {
                let what = arrived(whose, at, &hash(sealed), people, before);
                let entry = forge(&drive, &chain(), &owner.inner.me.keys, now(), what);
                assert!(hers.members().is_err(), "of {whose} as of {people}, {before}");
                drive.delete(&entry).unwrap();
            }
        }
    }
    // What he may write, for a device that was taken out, is about files of that member and as of its role.
    for (whose, people) in [(&anna, removed[0]), (&me, removed[1])] {
        for (at, sealed) in &boxes {
            let chain = chain();
            forge(&drive, &chain, &owner.inner.me.keys, now(), arrived(whose, at, &hash(sealed), people, chain.next));
            hers.members().unwrap();
        }
        let again = lab.annas_pc.connect().unwrap().space("books", false).unwrap();
        assert_eq!(names(again.drive().unwrap().as_ref()), ["in/form.txt"], "of {whose}");
        assert_eq!(again.drive().unwrap().get("in/form.txt").unwrap(), b"form");
        for (at, sealed) in &boxes {
            hers.bucket.put(at, sealed).unwrap();
        }
    }
}

/// A link that ended long ago, of somebody who stays: the moment another one goes does not open it.
#[test]
fn the_moment_somebody_goes_opens_no_link_of_anybody_else() {
    for end in [End::Member, End::Role] {
        let lab = Lab::new(Role::Uploader);
        let write = LinkSettings { write: true, ..LinkSettings::default() };
        let link = lab.space.create_link("in/", &write).unwrap();
        let visitor = Visitor { device: [1; 16], ..Visitor::default() };
        let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
        lab.space.revoke_link(&link.id).unwrap();
        lab.end(end, move || leave_past_the_desk(&open, b"late"));
        assert_eq!(lab.files(), ["in/form.txt"], "{end:?}");
    }
}

/// A device that cannot take a noted file in does not say that the note is used up.
#[test]
fn a_noted_file_that_cannot_be_taken_in_now_is_taken_in_later() {
    let lab = Lab::new(Role::Uploader);
    let kept = lab.anna.space("books", false).unwrap().drive().unwrap();
    let said = Said::default();
    let tell = Arc::clone(&said);
    // The name is below a file: there is no room for it yet.
    lab.end(End::Member, move || *tell.lock().unwrap() = Some(kept.put("in/form.txt/last", b"last")));
    heard(&said).unwrap();
    assert_eq!(lab.files(), ["in/form.txt"]);
    lab.space.drive().unwrap().delete("in/form.txt").unwrap();
    assert_eq!(lab.files(), ["in/form.txt/last"]);
    assert!(lab.pc.connect().unwrap().space("books", false).unwrap().with_chain(|c, _| Ok(c.noted().is_empty())).unwrap());
}

/// Somebody who is out writes the note itself, or an owner notes for somebody who is not out.
#[test]
fn a_note_counts_only_from_those_who_may_write_one() {
    let lab = Lab::new(Role::Uploader);
    let before = lab.pc.connect().unwrap().inner.people().unwrap().next;
    lab.pc.connect().unwrap().remove_member("anna", false).unwrap();
    let at = format!("d/00000001-{}.box", "ab".repeat(16));
    put_box(&lab.space, &lab.anna, &at, "in/late.txt", b"late");
    let hash = crate::util::hex(&azul_crypto::hash::blake3_256(&lab.space.bucket.get(&at).unwrap()));
    let anna = crate::util::hex(lab.anna.inner.me.member.as_bytes());
    let note = |people, before| arrived(&anna, &at, &hash, people, before);
    let drive = ServiceFolder::new(lab.dir.path());
    let len = lab.space.with_chain(|chain, _| Ok(chain.clone())).unwrap().next;
    for what in [note(before, len), note(before, len - 1), note(before, 1), ChainOp::Taken] {
        for as_of in [before, before + 1] {
            let chain = lab.space.with_chain(|chain, _| Ok(chain.clone())).unwrap();
            let entry = forge(&drive, &chain, &lab.anna.inner.me.keys, as_of, what.clone());
            assert!(lab.space.members().is_err(), "{what:?} as of {as_of}");
            drive.delete(&entry).unwrap();
        }
    }
    assert_eq!(lab.files(), ["in/form.txt"]);
}
