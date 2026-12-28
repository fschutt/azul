//! An account that version 1 of this library wrote (testdata/account-v1.pack, made on 22 December 2026 by the library as of 2731f96a9f; the keys in it
//! are of nobody). It opens for all its members, before and after an owner has opened it with this version.
//!
//! The laptop and the phone are the owner's. Anna writes in "books" and manages "hers", where the owner has no role any more. Ben managed "books"
//! and was removed. The pack holds what lay on the drive, and the keyring and the state folder of each computer: names and bytes, each with its
//! length in front.
//!
//! With `NEW_OUT` the first two tests leave what they did in that folder, for the older version to look at.

use azul_storage::ops::list_all;

use super::*;
use crate::log::{log_test::put_old_line, Line};

const PACK: &[u8] = include_bytes!("../../testdata/account-v1.pack");
const SERVICE: &str = "folder:old";

struct Old {
    dir: TempDir,
    pcs: Vec<Computer>,
    code: String,
}

impl Old {
    fn unpack() -> Old {
        let dir = folder();
        let pcs: Vec<Computer> = ["laptop", "phone", "anna", "ben"]
            .into_iter()
            .map(|name| Computer { service: SERVICE.to_string(), ..Computer::new(dir.path(), name) })
            .collect();
        let mut code = String::new();
        let mut rest = PACK;
        let take = |rest: &mut &'static [u8]| {
            let (len, more) = rest.split_at(4);
            let (bytes, more) = more.split_at(u32::from_le_bytes(len.try_into().unwrap()) as usize);
            *rest = more;
            bytes
        };
        while !rest.is_empty() {
            let (name, bytes) = (std::str::from_utf8(take(&mut rest)).unwrap(), take(&mut rest));
            let pc = |name: &str| pcs.iter().find(|pc| pc.name == name).unwrap();
            let path = match name.split_once('/') {
                Some(("drive", path)) => dir.path().join(path),
                Some(("keys", who)) => {
                    pc(who).keyring.set(&crate::service::entry_of(SERVICE), std::str::from_utf8(bytes).unwrap()).unwrap();
                    continue;
                }
                Some(("state", rest)) => {
                    let (who, path) = rest.split_once('/').unwrap();
                    pc(who).state.path().join(path)
                }
                _ => {
                    code = String::from_utf8(bytes.to_vec()).unwrap();
                    continue;
                }
            };
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        Old { dir, pcs, code }
    }

    fn pc(&self, name: &str) -> &Computer {
        self.pcs.iter().find(|pc| pc.name == name).unwrap()
    }

    fn leave(&self, case: &str) {
        let Some(out) = std::env::var_os("NEW_OUT").map(|out| std::path::PathBuf::from(out).join(case)) else { return };
        copy_tree(self.dir.path(), &out.join("drive"));
        for pc in &self.pcs {
            copy_tree(pc.state.path(), &out.join("state").join(pc.name));
            std::fs::create_dir_all(out.join("keys")).unwrap();
            std::fs::write(out.join("keys").join(pc.name), pc.keyring.get(&crate::service::entry_of(SERVICE)).unwrap().unwrap()).unwrap();
        }
    }
}

fn texts(lines: &[Line]) -> Vec<&str> {
    lines.iter().map(|line| line.text.as_str()).collect()
}

const LINES: [&str; 3] = ["of anna", "of ben", "of the owner"];

fn reads_everything(service: &Service, case: &str) {
    let space = service.space("books", false).unwrap();
    let drive = space.drive().unwrap();
    for (name, bytes) in [("a.txt", &b"two"[..]), ("ben.txt", b"of ben"), ("dir/anna.txt", b"of anna")] {
        assert_eq!(drive.get(name).unwrap(), bytes, "{case}: {name}");
    }
    assert_eq!(space.versions("a.txt").unwrap().len(), 2, "{case}");
    let lines = space.log("web").unwrap().read(1, 3).unwrap();
    assert_eq!(texts(&lines), LINES, "{case}");
    assert_eq!((lines[1].by.as_str(), lines[1].role, lines[1].rank), ("ben", None, None), "{case}");
    assert_eq!(texts(&space.log("web").unwrap().read(3, 1).unwrap()), ["of the owner"], "{case}");
}

/// The owner is first. From then on the older version says that it has to be updated.
#[test]
fn an_account_of_version_1_opens_for_all_its_members() {
    let old = Old::unpack();
    for name in ["laptop", "phone", "anna"] {
        let service = old.pc(name).connect().unwrap();
        assert_eq!(service.members().unwrap().len(), 2, "{name}");
        reads_everything(&service, name);
        service.space("books", false).unwrap().drive().unwrap().put(&format!("new of {name}"), b"x").unwrap();
        service.space("books", false).unwrap().log("web").unwrap().append(&format!("new of {name}")).unwrap();
    }
    assert!(old.pc("ben").connect().is_ok_and(|ben| ben.members().is_err()));
    let anna = old.pc("anna").connect().unwrap();
    assert_eq!(anna.space("hers", false).unwrap().drive().unwrap().get("hers.txt").unwrap(), b"hers");
    let owner = old.pc("laptop").connect().unwrap();
    let all = owner.space("books", false).unwrap().log("web").unwrap().read(1, 20).unwrap();
    assert_eq!(texts(&all)[3..], ["new of laptop", "new of phone", "new of anna"]);
    // The entry that raised the version, as the older program parses it: it looks at `v` after that.
    let people = owner.inner.people().unwrap().clone();
    let raw = std::fs::read(old.dir.path().join(format!("people/{:012}.json", people.raised.unwrap()))).unwrap();
    let entry: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let body: serde_json::Value = serde_json::from_slice(&crate::util::unb64("", entry["body"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!((body["v"].as_u64(), &body["what"]), (Some(2), &serde_json::json!({ "op": "withdraw", "invite": "" })));
    // The new ways, in the old account: another owner, and the first one gives up the rank.
    owner.set_rank("anna", Rank::Owner).unwrap();
    old.leave("raised");
    // His recovery code ends with the rank: a space that he does not manage gets its new key from the one who does.
    assert_eq!(owner.set_rank("laptop", Rank::Member).unwrap(), ["hers"]);
    assert_eq!(anna.space("hers", false).unwrap().drive().unwrap().get("hers.txt").unwrap(), b"hers");
    anna.space("hers", false).unwrap().drive().unwrap().put("again.txt", b"x").unwrap();
    for name in ["laptop", "phone", "anna"] {
        reads_everything(&old.pc(name).connect().unwrap(), name);
    }
    denied(owner.set_rank("laptop", Rank::Owner));
}

/// Anna is first. Nothing that she does stops the older version: what it cannot read waits for the owner.
#[test]
fn an_account_of_version_1_goes_on_until_an_owner_opens_it() {
    let old = Old::unpack();
    let anna = old.pc("anna").connect().unwrap();
    reads_everything(&anna, "anna");
    let space = anna.space("books", false).unwrap();
    space.drive().unwrap().put("new.txt", b"new").unwrap();
    assert!(denied(space.log("web").unwrap().append("new")).contains("older version"));
    anna.space("hers", false).unwrap().grant("laptop", Role::Viewer).unwrap();
    anna.invite_device().unwrap();
    assert_eq!(anna.inner.people().unwrap().format, 1);
    old.leave("not-raised");
    let owner = old.pc("laptop").connect().unwrap();
    assert_eq!(owner.space("hers", false).unwrap().drive().unwrap().get("hers.txt").unwrap(), b"hers");
    space.log("web").unwrap().append("new").unwrap();
}

/// Ben signs lines of version 1, which do not say in which state. They end with the first line of the new version, and he begins no old log.
#[test]
fn a_removed_member_goes_on_in_no_log_of_version_1() {
    let old = Old::unpack();
    let ben = old.pc("ben").connect().unwrap();
    let laptop = old.pc("laptop").connect().unwrap();
    let space = laptop.space("books", false).unwrap();
    let web = space.log("web").unwrap();
    assert!(web.is_settled().unwrap());
    put_old_line(&web, &ben, 1);
    put_old_line(&web, &ben, 2);
    let rules = space.log("rules").unwrap();
    put_old_line(&rules, &ben, 1);
    assert_eq!(texts(&web.read(1, 20).unwrap()), LINES);
    assert!(rules.read(1, 20).unwrap().is_empty());
    let phone = old.pc("phone").connect().unwrap().space("books", false).unwrap();
    assert_eq!(texts(&phone.log("web").unwrap().read(1, 20).unwrap()), LINES);
    assert!(phone.log("rules").unwrap().read(1, 20).unwrap().is_empty());
}

#[test]
fn the_recovery_code_of_version_1_still_opens_everything() {
    let old = Old::unpack();
    let owner = old.pc("laptop").connect().unwrap();
    owner.space("books", false).unwrap().drive().unwrap();
    owner.lockdown().unwrap();
    assert!(old.pc("anna").connect().unwrap().members().is_err());
    owner.lockdown_cancel(&old.code).unwrap();
    reads_everything(&old.pc("anna").connect().unwrap(), "after a lockdown");
}

/// Version 1 named the folders by the first key itself, and its key changes do not carry it. While the file with the older keys is missing, the log "web" and
/// a document "plan" answer that the older keys have not arrived yet, and no new folder begins. The file arrives, and the lines are there.
#[test]
fn a_space_of_version_1_waits_for_the_older_keys() {
    let old = Old::unpack();
    let space = old.pc("laptop").connect().unwrap().space("books", false).unwrap();
    let at = list_all(space.bucket.as_ref(), "o/").unwrap()[0].key.clone();
    let late = space.bucket.get(&at).unwrap();
    space.bucket.delete(&at).unwrap();
    let phone = old.pc("phone").connect().unwrap();
    let space = phone.space("books", false).unwrap();
    let names = || -> Vec<String> { list_all(space.bucket.as_ref(), "").unwrap().into_iter().map(|object| object.key).collect() };
    let before = names();
    for why in [space.log("web").map(|_| ()).unwrap_err(), space.document("plan").map(|_| ()).unwrap_err()] {
        assert!(matches!(&why, DriveError::Corrupt { key, .. } if *key == at) && why.to_string().contains("have not arrived yet"), "{why}");
    }
    assert_eq!(names(), before);
    space.bucket.put(&at, &late).unwrap();
    reads_everything(&phone, "after the file has arrived");
    assert_eq!(space.document("plan").unwrap().add(0, b"one").unwrap(), 1);
}
