//! A transfer that was paused because its drive was locked goes on where it stopped: every file is
//! at the source or at the target at every moment, nothing is copied twice, and nothing that came to
//! the target meanwhile is written over.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use azul_appkit::l10n::Text;
use azul_storage::{
    config::{DriveAuth, DriveEntry, DriveLocation},
    meta::MemoryBucket,
    testing::TempDir,
    xfer::Choice,
    Drive,
};

use crate::{
    fileops::{plan_transfer, run_transfer, JobState, Plan, SourceItem, TransferKind, TransferQueue, TransferReport},
    scene::DriveScene,
    changed_while_locked,
    suspend::{is_open, lock_encrypted, pause_transfers, paused_of, same_place, what_is_left, Before},
    take_rotated, DriveState, Popup, Rotated, Slot, TransferJob,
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

/// One file picked twice for two places - a folder of a search's results, and a file in it: the pause fell
/// between its two copies, and both are there in the end.
#[test]
fn a_file_picked_for_two_places_arrives_at_both() {
    let (from, to) = (bucket(&["invoice/a.bin"]), bucket(&[]));
    let picked = [
        SourceItem { key: "invoice/".to_string(), is_folder: true, size: None },
        SourceItem { key: "invoice/a.bin".to_string(), is_folder: false, size: None },
    ];
    let plan = plan_transfer(&from, &picked, &to, "", TransferKind::Copy, "Copy").expect("a plan");
    assert_eq!(plan.files.len(), 2, "premise: two places");
    let first = run_until(&plan, &from, &to, TransferKind::Copy, 1);
    assert_eq!(first.done, 1, "premise: it stopped between the two: {first:?}");
    let left = what_is_left(plan, &after(&first), &to).expect("a look");
    assert_eq!(left.files.len(), 1);
    let last = run_until(&left, &from, &to, TransferKind::Copy, usize::MAX);
    assert!(last.failed.is_empty(), "{last:?}");
    for place in ["invoice/a.bin", "a.bin"] {
        assert_eq!(to.get(place).expect(place), content("invoice/a.bin"));
    }
}

const VAULT: &str = "vault";

/// A window with an encrypted drive that is open.
fn window(tmp: &TempDir) -> DriveState {
    let sandbox = Some(tmp.0.join("sandbox").to_string_lossy().into_owned());
    let mut s = DriveScene { sandbox, ..DriveScene::default() }
        .into_state()
        .unwrap_or_else(|why| panic!("no state: {why}"));
    let mut slot = Slot::new(DriveEntry {
        id: VAULT.to_string(),
        name: "Vault".to_string(),
        location: DriveLocation::S3 {
            endpoint: "https://s3.example.com".to_string(),
            region: "eu-central-1".to_string(),
            bucket: "vault".to_string(),
            path_style: false,
            auth: DriveAuth::Azlin {
                drive_id: "d_1".to_string(),
                account_url: String::new(),
                encrypted: true,
                key_id: None,
            },
        },
    });
    slot.secret = Some(azcloud_kit::Zeroizing::new("a session".to_string()));
    s.slots.push(slot);
    s
}

fn vault(s: &DriveState) -> &Slot {
    s.slots.iter().find(|slot| slot.entry.id == VAULT).expect("the vault")
}

fn refreshed(s: &DriveState, unsaved: Option<&str>) {
    s.rotated.lock().expect("the queue").push(Rotated {
        drive_id: VAULT.to_string(),
        secret: azcloud_kit::Zeroizing::new("a newer session".to_string()),
        unsaved: unsaved.map(str::to_string),
    });
}

/// The thread that was told to stop can refresh the drive's session after the lock: the drive stays locked,
/// and no paused transfer opens it.
#[test]
fn a_session_refreshed_after_the_lock_does_not_open_the_drive() {
    let tmp = TempDir::new("azdrive-away");
    let mut s = window(&tmp);
    assert!(is_open(&s, VAULT), "premise: it is open");
    lock_encrypted(&mut s);
    assert!(vault(&s).locked() && !is_open(&s, VAULT));

    refreshed(&s, None);
    take_rotated(&mut s);
    assert!(vault(&s).locked(), "the keychain has the session; Unlock reads it there");

    // The keychain did not take it: this copy is the only one. It is kept, and opens nothing by itself.
    refreshed(&s, Some("no space"));
    take_rotated(&mut s);
    assert!(vault(&s).secret.is_some());
    assert!(!is_open(&s, VAULT), "a paused transfer waits for the user");
}

/// Transfer `id` from the vault to `target`, running, with a conflict nobody decided yet.
fn running(s: &mut DriveState, target: &str) -> u64 {
    let (from, to) = (bucket(&["a.bin"]), bucket(&["a.bin"]));
    let plan = planned(&from, &to, &["a.bin"], TransferKind::Copy);
    assert!(plan.unresolved().is_some(), "premise: a conflict");
    let id = s.queue.push(Text::plain("a"));
    s.queue.start(id, 1);
    s.transfers.insert(
        id,
        TransferJob {
            kind: TransferKind::Copy,
            source_id: VAULT.to_string(),
            target_id: target.to_string(),
            source: Some(Arc::new(from)),
            target: Some(Arc::new(to)),
            items: items(&["a.bin"]),
            target_prefix: String::new(),
            plan: Some(plan),
            cancel: Arc::new(AtomicBool::new(false)),
            auto: None,
            action: 0,
            paused: false,
            before: Before::default(),
        },
    );
    id
}

fn state_of(s: &DriveState, id: u64) -> JobState {
    s.queue.jobs().iter().find(|job| job.id == id).expect("the job").state.clone()
}

/// Its thread looks for what is left of a plan with an open conflict: it is paused when that thread has
/// answered, or a second one would start beside it. One that asks the user has no thread.
#[test]
fn a_transfer_is_paused_at_once_only_when_it_asks_the_user() {
    let tmp = TempDir::new("azdrive-away");
    let mut s = window(&tmp);
    let looking = running(&mut s, "elsewhere");
    pause_transfers(&mut s, VAULT);
    assert_eq!(state_of(&s, looking), JobState::Running);
    assert!(s.transfers[&looking].cancel.load(Ordering::SeqCst), "it is told to stop");
    s.queue.stopped(looking);
    s.transfers.remove(&looking);

    let asking = running(&mut s, "elsewhere");
    s.popup.open_when_free(Popup::Conflict { id: asking, apply_all: false });
    pause_transfers(&mut s, VAULT);
    assert_eq!(state_of(&s, asking), JobState::Paused);
    assert!(!s.popup.drop_conflict(asking), "its question is gone");
    assert_eq!(paused_of(&s, VAULT), [asking], "a removal of the drive ends it");
    assert!(paused_of(&s, "another").is_empty());
}

/// A paused transfer keeps no drive of the window: its handle would hold the keys through a later Lock.
#[test]
fn a_paused_transfer_holds_neither_drive() {
    let tmp = TempDir::new("azdrive-away");
    let mut s = window(&tmp);
    let home = s.slots[0].entry.id.clone();
    let id = running(&mut s, &home);
    pause_transfers(&mut s, VAULT);
    let job = &s.transfers[&id];
    assert!(job.source.is_none() && job.target.is_none());
    // A place that is no drive of the window has no keys and could not be opened again.
    s.queue.stopped(id);
    s.transfers.remove(&id);
    let id = running(&mut s, "a folder");
    pause_transfers(&mut s, VAULT);
    let job = &s.transfers[&id];
    assert!(job.source.is_none() && job.target.is_some());
}

/// The status line and the Transfers button count a paused transfer: its Cancel is behind them.
#[test]
fn a_paused_transfer_is_named_in_the_status_line() {
    let mut queue = TransferQueue::default();
    let id = queue.push(Text::plain("a"));
    queue.start(id, 1);
    queue.pause(id);
    assert!(!queue.is_idle());
    assert_ne!(queue.status_text(), Text::default());
}

/// What ends after the lock refreshes the folder it wrote into - not by unlocking the drive: the folder is
/// listed when the user has opened the drive.
#[test]
fn a_change_in_a_locked_drive_waits_for_the_unlock() {
    let tmp = TempDir::new("azdrive-away");
    let mut s = window(&tmp);
    let node = (VAULT.to_string(), "Docs/".to_string());
    s.tree.expanded.insert(node.clone());
    s.tree.loaded.insert(node.clone(), Vec::new());
    assert!(!changed_while_locked(&mut s, VAULT, "Docs/"), "an open drive is read at once");

    lock_encrypted(&mut s);
    assert!(changed_while_locked(&mut s, VAULT, "Docs/"));
    assert!(vault(&s).locked());
    assert!(!s.tree.loaded.contains_key(&node));
    assert_eq!(s.tree.pending.iter().filter(|waiting| **waiting == node).count(), 1);
    assert!(changed_while_locked(&mut s, VAULT, "Docs/"));
    assert_eq!(s.tree.pending.iter().filter(|waiting| **waiting == node).count(), 1, "once");
}

/// A drive signed in again under its id: the same bucket goes on, another one does not get the rest of a
/// transfer that was planned for the first.
#[test]
fn a_drive_that_names_another_place_is_not_the_same() {
    let tmp = TempDir::new("azdrive-away");
    let s = window(&tmp);
    let old = vault(&s).entry.clone();
    let mut joined = old.clone();
    assert!(same_place(&old, &joined));
    if let DriveLocation::S3 { auth: DriveAuth::Azlin { encrypted, .. }, .. } = &mut joined.location {
        *encrypted = false;
    }
    assert!(same_place(&old, &joined), "what this device wrote down is not the place");
    let plain = |bucket: &str| DriveEntry {
        id: VAULT.to_string(),
        name: "Vault".to_string(),
        location: DriveLocation::S3 {
            endpoint: "https://s3.example.com".to_string(),
            region: "eu-central-1".to_string(),
            bucket: bucket.to_string(),
            path_style: false,
            auth: DriveAuth::Keyring,
        },
    };
    assert!(same_place(&plain("a"), &plain("a")));
    assert!(!same_place(&plain("a"), &plain("b")));
    assert!(!same_place(&old, &plain("vault")));
}
