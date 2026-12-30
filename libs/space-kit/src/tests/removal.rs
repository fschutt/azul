//! What is left to somebody who is gone, past every check of its own program: a removed member, a
//! stolen device, a code in the wrong hands. Each of them can still write to the folder.

use azul_storage::ops::list_all;

use super::*;
use crate::{
    chain::{chain_test::forge, ChainOp},
    people::PeopleOp,
    util::hex,
};

fn hex_id(space: &Space) -> String {
    hex(space.id.as_bytes())
}

fn member(dir: &TempDir, owner: &Service, name: &'static str) -> Service {
    Computer::new(dir.path(), name).join(&owner.invite_member(name).unwrap()).unwrap()
}

fn waits<T>(result: Result<T>) {
    let refused = denied(result.map(|_| ()));
    assert!(refused.contains("waits for one of its managers"), "{refused}");
}

fn people_len(service: &Service) -> u64 {
    service.inner.people().unwrap().next
}

fn invite_keys(service: &Service, id: &str) -> crate::keys::PublicKeys {
    let people = service.inner.people().unwrap();
    let invite = people.invites.iter().find(|(key, _)| hex(key.as_bytes()) == id).unwrap().1;
    invite.keys.clone()
}

fn id_of(service: &Service, name: &str) -> String {
    hex(service.inner.member_named(name).unwrap().as_bytes())
}

#[test]
fn an_owner_that_is_no_manager_takes_over_a_space_whose_manager_it_removes() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let mine = owner.space("books", true).unwrap();
    let anna = member(&dir, &owner, "anna");
    mine.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    hers.grant("owner", Role::Editor).unwrap();
    let kept = hers.ready().unwrap();

    assert!(owner.remove_member("anna", false).unwrap().is_empty());
    let stamp = mine.stamp().unwrap();
    assert_eq!((stamp.epoch, stamp.role, stamp.waits), (2, Role::Manager, false));
    mine.drive().unwrap().put("new.txt", b"new").unwrap();
    assert!(kept.files.get("new.txt").is_err());
    assert_eq!(mine.members().unwrap().len(), 1);
}

#[test]
fn a_space_the_remover_cannot_read_takes_no_file_until_its_key_is_changed() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let (anna, ben) = (member(&dir, &owner, "anna"), member(&dir, &owner, "ben"));
    let mine = owner.space("books", true).unwrap();
    mine.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    hers.grant("ben", Role::Editor).unwrap();
    hers.revoke("owner").unwrap();
    let bens = ben.space("books", false).unwrap();
    bens.drive().unwrap().put("old.txt", b"old").unwrap();
    assert!(matches!(owner.space("books", false), Err(DriveError::NotFound { .. })));

    // The owner has no key of the space. It becomes its manager, and says that the space waits.
    assert_eq!(owner.remove_member("anna", false).unwrap(), ["books"]);
    denied(anna.space_names());
    let drive = bens.drive().unwrap();
    assert_eq!(drive.get("old.txt").unwrap(), b"old");
    waits(drive.put("new.txt", b"new"));
    waits(bens.create_link("old.txt", &LinkSettings::default()));
    waits(bens.log("web").unwrap().append("x"));
    waits(bens.restore_as_of("old.txt", i64::MAX));
    // Ben's device has sealed the key to the owner. The next look of the owner changes it.
    let mine = owner.space("books", false).unwrap();
    assert_eq!(mine.drive().unwrap().get("old.txt").unwrap(), b"old");
    assert_eq!(mine.stamp().unwrap().epoch, 3, "one change when the owner left, one now");
    bens.drive().unwrap().put("new.txt", b"new").unwrap();
    assert!(owner.remove_member("anna", false).unwrap().is_empty(), "nothing waits any more");
}

#[test]
fn a_viewer_that_is_the_only_one_left_with_the_key_hands_it_on() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let (anna, ben) = (member(&dir, &owner, "anna"), member(&dir, &owner, "ben"));
    let made = owner.space("books", true).unwrap();
    made.drive().unwrap().put("old.txt", b"old").unwrap();
    made.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    hers.grant("ben", Role::Viewer).unwrap();
    hers.revoke("owner").unwrap();
    assert_eq!(owner.remove_member("anna", false).unwrap(), ["books"]);
    let mine = owner.space("books", false).unwrap();
    assert!(matches!(mine.drive(), Err(DriveError::Locked { .. })));
    let bens = ben.space("books", false).unwrap();
    assert_eq!(bens.drive().unwrap().get("old.txt").unwrap(), b"old");
    mine.drive().unwrap().put("new.txt", b"new").unwrap();
    assert_eq!(mine.stamp().unwrap().epoch, 3);
    assert_eq!(bens.drive().unwrap().get("new.txt").unwrap(), b"new");
}

#[test]
fn a_space_with_another_manager_waits_for_it() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let (anna, carl) = (member(&dir, &owner, "anna"), member(&dir, &owner, "carl"));
    let mine = owner.space("books", true).unwrap();
    for name in ["anna", "carl"] {
        mine.grant(name, Role::Manager).unwrap();
    }
    anna.space("books", false).unwrap().grant("owner", Role::Editor).unwrap();
    let uploader = member(&dir, &owner, "ulla");
    let his = carl.space("books", false).unwrap();
    his.grant("ulla", Role::Uploader).unwrap();
    let box_drive = uploader.space("books", false).unwrap();
    box_drive.drive().unwrap();

    assert_eq!(owner.remove_member("anna", false).unwrap(), ["books"]);
    waits(mine.drive().unwrap().put("new.txt", b"new"));
    waits(box_drive.drive());
    his.drive().unwrap();
    assert_eq!((mine.stamp().unwrap().epoch, mine.stamp().unwrap().role), (2, Role::Editor));
    mine.drive().unwrap().put("new.txt", b"new").unwrap();
    box_drive.drive().unwrap().put("up.txt", b"up").unwrap();
    assert_eq!(names(mine.drive().unwrap().as_ref()), ["new.txt", "up.txt"]);
}

#[test]
fn a_removed_device_signs_nothing_into_any_chain() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    let anna = member(&dir, &owner, "anna");
    let mine = owner.space("mine", true).unwrap();
    // In this one the owner has no role. As an owner of the account it could still end one there.
    owner.space("hers", true).unwrap().grant("anna", Role::Manager).unwrap();
    let hers = anna.space("hers", false).unwrap();
    hers.revoke("owner").unwrap();
    hers.drive().unwrap();
    mine.drive().unwrap();
    let before = people_len(&owner);
    let (epoch, role) = (mine.stamp().unwrap().epoch, hers.stamp().unwrap());

    assert!(owner.remove_device(&phone.info().unwrap().device, false).unwrap().is_empty());
    assert_eq!(mine.stamp().unwrap().epoch, epoch + 1);
    assert_eq!(hers.stamp().unwrap(), role, "the key of this one was never known to it");
    let drive = ServiceFolder::new(dir.path());
    let keys = &phone.inner.me.keys;
    let grant = ChainOp::Grant { member: id_of(&owner, "anna"), role: "manager".into() };
    let revoke = ChainOp::Revoke { member: id_of(&owner, "anna") };
    for (space, what) in [(&mine, grant), (&hers, revoke)] {
        for as_of in [before, before + 1, people_len(&owner)] {
            let chain = space.with_chain(|chain, _| Ok(chain.clone())).unwrap();
            forge(&drive, &chain, keys, as_of, what.clone());
            // It lets nobody in, and stops nobody.
            assert_eq!(space.members().unwrap().len(), 1, "as of {as_of}");
        }
        assert_eq!(space.members().unwrap().len(), 1);
    }
}

#[test]
fn a_code_ends_with_the_device_that_made_it_and_its_keys_open_nothing_new() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    let code = phone.invite_device().unwrap();
    let listed = owner.invitations().unwrap();
    let device = phone.info().unwrap().device;
    assert_eq!((listed.len(), &listed[0].member, &listed[0].by, &listed[0].device), (1, &"owner".into(), &"owner".into(), &device));
    let all = owner.devices().unwrap();
    assert_eq!(all.iter().filter(|d| !d.own).map(|d| (&d.id, d.member.as_str())).collect::<Vec<_>>(), [(&device, "owner")]);
    owner.remove_device(&device, false).unwrap();
    assert_eq!(owner.devices().unwrap().len(), 1);
    assert!(owner.invitations().unwrap().is_empty());
    assert!(list_all(&ServiceFolder::new(dir.path()), "people/i/").unwrap().is_empty(), "its package is gone");
    denied(Computer::new(dir.path(), "thief").join(&code));

    // A code that is taken back: it carried the key, so the key goes.
    let epoch = space.stamp().unwrap().epoch;
    let code = owner.invite_device().unwrap();
    let id = owner.invitations().unwrap()[0].id.clone();
    assert!(owner.withdraw(&id).unwrap().is_empty());
    assert_eq!(space.stamp().unwrap().epoch, epoch + 1);
    denied(Computer::new(dir.path(), "thief").join(&code));
    assert!(matches!(owner.withdraw(&id), Err(DriveError::Conflict { .. })));
    assert!(matches!(owner.withdraw(&"0".repeat(32)), Err(DriveError::NotFound { .. })));
    // One for a new member carries no key.
    owner.invite_member("anna").unwrap();
    owner.withdraw(&owner.invitations().unwrap()[0].id).unwrap();
    assert_eq!(space.stamp().unwrap().epoch, epoch + 1);
}

#[test]
fn a_code_nobody_used_opens_nothing_after_a_lockdown_or_its_last_day() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let code = Service::new_recovery_code().unwrap();
    owner.set_recovery_code(&code, None).unwrap();
    owner.invite_device().unwrap();
    assert_eq!(space.stamp().unwrap().epoch, 1);
    owner.lockdown().unwrap();
    assert_eq!(space.stamp().unwrap().epoch, 2, "the only device made a new key all the same");
    owner.lockdown_cancel(&code).unwrap();

    // A code whose last day is over.
    let invite = crate::keys::SecretKeys::of_secret(&[7; 32]).unwrap();
    let me = id_of(&owner, "owner");
    let what = PeopleOp::Invite { invite: invite.public.clone(), member: me, name: None, until: crate::util::now() - 1, with_keys: true };
    owner.inner.append(&what, None).unwrap();
    assert!(space.stamp().unwrap().waits);
    space.drive().unwrap();
    let stamp = space.stamp().unwrap();
    assert_eq!((stamp.epoch, stamp.waits), (3, false));
    // A clock that is set back does not bring it to life: the log says that it is over.
    let thief = crate::keys::SecretKeys::generate().unwrap();
    let join = PeopleOp::Join { invite: hex(invite.id.as_bytes()), keys: thief.public.clone() };
    let mut people = owner.inner.people().unwrap().clone();
    let refused = people.append(&ServiceFolder::new(dir.path()), &join, &thief, Some(&invite));
    assert!(denied(refused).contains("taken back"));
}

#[test]
fn nobody_takes_over_the_code_of_another_member() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = member(&dir, &owner, "anna");
    let code = owner.invite_member("ben").unwrap();
    let theirs = owner.inner.people().unwrap().invites.keys().copied().collect::<Vec<_>>();
    for id in theirs {
        let id = hex(id.as_bytes());
        let first = std::fs::read_dir(dir.path().join("people")).unwrap().count();
        let keys = invite_keys(&owner, &id);
        let me = id_of(&anna, "anna");
        let what = PeopleOp::Invite { invite: keys, member: me, name: None, until: crate::util::now() + 60, with_keys: false };
        assert!(anna.inner.append(&what, None).is_err());
        assert_eq!(std::fs::read_dir(dir.path().join("people")).unwrap().count(), first);
    }
    // Another package, sealed to the public keys that the log names for the code: every member can make one, with the right key for
    // names in it. It does not open: what the code opens is made with the code.
    let id = owner.invitations().unwrap()[0].id.clone();
    let at = format!("people/i/{id}.box");
    let keys = invite_keys(&owner, &id);
    let drive = ServiceFolder::new(dir.path());
    let real = drive.get(&at).unwrap();
    let package = format!("{{\"names\":\"{}\",\"spaces\":{{}}}}", hex(anna.inner.me.names.as_slice()));
    drive.put(&at, &keys.seal("x", at.as_bytes(), package.as_bytes()).unwrap()).unwrap();
    let ben = Computer::new(dir.path(), "ben");
    assert!(matches!(ben.join(&code), Err(DriveError::Corrupt { .. })));
    drive.put(&at, &real).unwrap();
    assert_eq!(ben.join(&code).unwrap().info().unwrap().member, "ben");
}

/// Whoever writes to the drive puts an older list of a space back before a new device looks at it for the first time. Bob is a
/// member again in that list: what the new device writes would be sealed for him too.
#[test]
fn a_new_device_refuses_a_list_that_is_older_than_its_invitation() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let bob = member(&dir, &owner, "bob");
    let space = owner.space("books", true).unwrap();
    space.grant("bob", Role::Editor).unwrap();
    bob.space("books", false).unwrap().drive().unwrap();
    space.drive().unwrap().put("a.txt", b"a").unwrap();
    let list = dir.path().join("s").join(hex_id(&space)).join("c");
    let older = folder();
    copy_tree(&list, older.path());
    space.revoke("bob").unwrap();
    let code = owner.invite_device().unwrap();
    let phone = Computer::new(dir.path(), "phone");
    let honest = folder();
    copy_tree(dir.path(), honest.path());

    // Every entry that came after the copy is gone again, on a drive that nobody else looks at in the meantime.
    for entry in std::fs::read_dir(&list).unwrap() {
        let path = entry.unwrap().path();
        if !older.path().join(path.file_name().unwrap()).exists() {
            std::fs::remove_file(path).unwrap();
        }
    }
    let joined = phone.join(&code).unwrap();
    let refused = joined.space("books", false);
    assert!(matches!(&refused, Err(DriveError::Corrupt { .. })), "{:?}", refused.map(|_| "the older list was taken"));

    // The same code on the drive as it was: the device is in, reads, and Bob is not among the members.
    let phone = Computer { service: phone.service.clone(), ..Computer::new(honest.path(), "phone") };
    let joined = phone.join(&code).unwrap();
    let theirs = joined.space("books", false).unwrap();
    assert_eq!(theirs.drive().unwrap().get("a.txt").unwrap(), b"a");
    assert!(theirs.members().unwrap().iter().all(|member| member.name != "bob"));
}

/// A newer list never gives way to an older one. Bob is taken out, and then whoever keeps the folder takes away the entries that say so. The computer that has
/// read them does not have Bob in the list again, and puts the entries back.
#[test]
fn a_list_that_got_shorter_lets_nobody_in_again() {
    let dir = folder();
    let owner_pc = Computer::new(dir.path(), "owner");
    let owner = owner_pc.connect().unwrap();
    let bob = member(&dir, &owner, "bob");
    let space = owner.space("books", true).unwrap();
    space.grant("bob", Role::Editor).unwrap();
    bob.space("books", false).unwrap().drive().unwrap();
    let list = dir.path().join("s").join(hex_id(&space)).join("c");
    let entries = || std::fs::read_dir(&list).unwrap().map(|entry| entry.unwrap().file_name()).collect::<std::collections::BTreeSet<_>>();
    let older = entries();
    space.revoke("bob").unwrap();
    let newer = entries();
    assert!(newer.len() > older.len());
    for name in newer.difference(&older) {
        std::fs::remove_file(list.join(name)).unwrap();
    }

    let again = owner_pc.connect().unwrap().space("books", false).unwrap();
    assert!(again.members().unwrap().iter().all(|member| member.name != "bob"));
    again.drive().unwrap().put("a.txt", b"a").unwrap();
    assert!(entries().is_superset(&newer), "the entries are there again");
    assert!(bob.space("books", false).and_then(|space| space.drive()).and_then(|drive| drive.get("a.txt")).is_err());
}

#[test]
fn a_folder_that_no_entry_names_is_no_space_and_a_chain_cannot_be_exchanged() {
    let dir = folder();
    let owner_pc = Computer::new(dir.path(), "owner");
    let owner = owner_pc.connect().unwrap();
    let phone_pc = Computer::new(dir.path(), "phone");
    phone_pc.join(&owner.invite_device().unwrap()).unwrap();
    // The device of an owner makes its own chain for the id of a space, where nobody looks.
    let elsewhere = folder();
    copy_tree(dir.path(), elsewhere.path());
    let real = owner.space("a", true).unwrap();
    let theirs = Space::create_as(&phone_pc.at_copy(elsewhere.path()).connect().unwrap(), real.id, "a").unwrap();
    assert_eq!(theirs.id, real.id);
    let below = |root: &Path, part: &str| root.join(format!("s/{}{part}", hex_id(&real)));

    // As a space nobody registered it is none.
    copy_tree(&below(elsewhere.path(), ""), &dir.path().join(format!("s/{}", "ab".repeat(16))));
    assert_eq!(owner.space_names().unwrap(), ["a"]);
    // In the place of the real one it is refused, by a device that has not seen the real one either.
    std::fs::remove_file(below(dir.path(), "/c/000000000000.json")).unwrap();
    copy_tree(&below(elsewhere.path(), ""), &below(dir.path(), ""));
    assert!(matches!(phone_pc.connect().unwrap().space("a", false), Err(DriveError::Corrupt { .. })));
    // The one that has read it puts the chain back.
    assert_eq!(owner_pc.connect().unwrap().space("a", false).unwrap().members().unwrap().len(), 1);
    assert_eq!(phone_pc.connect().unwrap().space("a", false).unwrap().members().unwrap().len(), 1);
}

#[test]
fn an_index_from_before_a_key_change_is_not_taken_back() {
    for (caches, is_lost) in [(false, false), (true, false), (false, true), (true, true)] {
        let dir = folder();
        let pc = if caches { Computer::with_cache(dir.path(), "owner") } else { Computer::new(dir.path(), "owner") };
        let owner = pc.connect().unwrap();
        let space = owner.space("books", true).unwrap();
        space.drive().unwrap().put("a.txt", b"one").unwrap();
        let anna = member(&dir, &owner, "anna");
        space.grant("anna", Role::Editor).unwrap();
        anna.space("books", false).unwrap().drive().unwrap();
        let index = dir.path().join(format!("s/{}/.azlin", hex_id(&space)));
        let kept = folder();
        copy_tree(&index, kept.path());
        space.drive().unwrap().put("b.txt", b"two").unwrap();
        owner.remove_member("anna", false).unwrap();
        space.drive().unwrap().put("c.txt", b"three").unwrap();
        // Everything of the old index is back, its manifest too. What the newer index is made of lies beside it, or is lost.
        if is_lost {
            std::fs::remove_dir_all(&index).unwrap();
        }
        copy_tree(kept.path(), &index);
        let again = pc.connect().unwrap().space("books", false).unwrap();
        if is_lost {
            assert!(again.drive().is_err(), "caches: {caches}");
        } else {
            // This computer has a copy of the manifest that it wrote last, and puts it back.
            let drive = again.drive().unwrap();
            for (name, text) in [("a.txt", "one"), ("b.txt", "two"), ("c.txt", "three")] {
                assert_eq!(drive.get(name).unwrap(), text.as_bytes(), "caches: {caches}: {name}");
            }
        }
        assert!(space.with_chain(|chain, _| Ok(chain.sealed() == chain.epoch())).unwrap());
    }
}

/// Ben adds the last file. Anna's computer reads that and writes nothing afterwards, so the index that it wrote itself lacks the file. When the index from
/// before a key change comes to lie there, her computer leaves it to the one of Ben to put the newest index back.
#[test]
fn an_index_that_lacks_what_its_computer_has_read_is_not_put_back() {
    use super::apart::{files, files_in};
    let dir = folder();
    let (annas, bens) = (Computer::with_cache(dir.path(), "Anna"), Computer::with_cache(dir.path(), "Ben"));
    let anna = annas.connect().unwrap();
    let space = anna.space("team", true).unwrap();
    let ben = bens.join(&anna.invite_member("Ben").unwrap()).unwrap();
    Computer::new(dir.path(), "Cleo").join(&anna.invite_member("Cleo").unwrap()).unwrap();
    space.grant("Ben", Role::Editor).unwrap();
    space.grant("Cleo", Role::Editor).unwrap();
    space.drive().unwrap().put("one.txt", b"1").unwrap();
    let index = dir.path().join(format!("s/{}/.azlin", hex_id(&space)));
    let before = folder();
    copy_tree(&index, before.path());

    space.revoke("Cleo").unwrap();
    space.drive().unwrap().put("two.txt", b"2").unwrap();
    ben.space("team", false).unwrap().drive().unwrap().put("three.txt", b"3").unwrap();
    // Her program has the space open all the time. One that opens it now takes the index of Ben for its own copy.
    let all = files_in(space.drive().unwrap().as_ref());
    assert_eq!(all.keys().collect::<Vec<_>>(), ["one.txt", "three.txt", "two.txt"]);

    copy_tree(before.path(), &index);
    let manifest = || std::fs::read(index.join("meta/manifest")).unwrap();
    let old = manifest();
    assert!(annas.connect().unwrap().space("team", false).and_then(|space| space.drive()).is_err());
    assert_eq!(manifest(), old);
    for pc in [&bens, &annas] {
        assert_eq!(files(&pc.connect().unwrap()), all, "{}", pc.name);
    }
}

/// The same without a new key. Anna's computer wrote "two.txt" and read "three.txt" of Ben, and then an index from before both comes to lie there. An index
/// with only the files of Anna in it would look like the newest one to somebody who has not seen "three.txt". So her computer refuses the space until the one
/// of Ben has brought the newest index in.
#[test]
fn an_index_that_lacks_what_its_computer_has_read_is_not_brought_in() {
    use super::apart::{files, files_in};
    let dir = folder();
    let (annas, bens) = (Computer::with_cache(dir.path(), "Anna"), Computer::with_cache(dir.path(), "Ben"));
    let anna = annas.connect().unwrap();
    let space = anna.space("team", true).unwrap();
    let ben = bens.join(&anna.invite_member("Ben").unwrap()).unwrap();
    space.grant("Ben", Role::Editor).unwrap();
    space.drive().unwrap().put("one.txt", b"1").unwrap();
    let index = dir.path().join(format!("s/{}/.azlin", hex_id(&space)));
    let before = folder();
    copy_tree(&index, before.path());

    space.drive().unwrap().put("two.txt", b"2").unwrap();
    ben.space("team", false).unwrap().drive().unwrap().put("three.txt", b"3").unwrap();
    // Her program has the space open all the time. One that opens it now takes the index of Ben for its own copy.
    let all = files_in(space.drive().unwrap().as_ref());
    assert_eq!(all.keys().collect::<Vec<_>>(), ["one.txt", "three.txt", "two.txt"]);

    copy_tree(before.path(), &index);
    let manifest = || std::fs::read(index.join("meta/manifest")).unwrap();
    let old = manifest();
    let drive = annas.connect().unwrap().space("team", false).and_then(|space| space.drive());
    assert!(drive.and_then(|drive| drive.list(&ListRequest::recursive("").refreshed())).is_err());
    assert_eq!(manifest(), old);
    for pc in [&bens, &annas] {
        assert_eq!(files(&pc.connect().unwrap()), all, "{}", pc.name);
    }
}

#[test]
fn the_older_keys_stay_through_many_changes() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let owner = pc.connect().unwrap();
    let space = owner.space("books", true).unwrap();
    space.log("web").unwrap().append("line of key 1").unwrap();
    let link = space.create_link("a/", &LinkSettings::default());
    assert!(link.is_err(), "no such folder");
    space.drive().unwrap().put("a/x.txt", b"x").unwrap();
    space.create_link("a/", &LinkSettings::default()).unwrap();
    for epoch in 2..=5 {
        owner.invite_device().unwrap();
        owner.withdraw(&owner.invitations().unwrap()[0].id).unwrap();
        assert_eq!(space.stamp().unwrap().epoch, epoch);
        space.log("web").unwrap().append(&format!("line of key {epoch}")).unwrap();
    }
    assert_eq!(list_all(space.bucket.as_ref(), "o/").unwrap().len(), 1, "one box holds all of them");
    let again = pc.connect().unwrap().space("books", false).unwrap();
    assert_eq!(again.log("web").unwrap().read(1, 10).unwrap().len(), 5);
    assert_eq!((again.ready().unwrap().older.known().len(), again.links().unwrap().len()), (4, 1));

    let last = again.log("web").unwrap().read(1, 10).unwrap()[4].number;

    // Without the box the files are read, and no new key is made: it would lose the older ones.
    let at = list_all(space.bucket.as_ref(), "o/").unwrap()[0].key.clone();
    let kept = space.bucket.get(&at).unwrap();
    space.bucket.delete(&at).unwrap();
    let again = pc.connect().unwrap().space("books", false).unwrap();
    assert_eq!(again.drive().unwrap().get("a/x.txt").unwrap(), b"x");
    // A line that nobody can read any more is not left out: whoever goes by the log would take a shorter one for all there is.
    let log = again.log("web").unwrap();
    assert!(matches!(log.read(1, 10), Err(DriveError::NotArrived { key, .. }) if key == at));
    assert_eq!(log.read(last, 10).unwrap()[0].text, "line of key 5");
    end_member_entry(&owner);
    let read_only = again.drive().unwrap();
    assert_eq!(read_only.get("a/x.txt").unwrap(), b"x");
    assert!(denied(read_only.put("a/y.txt", b"y")).contains(&at), "it names the file that is missing");
    assert!(matches!(again.log("web").unwrap().append("x"), Err(DriveError::NotArrived { key, .. }) if key == at));
    space.bucket.put(&at, &kept).unwrap();
    let again = pc.connect().unwrap().space("books", false).unwrap();
    assert_eq!(again.log("web").unwrap().read(1, 10).unwrap().len(), 5);
    assert_eq!(again.stamp().unwrap().epoch, 6);
}

/// The file with the older keys can arrive later than the entry that names the new key. The space that is open has them as soon as the file is there: the
/// program is not started again for it.
#[test]
fn older_keys_that_arrive_late_are_taken_when_they_come() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let owner = pc.connect().unwrap();
    let space = owner.space("books", true).unwrap();
    space.log("web").unwrap().append("line of key 1").unwrap();
    owner.invite_device().unwrap();
    owner.withdraw(&owner.invitations().unwrap()[0].id).unwrap();
    space.log("web").unwrap().append("line of key 2").unwrap();
    let at = list_all(space.bucket.as_ref(), "o/").unwrap()[0].key.clone();
    let late = space.bucket.get(&at).unwrap();
    space.bucket.delete(&at).unwrap();
    let again = pc.connect().unwrap().space("books", false).unwrap();
    // The log is found, and its second line is read. The first line waits for its key.
    let log = again.log("web").unwrap();
    assert_eq!(log.read(2, 10).unwrap()[0].text, "line of key 2");
    assert!(matches!(log.read(1, 10), Err(DriveError::NotArrived { key, .. }) if key == at));
    space.bucket.put(&at, &late).unwrap();
    assert_eq!(again.log("web").unwrap().read(1, 10).unwrap().len(), 2);
}

/// Something that makes a new key due, and no pass over the spaces: the program stopped.
pub(super) fn end_member_entry(owner: &Service) {
    owner.invite_device().unwrap();
    let id = owner.invitations().unwrap()[0].id.clone();
    owner.inner.append(&PeopleOp::Withdraw { invite: id }, None).unwrap();
}

#[test]
fn a_removed_member_writes_nothing_through_links_and_logs() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = member(&dir, &owner, "anna");
    let mine = owner.space("books", true).unwrap();
    mine.drive().unwrap().put("plan.txt", b"mine").unwrap();
    mine.grant("anna", Role::Editor).unwrap();
    let hers = anna.space("books", false).unwrap();
    let write = LinkSettings { write: true, ..LinkSettings::default() };
    let link = hers.create_link("plan.txt", &write).unwrap();
    let desk = || Computer::new(dir.path(), "x").desk();
    let visitor = Visitor { device: [1; 16], ..Visitor::default() };
    let open = SharedLink::open(desk(), &link.url, &visitor).unwrap();
    let record = dir.path().join(format!("links/{}.json", link.id));
    let kept = std::fs::read(&record).unwrap();
    hers.log("web").unwrap().append("hers").unwrap();
    mine.log("web").unwrap().append("mine").unwrap();
    let shares = dir.path().join(format!("s/{}/.azlin/shares", hex_id(&mine)));
    let kept_shares = folder();
    copy_tree(&shares, kept_shares.path());

    // A link record she puts back after she is out.
    owner.remove_member("anna", false).unwrap();
    std::fs::write(&record, &kept).unwrap();
    copy_tree(kept_shares.path(), &shares);
    assert!(denied(open.upload("x", b"hostile")).contains("does not share"));
    crate::links::links_test::leave_past_the_desk(&open, b"hostile");
    denied(SharedLink::open(desk(), &link.url, &visitor).map(|_| ()));
    assert_eq!(mine.drive().unwrap().get("plan.txt").unwrap(), b"mine");
    assert!(mine.links().unwrap().is_empty());

    // Nobody changes what the maker signed: not the end, not the path, not the name.
    let other = mine.create_link("plan.txt", &write).unwrap();
    let at = dir.path().join(format!("links/{}.json", other.id));
    let mut stored: serde_json::Value = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
    let theirs: serde_json::Value = serde_json::from_slice(&kept).unwrap();
    stored["terms"] = theirs["terms"].clone();
    std::fs::write(&at, serde_json::to_vec(&stored).unwrap()).unwrap();
    assert!(SharedLink::open(desk(), &other.url, &visitor).is_err());

    // A line under the old key, after one under the new key: her program would not write it.
    mine.log("web").unwrap().append("after").unwrap();
    let kit = mine.log("web").unwrap();
    crate::log::log_test::forge(&kit, &anna, 1);
    assert_eq!(kit.append("later").unwrap(), 6);
    let texts = |from| kit.read(from, 100).unwrap().into_iter().map(|l| (l.number, l.text)).collect::<Vec<_>>();
    // The third one says nothing: the library wrote it when she went.
    let all = [(1, "hers"), (2, "mine"), (4, "after"), (6, "later")].map(|(n, t)| (n, t.to_string()));
    assert_eq!(texts(1), all);
    assert_eq!(texts(5), all[3..]);
    let fresh = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    let fresh = fresh.space("books", false).unwrap();
    assert_eq!(fresh.log("web").unwrap().read(5, 100).unwrap().len(), 1, "read from the middle, by a device that saw nothing");
}
