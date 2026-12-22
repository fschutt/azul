//! The order in which session archives are read and written, and which archive a file has: nothing marked is lost on the way to another
//! file. No window.

use super::*;
use crate::{
    lib_test::{file_named, scratch_folder},
    model::{InkPoint, Semantic, Stroke, VoiceClip},
};

fn write(key: &str, bytes: &[u8]) -> Write {
    Write { key: key.to_string(), bytes: bytes.to_vec() }
}

fn stroke(id: u64) -> Stroke {
    let point = |x: f32| InkPoint { x, y: 40.0, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: 0 };
    Stroke { page: 0, semantic: Semantic::Issue, points: vec![point(40.0), point(90.0)], id, epoch: 0, started_unix_ms: 0 }
}

/// The app on the files `a.rs` and `b.rs` of `root`, its archives under `data`; `a.rs` is open.
fn app(root: &Path, data: &Path) -> AppState {
    let mut s = AppState::create(root.to_path_buf(), vec![file_named("a.rs"), file_named("b.rs")], RefAny::new(0u8), data.to_path_buf());
    assert!(s.open_path("a.rs"));
    s
}

/// Reads the archive of the open file as the window does, at once.
fn read(s: &mut AppState) -> usize {
    let file = s.file().expect("a file").display.clone();
    let (plain, own) = keys_of(&s.root, &file);
    let found = pick(&s.root, &file, s.archive_now(&plain).expect("plain"), s.archive_now(&own).expect("own"));
    assert!(s.shelf.was_read(&file, &found.key));
    if let Some(loaded) = found.loaded {
        assert!(s.adopt(loaded));
    }
    s.strokes.len()
}

/// Puts everything that waits on the disk.
fn flush(s: &mut AppState, data: &Path) {
    let drive = LocalDrive::new(data.to_path_buf());
    for w in s.shelf.take_all() {
        assert_eq!(run_job(&drive, FileJob::Put { key: w.key, bytes: w.bytes }).error(), None);
    }
    s.shelf.writing = None;
}

#[test]
fn a_file_that_is_left_while_the_disk_is_busy_waits_its_turn_and_is_not_forgotten() {
    let mut shelf = Shelf::default();
    assert!(shelf.opened("a"));
    assert!(shelf.was_read("a", "a.zip"));
    assert!(shelf.may_save());
    assert!(shelf.put(write("a.zip", b"1")).is_some(), "written now");
    assert!(!shelf.may_save(), "one writer: a second stroke waits");
    assert!(shelf.put(write("a.zip", b"2")).is_none(), "the file is left with the second stroke: it waits");
    assert_eq!(shelf.newest("a.zip"), Some(&b"2"[..]));
    assert!(!shelf.opened("b"), "the archive of the next file is read after the writes");
    assert_eq!(shelf.wrote(true), Next::Write(write("a.zip", b"2")));
    assert_eq!(shelf.wrote(true), Next::Read);
}

#[test]
fn nothing_is_written_for_a_file_before_its_archive_was_read() {
    let mut shelf = Shelf::default();
    assert!(shelf.opened("a"));
    assert!(!shelf.may_save(), "a stroke that is quicker than the disk would replace what was marked before");
    assert!(shelf.wants_save());
    assert!(!shelf.was_read("b", "b.zip"), "an answer for another file");
    assert!(shelf.was_read("a", "a.zip"));
    assert!(shelf.may_save());
    shelf.closed();
    assert!(!shelf.unread() && !shelf.wants_save());
}

#[test]
fn an_archive_that_could_not_be_written_is_tried_again_after_one_that_could() {
    let mut shelf = Shelf::default();
    assert!(shelf.put(write("left.zip", b"x")).is_some());
    assert_eq!(shelf.wrote(false), Next::Nothing, "a full disk is not asked again at once");
    assert_eq!(shelf.newest("left.zip"), Some(&b"x"[..]), "the bytes are kept");
    assert!(shelf.put(write("open.zip", b"y")).is_some());
    assert_eq!(shelf.wrote(true), Next::Write(write("left.zip", b"x")));
}

#[test]
fn what_was_marked_on_a_file_is_there_when_it_is_opened_again() {
    let root = scratch_folder("session-io-again", &[]);
    let data = scratch_folder("session-io-again-data", &[]);
    let mut s = app(&root, &data);
    assert!(s.shelf.opened("a.rs"));
    assert_eq!(read(&mut s), 0);
    s.keep(stroke(1));
    s.clips.push(VoiceClip { samples: vec![0.0, 0.5, -1.0], sample_rate: 48_000, stroke_ids: vec![1] });
    let _ = s.leave_open_file();
    assert!(s.open_path("b.rs"));
    assert!(s.clips.is_empty(), "a clip belongs to the file it was recorded on");
    let _ = s.shelf.opened("b.rs");
    flush(&mut s, &data);
    assert!(s.open_path("a.rs"));
    assert!(s.shelf.opened("a.rs"));
    assert_eq!(read(&mut s), 1);
    assert_eq!(s.clips.len(), 1, "the clip is written again with the next stroke");
    assert_eq!((s.clips[0].stroke_ids.clone(), s.clips[0].samples.len()), (vec![1], 3));
    assert!((s.clips[0].samples[1] - 0.5).abs() < 0.001);
}

#[test]
fn a_stroke_drawn_before_the_archive_was_read_does_not_replace_it_when_the_file_is_left() {
    let root = scratch_folder("session-io-quick", &[]);
    let data = scratch_folder("session-io-quick-data", &[]);
    let mut s = app(&root, &data);
    s.keep(stroke(1));
    let _ = s.leave_open_file();
    flush(&mut s, &data);
    // opened again, and left again before the read came back
    assert!(s.open_path("a.rs"));
    assert!(s.shelf.opened("a.rs"));
    s.next_stroke_id = 1;
    s.keep(stroke(1));
    let _ = s.leave_open_file();
    flush(&mut s, &data);
    assert!(s.open_path("a.rs"));
    assert!(s.shelf.opened("a.rs"));
    assert_eq!(read(&mut s), 2, "the old stroke and the new one");
}

#[test]
fn a_file_of_the_same_name_in_another_folder_has_an_archive_of_its_own() {
    let one = scratch_folder("session-io-one", &[]);
    let two = scratch_folder("session-io-two", &[]);
    let data = scratch_folder("session-io-two-data", &[]);
    let mut s = app(&one, &data);
    s.keep(stroke(1));
    let (_, bytes) = session::archive(&s);
    let (plain, own) = keys_of(&two, "a.rs");
    assert_eq!(keys_of(&one, "a.rs").0, plain, "the plain name is the same");
    let theirs = pick(&two, "a.rs", Some(bytes.clone()), None);
    assert_eq!((theirs.key, theirs.loaded), (own, None), "the marks of one folder do not stand on the file of another");
    let ours = pick(&one, "a.rs", Some(bytes.clone()), None);
    assert_eq!(ours.key, plain);
    assert_eq!(ours.loaded.map(|l| l.strokes.len()), Some(1));
    assert_eq!(pick(&one, "a_rs", Some(bytes), None).loaded, None, "nor on another file of the same folder");
}

#[test]
fn a_folder_that_was_moved_keeps_its_marks_and_a_damaged_archive_is_kept_beside_the_new_one() {
    let here = scratch_folder("session-io-moved", &[]);
    assert!(same_folder("", &here), "an archive from before the folder was in it");
    assert!(same_folder(".", &here), "an archive of `azreview .` does not say which folder that was");
    assert!(same_folder("/no/such/folder/any/more", &here));
    assert!(same_folder(&here.to_string_lossy(), &here));
    let found = pick(&here, "a.rs", Some(b"no zip".to_vec()), None);
    assert!(found.loaded.is_none());
    let (why, bytes) = found.damaged.expect("it is told and kept");
    assert!(!why.is_empty());
    assert_eq!(bytes, b"no zip");
}

#[test]
fn a_window_that_closes_writes_the_clip_that_records() {
    let root = scratch_folder("session-io-close", &[]);
    let data = scratch_folder("session-io-close-data", &[]);
    let mut s = app(&root, &data);
    s.recording = Some(VoiceClip { samples: vec![0.25; 8], sample_rate: 48_000, stroke_ids: Vec::new() });
    write_before_close(&mut s);
    assert!(s.recording.is_none());
    let mut again = app(&root, &data);
    assert!(again.shelf.opened("a.rs"));
    let _ = read(&mut again);
    assert_eq!(again.clips.len(), 1);
}

/// The disk refuses the archive (a permission, a bad block): the next stroke must not replace what may still be saved.
#[test]
fn an_archive_the_disk_does_not_give_is_not_written_over() {
    let here = scratch_folder("session-io-refused", &[]);
    let (plain, own) = keys_of(&here, "a.rs");
    let refused = || Err(String::from("permission denied"));
    let found = pick_read(&here, "a.rs", refused(), Ok(None));
    assert_ne!(found.key, plain);
    assert_eq!((found.key, found.loaded, found.damaged), (own.clone(), None, None));
    for plain_read in [Ok(None), refused()] {
        let found = pick_read(&here, "a.rs", plain_read, refused());
        assert!(found.key != plain && found.key != own, "its own archive is there too: {}", found.key);
        assert!(found.key.ends_with(".azreview.zip"));
    }
}

/// A clip that was begun and never heard anything.
#[test]
fn an_empty_clip_comes_back_beside_the_strokes() {
    let root = scratch_folder("session-io-clip", &[]);
    let data = scratch_folder("session-io-clip-data", &[]);
    let mut s = app(&root, &data);
    s.keep(stroke(1));
    s.clips.push(VoiceClip { samples: Vec::new(), sample_rate: 48_000, stroke_ids: Vec::new() });
    let (_, bytes) = session::archive(&s);
    let loaded = session::load(&bytes).expect("it reads");
    assert_eq!((loaded.strokes.len(), loaded.clips.len()), (1, 1));
    assert!(loaded.clips[0].samples.is_empty());
}

/// Two folders opened with `azreview .` one after the other: each file has the marks of its own folder.
#[test]
fn the_folder_named_by_a_dot_is_written_out() {
    let named = crate::whole_path(Path::new("."));
    assert!(named.is_absolute());
    assert_eq!(std::fs::canonicalize(&named).expect("it is there"), std::fs::canonicalize(".").expect("the folder of the test"));
    assert_eq!(crate::whole_path(&named), named);
}
