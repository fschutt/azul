//! The very moment somebody's right to send ends: a file that lands right before the end is written, after the
//! waiting ones were taken in. Its sender hears that it arrived, so it is in the space. What comes after the
//! end is not, whatever a program does that asks nobody.

use azul_storage::ops::list_all;

use super::*;
use crate::{
    chain::{chain_test::forge, ChainOp},
    held::Why,
    links::links_test::{bring_back, leave_past_the_desk, leave_without_the_key, mark_ended},
    uploads::uploads_test::{leave_as, leave_forged, leave_unchecked, put_box},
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
    annas_phone: Service,
}

impl Lab {
    fn new(role: Role) -> Lab {
        let dir = folder();
        let pc = Computer::new(dir.path(), "owner");
        let owner = pc.connect().unwrap();
        let annas_pc = Computer::new(dir.path(), "anna");
        let anna = annas_pc.join(&owner.invite_member("anna").unwrap()).unwrap();
        let annas_phone = Computer::new(dir.path(), "annas phone").join(&anna.invite_device().unwrap()).unwrap();
        let space = owner.space("books", true).unwrap();
        space.drive().unwrap().put("in/form.txt", b"form").unwrap();
        space.grant("anna", role).unwrap();
        space.drive().unwrap();
        Lab { dir, pc, space, annas_pc, anna, annas_phone }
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

/// What a manager sees of the files that are held: who sent them, and for which path.
fn held(space: &Space) -> Vec<(String, String)> {
    space.held_files().unwrap().into_iter().map(|file| (file.by, file.path)).collect()
}

fn gone<T: std::fmt::Debug>(result: Result<T>) {
    assert!(matches!(result, Err(DriveError::NotFound { .. })), "{result:?}");
}

/// `last.txt` of `by` was sent in time and nobody could note it. It is not in the space, it is not lost, and it
/// comes in when a manager says so.
fn is_held_until_a_manager_takes_it_in(space: &Space, by: &str, case: &str) {
    let there = names(space.drive().unwrap().as_ref());
    assert!(!there.contains(&"in/last.txt".to_string()), "{case}: {there:?}");
    let files = space.held_files().unwrap();
    let [file] = &files[..] else { panic!("{case}: {files:?}") };
    assert_eq!((file.by.as_str(), file.path.as_str(), file.size, &file.link), (by, "in/last.txt", 4, &None), "{case}");
    assert!(space.versions("in/last.txt").is_err(), "{case}: it is no version of anything");
    assert_eq!(space.take_held(&file.id).unwrap(), "in/last.txt", "{case}");
    assert_eq!(space.drive().unwrap().get("in/last.txt").unwrap(), b"last", "{case}");
    assert!(held(space).is_empty(), "{case}");
    gone(space.take_held(&file.id));
    let name = file.id.rsplit_once('-').unwrap().0;
    assert!(list_all(space.bucket.as_ref(), "h/").unwrap().iter().all(|object| !object.key.contains(name)), "{case}");
}

/// The program that removes her stops after the entry that does, or does not look first.
#[test]
fn a_file_that_nobody_noted_is_held_for_a_manager() {
    for stopped in [true, false] {
        let lab = Lab::new(Role::Uploader);
        lab.anna.space("books", false).unwrap().drive().unwrap().put("in/last.txt", b"last").unwrap();
        let owner = lab.pc.connect().unwrap();
        if stopped {
            let member = crate::util::hex(lab.anna.inner.me.member.as_bytes());
            owner.inner.append(&crate::people::PeopleOp::RemoveMember { member }, None).unwrap();
        }
        owner.remove_member("anna", true).unwrap();
        is_held_until_a_manager_takes_it_in(&owner.space("books", false).unwrap(), "anna", &format!("stopped: {stopped}"));
    }
}

/// She leaves by herself, or takes the device out she has in her hands: what the other device sent in that
/// moment nobody lists.
#[test]
fn a_file_that_lands_while_its_sender_leaves_by_itself_is_held_for_a_manager() {
    for role in [true, false] {
        let lab = Lab::new(Role::Uploader);
        // The computer that goes is the one that sends, and the one that ends it is another start of its program.
        let sends = if role { &lab.annas_phone } else { &lab.anna };
        let kept = sends.space("books", false).unwrap().drive().unwrap();
        let (drive, armed) = meanwhile(lab.dir.path(), if role { of_a_chain } else { of_the_people });
        let anna = Service::connect(Host { drive, ..lab.annas_pc.host() }, "anna").unwrap();
        let hers = anna.space("books", false).unwrap();
        *armed.lock().unwrap() = Some(Box::new(move || kept.put("in/last.txt", b"last").unwrap()));
        if role {
            hers.revoke("anna").unwrap();
        } else {
            anna.remove_device(&lab.anna.info().unwrap().device, false).unwrap();
        }
        assert!(armed.lock().unwrap().is_none(), "nothing was sent");
        is_held_until_a_manager_takes_it_in(&lab.space, "anna", &format!("role: {role}"));
    }
}

/// An owner of the account that does not manage the space takes somebody out of the account, or ends a role.
#[test]
fn what_an_owner_that_does_not_manage_the_space_finds_is_held_for_a_manager() {
    for role in [None, Some(Role::Editor)] {
        let lab = Lab::new(Role::Manager);
        let hers = lab.anna.space("books", false).unwrap();
        match role {
            None => drop(hers.revoke("owner").unwrap()),
            Some(role) => hers.grant("owner", role).unwrap(),
        }
        let owner = lab.pc.connect().unwrap();
        let ulla = Computer::new(lab.dir.path(), "ulla").join(&owner.invite_member("ulla").unwrap()).unwrap();
        hers.grant("ulla", Role::Uploader).unwrap();
        let kept = ulla.space("books", false).unwrap().drive().unwrap();

        let (drive, armed) = meanwhile(lab.dir.path(), if role.is_none() { of_the_people } else { of_a_chain });
        let owner = Service::connect(Host { drive, ..lab.pc.host() }, "owner").unwrap();
        let his = role.map(|_| owner.space("books", false).unwrap());
        *armed.lock().unwrap() = Some(Box::new(move || kept.put("in/last.txt", b"last").unwrap()));
        match his {
            None => drop(owner.remove_member("ulla", false).unwrap()),
            Some(his) => drop(his.revoke("ulla").unwrap()),
        }
        assert!(armed.lock().unwrap().is_none(), "nothing was sent");
        assert!(hers.with_chain(|chain, _| Ok(chain.noted().is_empty())).unwrap());
        is_held_until_a_manager_takes_it_in(&hers, "ulla", &format!("{role:?}"));
    }
}

/// The list of held files has nothing in it that nobody of the account sent, and only a manager sees it and
/// decides.
#[test]
fn only_a_manager_decides_and_only_about_files_with_a_proof() {
    let lab = Lab::new(Role::Uploader);
    let owner = lab.pc.connect().unwrap();
    let eve = Computer::new(lab.dir.path(), "eve").join(&owner.invite_member("eve").unwrap()).unwrap();
    let ben = Computer::new(lab.dir.path(), "ben").join(&owner.invite_member("ben").unwrap()).unwrap();
    lab.space.grant("ben", Role::Editor).unwrap();
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = ben.space("books", false).unwrap().create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
    // Eve is of the account and never had a role here. A file in Anna's name that another device signed is no file
    // of Anna, one that names a link and has no proof did not come through it, and rubbish is no file.
    leave_as(&lab.space, &eve, "in/eve.txt", b"eve");
    lab.space.revoke("anna").unwrap();
    lab.space.revoke("ben").unwrap();
    leave_forged(&lab.space, &lab.anna, &eve, "in/forged.txt");
    leave_without_the_key(&open, b"forged");
    leave_unchecked(&lab.space, &lab.anna, ".azlin/sync/x");
    put_box(&lab.space, &lab.anna, "d/+1-zz.box", "in/odd.txt", b"no box has such a name");
    for folder in ["d", "h"] {
        lab.space.bucket.put(&format!("{folder}/00000001-{}.box", "cd".repeat(16)), b"rubbish").unwrap();
    }
    leave_as(&lab.space, &lab.anna, "in/last.txt", b"last");
    assert_eq!(held(&lab.space), [("anna".to_string(), "in/last.txt".to_string())]);

    lab.space.grant("ben", Role::Editor).unwrap();
    let his = ben.space("books", false).unwrap();
    let id = lab.space.held_files().unwrap()[0].id.clone();
    denied(his.held_files());
    denied(his.take_held(&id));
    denied(his.refuse_held(&id));
    for id in ["", "-", "x", "../d/x-y", &id[..id.len() - 1]] {
        gone(lab.space.take_held(id));
        gone(lab.space.refuse_held(id));
    }
    is_held_until_a_manager_takes_it_in(&lab.space, "anna", "a manager");
}

/// Somebody who is out names a file that is there. It is told apart from the versions of that file, it replaces
/// nothing, and a manager gets rid of it.
#[test]
fn a_held_file_replaces_nothing_and_can_be_refused() {
    let lab = Lab::new(Role::Uploader);
    lab.space.revoke("anna").unwrap();
    leave_as(&lab.space, &lab.anna, "in/form.txt", b"another form");
    leave_as(&lab.space, &lab.anna, "in/form.txt", b"rubbish");
    let files = lab.space.held_files().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(lab.space.versions("in/form.txt").unwrap().len(), 1);
    let (form, rubbish) = if files[0].size == 12 { (&files[0], &files[1]) } else { (&files[1], &files[0]) };
    lab.space.refuse_held(&rubbish.id).unwrap();
    gone(lab.space.refuse_held(&rubbish.id));
    gone(lab.space.take_held(&rubbish.id));
    assert_eq!(lab.space.take_held(&form.id).unwrap(), "in/form (2).txt");
    let drive = lab.space.drive().unwrap();
    assert_eq!((drive.get("in/form.txt").unwrap(), drive.get("in/form (2).txt").unwrap()), (b"form".to_vec(), b"another form".to_vec()));
    assert!(held(&lab.space).is_empty());
}

/// Between the list and the word of the manager somebody else, who is out too, puts another file in the place.
#[test]
fn what_a_manager_takes_in_is_the_file_that_was_listed() {
    let lab = Lab::new(Role::Uploader);
    let owner = lab.pc.connect().unwrap();
    let eve = Computer::new(lab.dir.path(), "eve").join(&owner.invite_member("eve").unwrap()).unwrap();
    lab.space.grant("eve", Role::Uploader).unwrap();
    lab.space.revoke("anna").unwrap();
    lab.space.revoke("eve").unwrap();
    leave_as(&lab.space, &lab.anna, "in/last.txt", b"last");
    let id = lab.space.held_files().unwrap()[0].id.clone();
    let lies = list_all(lab.space.bucket.as_ref(), "h/").unwrap()[0].key.clone();
    let sent = lies.replacen("h/", "d/", 1);
    put_box(&lab.space, &eve, &sent, "in/last.txt", b"evil");
    let sealed = lab.space.bucket.get(&sent).unwrap();
    lab.space.bucket.delete(&sent).unwrap();
    lab.space.bucket.put(&lies, &sealed).unwrap();
    gone(lab.space.take_held(&id));
    assert_eq!(names(lab.space.drive().unwrap().as_ref()), ["in/form.txt"]);
    assert_eq!(held(&lab.space), [("eve".to_string(), "in/last.txt".to_string())]);
}

/// A file through a link is held when the maker of the link went, and when somebody had ended the link. It says that it came through the link, and why it is
/// not in the space.
#[test]
fn a_file_through_a_link_is_held_and_says_why() {
    for ended in [false, true] {
        let lab = Lab::new(Role::Editor);
        let write = LinkSettings { write: true, ..LinkSettings::default() };
        let hers = lab.anna.space("books", false).unwrap();
        let link = hers.create_link("in/", &write).unwrap();
        let visitor = Visitor { device: [1; 16], ..Visitor::default() };
        let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
        if ended {
            hers.revoke_link(&link.id).unwrap();
        }
        lab.space.revoke("anna").unwrap();
        leave_past_the_desk(&open, b"late");
        let files = lab.space.held_files().unwrap();
        let [file] = &files[..] else { panic!("ended: {ended}: {files:?}") };
        assert_eq!((file.by.as_str(), file.path.as_str(), file.link.as_deref()), ("anna", "in/file", Some(&link.id[..])));
        assert_eq!(file.why, if ended { Why::LinkHadEnded } else { Why::SenderMayNotSend });
        assert_eq!(names(lab.space.drive().unwrap().as_ref()), ["in/form.txt"]);
    }
}

/// A visitor sent a file and heard that it had arrived. The folder is a synced one: the end of the link gets to the others before the file does, and names no
/// file. The file is not in the space, and a manager sees it and why.
#[test]
fn a_file_that_arrives_after_the_end_of_its_link_is_shown_to_a_manager() {
    let lab = Lab::new(Role::Editor);
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let hers = lab.anna.space("books", false).unwrap();
    let link = hers.create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap().upload("cv.txt", b"cv").unwrap();
    let on_its_way = keep_for_later(&lab.space);
    hers.revoke_link(&link.id).unwrap();
    on_its_way.iter().for_each(|(at, sealed)| lab.space.bucket.put(at, sealed).unwrap());
    assert_eq!(names(hers.drive().unwrap().as_ref()), ["in/form.txt"], "an editor does not decide");
    let files = lab.space.held_files().unwrap();
    let [file] = &files[..] else { panic!("{files:?}") };
    assert_eq!((file.path.as_str(), file.link.as_deref(), file.why), ("in/cv.txt", Some(&link.id[..]), Why::LinkHadEnded));
    assert_eq!(lab.space.take_held(&file.id).unwrap(), "in/cv.txt");
    assert_eq!(lab.files(), ["in/cv.txt", "in/form.txt"]);
}

/// The drive keeps a copy of a file as it was sent, and puts it back after somebody replaced or deleted that file.
#[test]
fn a_file_that_was_taken_in_once_does_not_come_again() {
    let lab = Lab::new(Role::Uploader);
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = lab.space.create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
    open.upload("offer.txt", b"monday").unwrap();
    lab.anna.space("books", false).unwrap().drive().unwrap().put("in/hers.txt", b"hers").unwrap();
    let copies = lab.boxes();
    assert_eq!(copies.len(), 2);
    assert_eq!(lab.files(), ["in/form.txt", "in/hers.txt", "in/offer.txt"]);
    let drive = lab.space.drive().unwrap();
    drive.put("in/offer.txt", b"tuesday").unwrap();
    drive.put("in/hers.txt", b"another text").unwrap();
    let put_back = || copies.iter().for_each(|(at, sealed)| lab.space.bucket.put(at, sealed).unwrap());
    put_back();
    // Another start of the program knows nothing but what lies there.
    assert_eq!(lab.files(), ["in/form.txt", "in/hers.txt", "in/offer.txt"]);
    assert_eq!(lab.space.drive().unwrap().get("in/offer.txt").unwrap(), b"tuesday");
    assert_eq!(lab.space.versions("in/offer.txt").unwrap().len(), 2);
    assert!(lab.boxes().is_empty());
    let drive = lab.space.drive().unwrap();
    drive.delete("in/offer.txt").unwrap();
    drive.delete("in/hers.txt").unwrap();
    put_back();
    assert_eq!(lab.files(), ["in/form.txt"]);
    assert!(held(&lab.space).is_empty());
    // A new file of the same visitor comes in.
    open.upload("offer.txt", b"monday").unwrap();
    assert_eq!(lab.files(), ["in/form.txt", "in/offer.txt"]);
}

/// A manager refused a file, and took another one in. The drive puts both back, where they were held and where they were sent.
#[test]
fn what_a_manager_decided_about_does_not_come_again() {
    let lab = Lab::new(Role::Uploader);
    lab.space.revoke("anna").unwrap();
    leave_as(&lab.space, &lab.anna, "in/one.txt", b"one");
    leave_as(&lab.space, &lab.anna, "in/two.txt", b"two");
    let copies = lab.boxes();
    let files = lab.space.held_files().unwrap();
    let [one, two] = &files[..] else { panic!("{files:?}") };
    lab.space.refuse_held(&one.id).unwrap();
    lab.space.take_held(&two.id).unwrap();
    lab.space.drive().unwrap().delete("in/two.txt").unwrap();
    for folder in ["h/", "d/"] {
        copies.iter().for_each(|(at, sealed)| lab.space.bucket.put(&at.replacen("d/", folder, 1), sealed).unwrap());
        let again = lab.pc.connect().unwrap().space("books", false).unwrap();
        assert_eq!(names(again.drive().unwrap().as_ref()), ["in/form.txt"], "{folder}");
        for space in [&again, &lab.space] {
            assert!(held(space).is_empty(), "{folder}");
            gone(space.take_held(&one.id));
            gone(space.take_held(&two.id));
        }
    }
}

/// Her role ends and so does her link. She gets a role again, and the link stays over: also at the moment she goes
/// once more, and when somebody takes its end out of the record.
#[test]
fn a_link_that_ended_with_its_maker_stays_over_when_the_maker_comes_back() {
    let lab = Lab::new(Role::Editor);
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = lab.anna.space("books", false).unwrap().create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let visit = || SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor);
    let open = visit().unwrap();
    lab.space.revoke("anna").unwrap();
    lab.space.grant("anna", Role::Editor).unwrap();
    let at = lab.dir.path().join(format!("links/{}.json", link.id));
    let record = std::fs::read(&at).unwrap();
    std::fs::write(&at, bring_back(&record, &link.id, &[])).unwrap();
    denied(visit().map(|_| ()));
    leave_past_the_desk(&open, b"late");
    assert_eq!(lab.files(), ["in/form.txt"]);
    std::fs::write(&at, record).unwrap();
    lab.end(End::Role, move || leave_past_the_desk(&open, b"late"));
    assert_eq!(lab.files(), ["in/form.txt"]);
}

/// The hash of a box, as a note has it.
fn hash_of(sealed: &[u8]) -> String {
    crate::util::hex(&azul_crypto::hash::blake3_256(sealed))
}

/// Takes what lies in the uploads away, to put it back later.
fn keep_for_later(space: &Space) -> Vec<(String, Vec<u8>)> {
    let bucket = &space.bucket;
    let boxes = list_all(bucket.as_ref(), "d/").unwrap().into_iter().map(|o| (o.key.clone(), bucket.get(&o.key).unwrap()));
    let boxes: Vec<_> = boxes.collect();
    boxes.iter().for_each(|(at, _)| bucket.delete(at).unwrap());
    boxes
}

/// Somebody names files that are not there yet, while it may, and leaves them when it may not any more. Beside them
/// lies rubbish that nobody can take in.
#[test]
fn nobody_names_files_to_leave_them_later() {
    for (looked, manages) in [(true, false), (false, false), (true, true), (false, true)] {
        let case = format!("a manager looked: {looked}, she managed: {manages}");
        let lab = Lab::new(if manages { Role::Manager } else { Role::Editor });
        let hers = lab.anna.space("books", false).unwrap();
        let write = LinkSettings { write: true, ..LinkSettings::default() };
        let link = hers.create_link("in/form.txt", &write).unwrap();
        let visitor = Visitor { device: [1; 16], ..Visitor::default() };
        let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
        leave_past_the_desk(&open, b"evil");
        leave_as(&hers, &lab.anna, "in/evil.txt", b"evil");
        let kept = keep_for_later(&hers);
        let rubbish = format!("d/00000001-{}.box", "cd".repeat(16));
        hers.bucket.put(&rubbish, b"rubbish").unwrap();
        let mut named: std::collections::BTreeMap<_, _> = kept.iter().map(|(at, sealed)| (at.clone(), hash_of(sealed))).collect();
        named.insert(rubbish, hash_of(b"rubbish"));
        if manages {
            let whose = crate::util::hex(lab.anna.inner.me.member.as_bytes());
            let (people, before) = hers.with_chain(|chain, people| Ok((people.next, chain.next))).unwrap();
            hers.sign(&ChainOp::Arrived { whose, boxes: named.clone(), people, before }).unwrap();
        }
        hers.sign(&ChainOp::LinkEnd { link: link.id.clone(), boxes: named }).unwrap();
        if looked {
            assert_eq!(lab.files(), ["in/form.txt"], "{case}");
        }
        lab.pc.connect().unwrap().remove_member("anna", true).unwrap();
        for _ in 0..2 {
            kept.iter().for_each(|(at, sealed)| lab.space.bucket.put(at, sealed).unwrap());
            assert_eq!(lab.files(), ["in/form.txt"], "{case}");
            assert_eq!(lab.space.drive().unwrap().get("in/form.txt").unwrap(), b"form", "{case}");
        }
        assert!(lab.space.with_chain(|chain, _| Ok(chain.noted().is_empty())).unwrap(), "{case}: every note is used up");
    }
}

/// Two links end on a device that cannot take a file in, because the space waits for a manager. Both files are
/// named by both ends, and each comes in through its own.
#[test]
fn files_of_two_links_that_end_one_after_the_other_arrive() {
    let lab = Lab::new(Role::Editor);
    let owner = lab.pc.connect().unwrap();
    let carl = Computer::new(lab.dir.path(), "carl").join(&owner.invite_member("carl").unwrap()).unwrap();
    lab.space.grant("carl", Role::Viewer).unwrap();
    let hers = lab.anna.space("books", false).unwrap();
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let links = [hers.create_link("in/", &write).unwrap(), hers.create_link("in/", &write).unwrap()];
    for (link, name) in links.iter().zip(["one.txt", "two.txt"]) {
        let desk = Computer::new(lab.dir.path(), "x").desk();
        SharedLink::open(desk, &link.url, &visitor).unwrap().upload(name, name.as_bytes()).unwrap();
    }
    carl.space("books", false).unwrap().revoke("carl").unwrap();
    for link in &links {
        hers.revoke_link(&link.id).unwrap();
    }
    assert_eq!(lab.boxes().len(), 2, "she could not take them in");
    assert_eq!(lab.files(), ["in/form.txt", "in/one.txt", "in/two.txt"]);
}

/// A phone is stolen and taken out at once. What a visitor had sent through a link made on it is held, also after
/// somebody ended the link.
#[test]
fn a_held_file_stays_when_its_link_ends() {
    let lab = Lab::new(Role::Editor);
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = lab.annas_phone.space("books", false).unwrap().create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap().upload("cv.txt", b"cv").unwrap();
    let phone = lab.annas_phone.info().unwrap().device;
    lab.pc.connect().unwrap().remove_device(&phone, true).unwrap();
    lab.space.revoke_link(&link.id).unwrap();
    let again = lab.pc.connect().unwrap().space("books", false).unwrap();
    let files = again.held_files().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].link.as_deref(), Some(&link.id[..]));
    assert_eq!(again.take_held(&files[0].id).unwrap(), "in/cv.txt");
}

/// Nobody is judged during a lockdown: what was sent before comes in when it is over.
#[test]
fn a_lockdown_puts_no_file_aside() {
    let lab = Lab::new(Role::Uploader);
    let owner = lab.pc.connect().unwrap();
    let code = Service::new_recovery_code().unwrap();
    owner.set_recovery_code(&code, None).unwrap();
    lab.anna.space("books", false).unwrap().drive().unwrap().put("in/last.txt", b"last").unwrap();
    owner.lockdown().unwrap();
    assert_eq!(lab.files(), ["in/form.txt"]);
    assert!(held(&lab.space).is_empty());
    owner.lockdown_cancel(&code).unwrap();
    assert_eq!(lab.files(), ["in/form.txt", "in/last.txt"]);
}

/// Somebody who can write to the folder marks a link as ended that is not. Its maker ends it all the same, and then
/// the mark does not matter.
#[test]
fn a_link_that_somebody_marked_as_ended_can_be_ended() {
    let lab = Lab::new(Role::Editor);
    let hers = lab.anna.space("books", false).unwrap();
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = hers.create_link("in/", &write).unwrap();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
    let at = lab.dir.path().join(format!("links/{}.json", link.id));
    let record = std::fs::read(&at).unwrap();
    std::fs::write(&at, mark_ended(&record, &link.id)).unwrap();
    hers.revoke_link(&link.id).unwrap();
    gone(hers.revoke_link(&link.id));
    std::fs::write(&at, bring_back(&record, &link.id, &[])).unwrap();
    leave_past_the_desk(&open, b"late");
    assert_eq!(lab.files(), ["in/form.txt"]);
    let audit: Vec<_> = lab.space.audit().unwrap().into_iter().map(|line| (line.by, line.text)).collect();
    let ended = audit.iter().filter(|line| **line == ("anna".to_string(), format!("ended the link {}", link.id)));
    assert_eq!(ended.count(), 1, "{audit:?}");
}

/// A file that is held stands in the way of an owner that cannot open the space only until a manager looked.
#[test]
fn a_held_file_keeps_nobody_in_the_account() {
    let lab = Lab::new(Role::Manager);
    let hers = lab.anna.space("books", false).unwrap();
    let owner = lab.pc.connect().unwrap();
    let join = |name: &'static str| Computer::new(lab.dir.path(), name).join(&owner.invite_member(name).unwrap()).unwrap();
    let (ulla, _ben) = (join("ulla"), join("ben"));
    hers.grant("ulla", Role::Uploader).unwrap();
    hers.grant("ben", Role::Uploader).unwrap();
    hers.revoke("owner").unwrap();
    owner.remove_member("ulla", false).unwrap();
    leave_as(&hers, &ulla, "in/last.txt", b"last");
    assert!(denied(owner.remove_member("ben", false)).contains("One of their managers"));
    hers.drive().unwrap();
    owner.remove_member("ben", false).unwrap();
    is_held_until_a_manager_takes_it_in(&hers, "ulla", "after ben went");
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
            for (whose, before) in [(&me, revoked), (&anna, revoked), (&me, 1), (&anna, 1), (&me, chain().next), (&anna, chain().next)] {
                let what = arrived(whose, at, &hash(sealed), people, before);
                forge(&drive, &chain(), &owner.inner.me.keys, now(), what);
                assert!(chain().noted().is_empty(), "of {whose} as of {people}, {before}");
            }
        }
    }
    // Nor alone, with the key of a link he knows from when he managed the space: Anna made it on a phone that is
    // gone, and a file through it would replace one.
    let phone = Computer::new(lab.dir.path(), "new phone").join(&lab.anna.invite_device().unwrap()).unwrap();
    let link = phone.space("books", false).unwrap().create_link("in/", &write).unwrap();
    let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
    let gone = now();
    lab.anna.remove_device(&phone.info().unwrap().device, true).unwrap();
    let before = lab.boxes().len();
    leave_past_the_desk(&open, b"his");
    let boxes = lab.boxes();
    assert_eq!(boxes.len(), before + 1);
    for (at, sealed) in &boxes {
        let named = [(at.clone(), hash(sealed))].into();
        let ends = ChainOp::LinkEnd { link: link.id.clone(), boxes: named };
        for what in [arrived(&anna, at, &hash(sealed), gone, revoked), arrived(&anna, at, &hash(sealed), gone, chain().next), ends] {
            forge(&drive, &chain(), &owner.inner.me.keys, now(), what.clone());
            assert!(chain().noted().is_empty(), "{what:?}");
        }
    }
    let again = lab.annas_pc.connect().unwrap().space("books", false).unwrap();
    assert_eq!(names(again.drive().unwrap().as_ref()), ["in/form.txt"]);
    assert_eq!(again.drive().unwrap().get("in/form.txt").unwrap(), b"form");
}

/// A link that somebody ended long ago: the moment one goes does not open it, whether it was a link of somebody
/// who stays or of the one who goes.
#[test]
fn the_moment_somebody_goes_opens_no_link_that_was_ended_before() {
    for (end, own) in [(End::Member, false), (End::Role, false), (End::Member, true), (End::Device, true), (End::Role, true)] {
        let lab = Lab::new(if own { Role::Editor } else { Role::Uploader });
        let write = LinkSettings { write: true, ..LinkSettings::default() };
        let maker = if own { lab.anna.space("books", false).unwrap() } else { lab.pc.connect().unwrap().space("books", false).unwrap() };
        let link = maker.create_link("in/", &write).unwrap();
        let visitor = Visitor { device: [1; 16], ..Visitor::default() };
        let open = SharedLink::open(Computer::new(lab.dir.path(), "x").desk(), &link.url, &visitor).unwrap();
        maker.revoke_link(&link.id).unwrap();
        lab.end(end, move || leave_past_the_desk(&open, b"late"));
        assert_eq!(lab.files(), ["in/form.txt"], "{end:?}, own: {own}");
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
    let chain = || lab.space.with_chain(|chain, _| Ok(chain.clone())).unwrap();
    let len = chain().next;
    for what in [note(before, len), note(before, len - 1), note(before, 1), ChainOp::Taken { boxes: vec![at.clone()] }] {
        for as_of in [before, before + 1] {
            forge(&drive, &chain(), &lab.anna.inner.me.keys, as_of, what.clone());
            assert!(chain().noted().is_empty(), "{what:?} as of {as_of}");
        }
    }
    assert_eq!(lab.space.members().unwrap().len(), 1);
    assert_eq!(lab.files(), ["in/form.txt"]);
}
