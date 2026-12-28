use super::*;
use crate::chain::{chain_test::forge, ChainOp};

/// An owner with a space, and Anna, who has joined and has no role yet.
fn team(dir: &TempDir) -> (Service, Space, Service) {
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    (owner, space, anna)
}

#[test]
fn each_role_does_what_it_says() {
    let dir = folder();
    let (_owner, space, anna) = team(&dir);
    space.drive().unwrap().put("a.txt", b"one").unwrap();

    space.grant("anna", Role::Viewer).unwrap();
    let hers = anna.space("books", false).unwrap();
    let drive = hers.drive().unwrap();
    assert_eq!(drive.get("a.txt").unwrap(), b"one");
    assert!(drive.put("b.txt", b"x").is_err() && drive.delete("a.txt").is_err());
    denied(hers.grant("anna", Role::Manager));
    denied(hers.revoke("owner"));
    denied(hers.restore_as_of("a.txt", i64::MAX));
    denied(hers.links());
    denied(hers.log("web").unwrap().append("x"));
    denied(hers.audit());

    space.grant("anna", Role::Editor).unwrap();
    hers.drive().unwrap().put("b.txt", b"two").unwrap();
    assert_eq!(space.drive().unwrap().get("b.txt").unwrap(), b"two");
    denied(hers.grant("anna", Role::Manager));

    space.grant("anna", Role::Manager).unwrap();
    hers.grant("owner", Role::Editor).unwrap();
    assert_eq!(space.role().unwrap(), Role::Editor);
    let mut members: Vec<_> = hers.members().unwrap().into_iter().map(|m| (m.name, m.role)).collect();
    members.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(members, [("anna".to_string(), Role::Manager), ("owner".to_string(), Role::Editor)]);
    denied(hers.revoke("anna"));
    assert!(matches!(hers.grant("nobody", Role::Viewer), Err(DriveError::NotFound { .. })));
}

#[test]
fn an_uploader_adds_files_and_reads_none() {
    let dir = folder();
    let (_owner, space, anna) = team(&dir);
    space.drive().unwrap().put("in/scan.pdf", b"mine").unwrap();
    space.grant("anna", Role::Uploader).unwrap();
    let hers = anna.space("books", false).unwrap();
    let drive = hers.drive().unwrap();
    for refused in [
        denied(drive.get("in/scan.pdf")),
        denied(drive.head("in/scan.pdf")),
        denied(drive.delete("in/scan.pdf")),
        denied(drive.list(&ListRequest::recursive(""))),
        denied(hers.versions("in/scan.pdf")),
        denied(hers.log("web").map(|_| ())),
    ] {
        assert!(refused.contains("reads none"), "{refused}");
    }
    drive.put("in/scan.pdf", b"hers").unwrap();
    drive.put("in/other.pdf", b"other").unwrap();
    assert!(!anywhere(dir.path(), b"hers"));

    // The owner's next look takes them in. Nothing of the owner's is replaced.
    let mine = space.drive().unwrap();
    assert_eq!(names(mine.as_ref()), ["in/other.pdf", "in/scan (2).pdf", "in/scan.pdf"]);
    assert_eq!(mine.get("in/scan.pdf").unwrap(), b"mine");
    assert_eq!(mine.get("in/scan (2).pdf").unwrap(), b"hers");

    // Paths that cannot be a file here, and a box of rubbish, stop nobody.
    for path in [".azlin/keys/x.key", ".azlin/policy.toml"] {
        denied(drive.put(path, b"hostile"));
        crate::uploads::uploads_test::leave_unchecked(&space, &anna, path);
    }
    drive.put("in/scan.pdf/below", b"hostile").unwrap();
    space.bucket.put(&format!("d/00000001-{}.box", "0".repeat(32)), b"rubbish").unwrap();
    space.bucket.put("d/odd", b"rubbish").unwrap();
    drive.put("in/good.pdf", b"good").unwrap();
    let mine = space.drive().unwrap();
    assert_eq!(mine.get("in/good.pdf").unwrap(), b"good");
    assert_eq!(mine.get("in/scan.pdf").unwrap(), b"mine");
    assert_eq!(space.members().unwrap().len(), 2);
    let waiting = azul_storage::ops::list_all(space.bucket.as_ref(), "d/").unwrap().len();
    space.drive().unwrap();
    assert_eq!(azul_storage::ops::list_all(space.bucket.as_ref(), "d/").unwrap().len(), waiting);

    // Out: what she sent before is in the space, and what a program of hers sends past the end is not.
    drive.put("in/last.pdf", b"last").unwrap();
    assert!(!space.revoke("anna").unwrap(), "nothing waits");
    denied(drive.put("in/late.pdf", b"late"));
    crate::uploads::uploads_test::leave_as(&space, &anna, "in/late.pdf", b"late");
    let there = names(space.drive().unwrap().as_ref());
    assert!(there.contains(&"in/last.pdf".to_string()) && !there.contains(&"in/late.pdf".to_string()), "{there:?}");
    denied(hers.drive().map(|_| ()));
}

#[test]
fn a_removed_member_opens_nothing_that_is_written_after() {
    let dir = folder();
    let (_owner, space, anna) = team(&dir);
    space.grant("anna", Role::Editor).unwrap();
    space.drive().unwrap().put("old.txt", b"old").unwrap();
    let hers = anna.space("books", false).unwrap();
    // What she can keep: the key and the encrypted drive as of now.
    let kept = hers.ready().unwrap();
    assert_eq!(kept.files.get("old.txt").unwrap(), b"old");

    space.revoke("anna").unwrap();
    space.drive().unwrap().put("new.txt", b"new").unwrap();
    assert_eq!(space.stamp().unwrap().epoch, 2);
    denied(hers.drive().map(|_| ()));
    assert!(matches!(anna.space("books", false), Err(DriveError::NotFound { .. })));

    // Past every check of the program, with the key she had: the new state does not open.
    let list = kept.files.list(&ListRequest::recursive("").refreshed());
    assert!(list.map_or(true, |page| page.objects.iter().all(|o| o.key != "new.txt")));
    assert!(kept.files.get("new.txt").is_err());
    let index = azul_storage::meta::open_encrypted_drive(
        Arc::new(space.bucket.clone()),
        kept.key.clone(),
        "x",
        "x",
        None,
        false,
    );
    assert!(index.and_then(|d| d.get("new.txt")).is_err());
    let sealed = azul_storage::ops::list_all(space.bucket.as_ref(), "k/").unwrap();
    assert!(!sealed.is_empty());
    for object in sealed {
        let holder = object.key.rsplit('/').next().unwrap().trim_end_matches(".box").to_string();
        let bytes = space.bucket.get(&object.key).unwrap();
        for ctx in 1..=2 {
            let ctx = format!("space/{}/epoch/{ctx}/for/{holder}", crate::util::hex(space.id.as_bytes()));
            assert!(anna.inner.me.keys.open("x", ctx.as_bytes(), &bytes).is_err());
        }
    }

    // Everybody who stays reads both, from the start too.
    assert_eq!(space.drive().unwrap().get("old.txt").unwrap(), b"old");
    // Let back in, she reads everything again.
    space.grant("anna", Role::Viewer).unwrap();
    let back = anna.space("books", false).unwrap().drive().unwrap();
    assert_eq!((back.get("old.txt").unwrap(), back.get("new.txt").unwrap()), (b"old".to_vec(), b"new".to_vec()));
}

#[test]
fn a_removed_member_cannot_bring_in_a_key_or_a_role() {
    let dir = folder();
    let (owner, space, anna) = team(&dir);
    space.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    hers.ready().unwrap();
    let before = owner.inner.people().unwrap().next;
    let me = crate::util::hex(owner.inner.member_named("anna").unwrap().as_bytes());
    owner.remove_member("anna", false).unwrap();
    // She signs what she could have signed before, at the right number and after the right entry.
    let key = crate::util::hex(&[5; 32]);
    let uploads = anna.inner.me.keys.public.kem.clone();
    let rekey = ChainOp::Rekey { epoch: 3, key, uploads, why: "removal".into(), index: 0, first: crate::chain::FirstKey::Unsaid };
    for what in [ChainOp::Grant { member: me, role: "manager".into() }, rekey, ChainOp::Sealed { epoch: 2 }, ChainOp::Seen] {
        for as_of in [before, before + 1] {
            let chain = space.with_chain(|chain, _| Ok(chain.clone())).unwrap();
            forge(&ServiceFolder::new(dir.path()), &chain, &anna.inner.me.keys, as_of, what.clone());
            // The entry is there and nobody takes it. It stops nobody.
            assert_eq!(space.members().unwrap().len(), 1, "{what:?} as of {as_of}");
        }
    }
    assert_eq!(space.members().unwrap().len(), 1);
}

#[test]
fn removing_a_device_or_a_member_from_the_account_changes_every_key_it_knew() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let phone_pc = Computer::new(dir.path(), "phone");
    let (a, b) = (owner.space("a", true).unwrap(), owner.space("b", true).unwrap());
    let phone = phone_pc.join(&owner.invite_device().unwrap()).unwrap();
    phone.space("a", false).unwrap().drive().unwrap().put("x", b"1").unwrap();
    owner.remove_device(&phone.info().unwrap().device, false).unwrap();
    assert_eq!((a.stamp().unwrap().epoch, b.stamp().unwrap().epoch), (2, 2));
    let refused = denied(phone.space("a", false).map(|_| ()));
    assert!(refused.contains("removed"), "{refused}");
    denied(phone_pc.connect().and_then(|s| s.space_names()));
    assert_eq!(a.drive().unwrap().get("x").unwrap(), b"1");
    // It comes back with a new code, as a new device.
    let back = phone_pc.join(&owner.invite_device().unwrap()).unwrap();
    assert_ne!(back.info().unwrap().device, phone.info().unwrap().device);
    assert_eq!(back.space("a", false).unwrap().drive().unwrap().get("x").unwrap(), b"1");
    assert!(matches!(phone_pc.join(&owner.invite_device().unwrap()), Err(DriveError::Conflict { .. })));

    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    a.grant("anna", Role::Viewer).unwrap();
    owner.remove_member("anna", false).unwrap();
    assert_eq!((a.stamp().unwrap().epoch, b.stamp().unwrap().epoch), (3, 2), "she never had the key of b");
    denied(anna.space_names());
    let stamps = (a.stamp().unwrap(), b.stamp().unwrap());
    assert!(owner.remove_member("anna", false).unwrap().is_empty(), "again changes nothing");
    assert_eq!((a.stamp().unwrap(), b.stamp().unwrap()), stamps);
    assert!(matches!(owner.remove_member("nobody", false), Err(DriveError::NotFound { .. })));
}

#[test]
fn a_member_that_got_a_role_before_its_device_joined_reads_once_a_manager_looked() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let space = owner.space("books", true).unwrap();
    space.drive().unwrap().put("a.txt", b"one").unwrap();
    let code = owner.invite_member("anna").unwrap();
    space.grant("anna", Role::Viewer).unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&code).unwrap();
    let hers = anna.space("books", false).unwrap();
    assert!(matches!(hers.drive(), Err(DriveError::Locked { .. })));
    space.drive().unwrap();
    assert_eq!(hers.drive().unwrap().get("a.txt").unwrap(), b"one");
}

/// The role of a member ends and the program stops before anything else.
pub(super) fn end_role(space: &Space, name: &str) {
    let id = space.svc.member_named(name).unwrap();
    space.sign(&ChainOp::Revoke { member: crate::util::hex(id.as_bytes()) }).unwrap();
}

#[test]
fn a_key_change_that_stopped_half_way_is_finished_by_the_next_manager() {
    let dir = folder();
    let owner_pc = Computer::new(dir.path(), "owner");
    let owner = owner_pc.connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    space.drive().unwrap().put("a.txt", b"one").unwrap();
    anna.space("books", false).unwrap().ready().unwrap();
    // The member goes; the process stops before the new key.
    end_role(&space, "anna");
    assert_eq!(space.stamp().unwrap().epoch, 1);
    assert!(space.stamp().unwrap().waits);
    let restarted = owner_pc.connect().unwrap();
    let again = restarted.space("books", false).unwrap();
    assert_eq!(again.drive().unwrap().get("a.txt").unwrap(), b"one");
    assert_eq!(again.stamp().unwrap().epoch, 2);
    assert_eq!(space.drive().unwrap().get("a.txt").unwrap(), b"one", "the other window goes on");
}

#[test]
fn versions_are_listed_and_come_back() {
    let dir = folder();
    let (owner, space, _) = team(&dir);
    let drive = space.drive().unwrap();
    drive.put("notes/plan.txt", b"one").unwrap();
    pause();
    drive.put("notes/plan.txt", b"three").unwrap();
    pause();
    let between = now();
    pause();
    drive.delete("notes/plan.txt").unwrap();
    drive.put("notes/new.txt", b"new").unwrap();

    let versions = space.versions("notes/plan.txt").unwrap();
    let shape: Vec<_> = versions.iter().map(|v| (v.size, v.deleted)).collect();
    assert_eq!(shape, [(0, true), (5, false), (3, false)], "newest first");
    space.restore_version("notes/plan.txt", &versions[2].id).unwrap();
    assert_eq!(space.drive().unwrap().get("notes/plan.txt").unwrap(), b"one");
    let new = space.versions("notes/new.txt").unwrap();
    assert!(matches!(space.restore_version("notes/plan.txt", &new[0].id), Err(DriveError::NotFound { .. })));
    assert!(matches!(space.versions("never.txt"), Err(DriveError::NotFound { .. })));

    // A file, then its folder, as of a time. The key change in between does not matter.
    owner.space("books", false).unwrap().grant("anna", Role::Viewer).unwrap();
    space.revoke("anna").unwrap();
    assert_eq!(space.restore_as_of("notes/plan.txt", between).unwrap().restored, 1);
    assert_eq!(space.drive().unwrap().get("notes/plan.txt").unwrap(), b"three");
    let done = space.restore_as_of("notes/", between).unwrap();
    assert_eq!((done.restored, done.removed), (0, 1));
    assert_eq!(names(space.drive().unwrap().as_ref()), ["notes/plan.txt"]);
    // Nothing is lost: the file that went is a version.
    assert_eq!(space.versions("notes/new.txt").unwrap().len(), 2);
    assert!(matches!(space.restore_as_of("notes/plan.txt", 1), Err(DriveError::NotFound { .. })));
    assert!(matches!(space.restore_as_of("none/", between), Err(DriveError::NotFound { .. })));
}

fn now() -> i64 {
    i64::try_from(crate::util::now()).unwrap()
}

/// Versions are told apart by the second.
fn pause() {
    std::thread::sleep(Duration::from_millis(1100));
}

#[test]
fn a_log_has_one_order_and_shows_a_changed_line() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let owner = pc.connect().unwrap();
    let space = owner.space("books", true).unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    let hers = anna.space("books", false).unwrap();
    let mine = space.log("web").unwrap();
    assert_eq!(mine.append("start").unwrap(), 1);
    std::thread::scope(|s| {
        for who in [&space, &hers] {
            s.spawn(move || {
                for n in 0..5 {
                    who.log("web").unwrap().append(&format!("line {n}")).unwrap();
                }
            });
        }
    });
    let lines = mine.read(1, 100).unwrap();
    assert_eq!(lines.len(), 11);
    assert_eq!(lines.iter().filter(|l| l.by == "anna").count(), 5);
    assert_eq!(hers.log("web").unwrap().read(1, 100).unwrap(), lines);
    assert_eq!(mine.read(10, 100).unwrap(), lines[9..]);
    assert!(space.log("other").unwrap().read(1, 10).unwrap().is_empty());

    // The key changes; the log goes on in the same place, and her lines still name her.
    space.revoke("anna").unwrap();
    // One line between says nothing: from it on she signs nothing that counts.
    assert_eq!(space.log("web").unwrap().append("after").unwrap(), 13);
    assert_eq!(space.log("web").unwrap().read(1, 100).unwrap().len(), 12);
    denied(hers.log("web").map(|_| ()));

    let audit: Vec<_> = space.audit().unwrap().into_iter().map(|l| format!("{}: {}", l.by, l.text)).collect();
    assert_eq!(
        audit,
        ["owner: made the space", "owner: gave anna the role editor", "owner: removed anna", "owner: changed the key (key 2)"]
    );
    denied(space.log("audit").unwrap().append("x"));
    assert_eq!(space.log("audit").unwrap().read(2, 1).unwrap()[0].text, "gave anna the role editor");

    // A line that is exchanged for another one: whoever has not read the log sees it, and whoever has puts it right.
    let lines = azul_storage::ops::list_all(space.bucket.as_ref(), "l/").unwrap();
    let (third, fourth) = (&lines[2].key, &lines[3].key);
    let real = space.bucket.get(third).unwrap();
    space.bucket.put(third, &space.bucket.get(fourth).unwrap()).unwrap();
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap().space("books", false).unwrap();
    assert!(matches!(phone.log("web").unwrap().read(1, 100), Err(DriveError::Corrupt { .. })));
    assert_eq!(space.log("web").unwrap().read(1, 100).unwrap().len(), 12);
    space.bucket.delete(third).unwrap();
    assert!(matches!(phone.log("web").unwrap().read(1, 100), Err(DriveError::Corrupt { .. })));
    let again = pc.connect().unwrap().space("books", false).unwrap();
    assert_eq!(again.log("web").unwrap().read(1, 100).unwrap().len(), 12);
    assert_eq!(space.bucket.get(third).unwrap(), real);
    assert_eq!(phone.log("web").unwrap().read(1, 100).unwrap().len(), 12);
}

#[test]
fn two_devices_that_make_the_same_space_at_once_have_one() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    std::thread::scope(|s| {
        for (service, name) in [(&owner, "a.txt"), (&phone, "b.txt")] {
            s.spawn(move || {
                let space = service.space("team", true).unwrap();
                space.drive().unwrap().put(name, b"x").unwrap();
            });
        }
    });
    for service in [&owner, &phone] {
        assert_eq!(names(service.space("team", false).unwrap().drive().unwrap().as_ref()), ["a.txt", "b.txt"]);
    }
}

#[test]
fn two_managers_that_look_after_a_removal_at_once_agree_on_one_key() {
    let dir = folder();
    let (owner, space, anna) = team(&dir);
    let ben = Computer::new(dir.path(), "ben-pc").join(&owner.invite_member("ben").unwrap()).unwrap();
    space.grant("anna", Role::Manager).unwrap();
    space.grant("ben", Role::Viewer).unwrap();
    space.drive().unwrap().put("a.txt", b"one").unwrap();
    let hers = anna.space("books", false).unwrap();
    hers.ready().unwrap();
    end_role(&space, "ben");
    std::thread::scope(|s| {
        for (who, name) in [(&space, "from me"), (&hers, "from anna")] {
            s.spawn(move || who.drive().unwrap().put(name, b"x").unwrap());
        }
    });
    assert_eq!((space.stamp().unwrap().epoch, hers.stamp().unwrap().epoch), (2, 2));
    for who in [&space, &hers] {
        assert_eq!(names(who.drive().unwrap().as_ref()), ["a.txt", "from anna", "from me"]);
        assert_eq!(who.drive().unwrap().get("a.txt").unwrap(), b"one");
    }
    assert!(ben.space("books", false).is_err());
}

#[test]
fn a_damaged_space_does_not_keep_a_member_in_the_others() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = Computer::new(dir.path(), "anna-pc").join(&owner.invite_member("anna").unwrap()).unwrap();
    let spaces: Vec<_> = ["a", "b", "c"].iter().map(|name| owner.space(name, true).unwrap()).collect();
    for space in &spaces {
        space.grant("anna", Role::Editor).unwrap();
    }
    // The spaces are looked at in the order of their ids: the first one is the damaged one.
    let first = spaces.iter().min_by_key(|s| *s.id.as_bytes()).unwrap().name().to_string();
    let damaged = spaces.iter().find(|s| s.name() == first).unwrap();
    damaged.bucket.put("c/000000000000.json", b"rubbish").unwrap();
    // This device has read the space before: it puts it right.
    assert!(owner.remove_member("anna", false).unwrap().is_empty());
    for space in &spaces {
        assert_eq!(space.members().unwrap().len(), 1);
        assert_eq!(space.stamp().unwrap().epoch, 2, "{} has a new key", space.name());
    }
    denied(anna.space_names());
}
