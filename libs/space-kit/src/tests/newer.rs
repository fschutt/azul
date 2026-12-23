//! Programs of another version. One that meets a kind of entry that it does not know goes on without it, and reads the rest as the newer one does. One
//! that must not go on is told so, and changes nothing.

use serde_json::json;

use super::*;
use crate::{
    chain::chain_test,
    people::{people_test, People, PeopleOp, FORMAT},
    places::Kept,
    util::{hex, now},
};

fn drive(dir: &TempDir) -> ServiceFolder {
    ServiceFolder::new(dir.path())
}

/// A later version adds a kind of entry to both lists, for example a link with a right to one document.
#[test]
fn an_entry_of_a_kind_that_nobody_here_knows_is_refused_and_the_rest_holds() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let owner = pc.connect().unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&owner.invite_member("anna").unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    let link = json!({ "op": "document_link", "link": "ab".repeat(16), "right": "edit", "until": 0, "keys": { "sign": "AA", "kem": "AA" } });
    // An entry of a kind that is known here, with a field more.
    let more = json!({ "op": "seen", "why": "later" });
    for what in [&link, &more] {
        let people = owner.inner.people_now().unwrap().clone();
        let prev = hex(people.end().head.as_bytes());
        people_test::write(&drive(&dir), &people, &owner.inner.me.keys, 1, now(), &prev, what);
        let (chain, len) = space.with_chain(|chain, people| Ok((chain.clone(), people.next))).unwrap();
        let prev = hex(chain.end().head.as_bytes());
        chain_test::write(&drive(&dir), &chain, &owner.inner.me.keys, len, now(), &prev, what);
        // The newer program goes on behind its entry, with the hash of what it signed. The older ones follow.
        assert_eq!(anna.members().unwrap().len(), if what == &link { 2 } else { 3 });
        owner.invite_member(if what == &link { "ben" } else { "carla" }).unwrap();
        space.grant("anna", if what == &link { Role::Viewer } else { Role::Editor }).unwrap();
    }
    assert_eq!(anna.members().unwrap().len(), 4);
    assert_eq!(anna.space("books", false).unwrap().role().unwrap(), Role::Editor);
    // The hash after the entry is that of the bytes that were signed, whoever knows it or not.
    let people = owner.inner.people().unwrap().clone();
    let raw = |seq: u64| {
        let entry: serde_json::Value = serde_json::from_slice(&Drive::get(&drive(&dir), &format!("people/{seq:012}.json")).unwrap()).unwrap();
        crate::util::unb64("", entry["body"].as_str().unwrap()).unwrap()
    };
    let bodies: Vec<serde_json::Value> = (0..people.next).map(|seq| serde_json::from_slice(&raw(seq)).unwrap()).collect();
    let at = bodies.iter().position(|body| body["what"]["op"] == "document_link").unwrap();
    let hash = azlin_seams::hash32("azlin-space-kit people entry v1", &[&raw(at as u64)]);
    assert_eq!(bodies[at + 1]["prev"], hex(hash.as_bytes()));
    // Somebody who connects for the first time, and the one who knows all of it, come to the same.
    let phone = Computer::new(dir.path(), "phone").join(&owner.invite_device().unwrap()).unwrap();
    assert_eq!(phone.space("books", false).unwrap().members().unwrap(), pc.connect().unwrap().space("books", false).unwrap().members().unwrap());
}

/// Only an owner says that the account needs a newer program. Whoever knows less stops there, says so, and changes nothing.
#[test]
fn an_account_that_needs_a_newer_program_is_left_alone() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    let owner = pc.connect().unwrap();
    let anna = Computer::new(dir.path(), "anna").join(&owner.invite_member("anna").unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    space.grant("anna", Role::Manager).unwrap();
    let hers = anna.space("books", false).unwrap();
    let files = hers.drive().unwrap();
    let raise = |by: &Service| {
        let people = owner.inner.people_now().unwrap().clone();
        let prev = hex(people.end().head.as_bytes());
        people_test::write(&drive(&dir), &people, &by.inner.me.keys, FORMAT + 1, now(), &prev, &PeopleOp::Withdraw { invite: String::new() })
    };
    raise(&anna);
    assert_eq!(owner.members().unwrap().len(), 2, "she is no owner");
    raise(&owner);
    let before = snapshot(dir.path());
    let needs = |result: DriveError| assert!(matches!(&result, DriveError::Unsupported(why) if why.contains("update this one")), "{result:?}");
    needs(anna.members().unwrap_err());
    needs(anna.invite_device().unwrap_err());
    needs(owner.remove_member("anna", true).unwrap_err());
    needs(pc.connect().unwrap_err());
    needs(hers.drive().map(|_| ()).unwrap_err());
    needs(hers.grant("owner", Role::Viewer).unwrap_err());
    needs(files.put("a.txt", b"a").unwrap_err());
    needs(People::load(&drive(&dir), Kept::default()).unwrap_err());
    assert_eq!(snapshot(dir.path()), before, "nothing was changed");
}

/// Every file with its bytes.
pub(super) fn snapshot(root: &Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.extend((!path.ends_with(".locks")).then_some(path));
            } else {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    out
}
