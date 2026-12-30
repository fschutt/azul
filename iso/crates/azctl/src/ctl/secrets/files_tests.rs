//! What somebody who can push to the secrets repo plants there, and what azctl makes of it.

use std::collections::BTreeMap;
use std::os::unix::fs::symlink;
use std::sync::Arc;

use super::*;
use crate::ctl::config::CtlConfig;
use crate::ctl::keychain::tests::{run_with, Counting};
use crate::ctl::{git, keychain, sealed_to, secrets, workers};

/// Every file below `dir` with its bytes, and every link with its target.
fn all_below(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
        if kind.is_symlink() {
            let target = std::fs::read_link(&path).unwrap();
            out.insert(path, target.to_string_lossy().into_owned().into_bytes());
        } else if kind.is_dir() {
            out.extend(all_below(&path));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            out.insert(path, bytes);
        }
    }
    out
}

/// A computer with a secrets repo, and an old export beside it that this computer's key opens.
struct Desk {
    dir: tempfile::TempDir,
    cfg: CtlConfig,
    repo: PathBuf,
    _entered: crate::ctx::Entered,
}

const EXPORT: &[u8] = b"an old export of the control database";

impl Desk {
    fn new() -> Desk {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Counting::default());
        let (_run, entered) = crate::ctx::begin(run_with(&store, dir.path()));
        let mut cfg = CtlConfig::default();
        secrets::init(&mut cfg, true).expect("secrets init --local");
        secrets::set(&cfg, "trial/cloudflare.token", "t1").unwrap();
        let repo = secrets::repo(&cfg, false).unwrap();
        let backup = dir.path().join("backup");
        std::fs::create_dir(&backup).unwrap();
        let export = secrets::encrypt(&repo, EXPORT).unwrap();
        std::fs::write(backup.join("old.yaml.age"), export).unwrap();
        Desk {
            dir,
            cfg,
            repo,
            _entered: entered,
        }
    }

    /// Every command that reads or writes the store ends with an error that says why, and nothing
    /// in the repo, in the backup or in the computer's own list is another than before.
    fn refuses_all(&self, planted: &str) {
        let before = all_below(self.dir.path());
        let cfg = &self.cfg;
        let own = sealed_to::Listed::read(&self.repo).unwrap();
        let stranger = secrets::Identity::generate().public();
        let values = [("old.token".to_string(), "x".to_string())];
        for (what, answer) in [
            ("add-recipient", secrets::add_recipient(cfg, &stranger)),
            (
                "rotate identity",
                secrets::rotate_identity(cfg, true, false).map(|_| ()),
            ),
            ("get", secrets::get(cfg, "live/old.token").map(|_| ())),
            ("set", secrets::set(cfg, "live/old.token", "x")),
            (
                "fill",
                secrets::fill(cfg, "live", &values, "fill").map(|_| ()),
            ),
            ("list", secrets::list_doc(cfg).map(|_| ())),
        ] {
            let e = answer.expect_err(&format!("{planted}: secrets {what}"));
            let said = format!("{e:#}");
            assert!(said.contains("live"), "{planted}: {what}: {said}");
            assert!(
                said.to_lowercase().contains("nothing was changed"),
                "{planted}: {what}: {said}"
            );
        }
        match workers::stored_file(cfg, "live", "old") {
            keychain::Read::Failed(why) => assert!(why.contains("live"), "{planted}: {why}"),
            other @ (keychain::Read::Absent | keychain::Read::Found(_)) => {
                panic!("{planted}: the Workers page read {other:?}")
            }
        }
        assert!(
            before == all_below(self.dir.path()),
            "{planted}: one of the commands changed a file"
        );
        let now = sealed_to::Listed::read(&self.repo).unwrap();
        assert_eq!(own.fingerprint(), now.fingerprint());
    }
}

/// `live/old.yaml.age` is a link to an export outside the repo that the operator's key opens.
/// `add-recipient` opened it through the link, sealed it for the new recipient and pushed it.
#[test]
fn a_link_in_the_place_of_a_file_is_refused_by_every_command() {
    let desk = Desk::new();
    let export = desk.dir.path().join("backup/old.yaml.age");
    symlink(&export, desk.repo.join("live/old.yaml.age")).unwrap();
    // the premise: the key opens what the link points at
    assert_eq!(
        secrets::decrypt(&std::fs::read(&export).unwrap()).unwrap(),
        EXPORT
    );
    desk.refuses_all("a linked file");
}

/// The same with the whole folder `live` as a link: each file in it is a plain file then.
#[test]
fn a_link_in_the_place_of_a_folder_is_refused_by_every_command() {
    let desk = Desk::new();
    let live = desk.repo.join("live");
    std::fs::remove_dir_all(&live).unwrap();
    symlink(desk.dir.path().join("backup"), &live).unwrap();
    desk.refuses_all("a linked folder");
}

/// The list of the recipients as a link: read through it, a file of the operator would say for whom
/// the repo is sealed, and `keep` would write into the repo what it says.
#[test]
fn a_link_in_the_place_of_the_list_of_recipients_is_refused() {
    let desk = Desk::new();
    let list = desk.repo.join(sealed_to::LIST);
    let elsewhere = desk.dir.path().join("list");
    std::fs::rename(&list, &elsewhere).unwrap();
    symlink(&elsewhere, &list).unwrap();
    let e = secrets::set(&desk.cfg, "trial/cloudflare.token", "t2").expect_err("a linked list");
    assert!(format!("{e:#}").contains("nothing was changed"), "{e:#}");
    assert_eq!(
        secrets::get(&desk.cfg, "trial/cloudflare.token").unwrap(),
        "t1"
    );
}

/// A name that leads out of the repo is refused, whoever typed it.
#[test]
fn a_name_that_leads_out_of_the_repo_is_neither_read_nor_written() {
    let desk = Desk::new();
    let before = all_below(desk.dir.path());
    let backup = desk.dir.path().join("backup/old.yaml.age");
    for name in ["../backup/old.yaml.age", backup.to_str().unwrap()] {
        assert!(read(&desk.repo, name).is_err(), "read {name}");
        assert!(write(&desk.repo, name, b"x").is_err(), "wrote {name}");
    }
    assert!(before == all_below(desk.dir.path()));
}

/// What is there is read, what is not there is none, and a first file makes its folder.
#[test]
fn a_file_is_read_as_it_was_written_and_a_missing_one_is_none() {
    let repo = tempfile::tempdir().unwrap();
    assert_eq!(read(repo.path(), "dev/a.yaml.age").unwrap(), None);
    assert!(sealed(repo.path()).unwrap().is_empty());
    write(repo.path(), "dev/a.yaml.age", b"1").unwrap();
    write(repo.path(), "live/b.yaml.age", b"2").unwrap();
    write(repo.path(), "trial/a.yaml.age", b"3").unwrap();
    std::fs::write(repo.path().join("trial/.DS_Store"), "").unwrap();
    assert_eq!(
        read(repo.path(), "live/b.yaml.age").unwrap().as_deref(),
        Some(&b"2"[..])
    );
    assert_eq!(
        sealed(repo.path()).unwrap(),
        ["live/b.yaml.age", "trial/a.yaml.age"]
    );
    // a file that `read` would refuse is not written
    let long = vec![0; LARGEST.get() as usize + 1];
    assert!(write(repo.path(), "live/b.yaml.age", &long).is_err());
    assert_eq!(
        read(repo.path(), "live/b.yaml.age").unwrap().as_deref(),
        Some(&b"2"[..])
    );
}

/// A commit records a link as a link and never what it points at.
#[test]
fn a_commit_holds_a_link_itself_and_not_the_file_behind_it() {
    let desk = Desk::new();
    let export = desk.dir.path().join("backup/old.yaml.age");
    symlink(&export, desk.repo.join("live/old.yaml.age")).unwrap();
    assert!(secrets::commit(&desk.repo, "a link").unwrap());
    let changes = git::last_changes(&desk.repo, &["live/old.yaml.age".to_string()]).unwrap();
    assert_eq!(changes.len(), 1);
    let repo = gix::open(&desk.repo).unwrap();
    let held = repo
        .head_tree()
        .unwrap()
        .lookup_entry_by_path("live/old.yaml.age")
        .unwrap()
        .expect("the entry");
    assert!(held.mode().is_link());
    assert_eq!(
        held.object().unwrap().data,
        export.to_str().unwrap().as_bytes()
    );
}
