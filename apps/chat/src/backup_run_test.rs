use azul_appkit::args::AppArgs;
use azul_chat_core::{
    backup::Already,
    record::Record,
    space::{Space, SpaceKind},
};
use azul_pim::write_queue::MainClose;
use azul_room_core::{crypto::Identity, entry::Entry};
use azul_storage::testing::TempDir;

use super::*;

const HISTORY: [u8; 32] = [7; 32];

/// A window with a store in `dir`, a team drive and a history key.
fn app(dir: &TempDir) -> ChatApp {
    let mut s = ChatApp::new(RefAny::new(()), &AppArgs::default());
    s.data_root = dir.path().join("here");
    std::fs::create_dir_all(dir.path().join("drive")).unwrap();
    s.drive_dir = Some(dir.path().join("drive"));
    s.me = String::from("dev-a");
    s.store = Some(Store::open(&s.data_root, SealKey::derive(b"dev-a", STORE_PURPOSE).unwrap(), "dev-a").unwrap());
    s.identity = Some(Identity::generate().unwrap());
    s.history = Some(HistoryKey::from_bytes(HISTORY));
    s.backup = BackupState { signed_in: true, on: true, has_key: true, ..BackupState::default() };
    s
}

fn room() -> String {
    azul_chat_core::sample::room_id(1)
}

fn message(n: u64) -> Record {
    Record { id: format!("m{n:04}"), sender: String::from("dev-a"), entry: Entry::message("hello", None, n) }
}

fn reply(work: Work, outcome: Outcome) -> Reply {
    Reply { work, outcome, taken: 0, turn: 0 }
}

/// A thread that ends, about the drive and the key as they are.
fn ends(s: &mut ChatApp, work: Work, outcome: Outcome) {
    let turn = s.backup.turn;
    let typed = done(s, Reply { work, outcome, taken: s.backup.waiting, turn });
    assert!(matches!(typed, TypedKey::None));
}

/// What a copy does on its thread.
fn copy(s: &ChatApp) -> Result<Outcome, Why> {
    let rooms: Vec<String> = s.index.spaces.iter().map(|sp| sp.id.clone()).collect();
    let key = SealKey::derive(b"dev-a", STORE_PURPOSE).unwrap();
    run(Work::Push, &s.data_root, key, &s.me, s.drive_dir.as_ref().unwrap(), &HistoryKey::from_bytes(HISTORY), &s.index, &rooms)
}

/// The segments in `folder`, by their names.
fn segments(folder: &std::path::Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder).map(|dir| dir.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    all.retain(|p| p.extension().is_some_and(|e| e == "seg"));
    all.sort();
    all
}

fn storage(s: &ChatApp) -> String {
    crate::ui_screens::storage_words(&s.backup)
}

/// "Everything is backed up." stood there with the backup off, without a key, before the first copy and after one that failed.
#[test]
fn backed_up_is_said_only_after_a_copy_that_ended_well() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-standing");
    let mut s = app(&dir);
    assert_eq!(s.backup.standing(), Standing::NotLooked);
    assert_eq!(storage(&s), "Not checked yet");
    let off = BackupState { on: false, ..s.backup.clone() };
    assert_eq!(off.standing(), Standing::Off);
    let no_key = BackupState { has_key: false, ..s.backup.clone() };
    assert_eq!(no_key.standing(), Standing::NoKey);
    assert_eq!(BackupState { signed_in: false, ..s.backup.clone() }.standing(), Standing::NoDrive);

    ends(&mut s, Work::Push, Outcome::Failed(Why::Drive(String::from("disk full"))));
    assert_eq!(storage(&s), "The backup failed: the team drive folder: disk full");
    ends(&mut s, Work::Push, Outcome::Pushed { segments: 2, unread: 0 });
    assert_eq!((s.backup.standing(), storage(&s).as_str()), (Standing::Whole, "Copied to the team drive folder"));
}

/// The count of what waits was never counted up.
#[test]
fn a_message_that_came_after_the_copy_waits() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-waits");
    let mut s = app(&dir);
    s.backup.last = LastCopy::At { ms: 1 };
    assert_eq!(s.keep(&room(), &[message(1)]), Kept::Whole);
    assert_eq!(s.backup.standing(), Standing::Behind(1));
    // one more is written while the copy runs
    let taken = s.backup.waiting;
    assert_eq!(s.keep(&room(), &[message(2)]), Kept::Whole);
    let _none = done(&mut s, Reply { work: Work::Push, outcome: Outcome::Pushed { segments: 1, unread: 0 }, taken, turn: 0 });
    assert_eq!(s.backup.standing(), Standing::Behind(1));
}

/// A drive that is gone was reported again every minute.
#[test]
fn a_copy_that_fails_every_minute_is_said_once() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-once");
    let mut s = app(&dir);
    let gone = || Outcome::Failed(Why::Drive(String::from("gone")));
    ends(&mut s, Work::Push, gone());
    assert!(!s.notice.is_empty());
    s.notice.clear();
    ends(&mut s, Work::Push, gone());
    assert!(s.notice.is_empty() && matches!(s.backup.standing(), Standing::Failed(_)));
}

/// A drive with the backup of `dev-b` under `key`: one conversation, two messages.
fn drive_of(dir: &TempDir, key: &[u8]) -> LocalDrive {
    let drive = LocalDrive::new(dir.path().join("drive"));
    let mut store = Store::open(&dir.path().join("there"), SealKey::derive(b"dev-b", STORE_PURPOSE).unwrap(), "dev-b").unwrap();
    store.append(&room(), &[message(1)]).unwrap();
    store.append(&room(), &[message(2)]).unwrap();
    let mut index = Index::default();
    index.put(Space::new(&room(), SpaceKind::Channel, "general"));
    let backup = Backup::new(&drive, key, "dev-b").unwrap();
    backup.push_room(&store, &room(), Already::Unproven).unwrap();
    backup.push_index(&index).unwrap();
    drive
}

fn read(drive: &LocalDrive) -> Found {
    Backup::new(drive, &HISTORY, "dev-a").unwrap().restore().unwrap()
}

fn found(drive: &LocalDrive) -> Outcome {
    Outcome::Restored(read(drive))
}

#[test]
fn a_restore_says_what_it_could_not_read() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-restore");
    let drive = drive_of(&dir, &HISTORY);
    let mut s = app(&dir);
    ends(&mut s, Work::Restore, found(&drive));
    assert_eq!(s.notice, "Restored 1 conversations and 2 messages.");
    // a cut upload
    std::fs::write(&segments(&dir.path().join("drive/chat").join(room()).join("dev-b"))[1], b"cut").unwrap();
    let fresh = TempDir::new("chat-restore-cut");
    let mut s = app(&fresh);
    ends(&mut s, Work::Restore, found(&drive));
    assert_eq!(s.notice, "Restored 1 conversations and 1 messages. 1 piece could not be read.");
}

/// A well-formed key of something else gave "Restored 0 conversations and 0 messages.", and the next copy ran under it.
#[test]
fn a_key_that_opens_nothing_is_said_and_not_kept() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-wrong-key");
    let drive = drive_of(&dir, b"the key of the other device");
    let mut s = app(&dir);
    s.backup.has_key = false;
    assert!(matches!(done(&mut s, reply(Work::TryKey, found(&drive))), TypedKey::Unproven));
    assert_eq!(s.notice, "This key does not open the backup on the team drive.");
    let typed = HistoryKey::from_bytes(HISTORY).text();
    assert!(s.history.is_none() && !s.backup.has_key && s.backup.entering == Some(typed), "it is back in its field");
    let empty = LocalDrive::new(dir.path().join("nothing"));
    assert_eq!(fold_restored(&mut s, read(&empty)), Restored::Nothing);
}

/// A drive that could not be read, or that holds nothing, says nothing about the key: it was kept, and the next copy ran under it.
#[test]
fn a_typed_key_is_kept_only_when_it_opened_something() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-try-key");
    let empty = LocalDrive::new(dir.path().join("nothing"));
    for outcome in [Outcome::Failed(Why::Drive(String::from("gone"))), found(&empty)] {
        let mut s = app(&dir);
        assert!(matches!(done(&mut s, reply(Work::TryKey, outcome)), TypedKey::Unproven));
        assert!(s.history.is_none() && !s.backup.has_key && s.backup.entering.is_some());
    }
    let mut s = app(&dir);
    assert!(matches!(done(&mut s, reply(Work::TryKey, found(&drive_of(&dir, &HISTORY)))), TypedKey::Opens(_)));
}

/// The first drive's copy ended after the folder was changed: the second one was called whole.
#[test]
fn the_answer_of_another_drive_changes_nothing() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-turn");
    let mut s = app(&dir);
    s.backup.waiting = 2;
    s.backup.busy = true;
    s.backup.forget_copy();
    let _none = done(&mut s, Reply { work: Work::Push, outcome: Outcome::Pushed { segments: 2, unread: 0 }, taken: 2, turn: 0 });
    assert_eq!((s.backup.busy, s.backup.waiting, s.backup.standing()), (false, 2, Standing::Behind(2)));
}

/// A folder that is not mounted was made anew beside the drive, and the copy into it was called whole.
#[test]
fn a_copy_makes_no_drive_folder() {
    let dir = TempDir::new("chat-no-folder");
    let mut s = app(&dir);
    s.drive_dir = Some(dir.path().join("elsewhere"));
    assert!(matches!(copy(&s), Err(Why::NoFolder)));
    assert!(!dir.path().join("elsewhere").exists());
}

/// One piece of the chats that does not read stopped every copy, at the same place, for good.
#[test]
fn a_piece_that_does_not_read_here_is_said_and_the_rest_is_copied() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-unread");
    let mut s = app(&dir);
    s.index.put(Space::new(&room(), SpaceKind::Channel, "general"));
    for n in 1..=3 {
        assert_eq!(s.keep(&room(), &[message(n)]), Kept::Whole);
    }
    let here = walk(&s.data_root);
    std::fs::write(&here[1], b"cut").unwrap();
    let outcome = copy(&s).unwrap();
    assert!(matches!(outcome, Outcome::Pushed { segments: 2, unread: 1 }));
    ends(&mut s, Work::Push, outcome);
    let words = "Copied to the team drive folder, but for 1 piece that cannot be read on this device";
    assert_eq!((s.backup.standing(), storage(&s).as_str(), s.notice.as_str()), (Standing::Unread(1), words, words));
    // it is so with every copy from now on: said once, and the last copy is this one
    s.notice.clear();
    let outcome = copy(&s).unwrap();
    ends(&mut s, Work::Push, outcome);
    assert!(s.notice.is_empty() && matches!(s.backup.last, LastCopy::Partly { unread: 1, .. }));
}

/// Every segment under `folder`.
fn walk(folder: &std::path::Path) -> Vec<PathBuf> {
    let mut all = segments(folder);
    for entry in std::fs::read_dir(folder).unwrap().flatten().filter(|e| e.path().is_dir()) {
        all.extend(walk(&entry.path()));
    }
    all.sort();
    all
}

/// Messages of a conversation that no device's list names were passed over, and "Restored" stood there.
#[test]
fn a_conversation_that_no_list_names_is_said() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-unnamed");
    let drive = drive_of(&dir, &HISTORY);
    Backup::new(&drive, &HISTORY, "dev-b").unwrap().push_index(&Index::default()).unwrap();
    let mut index = read(&drive).index;
    assert_eq!(index.spaces.len(), 1, "a list that lost a conversation does not take it away");
    // the list itself is gone
    index.spaces.clear();
    let mut s = app(&dir);
    let without = Found { index: index.clone(), ..read(&drive) };
    let left_out = LeftOut { unnamed: 1, ..LeftOut::default() };
    assert_eq!(fold_restored(&mut s, without), Restored::Partly { spaces: 0, records: 0, left_out });
    // one that was left on purpose is no news
    let left = Found { index, gone: std::iter::once(room()).collect(), ..read(&drive) };
    assert_eq!(fold_restored(&mut s, left), Restored::All { spaces: 0, records: 0 });
}

/// What could not be written was shown, counted as known, and gone with the next start.
#[test]
fn what_cannot_be_written_waits_and_is_tried_again() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-unkept");
    let mut s = app(&dir);
    s.backup.last = LastCopy::At { ms: 1 };
    // a file where the store wants its folder
    std::fs::write(dir.path().join("file"), b"").unwrap();
    let blocked = Store::open(dir.path().join("file/below"), SealKey::derive(b"dev-a", STORE_PURPOSE).unwrap(), "dev-a").unwrap();
    let whole = s.store.replace(blocked);
    assert!(matches!(s.keep(&room(), &[message(1)]), Kept::Not(_)));
    assert_eq!(s.backup.standing(), Standing::Unkept);
    // another notice does not take its place, and the window does not go without a word
    s.notice = String::from("The key is copied.");
    let said = crate::ui_composer::said(&s);
    assert!(said.starts_with("The key is copied. The chats could not be saved: "), "{said}");
    assert_eq!(s.close_step(), MainClose::Tell);
    assert!(crate::ui_composer::said(&s).ends_with("Close the window again to quit anyway."));
    assert_eq!(s.close_step(), MainClose::Close);
    s.store = whole;
    s.keep_again();
    assert_eq!((s.backup.unkept, s.store.as_ref().unwrap().load(&room()).unwrap().records.len()), (0, 1));
    assert_eq!(crate::ui_composer::said(&s), "The key is copied.");
    assert_eq!(s.close_step(), MainClose::Close);
}
