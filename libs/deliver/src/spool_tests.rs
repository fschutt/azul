//! The spool: whole files only, the usage, and the sweep.

use azlin_drop::handover::{ack_file, err_file, sealed_file};

use crate::{disk::free_bytes, spool::Spool, testdir::TestDir};

const A: &str = "0123456789abcdef0123456789abcdef";
const B: &str = "fedcba9876543210fedcba9876543210";

#[test]
fn a_sealed_file_is_written_whole_under_its_final_name() {
    let dir = TestDir::new("s-write");
    let spool = Spool::new(&dir.join("spool"));
    spool.ensure().unwrap();
    spool.write_sealed(A, b"sealed bytes").unwrap();
    assert!(spool.has_sealed(A) && !spool.has_sealed(B));
    assert_eq!(spool.read_sealed(A, 100).unwrap(), b"sealed bytes");
    assert_eq!(spool.read_sealed(A, 5).err().as_deref(), Some("too-large"));
    let names: Vec<String> = std::fs::read_dir(spool.dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec![sealed_file(A)], "no temp file is left");
}

#[test]
fn the_usage_counts_sealed_files_and_acks_and_nothing_else() {
    let dir = TestDir::new("s-usage");
    let spool = Spool::new(dir.path());
    spool.write_sealed(A, &[0u8; 100]).unwrap();
    spool.write_sealed(B, &[0u8; 50]).unwrap();
    std::fs::write(dir.join(&ack_file(A)), "{}").unwrap();
    std::fs::write(dir.join(&err_file(B)), "{}").unwrap();
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    std::fs::write(dir.join("short.azx"), "x").unwrap();
    let usage = spool.usage();
    assert_eq!(
        (usage.files, usage.bytes, usage.acks, usage.capped),
        (2, 150, 1, false)
    );
    assert_eq!(spool.acked_names(), vec![A.to_string()]);
}

#[test]
fn remove_all_takes_the_three_files_and_a_missing_one_is_fine() {
    let dir = TestDir::new("s-remove");
    let spool = Spool::new(dir.path());
    spool.write_sealed(A, b"x").unwrap();
    std::fs::write(dir.join(&ack_file(A)), "{}").unwrap();
    spool.write_note(A, "{}").unwrap();
    spool.remove_all(A);
    spool.remove_all(B);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn an_ack_is_read_with_a_cap_and_a_missing_one_is_none() {
    let dir = TestDir::new("s-ack");
    let spool = Spool::new(dir.path());
    assert_eq!(spool.read_ack(A).unwrap(), None);
    std::fs::write(dir.join(&ack_file(A)), vec![b'x'; 10_000]).unwrap();
    assert_eq!(
        spool.read_ack(A).unwrap().unwrap().len(),
        azlin_drop::handover::MAX_RECORD_BYTES + 1
    );
    spool.remove_ack(A);
    assert_eq!(spool.read_ack(A).unwrap(), None);
}

#[test]
fn old_temp_files_are_swept_and_young_ones_are_not() {
    let dir = TestDir::new("s-sweep");
    let spool = Spool::new(dir.path());
    std::fs::write(dir.join(".tmp-old"), "x").unwrap();
    std::fs::write(dir.join("keep.txt"), "x").unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    spool.sweep_temp(now, 86_400);
    assert!(
        dir.join(".tmp-old").exists(),
        "a young temp file may be one that is being written"
    );
    spool.sweep_temp(now + 2 * 86_400, 86_400);
    assert!(!dir.join(".tmp-old").exists());
    assert!(dir.join("keep.txt").exists());
}

#[cfg(unix)]
#[test]
fn the_free_space_of_a_disk_is_known_and_a_missing_path_is_not() {
    let dir = TestDir::new("s-disk");
    assert!(free_bytes(dir.path()).is_some_and(|b| b > 0));
    assert_eq!(free_bytes(&dir.join("nope/none")), None);
}
