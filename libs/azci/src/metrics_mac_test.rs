//! The calls into libproc: a process of this machine, its children, the clock and the space of a folder.

use super::*;
use std::process::Command;

#[test]
fn this_process_is_read_with_its_memory_and_its_threads() {
    let task = task(std::process::id(), &Clock::read()).expect("the own process can be read");
    assert!(task.rss_kb > 100, "{task:?}");
    assert!(task.threads >= 1, "{task:?}");
    assert!(task.user_ms + task.system_ms > 0, "{task:?}");
}

#[test]
fn a_process_that_is_not_there_gives_nothing() {
    assert_eq!(task(2_000_000_000, &Clock::SAME), None);
    assert_eq!(task(u32::MAX, &Clock::SAME), None);
    assert!(children(2_000_000_000).is_empty());
}

#[test]
fn the_children_and_the_grandchildren_of_a_process_are_found() {
    let mut child = Command::new(azul_testroom::child()).args(["leave", "20000", "reap"]).spawn().unwrap();
    let me = std::process::id();
    let mut found = Vec::new();
    // the child needs a moment to start its own
    for _ in 0..100 {
        found = tree(me);
        if found.len() >= 3 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(found[0], me);
    assert!(found.contains(&child.id()), "{found:?}");
    assert!(found.len() >= 3, "the child and its own child are in the tree: {found:?}");
    assert!(children(me).contains(&child.id()));
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn the_clock_turns_ticks_into_milliseconds() {
    // Apple silicon: 24 million ticks of 125/3 nanoseconds are one second
    let silicon = Clock { numer: 125, denom: 3 };
    assert_eq!(silicon.ms(24_000_000), 1000);
    assert_eq!(Clock::SAME.ms(5_000_000), 5);
    assert_eq!(Clock { numer: 1, denom: 0 }.ms(7_000_000), 7);
    assert!(silicon.ms(u64::MAX) > 0);
    let read = Clock::read();
    assert!(read.numer > 0 && read.denom > 0);
}

#[test]
fn the_space_of_a_folder_has_blocks_and_inodes() {
    let (blocks, inodes) = space(Path::new(env!("CARGO_MANIFEST_DIR"))).expect("the folder of the sources is on a file system");
    assert!(blocks.total > 0 && blocks.free > 0 && blocks.used > 0, "{blocks:?}");
    assert!(blocks.free <= blocks.total, "{blocks:?}");
    assert!(inodes.total > 0 && inodes.free > 0, "{inodes:?}");
    assert_eq!(space(Path::new("/this/folder/is/not/there")), None);
}
