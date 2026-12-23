use azul_appkit::args::AppArgs;
use azul_chat_core::{
    backup::Already,
    record::Record,
    space::{Space, SpaceKind},
};
use azul_room_core::{entry::Entry, identity::Identity};
use azul_storage::testing::TempDir;

use super::*;

const HISTORY: [u8; 32] = [7; 32];

/// A window with a store in `dir`, a team drive and a history key.
fn app(dir: &TempDir) -> ChatApp {
    let mut s = ChatApp::new(RefAny::new(()), &AppArgs::default());
    s.data_root = dir.path().join("here");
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
    Reply { work, outcome, taken: 0 }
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

    assert_eq!(done(&mut s, reply(Work::Push, Outcome::Failed(Why::Drive(String::from("disk full"))))), None);
    assert_eq!(storage(&s), "The backup failed: the team drive folder: disk full");
    assert_eq!(done(&mut s, reply(Work::Push, Outcome::Pushed { segments: 2 })), None);
    assert_eq!((s.backup.standing(), storage(&s).as_str()), (Standing::Whole, "Backed up"));
}

/// The count of what waits was never counted up.
#[test]
fn a_message_that_came_after_the_copy_waits() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-waits");
    let mut s = app(&dir);
    s.backup.last = LastCopy::At { ms: 1 };
    assert!(s.keep(&room(), &[message(1)]));
    assert_eq!(s.backup.standing(), Standing::Behind(1));
    // one more is written while the copy runs
    let taken = s.backup.waiting;
    assert!(s.keep(&room(), &[message(2)]));
    assert_eq!(done(&mut s, Reply { work: Work::Push, outcome: Outcome::Pushed { segments: 1 }, taken }), None);
    assert_eq!(s.backup.standing(), Standing::Behind(1));
}

/// A drive that is gone was reported again every minute.
#[test]
fn a_copy_that_fails_every_minute_is_said_once() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-once");
    let mut s = app(&dir);
    let gone = || reply(Work::Push, Outcome::Failed(Why::Drive(String::from("gone"))));
    assert_eq!(done(&mut s, gone()), None);
    assert!(!s.notice.is_empty());
    s.notice.clear();
    assert_eq!(done(&mut s, gone()), None);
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

fn found(drive: &LocalDrive) -> Outcome {
    Outcome::Restored(Backup::new(drive, &HISTORY, "dev-a").unwrap().restore().unwrap())
}

#[test]
fn a_restore_says_what_it_could_not_read() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("chat-restore");
    let drive = drive_of(&dir, &HISTORY);
    let mut s = app(&dir);
    assert_eq!(done(&mut s, reply(Work::Restore, found(&drive))), Some(Restored::All { spaces: 1, records: 2 }));
    assert_eq!(s.notice, "Restored 1 conversations and 2 messages.");
    // a cut upload
    std::fs::write(dir.path().join("drive/chat").join(room()).join("dev-b/00000002.seg"), b"cut").unwrap();
    let fresh = TempDir::new("chat-restore-cut");
    let mut s = app(&fresh);
    assert_eq!(done(&mut s, reply(Work::Restore, found(&drive))), Some(Restored::Partly { spaces: 1, records: 1, pieces: 1, others: 0 }));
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
    assert_eq!(done(&mut s, reply(Work::TryKey, found(&drive))), Some(Restored::WrongKey));
    assert_eq!(s.notice, "This key does not open the backup on the team drive.");
    assert!(s.history.is_none() && !s.backup.has_key && s.backup.entering.is_some(), "the field is open for the right one");
    let empty = LocalDrive::new(dir.path().join("nothing"));
    assert_eq!(done(&mut s, reply(Work::Restore, found(&empty))), Some(Restored::Nothing));
}
