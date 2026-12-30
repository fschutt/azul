//! What AzMail decides about a mailbox on Azlin servers. No server is asked: the way through them is tested in `azlin-cloud-kit` (`tests/`).

use azul_storage::{keyring::MemoryKeyring, LocalDrive};

use super::*;
use crate::testutil::{MailFolder, TempDir};

const NOW: i64 = 1_790_000_000;

fn place(dir: &TempDir) -> Place {
    Place::of(&dir.folder(), "ada", Arc::new(MemoryKeyring::new()))
}

#[test]
fn a_mail_that_is_still_on_its_way_is_not_said_and_a_false_key_is_the_first() {
    let stays = [
        Stays::NotComplete { there: 1, of: None },
        Stays::NoFirst,
        Stays::Kept,
        Stays::TooLong,
        Stays::NotOpened,
        Stays::Changed,
        Stays::FalseKey,
        Stays::NoSender,
        Stays::Newer,
    ];
    let said: Vec<(Waits, u64)> = waiting(stays.into_iter()).into_iter().collect();
    assert_eq!(
        said,
        [(Waits::FalseKey, 1), (Waits::Manager, 1), (Waits::NoKey, 1), (Waits::Update, 1), (Waits::Damaged, 2)]
    );

    let _words = crate::l10n::in_english();
    let report = SyncReport {
        waiting: waiting([Stays::Newer, Stays::FalseKey].into_iter()),
        ..SyncReport::default()
    };
    let sentences = azlin_sync::drive_sentences(&report);
    assert_eq!(sentences.len(), 2, "{sentences:?}");
    assert!(sentences[0].contains("Check the mail server"), "{sentences:?}");
}

/// The mails lie in the folders of the drive as in a bucket, so the rest of Send / Receive is the same.
#[test]
fn the_folders_come_from_the_drive_and_a_storage_that_was_set_back_takes_no_mail_away() {
    let (servers, here) = (TempDir::new("space-mail-servers"), TempDir::new("space-mail-here"));
    let drive = LocalDrive::without_manifest(servers.0.clone());
    let store = MailStore::new(here.folder());
    let mail = b"Message-ID: <m1@example.org>\r\nSubject: Garden plan\r\n\r\nHi\r\n";
    let key = crate::azlin::message_key("Inbox", &crate::azlin::object_name(mail, NOW as u64));
    drive.put(&key, mail).unwrap();
    let run = |restored: Option<RestoreNotice>| {
        sync_over(&TakenIn::default(), &drive, &store, NOW, &|| restored.clone(), &mut |_| true).unwrap()
    };
    assert_eq!(run(None).fetched(), 1);

    drive.delete(&key).unwrap();
    let notice = RestoreNotice {
        epoch: 1,
        ..RestoreNotice::default()
    };
    let report = run(Some(notice));
    assert_eq!((report.removed(), report.kept_after_restore()), (0, 1));
    assert!(drive.head(&key).is_ok(), "this computer puts it back");
}

#[test]
fn a_folder_without_an_account_gives_no_files_and_a_code() {
    let dir = TempDir::new("space-mail-nobody");
    let (mailboxes, place) = (Mailboxes::default(), place(&dir));
    assert!(mailboxes.files(&place).is_err());
    let Ok(Begun::Shown(coming)) = begin(&mailboxes, &place) else {
        panic!("no code");
    };
    let (code, words) = shown(&coming);
    assert!(!code.is_empty());
    assert_eq!(words.split_whitespace().count(), 6, "{words}");
    assert_eq!(hears(&coming, ""), Err(NotConnected::NotTheLine));
    assert_eq!(hears(&coming, "https://example.org"), Err(NotConnected::NotTheLine));
}

/// Another program or a later AzMail may have written it. A new code would lead to a second device over the keys of the first.
#[test]
fn a_folder_that_cannot_be_read_gets_no_code_and_stays() {
    let dir = TempDir::new("space-mail-odd");
    let (mailboxes, place) = (Mailboxes::default(), place(&dir));
    let record = place.folder.join("account/account.json");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, b"{\"form\": 99}").unwrap();
    assert!(begin(&mailboxes, &place).is_err());
    assert!(mailboxes.files(&place).is_err());
    assert!(record.exists());
}
