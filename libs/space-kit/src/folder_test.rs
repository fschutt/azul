use azul_storage::{testing::TempDir, Drive, Precondition};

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
    assert_eq!(folder.get("a").unwrap(), b"22");
    assert!(dir.path().join(LOCKS).is_dir());
}
