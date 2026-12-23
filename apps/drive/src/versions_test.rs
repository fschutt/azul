use azul_storage::keyring::{KeyringStore, MemoryKeyring};

use super::*;

fn job(auto: &Arc<AutoEncrypted>, back: Option<(ObjectId, i64)>) -> VersionJob {
    VersionJob {
        dialog: 1,
        drive_id: String::from("d_versions"),
        key: String::from("notes/plan.txt"),
        name: String::from("plan.txt"),
        auto: Arc::clone(auto),
        back,
    }
}

/// The older text of a file is found and is the file again, and the newer one is not lost with it.
#[test]
fn an_older_version_comes_back_and_the_newer_one_stays_in_the_list() {
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let auto = crate::encryption::tests::drive_with_history("d_versions", keyring);
    auto.put("notes/plan.txt", b"first").unwrap();
    auto.put("notes/plan.txt", b"second").unwrap();
    auto.put("other.txt", b"another file").unwrap();

    let listed = run(job(&auto, None));
    let versions = listed.result.unwrap_or_else(|why| panic!("{why:?}"));
    assert_eq!((versions.len(), listed.back, listed.gone), (2, None, false), "a file of its own is no version");

    let oldest = &versions[1];
    let done = run(job(&auto, Some((oldest.id, oldest.at))));
    let after = done.result.unwrap_or_else(|why| panic!("{why:?}"));
    assert_eq!(done.back, Some(oldest.at));
    assert_eq!(auto.get("notes/plan.txt").unwrap(), b"first");
    assert_eq!(after.iter().map(|v| v.id).collect::<Vec<_>>(), [versions[1].id, versions[0].id, versions[1].id]);

    let newer = &versions[0];
    assert!(run(job(&auto, Some((newer.id, newer.at)))).result.is_ok());
    assert_eq!(auto.get("notes/plan.txt").unwrap(), b"second");
}

/// A version the drive never had changes nothing.
#[test]
fn a_version_that_is_not_there_is_an_error() {
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let auto = crate::encryption::tests::drive_with_history("d_versions_none", keyring);
    auto.put("notes/plan.txt", b"first").unwrap();
    assert!(run(job(&auto, Some((ObjectId([7; 32]), 1)))).result.is_err());
    assert_eq!(auto.get("notes/plan.txt").unwrap(), b"first");
}

/// A file that another computer deleted meanwhile: its last version can go back.
#[test]
fn the_last_version_of_a_deleted_file_comes_back() {
    let keyring: Arc<dyn KeyringStore> = Arc::new(MemoryKeyring::new());
    let auto = crate::encryption::tests::drive_with_history("d_versions_gone", keyring);
    auto.put("notes/plan.txt", b"first").unwrap();
    auto.delete("notes/plan.txt").unwrap();
    let listed = run(job(&auto, None));
    let versions = listed.result.unwrap_or_else(|why| panic!("{why:?}"));
    assert!(listed.gone && versions.len() == 1);
    assert!(run(job(&auto, Some((versions[0].id, versions[0].at)))).result.is_ok());
    assert_eq!(auto.get("notes/plan.txt").unwrap(), b"first");
}
