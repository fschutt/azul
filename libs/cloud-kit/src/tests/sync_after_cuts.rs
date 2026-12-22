//! What a cut pass leaves for the next one (the note of what it sent, the journal of what it got) is used
//! only where it is still true. Each test cuts a pass, changes what the note and the journal were about -
//! a new pairing, a folder left out, a file freed, another device's work - and looks that nothing is
//! deleted or overwritten on their account. (Found by the review of the notes, each red before.)

use std::{
    fs,
    path::Path,
    sync::{atomic::AtomicBool, Arc},
};

use azul_storage::testing::TempDir;

use super::{
    fake_s3::S3Bucket,
    sync_faults::{faulted_as, pass, PREFIX},
};
use crate::{
    store::RemoteStore,
    sync::{
        faults,
        remote::{index_key, RemoteIndex},
        session::{AutoDownload, SyncSession, SyncSetup},
    },
};

fn index_of(store: &Arc<S3Bucket>) -> RemoteIndex {
    RemoteIndex::parse(&store.read(&index_key(PREFIX)).expect("an index")).unwrap()
}

/// The device's pairing with `line` left out by selective sync.
fn without(device: &str, folder: &Path, state: &Path, store: &Arc<S3Bucket>, line: &str) -> SyncSession {
    let remote: Arc<dyn RemoteStore> = store.clone();
    let root = folder.to_path_buf();
    let mut setup = SyncSetup::new("d_faults", PREFIX, folder);
    setup.exclude.push(line.to_string());
    SyncSession::plain(setup, state.to_path_buf(), device, remote)
        .with_points(Arc::new(move |name: &str| faults::point(&root, name)))
}

/// Two computers and their drive.
struct Two {
    store: Arc<S3Bucket>,
    a: TempDir,
    b: TempDir,
    sa: TempDir,
    sb: TempDir,
}

impl Two {
    fn new() -> Two {
        Two {
            store: Arc::new(S3Bucket::new()),
            a: TempDir::new("azcloud-cuts-a"),
            b: TempDir::new("azcloud-cuts-b"),
            sa: TempDir::new("azcloud-cuts-a-state"),
            sb: TempDir::new("azcloud-cuts-b-state"),
        }
    }

    fn on_a(&self) -> SyncSession {
        faulted_as("laptop", self.a.path(), self.sa.path(), &self.store)
    }

    fn on_b(&self) -> SyncSession {
        faulted_as("phone", self.b.path(), self.sb.path(), &self.store)
    }

    fn put(&self, on: &TempDir, key: &str, text: &str) {
        let path = on.path().join(key);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn cut(&self, session: &SyncSession, folder: &TempDir, at: &str) {
        faults::arm_crash(folder.path(), at);
        assert!(pass(session).is_err(), "cut at {at}");
    }

    /// The drive's files.
    fn there(&self) -> Vec<String> {
        index_of(&self.store).files.keys().cloned().collect()
    }
}

impl Drop for Two {
    fn drop(&mut self) {
        faults::clear(self.a.path());
        faults::clear(self.b.path());
    }
}

/// First pass of b cut, pairing stopped, one file removed, paired again.
#[test]
fn paired_again_after_a_cut_pass_a_file_gone_here_stays_on_the_drive() {
    let two = Two::new();
    for k in ["one.txt", "two.txt", "three.txt"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    crate::sync::session::forget_base(two.sb.path()).unwrap();
    fs::remove_file(two.b.path().join("two.txt")).unwrap();
    pass(&two.on_b()).unwrap();
    assert_eq!(two.there(), ["one.txt", "three.txt", "two.txt"], "the drive lost a file");
}

/// Many small files come down together. A pass that ends when they have their names and before anything calls
/// them here leaves them to the next one as files that came down: what the user changed since is his edit
/// (never a conflict with the version he edited), and what he renamed or removed is on the drive still.
#[test]
fn a_file_changed_after_a_cut_in_the_middle_of_a_group_is_an_edit_and_no_conflict() {
    let two = Two::new();
    for i in 0..20 {
        two.put(&two.a, &format!("many/{i:02}.txt"), &format!("version one of {i}"));
    }
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "group-renamed");
    let came: Vec<String> = (0..20)
        .map(|i| format!("many/{i:02}.txt"))
        .filter(|key| two.b.path().join(key).exists())
        .collect();
    assert!(!came.is_empty(), "the pass was cut after files had their names");
    // Written over in place, as most programs do.
    two.put(&two.b, &came[0], "edited on b");
    let report = two.on_b().pass(&AtomicBool::new(false), &mut |_| {}).unwrap().report.expect("a report");
    assert!(report.conflicts.is_empty() && report.held.is_empty(), "{:?} {:?}", report.conflicts, report.held);
    pass(&two.on_a()).unwrap();
    assert_eq!(fs::read_to_string(two.a.path().join(&came[0])).unwrap(), "edited on b");
    assert_eq!(two.there().len(), 20, "no copy and nothing lost: {:?}", two.there());
    for i in 0..20 {
        assert!(two.b.path().join(format!("many/{i:02}.txt")).exists(), "{i} did not come");
    }
}

/// The same cut, and another file is put under the name of one that came down, as an editor that saves
/// through a new file does: that one is compared with the drive's, and both versions are kept.
#[test]
fn a_new_file_under_the_name_after_a_cut_in_a_group_never_goes_over_the_drives_version() {
    let two = Two::new();
    two.put(&two.a, "report.txt", "from a");
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "group-renamed");
    let path = two.b.path().join("report.txt");
    fs::write(path.with_extension("new"), "another file").unwrap();
    fs::rename(path.with_extension("new"), &path).unwrap();
    let report = two.on_b().pass(&AtomicBool::new(false), &mut |_| {}).unwrap().report.expect("a report");
    assert_eq!(report.conflicts.len() + report.held.len(), 1, "both versions are kept");
    let index = index_of(&two.store);
    assert_eq!(index.files["report.txt"].hash, crate::sync::local::hash_bytes(b"from a"));
}

/// The same, and the drive deleted a file while the pairing was off (D5: kept here).
#[test]
fn paired_again_after_a_cut_pass_a_file_the_drive_deleted_stays_here() {
    let two = Two::new();
    for k in ["one.txt", "two.txt", "three.txt"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    crate::sync::session::forget_base(two.sb.path()).unwrap();
    fs::remove_file(two.a.path().join("two.txt")).unwrap();
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    assert!(two.b.path().join("two.txt").exists(), "a new pairing took a file away here");
}

/// The first pass ever is cut; the disk is not mounted at the next one (an empty folder, no marker).
#[test]
fn an_empty_mount_point_after_a_first_pass_that_was_cut_deletes_nothing() {
    let two = Two::new();
    two.put(&two.a, "one.txt", "one");
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    let away = two.b.path().with_extension("away");
    fs::rename(two.b.path(), &away).unwrap();
    fs::create_dir(two.b.path()).unwrap();
    pass(&two.on_b()).unwrap();
    let _ = fs::remove_dir_all(&away);
    assert_eq!(two.there(), ["one.txt"], "the drive lost a file");
}

/// The base is damaged after a cut pass: "this run pairs it afresh and deletes nothing".
#[test]
fn a_base_that_got_damaged_after_a_cut_pass_deletes_nothing() {
    let two = Two::new();
    two.put(&two.a, "keep.txt", "keep");
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    for k in ["one.txt", "two.txt"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    fs::write(two.sb.path().join("index.json"), b"{ damaged").unwrap();
    fs::remove_file(two.b.path().join("one.txt")).unwrap();
    pass(&two.on_b()).unwrap();
    assert_eq!(two.there(), ["keep.txt", "one.txt", "two.txt"], "a fresh pairing deleted a file");
}

/// Files a cut pass got, left out by selective sync, removed here to save space, taken in again; no
/// pass ran to its end while they were left out.
#[test]
fn a_folder_a_cut_pass_got_can_be_left_out_and_taken_in_again() {
    let two = Two::new();
    for k in ["k1.txt", "k2.txt", "k3.txt", "k4.txt"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    for k in ["photos/1.jpg", "photos/2.jpg"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    let without = without("phone", two.b.path(), two.sb.path(), &two.store, "/photos/");
    two.cut(&without, &two.b, "before-upload");
    fs::remove_dir_all(two.b.path().join("photos")).unwrap();
    two.cut(&without, &two.b, "before-upload");
    pass(&two.on_b()).unwrap();
    let photos: Vec<String> = two.there().into_iter().filter(|k| k.starts_with("photos")).collect();
    assert_eq!(photos, ["photos/1.jpg", "photos/2.jpg"], "the drive lost the left-out folder");
}

/// Two versions came down (the first pass cut); the second pass saved its base and ended before the
/// journal's line (killed, or the line could not be written: a full disk); then "Free up space".
#[test]
fn a_file_freed_after_a_base_was_saved_without_its_line_stays_on_the_drive() {
    let two = Two::new();
    for k in ["film.txt", "other.txt", "third.txt"] {
        two.put(&two.a, k, "v0");
    }
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    two.put(&two.a, "film.txt", "v1 longer");
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    two.put(&two.a, "film.txt", "v2 longer still");
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    let journal = two.sb.path().join("journal.jsonl");
    let text = fs::read_to_string(&journal).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.last().unwrap().contains("saved"), "{text}");
    fs::write(&journal, format!("{}\n", lines[..lines.len() - 1].join("\n"))).unwrap();
    let freed = two.on_b().free_up(&[String::from("film.txt")]).unwrap();
    assert_eq!(freed.freed, ["film.txt"], "{:?}", freed.kept);
    pass(&two.on_b()).unwrap();
    assert_eq!(two.there(), ["film.txt", "other.txt", "third.txt"], "the drive lost the freed file");
}

/// Two sends of one file, no base saved; another device puts the older version back.
#[test]
fn an_older_version_another_device_put_back_is_not_taken_for_our_own() {
    let two = Two::new();
    two.put(&two.a, "k.txt", "v0");
    two.put(&two.a, "x.txt", "x");
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    two.put(&two.a, "k.txt", "v1 good");
    two.cut(&two.on_a(), &two.a, "after-commit");
    two.put(&two.a, "k.txt", "v2 bad, longer");
    two.cut(&two.on_a(), &two.a, "after-commit");
    pass(&two.on_b()).unwrap();
    two.put(&two.b, "k.txt", "v1 good");
    pass(&two.on_b()).unwrap();
    pass(&two.on_a()).unwrap();
    assert_eq!(
        index_of(&two.store).files["k.txt"].hash,
        crate::sync::local::hash_bytes(b"v1 good"),
        "a's pass wrote its older change over b's newer one"
    );
}

/// A new file sent, then deleted, no base saved; another device puts the file back from its trash.
#[test]
fn a_file_another_device_put_back_is_not_deleted_again() {
    let two = Two::new();
    for k in ["1", "2", "3"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    two.put(&two.a, "draft.txt", "a draft");
    two.cut(&two.on_a(), &two.a, "after-commit");
    pass(&two.on_b()).unwrap();
    fs::remove_file(two.a.path().join("draft.txt")).unwrap();
    two.cut(&two.on_a(), &two.a, "after-commit");
    pass(&two.on_b()).unwrap();
    assert!(!two.b.path().join("draft.txt").exists());
    two.put(&two.b, "draft.txt", "a draft");
    pass(&two.on_b()).unwrap();
    assert!(two.there().contains(&String::from("draft.txt")));
    pass(&two.on_a()).unwrap();
    assert!(two.there().contains(&String::from("draft.txt")), "a deleted the file b put back");
}

/// A file that came down in a cut pass; then the other device makes it executable.
#[cfg(unix)]
#[test]
fn an_executable_bit_another_device_set_after_a_cut_pass_stays_set() {
    use std::os::unix::fs::PermissionsExt;
    let two = Two::new();
    two.put(&two.a, "x.txt", "x");
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    two.put(&two.a, "tool.sh", "#!/bin/sh");
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    fs::set_permissions(two.a.path().join("tool.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    pass(&two.on_a()).unwrap();
    assert!(index_of(&two.store).files["tool.sh"].exec);
    pass(&two.on_b()).unwrap();
    assert!(index_of(&two.store).files["tool.sh"].exec, "b's pass took a's change of the bit back");
}

/// "Keep" as the answer to the question about files a cut pass got and that are gone here.
#[test]
fn keep_ends_the_question_about_files_a_cut_pass_got() {
    let two = Two::new();
    two.put(&two.a, "x.txt", "x");
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    for k in ["docs/1", "docs/2", "docs/3"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    for k in ["docs/1", "docs/2", "docs/3"] {
        fs::remove_file(two.b.path().join(k)).unwrap();
    }
    pass(&two.on_b()).unwrap();
    assert!(two.on_b().states().mass_delete.is_some(), "asked");
    two.on_b().answer_mass_delete(false).unwrap();
    pass(&two.on_b()).unwrap();
    assert!(two.on_b().states().mass_delete.is_none(), "asked again after \"keep\"");
    assert_eq!(two.there().len(), 4);
}

/// A folder renamed here and named back after a pass that failed before it told the drive; another
/// device moves one file to that name meanwhile.
#[test]
fn a_folder_named_back_after_a_failed_pass_leaves_another_devices_move_alone() {
    let two = Two::new();
    for k in ["docs/k.txt", "docs/l.txt", "x.txt"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    fs::rename(two.a.path().join("docs"), two.a.path().join("letters")).unwrap();
    two.cut(&two.on_a(), &two.a, "before-upload");
    fs::rename(two.a.path().join("letters"), two.a.path().join("docs")).unwrap();
    fs::create_dir(two.b.path().join("letters")).unwrap();
    fs::rename(two.b.path().join("docs/k.txt"), two.b.path().join("letters/k.txt")).unwrap();
    pass(&two.on_b()).unwrap();
    assert_eq!(two.there(), ["docs/l.txt", "letters/k.txt", "x.txt"]);
    pass(&two.on_a()).unwrap();
    assert_eq!(two.there(), ["docs/l.txt", "letters/k.txt", "x.txt"], "a took b's move back");
}

/// B deletes a file and puts the same one back, a cut pass of a after each; then a frees it.
#[test]
fn a_file_that_went_and_came_back_in_cut_passes_can_be_freed() {
    let two = Two::new();
    for k in ["film.txt", "other.txt", "third.txt"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    fs::remove_file(two.a.path().join("film.txt")).unwrap();
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    two.put(&two.a, "film.txt", "film.txt");
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    let freed = two.on_b().free_up(&[String::from("film.txt")]).unwrap();
    assert_eq!(freed.freed, ["film.txt"], "{:?}", freed.kept);
    pass(&two.on_b()).unwrap();
    assert_eq!(two.there(), ["film.txt", "other.txt", "third.txt"], "the drive lost the freed file");
}

/// What a cut pass sent, left out by selective sync, removed here and taken in again: as with what it got.
#[test]
fn a_folder_a_cut_pass_sent_can_be_left_out_and_taken_in_again() {
    let two = Two::new();
    for k in ["k1.txt", "k2.txt", "k3.txt", "k4.txt"] {
        two.put(&two.b, k, k);
    }
    pass(&two.on_b()).unwrap();
    for k in ["photos/1.jpg", "photos/2.jpg"] {
        two.put(&two.b, k, k);
    }
    two.cut(&two.on_b(), &two.b, "after-commit");
    let without = without("phone", two.b.path(), two.sb.path(), &two.store, "/photos/");
    two.cut(&without, &two.b, "before-upload");
    fs::remove_dir_all(two.b.path().join("photos")).unwrap();
    two.cut(&without, &two.b, "before-upload");
    pass(&two.on_b()).unwrap();
    let photos: Vec<String> = two.there().into_iter().filter(|k| k.starts_with("photos")).collect();
    assert_eq!(photos, ["photos/1.jpg", "photos/2.jpg"], "the drive lost the left-out folder");
}

/// The first pass ever sent a file and was cut; at the next one the disk is not mounted.
#[test]
fn an_empty_mount_point_after_a_first_pass_that_sent_files_deletes_nothing() {
    let two = Two::new();
    two.put(&two.b, "one.txt", "one");
    two.cut(&two.on_b(), &two.b, "after-commit");
    let away = two.b.path().with_extension("away");
    fs::rename(two.b.path(), &away).unwrap();
    fs::create_dir(two.b.path()).unwrap();
    pass(&two.on_b()).unwrap();
    let _ = fs::remove_dir_all(&away);
    assert_eq!(two.there(), ["one.txt"], "the drive lost a file");
}

/// The common case of a first sync that takes hours and is interrupted: the user goes on meanwhile.
#[test]
fn an_edit_after_a_first_pass_that_was_cut_is_no_conflict() {
    let two = Two::new();
    two.put(&two.b, "sent.txt", "one");
    two.cut(&two.on_b(), &two.b, "after-commit");
    two.put(&two.b, "sent.txt", "one, and more");
    pass(&two.on_b()).unwrap();
    assert!(two.on_b().states().conflicts().is_empty());
    let hash = crate::sync::local::hash_bytes(b"one, and more");
    assert_eq!(index_of(&two.store).files["sent.txt"].hash, hash);
}

/// The drive moved a file into a folder; the pass that renamed it here is cut; the folder is left out,
/// removed here and taken in again.
#[test]
fn a_file_the_drive_moved_into_a_folder_that_is_left_out_stays_there() {
    let two = Two::new();
    for k in ["a.txt", "k1.txt", "k2.txt", "k3.txt"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    pass(&two.on_b()).unwrap();
    fs::create_dir(two.a.path().join("photos")).unwrap();
    fs::rename(two.a.path().join("a.txt"), two.a.path().join("photos/a.txt")).unwrap();
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    assert!(two.b.path().join("photos/a.txt").exists());
    let without = without("phone", two.b.path(), two.sb.path(), &two.store, "/photos/");
    two.cut(&without, &two.b, "before-upload");
    fs::remove_dir_all(two.b.path().join("photos")).unwrap();
    two.cut(&without, &two.b, "before-upload");
    pass(&two.on_b()).unwrap();
    assert!(two.there().contains(&String::from("photos/a.txt")), "deleted on the drive: {:?}", two.there());
}

/// A folder renamed here, the pass cut after the drive has it; the new name is left out, removed here
/// and taken in again.
#[test]
fn a_folder_renamed_to_a_name_that_is_left_out_stays_there() {
    let two = Two::new();
    for k in ["docs/1", "docs/2", "k1.txt", "k2.txt", "k3.txt"] {
        two.put(&two.b, k, k);
    }
    pass(&two.on_b()).unwrap();
    fs::rename(two.b.path().join("docs"), two.b.path().join("letters")).unwrap();
    two.cut(&two.on_b(), &two.b, "after-commit");
    let without = without("phone", two.b.path(), two.sb.path(), &two.store, "/letters/");
    two.cut(&without, &two.b, "before-upload");
    fs::remove_dir_all(two.b.path().join("letters")).unwrap();
    two.cut(&without, &two.b, "before-upload");
    pass(&two.on_b()).unwrap();
    let there: Vec<String> = two.there().into_iter().filter(|k| k.starts_with("letters")).collect();
    assert_eq!(there, ["letters/1", "letters/2"], "deleted on the drive");
}

/// "Keep" after a first pass that was cut: there is no base to edit.
#[test]
fn keep_ends_the_question_after_a_first_pass_that_was_cut_too() {
    let two = Two::new();
    for k in ["docs/1", "docs/2", "docs/3"] {
        two.put(&two.a, k, k);
    }
    pass(&two.on_a()).unwrap();
    two.cut(&two.on_b(), &two.b, "before-base-save");
    for k in ["docs/1", "docs/2", "docs/3"] {
        fs::remove_file(two.b.path().join(k)).unwrap();
    }
    pass(&two.on_b()).unwrap();
    assert!(two.on_b().states().mass_delete.is_some(), "asked");
    two.on_b().answer_mass_delete(false).unwrap();
    pass(&two.on_b()).unwrap();
    assert!(two.on_b().states().mass_delete.is_none(), "asked again after \"keep\"");
}

fn on_demand(two: &Two) -> SyncSession {
    let remote: Arc<dyn RemoteStore> = two.store.clone();
    let root = two.b.path().to_path_buf();
    let mut setup = SyncSetup::new("d_faults", PREFIX, two.b.path());
    setup.auto_download = AutoDownload::Nothing;
    SyncSession::plain(setup, two.sb.path().to_path_buf(), "phone", remote)
        .with_points(Arc::new(move |name: &str| faults::point(&root, name)))
}

/// A cut pass sent an edit; the user opens another file from the cloud and edits the first one again.
#[test]
fn an_edit_after_a_cut_pass_and_a_file_opened_is_no_conflict() {
    let two = Two::new();
    two.put(&two.a, "film.txt", "film");
    pass(&two.on_a()).unwrap();
    two.put(&two.b, "mine.txt", "one");
    pass(&on_demand(&two)).unwrap();
    two.put(&two.b, "mine.txt", "one, two");
    two.cut(&on_demand(&two), &two.b, "after-commit");
    on_demand(&two).open("film.txt").unwrap();
    two.put(&two.b, "mine.txt", "one, two, three");
    pass(&on_demand(&two)).unwrap();
    assert!(on_demand(&two).states().conflicts().is_empty(), "a conflict with its own older version");
}

/// A cut pass sent an edit; then the user deletes the file in the app.
#[test]
fn a_file_a_cut_pass_sent_and_the_app_deleted_does_not_come_back() {
    let two = Two::new();
    for k in ["mine.txt", "k1.txt", "k2.txt"] {
        two.put(&two.b, k, k);
    }
    pass(&two.on_b()).unwrap();
    two.put(&two.b, "mine.txt", "one, two");
    two.cut(&two.on_b(), &two.b, "after-commit");
    two.on_b().delete(&[String::from("mine.txt")]).unwrap();
    pass(&two.on_b()).unwrap();
    assert!(!two.b.path().join("mine.txt").exists(), "the deleted file came back");
}
