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
        Stays::OnItsWay,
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
        [
            (Waits::FalseKey, 1),
            (Waits::Manager, 1),
            (Waits::NoKey, 1),
            (Waits::Update, 1),
            (Waits::Damaged, 2),
            (Waits::Pieces, 2),
        ]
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
    let Ok(Begun::Shown(coming)) = begin(&mailboxes, &place, IfClosed::Ask) else {
        panic!("no code");
    };
    let (code, words) = shown(&coming);
    assert!(!code.is_empty());
    assert_eq!(words.split_whitespace().count(), 6, "{words}");
    for line in ["", "https://example.org"] {
        assert_eq!(hears(&mailboxes, "ada", &coming, line), Err(NotConnected::NotTheLine));
    }
}

/// Puts a record into the folder of the device, as an earlier AzMail has left it.
fn write_record(place: &Place, text: &str) -> PathBuf {
    let record = place.folder.join("account/account.json");
    std::fs::create_dir_all(record.parent().unwrap()).unwrap();
    std::fs::write(&record, text).unwrap();
    record
}

/// An account on its way here. The servers do not know this computer yet, and the only keys of a person can lie in this folder.
#[test]
fn an_account_that_is_not_ready_gets_no_code_and_stays() {
    let line = format!("azlin://203.0.113.7:12611/{}?map={}&account={}", "a1".repeat(48), "5c".repeat(48), "07".repeat(16));
    for stage in ["opening", "coming", "back"] {
        let dir = TempDir::new(&format!("space-mail-{stage}"));
        let (mailboxes, place) = (Mailboxes::default(), place(&dir));
        let text = format!(r#"{{"form": 1, "line": "{line}", "stage": "{stage}", "member": null, "spaces": [], "making": null}}"#);
        let record = write_record(&place, &text);
        assert!(begin(&mailboxes, &place, IfClosed::Ask).is_err(), "{stage}");
        assert_eq!(std::fs::read_to_string(&record).unwrap(), text);
    }
}

/// One server says no, and the next one may still take the device. So AzMail signs its end only when the device is out, or when the person wants it.
#[test]
fn a_device_leaves_its_account_only_when_it_is_out_or_the_person_says_so() {
    use azcloud_kit::devices::{Closed, Ended, Said};
    for if_closed in [IfClosed::Ask, IfClosed::Remove] {
        for refused in [
            Refused::Update { at_least: Said::Nothing },
            Refused::SignInAtTheCompany,
            Refused::NotYet { until: Said::Nothing },
            Refused::SignInAgain(Ended::NotKnown),
            Refused::AppEnded,
        ] {
            assert_eq!(next(&Fault::NoCredential(refused), if_closed), Next::Stays, "{refused:?}");
        }
        for fault in [Fault::InUse, Fault::NoSpaceKnown, Fault::NotConfirmed, Fault::Busy] {
            assert_eq!(next(&fault, if_closed), Next::Stays, "{fault}");
        }
        assert_eq!(next(&Fault::SignedOut(Ended::TakenOut), if_closed), Next::Leaves(devices::IfClosed::Ask));
        assert_eq!(next(&Fault::Waits { until: None }, if_closed), Next::Waits(None));
    }
    for closed in [Closed::Locked, Closed::Banned] {
        let closed = Fault::NoCredential(Refused::Closed(closed));
        assert_eq!(next(&closed, IfClosed::Ask), Next::AsksHer);
        assert_eq!(next(&closed, IfClosed::Remove), Next::Leaves(devices::IfClosed::RemoveAnyway));
    }
}

/// Send / Receive runs on another thread. While the folder of the device changes its owner, it waits.
#[test]
fn nobody_opens_the_folder_while_the_device_comes_into_an_account() {
    let dir = TempDir::new("space-mail-seat");
    let (mailboxes, place) = (Mailboxes::default(), place(&dir));
    let seat = mailboxes.seat("ada");
    let held = locked(&seat);
    let (says, hears_it) = std::sync::mpsc::channel();
    let (all, here) = (&mailboxes, &place);
    std::thread::scope(|threads| {
        threads.spawn(move || {
            let begun = begin(all, here, IfClosed::Ask);
            says.send(matches!(begun, Ok(Begun::Shown(_)))).unwrap();
        });
        let early = hears_it.recv_timeout(std::time::Duration::from_millis(200));
        assert!(early.is_err(), "the seat is taken");
        drop(held);
        assert_eq!(hears_it.recv(), Ok(true));
    });
}

/// Another program or a later AzMail may have written it. A new code would lead to a second device over the keys of the first.
#[test]
fn a_folder_that_cannot_be_read_gets_no_code_and_stays() {
    let dir = TempDir::new("space-mail-odd");
    let (mailboxes, place) = (Mailboxes::default(), place(&dir));
    let record = write_record(&place, r#"{"form": 99}"#);
    assert!(begin(&mailboxes, &place, IfClosed::Ask).is_err());
    assert!(mailboxes.files(&place).is_err());
    assert!(record.exists());
}
