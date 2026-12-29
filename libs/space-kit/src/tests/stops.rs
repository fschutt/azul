//! Every operation meets a fault at its first, second, third ... write: the program stops there, or the
//! write is done and its answer is lost and the program goes on. Then another start of the program goes
//! on, and nothing may be lost, locked for good, or open to somebody who is gone.

use std::{
    io::Read,
    sync::atomic::{AtomicBool, AtomicI64, Ordering},
};

use azul_storage::{ops::list_all, Ctl};

use super::*;

/// What happens at a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// It is not done, and no write after it.
    Stops,
    /// It is done, and the program hears an error. The writes after it work.
    AnswerLost,
}

/// A folder with a fault at one write.
struct Breaks {
    below: ServiceFolder,
    left: AtomicI64,
    fault: Fault,
    broken: AtomicBool,
}

impl Breaks {
    fn write<T>(&self, write: impl FnOnce(&dyn Drive) -> Result<T>) -> Result<T> {
        let left = self.left.fetch_sub(1, Ordering::SeqCst);
        if left > 0 || (left < 0 && self.fault == Fault::AnswerLost) {
            return write(&self.below);
        }
        self.broken.store(true, Ordering::SeqCst);
        if self.fault == Fault::AnswerLost {
            let _ = write(&self.below);
        }
        Err(DriveError::Transport("no answer".into()))
    }
}

impl azul_storage::DriveDelegate for Breaks {
    fn below(&self) -> &dyn Drive {
        &self.below
    }
    fn conditional_writes(&self) -> bool {
        true
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<()> {
        self.write(|d| d.put(key, bytes))
    }
    fn put_if(&self, key: &str, bytes: &[u8], condition: &Precondition) -> Result<Option<String>> {
        self.write(|d| d.put_if(key, bytes, condition))
    }
    fn put_from(&self, key: &str, body: &mut dyn Read) -> Result<u64> {
        self.write(|d| d.put_from(key, body))
    }
    fn put_from_if(&self, key: &str, body: &mut dyn Read, condition: &Precondition) -> Result<Option<String>> {
        self.write(|d| d.put_from_if(key, body, condition))
    }
    fn put_file_if(&self, key: &str, path: &Path, condition: &Precondition, ctl: &dyn Ctl) -> Result<Option<String>> {
        self.write(|d| d.put_file_if(key, path, condition, ctl))
    }
    fn delete(&self, key: &str) -> Result<()> {
        self.write(|d| d.delete(key))
    }
    fn delete_folder(&self, prefix: &str) -> Result<()> {
        self.write(|d| d.delete_folder(prefix))
    }
}

azul_storage::delegate_drive!(Breaks);

/// An account in a folder, and its computers.
struct Lab {
    dir: TempDir,
    pcs: Vec<Computer>,
}

impl Lab {
    fn copy(&self) -> Lab {
        let dir = folder();
        copy_tree(self.dir.path(), dir.path());
        let pcs = self.pcs.iter().map(|pc| pc.at_copy(dir.path())).collect();
        Lab { dir, pcs }
    }

    fn service(&self, n: usize) -> Service {
        self.pcs[n].connect().unwrap()
    }
}

/// Runs `op` on copies of `base`, with a fault at each of its writes, and `check` after each.
fn at_every_write(base: &Lab, op: impl Fn(&Lab, Host) -> Result<()>, check: impl Fn(&Lab, &str)) {
    let mut writes = 0;
    for fault in [Fault::Stops, Fault::AnswerLost] {
        for n in 0.. {
            let lab = base.copy();
            let drive = Arc::new(Breaks {
                below: ServiceFolder::new(lab.dir.path()),
                left: AtomicI64::new(n),
                fault,
                broken: AtomicBool::new(false),
            });
            let result = op(&lab, Host { drive: drive.clone(), ..lab.pcs[0].host() });
            let case = format!("write {n}: {fault:?}");
            if !drive.broken.load(Ordering::SeqCst) {
                result.unwrap_or_else(|e| panic!("{case}: {e}"));
                check(&lab, &case);
                break;
            }
            check(&lab, &case);
            writes += 1;
            assert!(n < 200, "it never ends");
        }
    }
    assert!(writes > 0, "it wrote nothing");
}

/// A space is whole: one key for everybody who stays, the index under it, and nothing left to do.
fn is_whole(space: &Space, epoch: u32, case: &str) {
    let stamp = space.stamp().unwrap();
    assert_eq!((stamp.epoch, stamp.waits), (epoch, false), "{case}");
    space
        .with_chain(|chain, people| {
            assert_eq!(chain.sealed(), epoch, "{case}");
            assert!(!chain.seen_due(people) && chain.known_outside(people).is_none(), "{case}");
            Ok(())
        })
        .unwrap();
    let ready = space.ready().unwrap();
    assert_eq!(ready.older.known().len() + 1, epoch as usize, "{case}: every older key is there");
    // A box of an older epoch may stay: it opens nothing new, and goes with the next change.
    let boxes = list_all(space.bucket.as_ref(), "k/").unwrap();
    assert!(boxes.iter().any(|o| o.key.starts_with(&format!("k/{epoch:08}-"))), "{case}");
}

/// The owner, Anna who writes in the space `books` and Ben who reads it, a second device of the owner.
fn office() -> Lab {
    let dir = folder();
    let pcs: Vec<_> = ["owner", "anna", "ben", "phone"].map(|name| Computer::new(dir.path(), name)).into();
    let owner = pcs[0].connect().unwrap();
    pcs[1].join(&owner.invite_member("anna").unwrap()).unwrap();
    pcs[2].join(&owner.invite_member("ben").unwrap()).unwrap();
    pcs[3].join(&owner.invite_device().unwrap()).unwrap();
    let space = owner.space("books", true).unwrap();
    space.grant("anna", Role::Editor).unwrap();
    space.grant("ben", Role::Viewer).unwrap();
    space.drive().unwrap().put("old.txt", b"old").unwrap();
    space.log("web").unwrap().append("one").unwrap();
    Lab { dir, pcs }
}

const CODE_SEED: [u8; 32] = [3; 32];

fn code() -> String {
    azul_crypto::recovery_code::code_to_text(&CODE_SEED).to_string()
}

#[test]
fn a_removal_that_stops_anywhere_is_finished_and_the_member_reads_nothing_new() {
    let base = office();
    let remove = |_: &Lab, host: Host| Service::connect(host, "owner")?.remove_member("anna", false).map(|_| ());
    at_every_write(&base, remove, |lab, case| {
        // What she can keep, and the state she finds on the folder.
        let anna = lab.service(1);
        let kept = anna.space("books", false).ok().and_then(|space| space.ready().ok());
        let owner = lab.service(0);
        assert!(owner.remove_member("anna", false).unwrap().is_empty(), "{case}");
        let space = owner.space("books", false).unwrap();
        is_whole(&space, 2, case);
        space.drive().unwrap().put("new.txt", b"new").unwrap();
        denied(anna.space_names());
        if let Some(kept) = kept {
            assert!(kept.files.get("new.txt").is_err(), "{case}");
        }
        let ben = lab.service(2).space("books", false).unwrap();
        let drive = ben.drive().unwrap();
        assert_eq!((drive.get("old.txt").unwrap(), drive.get("new.txt").unwrap()), (b"old".to_vec(), b"new".to_vec()));
        assert_eq!(ben.log("web").unwrap().read(1, 9).unwrap().len(), 1, "{case}");
    });
}

#[test]
fn a_removal_that_stopped_is_finished_by_the_next_look_of_a_manager() {
    let base = office();
    let remove = |_: &Lab, host: Host| Service::connect(host, "owner")?.remove_member("anna", false).map(|_| ());
    at_every_write(&base, remove, |lab, case| {
        // Whatever is half done, who stays reads.
        let ben = lab.service(2).space("books", false).unwrap();
        assert_eq!(ben.drive().unwrap().get("old.txt").unwrap(), b"old", "{case}");
        // Nobody calls the removal again: the owner's phone only opens the space.
        let phone = lab.service(3);
        let out = phone.members().unwrap().iter().all(|m| m.name != "anna");
        let space = phone.space("books", false).unwrap();
        space.drive().unwrap().put("new.txt", b"new").unwrap();
        is_whole(&space, if out { 2 } else { 1 }, case);
        assert_eq!(space.members().unwrap().len(), if out { 2 } else { 3 }, "{case}");
        assert_eq!(lab.service(2).space("books", false).unwrap().drive().unwrap().get("new.txt").unwrap(), b"new");
    });
}

/// The program stops while the space gets its third key, and then the drive loses the file that holds the keys 1 and 2 under it. The file of the second
/// key still holds key 1. It stays, and the change waits, until the lost file is back.
#[test]
fn no_box_is_cleared_away_while_the_file_with_the_older_keys_is_missing() {
    let base = office();
    let owner = base.service(0);
    owner.invite_device().unwrap();
    owner.withdraw(&owner.invitations().unwrap()[0].id).unwrap();
    let remove = |_: &Lab, host: Host| Service::connect(host, "owner")?.remove_member("anna", false).map(|_| ());
    let waited = AtomicI64::new(0);
    at_every_write(&base, remove, |lab, case| {
        let drive = ServiceFolder::new(lab.dir.path());
        let boxes = |epoch: u32| -> Vec<String> {
            let of = format!("/o/{epoch:08}-");
            list_all(&drive, "s/").unwrap().into_iter().map(|o| o.key).filter(|key| key.contains(&of)).collect()
        };
        let state = || lab.service(0).space("books", false).unwrap().with_chain(|chain, _| Ok((chain.epoch(), chain.sealed()))).unwrap();
        let (before, lost) = (boxes(2), boxes(3));
        // Only the stops between the entry of the new key and the end of the change are looked at here.
        let ([lost], false) = (&lost[..], before.is_empty()) else { return };
        let bytes = drive.get(lost).unwrap();
        drive.delete(lost).unwrap();
        if state() != (3, 2) {
            return;
        }
        waited.fetch_add(1, Ordering::SeqCst);
        // A manager opens the space, and it may be refused. What counts is what is on the drive afterwards.
        let space = lab.service(0).space("books", false).unwrap();
        let _ = space.drive().map(|drive| denied(drive.put("new.txt", b"new")));
        assert_eq!((boxes(2), state()), (before, (3, 2)), "{case}");
        drive.put(lost, &bytes).unwrap();
        let space = lab.service(0).space("books", false).unwrap();
        space.drive().unwrap().put("new.txt", b"new").unwrap();
        is_whole(&space, 3, case);
        assert_eq!(space.log("web").unwrap().read(1, 9).unwrap()[0].text, "one", "{case}");
    });
    assert!(waited.load(Ordering::SeqCst) > 0, "no stop left the change open");
}

#[test]
fn a_space_whose_making_stopped_is_made_again_or_is_there() {
    let dir = folder();
    let pc = Computer::new(dir.path(), "owner");
    pc.connect().unwrap();
    let base = Lab { dir, pcs: vec![pc] };
    let make = |_: &Lab, host: Host| Service::connect(host, "owner")?.space("notes", true).map(|_| ());
    at_every_write(&base, make, |lab, case| {
        let owner = lab.service(0);
        let listed = owner.space_names().unwrap();
        assert!(listed.is_empty() || listed == ["notes"], "{case}");
        let space = owner.space("notes", true).unwrap();
        space.drive().unwrap().put("a.txt", b"a").unwrap();
        is_whole(&space, 1, case);
        let again = lab.service(0);
        assert_eq!(again.space_names().unwrap(), ["notes"], "{case}");
        assert_eq!(again.space("notes", false).unwrap().drive().unwrap().get("a.txt").unwrap(), b"a", "{case}");
    });
}

#[test]
fn a_lockdown_and_its_end_stop_anywhere_and_are_finished() {
    let base = office();
    base.service(0).set_recovery_code(&code(), None).unwrap();
    let lock = |_: &Lab, host: Host| Service::connect(host, "owner")?.lockdown().map(|_| ());
    at_every_write(&base, lock, |lab, case| {
        let owner = lab.service(0);
        assert!(owner.lockdown().unwrap().is_empty(), "{case}");
        is_whole(&owner.space("books", false).unwrap(), 2, case);
        denied(lab.service(3).space_names());
    });

    let locked = base;
    locked.service(0).lockdown().unwrap();
    locked.service(0).space("books", false).unwrap().drive().unwrap().put("during.txt", b"2").unwrap();
    let cancel = |_: &Lab, host: Host| Service::connect(host, "owner")?.lockdown_cancel(&code()).map(|_| ());
    at_every_write(&locked, cancel, |lab, case| {
        lab.service(0).lockdown_cancel(&code()).unwrap();
        for n in 1..4 {
            let space = lab.service(n).space("books", false).unwrap();
            assert_eq!(space.drive().unwrap().get("during.txt").unwrap(), b"2", "{case}, computer {n}");
        }
    });
}

#[test]
fn a_new_recovery_code_stops_anywhere_and_one_of_the_two_is_the_code() {
    let base = office();
    base.service(0).set_recovery_code(&code(), None).unwrap();
    let next = azul_crypto::recovery_code::code_to_text(&[4; 32]).to_string();
    let replace = |_: &Lab, host: Host| Service::connect(host, "owner")?.set_recovery_code(&next, Some(&code())).map(|_| ());
    at_every_write(&base, replace, |lab, case| {
        let owner = lab.service(0);
        // The user has both and tries again.
        owner.set_recovery_code(&next, Some(&code())).unwrap();
        is_whole(&owner.space("books", false).unwrap(), 2, case);
        owner.lockdown().unwrap();
        denied(owner.lockdown_cancel(&code()));
        owner.lockdown_cancel(&next).unwrap();
    });
}

#[test]
fn a_first_connection_that_stops_anywhere_is_tried_again() {
    let dir = folder();
    let base = Lab { pcs: vec![Computer::new(dir.path(), "owner")], dir };
    let connect = |_: &Lab, host: Host| Service::connect(host, "owner").map(|_| ());
    at_every_write(&base, connect, |lab, case| {
        let owner = lab.pcs[0].connect().unwrap_or_else(|e| panic!("{case}: {e}"));
        owner.space("notes", true).unwrap().drive().unwrap().put("a.txt", b"a").unwrap();
        assert_eq!(owner.members().unwrap().len(), 1);
    });
}

#[test]
fn a_join_that_stops_anywhere_is_tried_again_with_the_same_code() {
    let mut base = office();
    let code = base.service(0).invite_device().unwrap();
    base.pcs.insert(0, Computer::new(base.dir.path(), "tablet"));
    let join = |_: &Lab, host: Host| Service::join(host, &code).map(|_| ());
    at_every_write(&base, join, |lab, case| {
        // The code again; when it is used up, the device is in.
        let joined = match lab.pcs[0].join(&code) {
            Err(DriveError::Conflict { .. }) => lab.service(0),
            other => other.unwrap_or_else(|e| panic!("{case}: {e}")),
        };
        // Another device looks: it seals the key where the join stopped before that.
        lab.service(1).space("books", false).unwrap().drive().unwrap();
        let space = joined.space("books", false).unwrap();
        assert_eq!(space.drive().unwrap().get("old.txt").unwrap(), b"old", "{case}");
        is_whole(&space, 1, case);
    });
}
