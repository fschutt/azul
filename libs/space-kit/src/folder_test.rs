use azul_storage::{ctl::Quiet, testing::TempDir, Drive, Precondition};

use super::{ServiceFolder, LOCKS};
use crate::util::update;

/// Two programs are two drives on one folder: they share nothing but its files.
#[test]
fn two_programs_that_change_one_file_lose_no_change() {
    let dir = TempDir::new("service-folder");
    ServiceFolder::new(dir.path()).put("count", b"").unwrap();
    std::thread::scope(|s| {
        for name in [b'a', b'b', b'c'] {
            let path = dir.path();
            s.spawn(move || {
                let mine = ServiceFolder::new(path);
                let limit = azul_storage::Limit::new("the count", 1024);
                for _ in 0..40 {
                    loop {
                        // `update` gives up after a number of tries: here everybody writes at once.
                        let add = |bytes: &[u8]| Ok(([bytes, &[name]].concat(), ()));
                        if update(&mine, "count", limit, add).is_ok() {
                            break;
                        }
                    }
                }
            });
        }
    });
    let count = ServiceFolder::new(dir.path()).get("count").unwrap();
    for name in [b'a', b'b', b'c'] {
        assert_eq!(count.iter().filter(|b| **b == name).count(), 40, "{}", String::from_utf8_lossy(&count));
    }
}

#[test]
fn a_write_of_a_version_that_is_gone_is_a_conflict_in_a_batch_too() {
    let dir = TempDir::new("service-folder");
    let folder = ServiceFolder::new(dir.path());
    assert!(folder.conditional_writes());
    let first = folder.put_if("a", b"1", &Precondition::Absent).unwrap().unwrap();
    assert!(folder.put_if("a", b"2", &Precondition::Absent).is_err());
    let old = Precondition::Matches(first);
    folder.put_if("a", b"22", &old).unwrap();
    let batch = [azul_storage::BatchPut { key: "a", bytes: b"3", condition: Some(&old) }];
    assert!(folder.put_many(&batch)[0].is_err());
    assert!(folder.put_from_if("a", &mut &b"3"[..], &old).is_err());
    let elsewhere = TempDir::new("service-folder-upload");
    let file = elsewhere.path().join("file");
    std::fs::write(&file, b"from a file").unwrap();
    assert!(folder.put_file_if("a", &file, &old, &Quiet).is_err());
    assert_eq!(folder.get("a").unwrap(), b"22");
    folder.put_file_if("b", &file, &Precondition::Absent, &Quiet).unwrap();
    assert!(folder.put_file_if("b", &file, &Precondition::Absent, &Quiet).is_err());
    assert_eq!(folder.get("b").unwrap(), b"from a file");
    assert!(dir.path().join(LOCKS).is_dir());
}

/// Another program holds the lock of the system: a write waits for it. The threads of one program take
/// turns before that, so only a lock taken past [`LockDir`] shows it.
#[test]
fn a_write_waits_for_the_lock_of_another_program() {
    let dir = TempDir::new("service-folder");
    let folder = ServiceFolder::new(dir.path());
    let tag = folder.put_if("a", b"1", &Precondition::Absent).unwrap().unwrap();
    let locks: Vec<_> = std::fs::read_dir(dir.path().join(LOCKS)).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(locks.len(), 1);
    let theirs = std::fs::OpenOptions::new().read(true).write(true).open(&locks[0]).unwrap();
    theirs.lock().unwrap();
    let done = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            folder.put_if("a", b"2", &Precondition::Matches(tag)).unwrap();
            done.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!done.load(std::sync::atomic::Ordering::SeqCst), "it did not wait");
        assert_eq!(folder.get("a").unwrap(), b"1");
        theirs.unlock().unwrap();
    });
    assert_eq!(folder.get("a").unwrap(), b"2");
}

/// Members are different people: a lock that only its maker may open would shut the others out.
#[cfg(unix)]
#[test]
fn a_lock_has_the_rights_of_the_files_beside_it() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = TempDir::new("service-folder");
    let folder = ServiceFolder::new(dir.path());
    folder.put_if("people/a", b"1", &Precondition::Absent).unwrap();
    let mode = |path: std::path::PathBuf| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let locks = dir.path().join(LOCKS);
    let lock = std::fs::read_dir(&locks).unwrap().next().unwrap().unwrap().path();
    assert_eq!(mode(locks), mode(dir.path().join("people")));
    assert_eq!(mode(lock), mode(dir.path().join("people/a")));
}
