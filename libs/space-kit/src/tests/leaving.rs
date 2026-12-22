//! Somebody goes, and nobody who stays loses anything: files on their way, links, the way back in, the key of a
//! space.

use azul_storage::LocalDrive;

use super::*;
use crate::{
    links::links_test::sign_again,
    people::{people_test::append_at, PeopleOp},
    util::{hex, now},
};

fn member(dir: &TempDir, owner: &Service, name: &'static str) -> Service {
    Computer::new(dir.path(), name).join(&owner.invite_member(name).unwrap()).unwrap()
}

fn id_of(service: &Service) -> String {
    service.info().unwrap().device
}

fn write() -> LinkSettings {
    LinkSettings { write: true, ..LinkSettings::default() }
}

fn visit(dir: &TempDir, link: &LinkInfo) -> Result<SharedLink> {
    SharedLink::open(Computer::new(dir.path(), "x").desk(), &link.url, &Visitor { device: [1; 16], ..Visitor::default() })
}

#[test]
fn a_member_of_another_space_cannot_take_a_link_over() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let eve = member(&dir, &owner, "eve");
    let (hr, shop) = (owner.space("hr", true).unwrap(), owner.space("shop", true).unwrap());
    shop.grant("eve", Role::Editor).unwrap();
    hr.drive().unwrap().put("in/form.txt", b"form").unwrap();
    let settings = LinkSettings { expires_at: Some(now() + 60), ..write() };
    let link = hr.create_link("in/", &settings).unwrap();
    // Everything she needs lies in the folder: the record, the list of the files, the files.
    let at = dir.path().join(format!("links/{}.json", link.id));
    let kept = std::fs::read(&at).unwrap();
    let below = |space: &Space| dir.path().join(format!("s/{}", hex(space.id.as_bytes())));
    for part in [".azlin/shares", "data"] {
        copy_tree(&below(&hr).join(part), &below(&shop).join(part));
    }
    std::fs::write(&at, sign_again(&kept, &link.id, &eve, &eve.space("shop", false).unwrap())).unwrap();
    // Her signature holds, and the key of the URL opens nothing for other terms than those it was made for.
    assert!(denied(visit(&dir, &link).map(|_| ())).contains("does not open it"));
    std::fs::write(&at, kept).unwrap();
    visit(&dir, &link).unwrap().upload("cv.txt", b"cv").unwrap();
    assert_eq!(hr.drive().unwrap().get("in/cv.txt").unwrap(), b"cv");
}

#[test]
fn the_links_of_a_computer_that_is_replaced_go_on() {
    let dir = folder();
    let old = Computer::new(dir.path(), "old").connect().unwrap();
    let new = Computer::new(dir.path(), "new").join(&old.invite_device().unwrap()).unwrap();
    let space = old.space("books", true).unwrap();
    space.drive().unwrap().put("in/form.txt", b"form").unwrap();
    let link = space.create_link("in/", &write()).unwrap();
    visit(&dir, &link).unwrap().upload("before.txt", b"1").unwrap();
    assert!(new.remove_device(&id_of(&old), false).unwrap().is_empty());
    visit(&dir, &link).unwrap().upload("after.txt", b"2").unwrap();
    let there = names(new.space("books", false).unwrap().drive().unwrap().as_ref());
    assert_eq!(there, ["in/after.txt", "in/before.txt", "in/form.txt"]);
}

#[test]
fn a_link_that_nobody_takes_files_from_says_so() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = member(&dir, &owner, "anna");
    Computer::new(dir.path(), "annas phone").join(&anna.invite_device().unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    space.drive().unwrap().put("in/form.txt", b"form").unwrap();
    space.grant("anna", Role::Editor).unwrap();
    let link = anna.space("books", false).unwrap().create_link("in/", &write()).unwrap();
    let open = visit(&dir, &link).unwrap();
    open.upload("before.txt", b"1").unwrap();
    // The owner takes the device of somebody else out. It cannot sign for her.
    owner.remove_device(&id_of(&anna), false).unwrap();
    assert!(denied(open.upload("after.txt", b"2")).contains("is gone"));
    assert_eq!(open.read("in/form.txt").unwrap(), b"form", "what it names is read on: she still shares here");
    assert_eq!(names(space.drive().unwrap().as_ref()), ["in/before.txt", "in/form.txt"], "nothing sent before is lost");
    let listed = space.links().unwrap();
    assert_eq!((listed.len(), listed[0].write), (1, false));
}

#[test]
fn the_only_device_of_a_member_stays() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = member(&dir, &owner, "anna");
    for lose in [false, true] {
        assert!(denied(owner.remove_device(&id_of(&owner), lose)).contains("only device"));
        assert!(denied(owner.remove_device(&id_of(&anna), lose)).contains("only device"));
    }
    owner.invite_member("ben").unwrap();
    // With a second one the first can go, and says goodbye itself.
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    owner.remove_device(&id_of(&owner), false).unwrap();
    denied(owner.members());
    assert_eq!(phone.members().unwrap().len(), 3);
    assert!(denied(phone.remove_device(&id_of(&phone), false)).contains("only device"));
}

#[test]
fn nobody_goes_who_has_the_only_key_of_a_space() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = member(&dir, &owner, "anna");
    let made = owner.space("hr", true).unwrap();
    made.drive().unwrap().put("a.txt", b"a").unwrap();
    made.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("hr", false).unwrap();
    hers.revoke("owner").unwrap();
    let entries = owner.inner.people().unwrap().next;
    assert!(denied(owner.remove_member("anna", false)).contains("hr"));
    assert_eq!(owner.inner.people().unwrap().next, entries, "nothing was done");
    denied(hers.revoke("anna"));
    assert_eq!(hers.drive().unwrap().get("a.txt").unwrap(), b"a");
    // Said twice, it is done, and the space that is lost stands in nobody's way.
    assert_eq!(owner.remove_member("anna", true).unwrap(), ["hr"]);
    assert!(matches!(owner.space("hr", false).unwrap().drive(), Err(DriveError::Locked { .. })));
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    phone.space("new", true).unwrap().drive().unwrap().put("b.txt", b"b").unwrap();
}

#[test]
fn a_device_without_a_key_of_its_own_gets_it_from_the_other_one_or_from_the_recovery_code() {
    let dir = folder();
    let laptop = Computer::new(dir.path(), "laptop").connect().unwrap();
    let code = laptop.invite_device().unwrap();
    let space = laptop.space("made in between", true).unwrap();
    space.drive().unwrap().put("a.txt", b"a").unwrap();
    let phone = Computer::new(dir.path(), "phone").join(&code).unwrap();
    let id = id_of(&laptop);
    assert!(denied(phone.remove_device(&id, false)).contains("made in between"));
    // The laptop is lost. With a recovery code from before nothing else is.
    let recovery = Service::new_recovery_code().unwrap();
    assert_eq!(phone.set_recovery_code(&recovery, None).unwrap(), ["made in between"], "the code does not open it yet");
    laptop.space("made in between", false).unwrap().ready().unwrap();
    assert!(phone.set_recovery_code(&recovery, None).unwrap().is_empty());
    assert!(phone.remove_device(&id, false).unwrap().is_empty());
    assert_eq!(phone.space("made in between", false).unwrap().drive().unwrap().get("a.txt").unwrap(), b"a");

    // The same with the code alone: another space, and a phone that is asked for nothing else.
    let tablet_pc = Computer::new(dir.path(), "tablet");
    let join = phone.invite_device().unwrap();
    let other = phone.space("second", true).unwrap();
    other.drive().unwrap().put("b.txt", b"b").unwrap();
    let tablet = tablet_pc.join(&join).unwrap();
    assert!(tablet.remove_device(&id_of(&phone), false).unwrap() == ["second"], "the code opens it, so nothing is lost");
    assert!(matches!(tablet.space("second", false).unwrap().drive(), Err(DriveError::Locked { .. })));
    assert!(tablet.lockdown_cancel(&recovery).unwrap().is_empty());
    assert_eq!(tablet.space("second", false).unwrap().drive().unwrap().get("b.txt").unwrap(), b"b");
}

#[test]
fn a_drive_that_is_in_use_stops_writing_when_somebody_goes() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let (anna, carl) = (member(&dir, &owner, "anna"), member(&dir, &owner, "carl"));
    let ben = member(&dir, &owner, "ben");
    let space = owner.space("books", true).unwrap();
    for (name, role) in [("anna", Role::Manager), ("carl", Role::Manager), ("ben", Role::Editor)] {
        space.grant(name, role).unwrap();
    }
    anna.space("books", false).unwrap().grant("owner", Role::Editor).unwrap();
    // A long pass has this drive for hours.
    let drive = ben.space("books", false).unwrap().drive().unwrap();
    drive.put("one.txt", b"1").unwrap();
    assert_eq!(owner.remove_member("anna", false).unwrap(), ["books"]);
    assert!(denied(drive.put("two.txt", b"2")).contains("waits for one of its managers"));
    assert!(denied(drive.delete("one.txt")).contains("waits"));
    let batch = [azul_storage::BatchPut::new("three.txt", b"3"), azul_storage::BatchPut::new("four.txt", b"4")];
    assert!(drive.put_many(&batch).into_iter().all(|r| r.is_err()));
    assert_eq!(drive.get("one.txt").unwrap(), b"1");
    carl.space("books", false).unwrap().drive().unwrap();
    // The key is another one now: the pass asks for the drive again.
    assert!(denied(drive.put("two.txt", b"2")).contains("try again"));
    let there = names(ben.space("books", false).unwrap().drive().unwrap().as_ref());
    assert_eq!(there, ["one.txt"]);
}

#[test]
fn a_removal_nobody_finished_is_finished_when_an_owner_comes_back() {
    let dir = folder();
    let owner_pc = Computer::new(dir.path(), "owner");
    let owner = owner_pc.connect().unwrap();
    let (anna, ben) = (member(&dir, &owner, "anna"), member(&dir, &owner, "ben"));
    let made = owner.space("books", true).unwrap();
    made.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    hers.grant("ben", Role::Editor).unwrap();
    hers.revoke("owner").unwrap();
    // The entry, and the program stops: the owner has no role there, and nobody else is a manager.
    let member = hex(owner.inner.member_named("anna").unwrap().as_bytes());
    owner.inner.append(&PeopleOp::RemoveMember { member }, None).unwrap();
    let bens = ben.space("books", false).unwrap();
    assert!(denied(bens.drive().unwrap().put("a.txt", b"a")).contains("waits"));
    let again = owner_pc.connect().unwrap();
    bens.drive().unwrap();
    again.space("books", false).unwrap().drive().unwrap();
    bens.drive().unwrap().put("a.txt", b"a").unwrap();
    assert_eq!(bens.members().unwrap().len(), 2);
}

#[test]
fn a_wrong_clock_dates_nobody_elses_entries() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = member(&dir, &owner, "anna");
    let drive = ServiceFolder::new(dir.path());
    let invite = crate::keys::SecretKeys::of_secret(&[9; 32]).unwrap();
    let me = hex(anna.inner.me.member.as_bytes());
    let what = |until| PeopleOp::Invite { invite: invite.public.clone(), member: me.clone(), name: None, until, with_keys: false };
    assert!(anna.inner.append(&what(now() + 8 * 86_400), None).is_err(), "seven days at most");
    // A clock that is a year ahead, or a member that wants a code to last.
    let ahead = now() + 365 * 86_400;
    let people = owner.inner.people().unwrap().clone();
    append_at(&drive, &people, &anna.inner.me.keys, ahead, what(ahead + 60));
    assert!(owner.invitations().unwrap().is_empty());
    // The next codes last a week from now, and the odd one ends.
    owner.invite_member("ben").unwrap();
    let open = owner.invitations().unwrap();
    assert!(open.len() == 1 && open[0].until <= now() + 7 * 86_400);
    owner.withdraw(&open[0].id).unwrap();
    assert!(owner.inner.people().unwrap().too_old().is_empty(), "it was withdrawn on the way");
    Computer::new(dir.path(), "carl").join(&owner.invite_member("carl").unwrap()).unwrap();
}

#[test]
fn a_file_that_is_no_link_and_a_space_that_is_damaged_stand_in_nobodys_way() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    member(&dir, &owner, "anna");
    let (space, other) = (owner.space("books", true).unwrap(), owner.space("other", true).unwrap());
    space.grant("anna", Role::Editor).unwrap();
    other.drive().unwrap();
    std::fs::create_dir_all(dir.path().join("links")).unwrap();
    std::fs::write(dir.path().join("links/abcdefghijkl.json"), vec![b' '; 9 << 20]).unwrap();
    std::fs::write(dir.path().join(format!("s/{}/c/000000000000.json", hex(other.id.as_bytes()))), b"rubbish").unwrap();
    assert!(owner.remove_member("anna", false).is_err(), "the damage is said");
    assert_eq!((space.members().unwrap().len(), space.stamp().unwrap().epoch), (1, 2));
    assert!(space.links().unwrap().is_empty());
    assert_eq!(owner.space_names().unwrap(), ["books", "other"]);
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    phone.space("books", false).unwrap().drive().unwrap().put("a.txt", b"a").unwrap();
}

#[test]
fn a_program_that_is_started_twice_makes_one_account() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let devices: Vec<_> = std::thread::scope(|s| {
        let starts: Vec<_> = (0..3).map(|_| s.spawn(|| pc.connect().unwrap().info().unwrap())).collect();
        starts.into_iter().map(|start| start.join().unwrap().device).collect()
    });
    assert!(devices.iter().all(|device| *device == devices[0]), "{devices:?}");
    assert_eq!(pc.connect().unwrap().members().unwrap().len(), 1);
}

#[test]
fn a_folder_without_locks_is_no_place_for_an_account() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let plain = Host { drive: Arc::new(LocalDrive::new(dir.path())), ..pc.host() };
    assert!(matches!(Service::connect(plain, "owner"), Err(DriveError::Unsupported(_))));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_key_change_leaves_the_boxes_of_later_keys() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let later = "k/00000009-00000000000000000000000000000000/x.box";
    space.bucket.put(later, b"of a device that is further").unwrap();
    owner.invite_device().unwrap();
    owner.withdraw(&owner.invitations().unwrap()[0].id).unwrap();
    assert_eq!(space.stamp().unwrap().epoch, 2);
    let boxes = azul_storage::ops::list_all(space.bucket.as_ref(), "k/").unwrap();
    assert!(boxes.iter().any(|o| o.key == later) && !boxes.iter().any(|o| o.key.starts_with("k/00000001")));
}
