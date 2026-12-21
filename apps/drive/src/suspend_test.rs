//! A transfer that was paused because its drive was locked goes on where it stopped: every file is
//! at the source or at the target at every moment, nothing is copied twice, and nothing that came to
//! the target meanwhile is written over.

use std::sync::atomic::{AtomicBool, Ordering};

use azul_appkit::l10n::Text;
use azul_storage::{meta::MemoryBucket, xfer::Choice, Drive};

use crate::{
    fileops::{plan_transfer, run_transfer, JobState, Plan, SourceItem, TransferKind, TransferQueue, TransferReport},
    suspend::{what_is_left, Before},
};

/// Big enough to go by itself: small files of a disk go in one batch.
fn content(name: &str) -> Vec<u8> {
    name.as_bytes().repeat(1000)
}

fn bucket(names: &[&str]) -> MemoryBucket {
    let bucket = MemoryBucket::new();
    for name in names {
        bucket.put(name, &content(name)).expect("a file");
    }
    bucket
}

fn items(names: &[&str]) -> Vec<SourceItem> {
    names
        .iter()
        .map(|name| SourceItem {
            key: (*name).to_string(),
            is_folder: false,
            size: Some(content(name).len() as u64),
        })
        .collect()
}

fn planned(from: &MemoryBucket, to: &MemoryBucket, names: &[&str], kind: TransferKind) -> Plan {
    plan_transfer(from, &items(names), to, "", kind, "Copy").expect("a plan")
}

/// Runs `plan` and stops it once `after` files are done.
fn run_until(plan: &Plan, from: &MemoryBucket, to: &MemoryBucket, kind: TransferKind, after: usize) -> TransferReport {
    let stop = AtomicBool::new(false);
    run_transfer(plan, from, to, kind, &stop, &mut |p| {
        if p.files_done >= after {
            stop.store(true, Ordering::SeqCst);
        }
    })
}

/// What the transfer remembers of a run that a pause stopped.
fn after(first: &TransferReport) -> Before {
    let mut before = Before::default();
    before.add(first.clone());
    before
}

fn has(bucket: &MemoryBucket, name: &str) -> bool {
    bucket.get(name).is_ok_and(|bytes| bytes == content(name))
}

const NAMES: [&str; 4] = ["a.bin", "b.bin", "c.bin", "d.bin"];

#[test]
fn a_paused_copy_goes_on_with_the_files_that_are_not_there() {
    let (from, to) = (bucket(&NAMES), bucket(&[]));
    let plan = planned(&from, &to, &NAMES, TransferKind::Copy);
    let first = run_until(&plan, &from, &to, TransferKind::Copy, 2);
    assert!(first.cancelled && first.done >= 2 && first.done < 4, "premise: it stopped inside: {first:?}");
    let before = after(&first);

    let left = what_is_left(plan, &before, &to).expect("a look");
    assert_eq!(left.files.len(), 4 - first.done);
    let last = run_until(&left, &from, &to, TransferKind::Copy, usize::MAX);
    assert!(last.failed.is_empty(), "{last:?}");
    assert_eq!(before.with(last).done, 4, "the end tells of all of it");
    assert!(NAMES.iter().all(|name| has(&from, name) && has(&to, name)));
}

#[test]
fn a_paused_move_has_every_file_on_one_side_and_ends_on_the_other() {
    let (from, to) = (bucket(&NAMES), bucket(&[]));
    let plan = planned(&from, &to, &NAMES, TransferKind::Move);
    let first = run_until(&plan, &from, &to, TransferKind::Move, 1);
    assert!(first.cancelled, "premise: it stopped inside");
    assert!(NAMES.iter().all(|name| has(&from, name) || has(&to, name)), "none is lost");

    let left = what_is_left(plan, &after(&first), &to).expect("a look");
    let last = run_until(&left, &from, &to, TransferKind::Move, usize::MAX);
    assert!(last.failed.is_empty(), "a file that moved before is no failure: {last:?}");
    assert!(NAMES.iter().all(|name| has(&to, name) && !has(&from, name)));
}

/// Another device saved a file under a name the plan found free: it stays, and the transfer says so.
#[test]
fn a_file_that_came_while_it_was_paused_is_not_written_over() {
    let (from, to) = (bucket(&NAMES), bucket(&[]));
    let plan = planned(&from, &to, &NAMES, TransferKind::Copy);
    let first = run_until(&plan, &from, &to, TransferKind::Copy, 1);
    let theirs = b"another file".to_vec();
    to.put("d.bin", &theirs).expect("their file");

    let left = what_is_left(plan, &after(&first), &to).expect("a look");
    let last = run_until(&left, &from, &to, TransferKind::Copy, usize::MAX);
    assert_eq!(last.failed.len(), 1, "{last:?}");
    assert_eq!(to.get("d.bin").expect("their file"), theirs);
}

/// ... also when it has the very size of the file that waits: only what the transfer wrote counts as
/// copied, or it would end well without the user's file.
#[test]
fn a_file_of_the_same_size_is_not_taken_for_the_copy() {
    let (from, to) = (bucket(&NAMES), bucket(&[]));
    let plan = planned(&from, &to, &NAMES, TransferKind::Move);
    let first = run_until(&plan, &from, &to, TransferKind::Move, 1);
    let theirs = vec![0_u8; content("d.bin").len()];
    to.put("d.bin", &theirs).expect("their file");

    let left = what_is_left(plan, &after(&first), &to).expect("a look");
    let last = run_until(&left, &from, &to, TransferKind::Move, usize::MAX);
    assert_eq!(last.failed.len(), 1, "{last:?}");
    assert_eq!(to.get("d.bin").expect("their file"), theirs);
    assert!(has(&from, "d.bin"), "the user's file is where it was");
}

#[test]
fn the_choices_of_the_user_stay() {
    let (from, to) = (bucket(&NAMES), bucket(&[]));
    for name in ["b.bin", "c.bin", "d.bin"] {
        to.put(name, b"old").expect("an old file");
    }
    let mut plan = planned(&from, &to, &NAMES, TransferKind::Copy);
    for (name, choice) in [("b.bin", Choice::Replace), ("c.bin", Choice::Skip), ("d.bin", Choice::KeepBoth)] {
        let at = plan.files.iter().position(|f| f.source_key == name).expect("planned");
        plan.choose(at, choice);
    }
    let first = run_until(&plan, &from, &to, TransferKind::Copy, 1);
    let left = what_is_left(plan, &after(&first), &to).expect("a look");
    assert!(left.unresolved().is_none(), "nothing is asked again");
    let last = run_until(&left, &from, &to, TransferKind::Copy, usize::MAX);
    assert!(last.failed.is_empty(), "{last:?}");
    assert!(has(&to, "a.bin") && has(&to, "b.bin"));
    assert_eq!(to.get("c.bin").expect("kept"), b"old");
    assert_eq!(to.get("d.bin").expect("kept beside the new one"), b"old");
}

#[test]
fn a_paused_transfer_keeps_its_place_and_lets_the_others_run() {
    let mut queue = TransferQueue::default();
    let (a, b) = (queue.push(Text::plain("a")), queue.push(Text::plain("b")));
    queue.start(a, 1);
    queue.pause(a);
    assert_eq!(queue.paused(), [a]);
    assert_eq!(queue.next_to_start(), Some(b), "a transfer of other drives runs");
    assert!(!queue.is_idle());
    queue.clear_finished();
    assert_eq!(queue.jobs().len(), 2, "it is not one of those that ended");
    queue.go_on(a);
    assert_eq!(queue.next_to_start(), Some(a));
    queue.pause(a);
    queue.cancel(a);
    assert_eq!(queue.jobs()[0].state, JobState::Cancelled, "Cancel ends a paused one");
}
