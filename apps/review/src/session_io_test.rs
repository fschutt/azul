//! The order in which session archives are read and written, and which archive a file has: nothing marked is lost on the way to another
//! file. No window.

use azul_appkit::files::MainClose;

use super::*;
use crate::{
    lib_test::{file_named, scratch_folder},
    model::{InkPoint, Semantic, Stroke, VoiceClip},
};

fn write(key: &str, bytes: &[u8]) -> Write {
    Write { key: key.to_string(), bytes: bytes.to_vec(), over: Over::Anything, holds: Vec::new() }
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
    s.shelf.on_disk = s.disk_now(&found.key);
    if let Some(loaded) = found.loaded {
        assert!(s.adopt(loaded));
    }
    s.strokes.len()
}

/// Puts everything that waits on the disk.
fn flush(s: &mut AppState, data: &Path) {
    write_all(&LocalDrive::new(data.to_path_buf()), s.shelf.take_all());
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
    assert!(!same_folder("", &here) && !same_folder(".", &here), "an archive that does not say which folder it is of is taken for nobody's");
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
    // (whose archive the plain one is cannot be said: marks under the own key would hide it for ever)
    let found = pick_read(&here, "a.rs", refused(), Ok(None), Ok(None));
    assert_eq!((found.key, found.loaded, found.damaged), (second_key(&own), None, None));
    for plain_read in [Ok(None), refused()] {
        let found = pick_read(&here, "a.rs", plain_read, refused(), Ok(None));
        assert!(found.key != plain && found.key != own, "its own archive is there too: {}", found.key);
        assert!(found.key.ends_with(".azreview.zip"));
    }
}

/// What was marked while the disk refused the archive is there when the file is opened again, whether the disk still refuses it or not, and
/// it comes once.
#[test]
fn marks_made_while_the_disk_refused_the_archive_come_back() {
    let _words = crate::l10n::in_english();
    let root = scratch_folder("session-io-second", &[]);
    let data = scratch_folder("session-io-second-data", &[]);
    let (_, own) = keys_of(&root, "a.rs");
    let at = |id: u64, ms: u64| Stroke { started_unix_ms: ms, ..stroke(id) };
    let archive_with = |ms: &[u64]| {
        let mut s = app(&root, &data);
        for (i, ms) in ms.iter().enumerate() {
            s.keep(at(i as u64 + 1, *ms));
        }
        session::archive(&s).1
    };
    let refused = || Err(String::from("permission denied"));
    let come = |own: Read, second: Read| {
        let mut s = app(&root, &data);
        assert!(s.shelf.opened("a.rs"));
        let came = s.archives_came("a.rs", Ok(None), own, second, Vec::new(), false).expect("the open file's");
        (s, came)
    };

    // it still refuses: the file goes on under the second key, with what stands there
    let (s, came) = come(refused(), Ok(Some(archive_with(&[7]))));
    assert_eq!(s.strokes.iter().map(|s| s.started_unix_ms).collect::<Vec<_>>(), vec![7]);
    assert_eq!(s.shelf.open_key.as_deref(), Some(second_key(&own).as_str()));
    assert!(!came.save && s.taken_in.is_empty(), "nothing goes: it is the file's archive for now");

    // it gives it again: both, in one archive that is written at once, and only then the second one goes
    let (mut s, came) = come(Ok(Some(archive_with(&[1, 2]))), Ok(Some(archive_with(&[7]))));
    let mut times: Vec<u64> = s.strokes.iter().map(|s| s.started_unix_ms).collect();
    times.sort_unstable();
    assert_eq!(times, vec![1, 2, 7]);
    let mut ids: Vec<u64> = s.strokes.iter().map(|s| s.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), 3, "no two strokes have one id");
    assert!(came.save);
    assert_eq!(s.open_write(false).key, own);
    assert_eq!(s.open_write(false).holds, vec![second_key(&own)]);

    // the program ended before the second one was gone: nothing comes twice
    let both = session::archive(&s).1;
    s.strokes.clear();
    let (s, _) = come(Ok(Some(both)), Ok(Some(archive_with(&[7]))));
    assert_eq!(s.strokes.len(), 3);

    // the plain name was refused, which is the archive a file usually has: what was marked meanwhile and what it holds are both there again
    let mut s = app(&root, &data);
    assert!(s.shelf.opened("a.rs"));
    let came = s.archives_came("a.rs", Ok(Some(archive_with(&[1]))), Ok(None), Ok(Some(archive_with(&[7]))), Vec::new(), false).expect("the open file's");
    assert!(came.save);
    assert_eq!(s.strokes.len(), 2);

    // neither can be read: a third, and nothing is written over
    for plain in [Ok(None), refused()] {
        let found = pick_read(&root, "a.rs", plain, refused(), refused());
        assert!(found.key != own && found.key != second_key(&own), "{}", found.key);
    }
    // the second one is damaged: it is put aside under its own name (an older damaged archive of the file is not written over), and goes when
    // that is on the disk
    let (s, came) = come(Ok(Some(archive_with(&[1]))), Ok(Some(b"no zip".to_vec())));
    assert_eq!(s.strokes.len(), 1);
    assert_eq!(came.writes, vec![Write { key: format!("{}.damaged", second_key(&own)), bytes: b"no zip".to_vec(), over: Over::Anything, holds: vec![second_key(&own)] }]);
    assert!(s.problem.is_some());
}

/// Two programs have one file open, and each writes the whole archive: neither loses what the other marked.
#[test]
fn two_windows_on_one_file_keep_the_marks_of_both() {
    let root = scratch_folder("session-io-two", &[]);
    let data = scratch_folder("session-io-two-data", &[]);
    let drive = LocalDrive::new(data.to_path_buf());
    let open = || {
        let mut s = app(&root, &data);
        s.read_open_now(false);
        s
    };
    let mark = |s: &mut AppState, ms: u64| {
        let id = s.next_stroke_id;
        s.next_stroke_id += 1;
        s.keep(Stroke { started_unix_ms: ms, ..stroke(id) });
    };
    let marks = |s: &AppState| {
        let mut times: Vec<u64> = s.strokes.iter().map(|s| s.started_unix_ms).collect();
        times.sort_unstable();
        times
    };
    let save = |s: &mut AppState| {
        let mut next = Next::SaveOpen;
        loop {
            next = match next {
                Next::Write(write) => match run_job(&drive, write.job()) {
                    FileOutcome::Changed { theirs, .. } => s.meet_theirs(theirs).0,
                    outcome => {
                        assert_eq!(outcome.error(), None);
                        s.shelf.wrote(true)
                    }
                },
                Next::SaveOpen => {
                    assert!(s.shelf.may_save());
                    let write = s.open_write(false);
                    s.shelf.put(write).map_or(Next::Nothing, Next::Write)
                }
                Next::Nothing | Next::Read => return,
            }
        }
    };

    let (mut ada, mut ben) = (open(), open());
    mark(&mut ada, 10);
    save(&mut ada);
    mark(&mut ben, 20);
    save(&mut ben);
    assert_eq!(marks(&ben), vec![10, 20]);

    // what one takes away does not come back from the other
    assert!(ada.undo());
    save(&mut ada);
    save(&mut ben);
    assert_eq!((marks(&ada), marks(&ben)), (vec![20], vec![20]));

    // a file that is left while the other window has written it: its marks are there when it opens again
    mark(&mut ada, 40);
    save(&mut ada);
    mark(&mut ben, 30);
    let _writes = ben.leave_open_file();
    write_all(&drive, ben.shelf.take_all());
    assert_eq!(marks(&open()), vec![20, 30, 40]);

    // and one that is left with nothing new writes nothing over what the other marked
    let mut idle = open();
    save(&mut idle);
    mark(&mut ada, 50);
    save(&mut ada);
    let _writes = idle.leave_open_file();
    write_all(&drive, idle.shelf.take_all());
    assert_eq!(marks(&open()), vec![20, 30, 40, 50]);
}

/// The disk was full for a moment and nothing was drawn since: a window that closes writes what is not on the disk.
#[test]
fn a_write_that_failed_is_made_up_for_when_the_window_closes() {
    let root = scratch_folder("session-io-failed", &[]);
    let data = scratch_folder("session-io-failed-data", &[]);
    let mut s = app(&root, &data);
    let (plain, _) = keys_of(&root, "a.rs");
    assert!(s.shelf.opened("a.rs") && s.shelf.was_read("a.rs", &plain));
    s.keep(stroke(1));
    let write = s.open_write(false);
    assert!(s.shelf.put(write).is_some());
    assert_eq!(s.shelf.wrote(false), Next::Nothing, "a full disk is not asked again at once");
    assert!(!s.shelf.wants_save() && s.shelf.is_unsaved());
    write_before_close(&mut s);
    let mut again = app(&root, &data);
    assert!(again.shelf.opened("a.rs"));
    assert_eq!(read(&mut again), 1);
    // written since: nothing is missing
    let mut shelf = Shelf::default();
    assert!(shelf.opened("a") && shelf.was_read("a", "a.zip"));
    shelf.put(write_of("a.zip"));
    shelf.wrote(false);
    shelf.put(write_of("a.zip"));
    shelf.wrote(true);
    assert!(!shelf.is_unsaved());
}

/// The disk takes nothing at the moment the window closes: the window stays and says so, the marks are in it, and the next close writes them.
#[test]
fn marks_that_the_disk_refuses_at_a_close_are_written_by_the_next_one() {
    let _words = crate::l10n::in_english();
    let root = scratch_folder("session-io-refused-close", &[]);
    let data = scratch_folder("session-io-refused-close-data", &[]);
    let mut s = app(&root, &data);
    let (plain, _) = keys_of(&root, "a.rs");
    assert!(s.shelf.opened("a.rs") && s.shelf.was_read("a.rs", &plain));
    s.keep(stroke(1));
    let write = s.open_write(false);
    assert!(s.shelf.put(write).is_some());
    assert_eq!(s.shelf.wrote(false), Next::Nothing);
    // a file stands where the folder of the archives has to be
    let in_the_way = data.join(ABOUT.app_folder);
    std::fs::write(&in_the_way, b"").expect("a file");
    let kept = write_before_close(&mut s);
    assert!(matches!(&kept, Kept::No(why) if !why.is_empty()), "{kept:?}");
    assert_eq!(s.asked_to_close(&kept, &Kept::Yes), MainClose::Tell);
    assert!(s.problem.as_deref().is_some_and(|told| told.contains("Close the window again")), "{:?}", s.problem);
    assert_eq!(s.strokes.len(), 1);
    assert!(s.shelf.may_save(), "the window that stays goes on writing");
    std::fs::remove_file(&in_the_way).expect("it was there");
    assert_eq!(write_before_close(&mut s), Kept::Yes);
    let mut again = app(&root, &data);
    assert!(again.shelf.opened("a.rs"));
    assert_eq!(read(&mut again), 1);
}

/// One archive is refused and the open file's is written: the first is still on the shelf, and the window knows what it wrote itself (else it
/// takes it for the marks of another window, and a stroke that is erased now would come back).
#[test]
fn a_window_that_stays_knows_which_archives_the_disk_has() {
    let root = scratch_folder("session-io-half", &[]);
    let data = scratch_folder("session-io-half-data", &[]);
    let mut s = app(&root, &data);
    let (plain, _) = keys_of(&root, "a.rs");
    let refused = keys_of(&root, "b.rs").0;
    std::fs::create_dir_all(data.join(&refused)).expect("a folder where the archive has to be");
    assert!(s.shelf.opened("a.rs") && s.shelf.was_read("a.rs", &plain));
    assert!(s.shelf.put(write_of(&refused)).is_some());
    assert_eq!(s.shelf.wrote(false), Next::Nothing);
    s.keep(stroke(1));
    let write = s.open_write(false);
    assert!(s.shelf.put(write).is_some());
    s.shelf.writing = None;
    s.shelf.open_failed = true;
    assert!(matches!(write_before_close(&mut s), Kept::No(_)));
    assert_eq!(s.shelf.newest(&refused), Some(&b"x"[..]), "it is tried again");
    assert!(s.shelf.writing.is_none() && !s.shelf.is_unsaved());
    let there = std::fs::read(data.join(&plain)).expect("the open file's archive");
    assert_eq!(s.shelf.on_disk, Some(Arc::new(there)));
}

fn write_of(key: &str) -> Write {
    Write { key: key.to_string(), bytes: b"x".to_vec(), over: Over::Anything, holds: Vec::new() }
}

fn wait_for(path: &Path, bytes: usize) -> Vec<u8> {
    for _ in 0..500 {
        if let Ok(have) = std::fs::read(path) {
            if have.len() >= bytes {
                return have;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{} never had {bytes} bytes", path.display());
}

/// The thread that wrote the file at `path` has ended (with the program, in a real run): nobody holds the file any more.
fn wait_free(path: &Path) {
    for _ in 0..500 {
        if !clip_part::in_use(path) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("{} is still in use", path.display());
}

/// The program ends while somebody speaks: the clip is there when the file is opened again, is written into the archive, and its own file
/// goes with that.
#[test]
fn a_clip_survives_the_end_of_the_program_while_it_is_spoken() {
    let root = scratch_folder("session-io-crash", &[]);
    let data = scratch_folder("session-io-crash-data", &[]);
    let mut s = app(&root, &data);
    s.recording = Some(VoiceClip { sample_rate: 48_000, ..VoiceClip::default() });
    assert_eq!(s.hear(&[0.5; 100]), Some(100));
    assert_eq!(s.hear(&[-0.25; 100]), Some(200));
    let key = s.clip_part.as_ref().expect("it is on the disk").key().to_string();
    let bytes = wait_for(&data.join(&key), 400);
    drop(s); // nothing was saved
    wait_free(&data.join(&key));

    let mut s = app(&root, &data);
    assert!(s.shelf.opened("a.rs"));
    let came = s.archives_came("a.rs", Ok(None), Ok(None), Ok(None), vec![(key.clone(), bytes.clone())], false).expect("the open file's");
    assert!(came.save && came.changed && came.gone.is_empty());
    assert_eq!(s.clips.len(), 1);
    assert_eq!(s.clips[0].samples.len(), 200);
    assert!((s.clips[0].samples[0] - 0.5).abs() < 0.001 && (s.clips[0].samples[150] + 0.25).abs() < 0.001);
    let _ = s.leave_open_file();
    flush(&mut s, &data);
    assert!(!data.join(&key).exists(), "it is in the archive now");

    // the archive was written and the file did not go: it goes now, and the clip does not come twice
    let mut s = app(&root, &data);
    assert!(s.shelf.opened("a.rs"));
    let (plain, _) = keys_of(&root, "a.rs");
    let archive = s.archive_now(&plain);
    let came = s.archives_came("a.rs", archive.clone(), Ok(None), Ok(None), vec![(key.clone(), bytes.clone())], false).expect("the open file's");
    assert_eq!((s.clips.len(), came.gone), (1, vec![key.clone()]));

    // the archive is only in memory (the disk is full): the file is all there is on the disk, and goes with the write that works
    let mut s = app(&root, &data);
    assert!(s.shelf.opened("a.rs"));
    let came = s.archives_came("a.rs", archive, Ok(None), Ok(None), vec![(key.clone(), bytes)], true).expect("the open file's");
    assert!(came.gone.is_empty());
    assert_eq!(s.open_write(false).holds, vec![key]);
}

/// Every stroke writes the archive. While somebody speaks the clip is not in it (it is on the disk by itself), and an archive that has the
/// beginning of it all the same does not make two clips of one.
#[test]
fn a_clip_is_not_doubled_by_the_strokes_that_are_made_while_it_is_spoken() {
    let root = scratch_folder("session-io-prefix", &[]);
    let data = scratch_folder("session-io-prefix-data", &[]);
    let mut s = app(&root, &data);
    s.recording = Some(VoiceClip { sample_rate: 48_000, stroke_ids: vec![1], ..VoiceClip::default() });
    s.hear(&[0.5; 100]);
    let clips = |write: &Write| session::load(&write.bytes).expect("it reads").clips.len();
    assert_eq!(clips(&s.open_write(false)), 0);
    let left = s.open_write(true);
    assert_eq!(clips(&left), 1, "the file is left: the clip ends with it");
    // a clip whose file does not have all of it is in the archive at every stroke
    s.clip_part = None;
    assert_eq!(clips(&s.open_write(false)), 1);

    // the archive with the beginning was written, the clip went on, the program ended
    s.recording = Some(VoiceClip { sample_rate: 48_000, ..VoiceClip::default() });
    s.hear(&[0.5; 100]);
    s.hear(&[0.25; 50]);
    let key = s.clip_part.as_ref().expect("it is on the disk").key().to_string();
    let bytes = wait_for(&data.join(&key), 300);
    drop(s);
    wait_free(&data.join(&key));
    let mut s = app(&root, &data);
    assert!(s.shelf.opened("a.rs"));
    let came = s.archives_came("a.rs", Ok(Some(left.bytes)), Ok(None), Ok(None), vec![(key, bytes)], false).expect("the open file's");
    assert!(came.save);
    assert_eq!(s.clips.iter().map(|c| c.samples.len()).collect::<Vec<_>>(), vec![150]);
    assert_eq!(s.clips[0].stroke_ids, vec![1], "it keeps the strokes it goes with");
}

/// A click on a file that is not there leaves the clip running; one on a file that is there ends it, and its own file goes with the archive.
#[test]
fn a_clip_that_goes_on_keeps_its_file() {
    let root = scratch_folder("session-io-goes-on", &[]);
    let data = scratch_folder("session-io-goes-on-data", &[]);
    let mut s = app(&root, &data);
    assert!(s.shelf.opened("a.rs"));
    assert!(s.shelf.was_read("a.rs", &keys_of(&root, "a.rs").0));
    s.recording = Some(VoiceClip { sample_rate: 48_000, ..VoiceClip::default() });
    s.hear(&[0.5; 100]);
    let key = s.clip_part.as_ref().expect("it is on the disk").key().to_string();
    let _ = s.leave_open_file();
    assert!(!s.open_path("nowhere.rs"));
    assert!(s.recording.is_some());
    assert!(s.shelf.held_by_write().is_empty(), "the archive has the beginning only");
    let _ = s.leave_open_file();
    assert!(s.open_path("b.rs"));
    assert!(s.recording.is_none() && s.clip_part.is_none());
    let writes = s.shelf.take_all();
    assert!(writes.iter().any(|w| w.holds.contains(&key)), "{:?}", writes.iter().map(|w| (&w.key, &w.holds)).collect::<Vec<_>>());
}

#[test]
fn a_clip_that_ended_well_leaves_no_file_behind() {
    let root = scratch_folder("session-io-clean", &[]);
    let data = scratch_folder("session-io-clean-data", &[]);
    let mut s = app(&root, &data);
    s.recording = Some(VoiceClip { sample_rate: 48_000, ..VoiceClip::default() });
    s.hear(&[0.5; 100]);
    let key = s.clip_part.as_ref().expect("it is on the disk").key().to_string();
    let _ = wait_for(&data.join(&key), 200);
    write_before_close(&mut s);
    assert!(!data.join(&key).exists());
    let mut again = app(&root, &data);
    assert!(again.shelf.opened("a.rs"));
    let _ = read(&mut again);
    assert_eq!(again.clips.len(), 1);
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

/// However a folder is named, its boards and read pages are kept under one name.
#[cfg(unix)]
#[test]
fn every_way_to_name_a_folder_is_one_name() {
    let root = scratch_folder("session-io-spelled", &[("a/x", ""), ("b/x", "")]);
    let whole = std::fs::canonicalize(root.join("a")).expect("it is there");
    let spelled = |text: String| crate::whole_path(Path::new(&text)).to_string_lossy().into_owned();
    let base = whole.parent().expect("a folder").display().to_string();
    for way in [format!("{base}/a"), format!("{base}/a/"), format!("{base}/./a"), format!("{base}/b/../a"), format!("{base}/b/../a/")] {
        assert_eq!(spelled(way.clone()), whole.to_string_lossy(), "{way}");
    }
}
