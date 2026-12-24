use std::sync::Mutex;

use super::*;
use crate::fakes_test::{fine, locked, Bucket, Disk, Files, Link, Roll, Way};

const WEB: ProjectId = ProjectId(0xa);

fn take(disk: &Disk, count: usize) -> Vec<u64> {
    let mut dice = Roll(99);
    let desk = Desk::new(WEB, disk);
    let give = |_| match desk.give(&mut dice, |_| false) {
        Given::Number(number) => Some(number),
        Given::NoneLeft => None,
        Given::NotSaved(why) => panic!("{why}"),
    };
    (0..count).map_while(give).collect()
}

fn settle(disk: &Disk, bucket: &Mutex<Bucket>, seed: u64, way: &(dyn Fn() -> Way + Send + Sync)) -> Result<(), Trouble> {
    Desk::new(WEB, disk).settle(0, &Link { bucket, way }, &mut Roll(seed))
}

#[test]
fn every_device_has_numbers_of_its_own_without_a_connection() {
    let bucket = Mutex::new(Bucket::default());
    let (a, b) = (Disk::default(), Disk::default());
    assert_eq!(take(&a, 1), Vec::<u64>::new());
    settle(&a, &bucket, 1, &fine).unwrap();
    settle(&b, &bucket, 2, &fine).unwrap();
    assert_eq!(take(&a, 3), [1, 2, 3]);
    assert_eq!(take(&b, 3), [21, 22, 23]);
    // With seventeen in hand nobody asks for more, with seven he does.
    settle(&a, &bucket, 3, &fine).unwrap();
    assert_eq!(locked(&bucket).logs["tasks/000000000000000a"].len(), 2);
    assert_eq!(take(&a, 10), (4..=13).collect::<Vec<u64>>());
    settle(&a, &bucket, 4, &fine).unwrap();
    assert_eq!(take(&a, 9), [14, 15, 16, 17, 18, 19, 20, 41, 42]);
}

#[test]
fn numbers_whose_answer_was_lost_are_found_later() {
    let bucket = Mutex::new(Bucket::default());
    let disk = Disk::default();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    // The log is read, then the line goes out and its answer is lost.
    let lost = || if calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 1 { Way::CutAfter } else { Way::Fine };
    assert!(settle(&disk, &bucket, 1, &lost).is_err());
    assert_eq!(take(&disk, 1), Vec::<u64>::new());
    settle(&disk, &bucket, 2, &fine).unwrap();
    assert_eq!(take(&disk, 1), [1]);
    assert_eq!(locked(&bucket).logs["tasks/000000000000000a"].len(), 1);
}

#[test]
fn a_copy_and_a_backup_have_no_numbers() {
    let bucket = Mutex::new(Bucket::default());
    let disk = Disk::default();
    settle(&disk, &bucket, 1, &fine).unwrap();
    assert_eq!(take(&disk, 2), [1, 2]);
    let device = Desk::new(WEB, &disk).device(&mut Roll(5)).unwrap();
    let copy = Disk(Mutex::new(Disk::copied(&locked(&disk.0), true, 1 << 40)));
    assert_eq!(take(&copy, 1), Vec::<u64>::new());
    assert_ne!(Desk::new(WEB, &copy).device(&mut Roll(6)).unwrap(), device);
    assert_eq!(take(&disk, 1), [3]);
}

#[test]
fn a_number_that_cannot_be_crossed_out_is_not_given() {
    let bucket = Mutex::new(Bucket::default());
    let disk = Disk::default();
    settle(&disk, &bucket, 1, &fine).unwrap();
    locked(&disk.0).is_full = true;
    let desk = Desk::new(WEB, &disk);
    assert_eq!(desk.give(&mut Roll(1), |_| false), Given::NotSaved(ShelfTrouble::Full));
    *locked(&disk.0) = Files { is_full: false, ..locked(&disk.0).clone() };
    assert_eq!(take(&disk, 1), [1]);
}

#[test]
fn a_log_that_was_set_back_gives_nothing_twice() {
    let bucket = Mutex::new(Bucket::default());
    let (a, b) = (Disk::default(), Disk::default());
    settle(&a, &bucket, 1, &fine).unwrap();
    let old = locked(&bucket).logs.clone();
    settle(&b, &bucket, 2, &fine).unwrap();
    assert_eq!(take(&b, 2), [21, 22]);
    locked(&bucket).logs = old;
    // b's line is gone, and what was left of its numbers with it. A task has 22, so the next ones begin after it.
    Desk::new(WEB, &b).settle(22, &Link { bucket: &bucket, way: &fine }, &mut Roll(3)).unwrap();
    assert_eq!(take(&b, 2), [23, 24]);
    // a's line is still there.
    settle(&a, &bucket, 4, &fine).unwrap();
    assert_eq!(take(&a, 1), [1]);
}

#[test]
fn lines_that_make_no_sense_count_for_nothing() {
    let bucket = Mutex::new(Bucket::default());
    let word = Uid(1);
    let says = [Say::Take { count: 0, word }, Say::Take { count: u64::MAX, word }, Say::Take { count: MOST + 1, word }, Say::From { at: u64::MAX }];
    for say in &says {
        locked(&bucket).line("tasks/000000000000000a", &serde_json::to_string(say).unwrap());
    }
    locked(&bucket).line("tasks/000000000000000a", "hello");
    let disk = Disk::default();
    settle(&disk, &bucket, 1, &fine).unwrap();
    assert_eq!(take(&disk, 1), [1]);
}
