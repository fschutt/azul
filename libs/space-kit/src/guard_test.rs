use azul_storage::{ctl::Quiet, BatchDelete, BatchPut, Drive, ListRequest, Precondition};

use super::GuardedDrive;
use crate::{
    chain::ChainOp,
    space::Gate,
    tests::{folder, Computer},
    util::hex,
    Role,
};

/// A [`GuardedDrive`] is what a member that writes gets from [`crate::Space::drive`].
#[test]
fn a_guarded_drive_sends_every_condition_down_and_no_write_once_the_space_waits() {
    let dir = folder();
    let owner = Computer::new(dir.path(), "owner").connect().unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&owner.invite_member("anna").unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    let hers = anna.space("books", false).unwrap();
    let guarded = GuardedDrive::new(hers.ready().unwrap().files, Gate::of(&hers).unwrap());

    guarded.put("a", b"1").unwrap();
    let first = guarded.head("a").unwrap().etag.unwrap();
    assert!(guarded.put_if("a", b"x", &Precondition::Absent).is_err());
    guarded.put("a", b"2").unwrap();
    let old = Precondition::Matches(first.clone());
    let file = dir.path().join("a file");
    std::fs::write(&file, b"x").unwrap();
    assert!(guarded.put_if("a", b"x", &old).is_err());
    assert!(guarded.put_from_if("a", &mut &b"x"[..], &old).is_err());
    assert!(guarded.put_file_if("a", &file, &old, &Quiet).is_err());
    assert!(guarded.put_many(&[BatchPut { key: "a", bytes: b"x", condition: Some(&old) }])[0].is_err());
    assert!(guarded.delete_many(&[BatchDelete::new("a").of_version(&first)])[0].is_err());
    assert_eq!(guarded.get("a").unwrap(), b"2");

    // Somebody goes, and no manager has looked yet.
    let id = owner.inner.member_named("anna").unwrap();
    space.sign(&ChainOp::Grant { member: hex(id.as_bytes()), role: "uploader".into() }).unwrap();
    let writes = [
        guarded.put("b", b"x"),
        guarded.delete("a"),
        guarded.put_from("b", &mut &b"x"[..]).map(|_| ()),
        guarded.put_if("b", b"x", &Precondition::Absent).map(|_| ()),
        guarded.copy("a", "b"),
        guarded.rename("a", "b"),
        guarded.create_folder("c/"),
        guarded.delete_folder("c/"),
        guarded.remove_empty_folder("c/").map(|_| ()),
        guarded.put_file("b", &file, &Quiet).map(|_| ()),
        guarded.put_from_if("b", &mut &b"x"[..], &Precondition::Absent).map(|_| ()),
        guarded.put_file_if("b", &file, &Precondition::Absent, &Quiet).map(|_| ()),
        guarded.put_many(&[BatchPut::new("b", b"x")]).remove(0).map(|_| ()),
        guarded.delete_many(&[BatchDelete::new("a")]).remove(0),
    ];
    for (n, refused) in writes.into_iter().enumerate() {
        assert!(matches!(refused, Err(azul_storage::DriveError::Denied { .. })), "write {n}: {refused:?}");
    }
    let there = guarded.list(&ListRequest::recursive("")).unwrap().objects;
    assert_eq!(there.iter().filter(|o| !o.key.ends_with('/')).map(|o| o.key.as_str()).collect::<Vec<_>>(), ["a"]);
}
