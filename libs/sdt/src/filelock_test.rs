use std::{fs, thread};

use azul_storage::testing::TempDir;

use super::*;

#[test]
fn the_lock_file_is_the_name_with_the_extension_lock() {
    assert_eq!(beside(Path::new("/a/b/proxy.txt")), Path::new("/a/b/proxy.lock"));
    assert_eq!(beside(Path::new("list")), Path::new("list.lock"));
}

#[test]
fn eight_threads_that_read_change_and_write_a_counter_under_the_lock_lose_no_change() {
    let dir = TempDir::new("sdt-filelock");
    let counter = dir.path().join("counter.txt");
    fs::write(&counter, "0").unwrap();
    let lock = beside(&counter);
    thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                for _ in 0..25 {
                    let held = hold(&lock).unwrap();
                    let now: u64 = fs::read_to_string(&counter).unwrap().parse().unwrap();
                    thread::yield_now();
                    fs::write(&counter, (now + 1).to_string()).unwrap();
                    drop(held);
                }
            });
        }
    });
    assert_eq!(fs::read_to_string(&counter).unwrap(), "200");
}

#[test]
fn a_lock_in_a_folder_that_is_not_there_is_an_io_error_with_the_path() {
    let dir = TempDir::new("sdt-filelock");
    let error = hold(&dir.path().join("none").join("x.lock")).unwrap_err();
    assert_eq!(error.code, "sdt-io");
    assert!(error.detail.contains("x.lock"), "{}", error.detail);
}
