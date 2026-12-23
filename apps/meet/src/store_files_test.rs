use azul_storage::testing::TempDir;

use super::*;

fn file(key: &str, text: &str) -> File {
    (key.to_string(), text.as_bytes().to_vec()).into()
}

/// Writes what waits as the save thread does, and takes it back as the window does.
fn round(files: &mut Files, root: &Path) -> Landed {
    let batch = files.take().expect("something waits");
    files.finish(write(root, batch))
}

/// A folder in which nothing can be written: a file stands where the data root should be.
fn blocked(dir: &TempDir) -> PathBuf {
    let root = dir.path().join("a-file");
    std::fs::write(&root, "x").unwrap();
    root
}

#[test]
fn a_file_saved_again_before_it_is_written_is_written_once_with_the_newer_bytes() {
    let dir = TempDir::new("meet-files");
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1"), file("meet/rooms.json", "r")]);
    files.put(vec![file("meet/a/chat.jsonl", "12")]);
    assert_eq!(round(&mut files, dir.path()), Landed::Same);
    assert_eq!(std::fs::read_to_string(dir.path().join("meet/a/chat.jsonl")).unwrap(), "12");
    assert!(files.take().is_none(), "nothing is left");
}

fn missing(files: &Files) -> usize {
    match files.missing() {
        Missing::Nothing => 0,
        Missing::Files { count, .. } => *count,
    }
}

/// The error of a write went to the terminal: the window said "Notes saved" and the file was not there.
#[test]
fn what_does_not_land_is_said_kept_and_written_with_the_next_file() {
    let dir = TempDir::new("meet-files-full");
    let full = blocked(&dir);
    let mut files = Files::default();
    files.put(vec![file("meet/a/notes.md", "# Notes")]);
    assert_eq!((round(&mut files, &full), missing(&files)), (Landed::Changed, 1));
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    assert_eq!(missing(&files), 1, "a try that runs does not take the line away");
    assert_eq!((round(&mut files, &full), missing(&files)), (Landed::Changed, 2));
    // there is room again
    let room = dir.path().join("root");
    files.put(vec![file("meet/a/chat.jsonl", "12")]);
    assert_eq!((round(&mut files, &room), missing(&files)), (Landed::Changed, 0));
    assert_eq!(std::fs::read_to_string(room.join("meet/a/notes.md")).unwrap(), "# Notes");
    assert_eq!(std::fs::read_to_string(room.join("meet/a/chat.jsonl")).unwrap(), "12");
}

/// A record of another device is confirmed to it only when the file that holds it is on this disk.
#[test]
fn who_waits_for_a_file_is_told_when_it_is_on_the_disk() {
    let dir = TempDir::new("meet-files-told");
    let done = Arc::new(AtomicU64::new(0));
    let chat = |number| File { key: "meet/a/chat.jsonl".to_string(), bytes: b"1".to_vec(), written: Some((done.clone(), number)) };
    let mut files = Files::default();
    files.put(vec![chat(1)]);
    let first = files.take().expect("a batch");
    files.put(vec![chat(2)]);
    assert!(files.take().is_none(), "one batch at a time");
    assert_eq!(files.finish(write(dir.path(), first)), Landed::Same);
    assert_eq!(done.load(Ordering::Acquire), 1, "the second is not written yet");
    assert_eq!(round(&mut files, &blocked(&dir)), Landed::Changed);
    assert_eq!(done.load(Ordering::Acquire), 1);
    files.put(Vec::new());
    assert_eq!(round(&mut files, dir.path()), Landed::Changed);
    assert_eq!(done.load(Ordering::Acquire), 2, "the try that worked counts");
}

/// The window went in the middle of a write, and what was queued behind it was gone.
#[test]
fn the_window_closes_when_everything_landed() {
    let dir = TempDir::new("meet-files-close");
    let mut files = Files::default();
    assert_eq!(files.close(0, HeldBack::Nothing), MainClose::Close);
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    assert_eq!(files.close(0, HeldBack::Nothing), MainClose::Wait);
    assert_eq!(round(&mut files, dir.path()), Landed::Same);
    assert_eq!(files.held(1, HeldBack::Nothing), Some(MainClose::Close));
}

/// Somebody spoke while the window was closed: the last sentence was no line yet, and was lost without a word.
#[test]
fn the_window_waits_for_the_last_sentence_of_the_transcript() {
    let dir = TempDir::new("meet-files-last-sentence");
    let mut files = Files::default();
    assert_eq!(files.close(0, HeldBack::Finishing), MainClose::Wait);
    assert_eq!(files.held(100, HeldBack::Finishing), None);
    files.put(vec![file("meet/a/transcript.jsonl", "the last sentence")]);
    assert_eq!(files.held(200, HeldBack::Nothing), None, "it is a line now, and on its way");
    assert_eq!(round(&mut files, dir.path()), Landed::Same);
    assert_eq!(files.held(300, HeldBack::Nothing), Some(MainClose::Close));
}

#[test]
fn a_disk_that_stays_full_holds_the_window_once_and_not_for_ever() {
    let dir = TempDir::new("meet-files-close-full");
    let full = blocked(&dir);
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _said = round(&mut files, &full);
    assert_eq!(files.close(0, HeldBack::Nothing), MainClose::Wait, "it is tried once more");
    let _said = round(&mut files, &full);
    assert_eq!(files.held(1, HeldBack::Nothing), Some(MainClose::Tell));
    // a call goes on writing: the second close waits for that write, and then goes
    files.put(vec![file("meet/a/transcript.jsonl", "2")]);
    assert_eq!(files.close(2, HeldBack::Nothing), MainClose::Wait);
    let _said = round(&mut files, &full);
    assert_eq!(files.held(3, HeldBack::Nothing), Some(MainClose::Close));
    assert_eq!(files.close(4, HeldBack::Nothing), MainClose::Close);
}

/// Told at ten, closed at eleven: an hour of lines went without a word.
#[test]
fn who_went_on_for_a_while_is_told_again() {
    let dir = TempDir::new("meet-files-told-again");
    let full = blocked(&dir);
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _said = round(&mut files, &full);
    assert_eq!(files.close(0, HeldBack::Nothing), MainClose::Wait);
    let _said = round(&mut files, &full);
    assert_eq!(files.held(1, HeldBack::Nothing), Some(MainClose::Tell));
    let later = TOLD_MS + 2;
    assert_eq!(files.close(later, HeldBack::Nothing), MainClose::Wait);
    let _said = round(&mut files, &full);
    assert_eq!(files.held(later + 1, HeldBack::Nothing), Some(MainClose::Tell));
}

/// A folder on a network that is gone gives no answer: every close waited, for ever.
#[test]
fn a_write_that_hangs_holds_the_window_no_longer_than_it_is_said() {
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _hangs = files.take().expect("a batch");
    assert_eq!(files.close(0, HeldBack::Nothing), MainClose::Wait);
    assert_eq!(files.close(HANGS_MS - 1, HeldBack::Nothing), MainClose::Wait);
    assert_eq!((files.close(HANGS_MS, HeldBack::Nothing), files.open()), (MainClose::Tell, 1));
    assert_eq!(files.close(HANGS_MS + 1, HeldBack::Nothing), MainClose::Close);
}

/// What was typed while an earlier visit's file was read was gone with the window.
#[test]
fn text_that_waits_for_an_earlier_file_holds_the_window() {
    let dir = TempDir::new("meet-files-held-back");
    let mut files = Files::default();
    assert_eq!(files.close(0, HeldBack::Reading), MainClose::Wait);
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _said = round(&mut files, dir.path());
    assert_eq!(files.held(1, HeldBack::Reading), None, "another room still waits");
    assert_eq!(files.held(2, HeldBack::Nothing), Some(MainClose::Close));
}

#[test]
fn what_did_not_land_is_tried_again_without_a_new_file() {
    let dir = TempDir::new("meet-files-retry");
    let full = blocked(&dir);
    let mut files = Files::default();
    assert!(!files.retry(RETRY_MS));
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _said = round(&mut files, &full);
    assert!(files.retry(RETRY_MS));
    let _said = round(&mut files, &full);
    assert!(!files.retry(RETRY_MS + 1), "not at every tick");
    assert!(files.retry(2 * RETRY_MS));
    assert_eq!((round(&mut files, dir.path()), missing(&files)), (Landed::Changed, 0));
}

/// The disk was full in a call, there was room again, the person came back: the older file was read and written over the lines that waited.
#[test]
fn a_meeting_is_read_with_what_could_not_be_written_yet() {
    let dir = TempDir::new("meet-files-waiting");
    let key = crate::notes::transcript_key("a").unwrap();
    let mut files = Files::default();
    files.put(vec![file(&key, "old")]);
    let _said = round(&mut files, dir.path());
    files.put(vec![file(&key, "old new")]);
    let on_its_way = files.take().expect("a batch");
    assert_eq!(read_earlier(dir.path(), "a", files.waiting_of("a")).transcript, Read::Here("old new".to_string()));
    let _said = files.finish(write(&blocked(&dir), on_its_way));
    assert_eq!(read_earlier(dir.path(), "a", files.waiting_of("a")).transcript, Read::Here("old new".to_string()));
    let earlier = read_earlier(dir.path(), "a", Waiting::default());
    assert_eq!((earlier.transcript, earlier.chat), (Read::Here("old".to_string()), Read::New));
}

/// "Close the window again to quit without them" stood there after everything had landed.
#[test]
fn what_was_said_of_a_close_goes_when_the_files_landed() {
    let dir = TempDir::new("meet-files-asked");
    let full = blocked(&dir);
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _said = round(&mut files, &full);
    assert_eq!((files.close(0, HeldBack::Nothing), files.asked()), (MainClose::Wait, Asked::Saving));
    let _said = round(&mut files, &full);
    assert_eq!((files.held(1, HeldBack::Nothing), files.asked()), (Some(MainClose::Tell), Asked::Told(1)));
    assert_eq!(files.told_ends(2, HeldBack::Nothing), Landed::Same);
    files.put(Vec::new());
    let _said = round(&mut files, dir.path());
    assert_eq!(files.told_ends(3, HeldBack::Blocked(1)), Landed::Same, "another one still does not land");
    assert_eq!((files.told_ends(4, HeldBack::Nothing), files.asked()), (Landed::Changed, Asked::Nobody));
}

/// "Saving files..." stood there until the next click, and a call that went on writing started the wait anew.
#[test]
fn a_close_that_hears_nothing_speaks_up_by_itself() {
    let dir = TempDir::new("meet-files-speaks");
    let mut files = Files::default();
    assert_eq!(files.close(0, HeldBack::Reading), MainClose::Wait);
    files.put(vec![file("meet/b/transcript.jsonl", "1")]);
    let _said = round(&mut files, dir.path());
    assert_eq!(files.held(HANGS_MS - 1, HeldBack::Reading), None);
    assert_eq!((files.held(HANGS_MS, HeldBack::Reading), files.asked()), (Some(MainClose::Tell), Asked::Told(1)));
    assert_eq!(files.held(HANGS_MS + 1, HeldBack::Reading), None, "it is said once");
    assert_eq!(files.close(HANGS_MS + 2, HeldBack::Reading), MainClose::Close);
}

/// The engine asks the app once more when it shuts its window: that close found a write on its way and began to wait anew.
#[test]
fn a_close_that_was_let_go_is_not_held_again() {
    let dir = TempDir::new("meet-files-second-ask");
    let full = blocked(&dir);
    let mut files = Files::default();
    files.put(vec![file("meet/a/chat.jsonl", "1")]);
    let _said = round(&mut files, &full);
    assert_eq!(files.close(0, HeldBack::Nothing), MainClose::Wait);
    let _said = round(&mut files, &full);
    assert_eq!(files.held(0, HeldBack::Nothing), Some(MainClose::Tell));
    files.put(vec![file("meet/a/transcript.jsonl", "2")]);
    let _hangs = files.take().expect("a batch");
    assert_eq!(files.close(5, HeldBack::Nothing), MainClose::Wait);
    let then = 5 + HANGS_MS;
    assert_eq!(files.held(then, HeldBack::Nothing), Some(MainClose::Close));
    assert_eq!(files.close(then, HeldBack::Nothing), MainClose::Close);
}

/// A chat that another program held shut was written over with the first new message.
#[test]
fn a_file_that_does_not_read_and_does_not_move_is_not_written_over() {
    let unread = |aside| Read::Unread(Unread { key: "meet/a/chat.jsonl".to_string(), why: "in use".to_string(), aside });
    let mut held = Blocked::default();
    held.read("a", &[&Read::New, &unread(Aside::At("meet/a/chat.jsonl-1.unread".to_string()))]);
    assert!(!held.has_room("a"), "it moved: its place is free");
    held.read("a", &[&unread(Aside::InPlace), &Read::New]);
    assert!(held.has_room("a") && !held.has_room("b"));
    let again = Again { index: false, rooms: vec!["a".to_string()] };
    assert_eq!((held.again(RETRY_MS), held.again(RETRY_MS + 1)), (again, Again::default()));
    held.read("a", &[&Read::Here("1".to_string()), &Read::New]);
    assert!(!held.has_room("a"));

    held.read_index(&Read::Unread(Unread { key: index_key(), why: "in use".to_string(), aside: Aside::InPlace }));
    assert!(held.has_index() && held.first().is_some());
    assert!(held.again(2 * RETRY_MS).index);
    assert!(!held.again(3 * RETRY_MS).index, "it is being read");
    held.read_index(&Read::Here(RoomIndex::default()));
    assert!(!held.has_index() && held.first().is_none());

    // the close says so at once: nothing is on its way
    let mut files = Files::default();
    assert_eq!((files.close(0, HeldBack::Blocked(2)), files.asked()), (MainClose::Tell, Asked::Told(2)));
    assert_eq!(files.close(1, HeldBack::Blocked(2)), MainClose::Close);
}

/// A list of rooms that did not read counted as none, and the next meeting was written over it.
#[test]
fn a_list_of_rooms_that_does_not_read_is_kept() {
    let dir = TempDir::new("meet-files-aside");
    assert_eq!(load_index(dir.path()), Read::New);
    let path = dir.path().join(index_key());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    for n in 1..=2 {
        std::fs::write(&path, "not a list").unwrap();
        let Read::Unread(unread) = load_index(dir.path()) else { panic!("it does not read") };
        assert_eq!(unread.aside, Aside::At(format!("meet/rooms.json-{n}.unread")));
        assert_eq!(std::fs::read_to_string(dir.path().join(format!("meet/rooms.json-{n}.unread"))).unwrap(), "not a list");
    }
    assert_eq!(load_index(dir.path()), Read::New);
}
