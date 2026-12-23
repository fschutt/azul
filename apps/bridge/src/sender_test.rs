use std::sync::atomic::AtomicBool;

use azmail_core::{
    send::TlsPolicy,
    testutil::{spawn_smtp_sink, SinkScript},
};
use azul_storage::{
    keyring::MemoryKeyring, testing::TempDir, ByteRange, Drive, DriveError, ListPage, ListRequest,
    ObjectInfo,
};

use super::*;
use crate::{memory::MemoryDrive, store::DriveMailStore};

const ACCOUNT: &str = "ada@example.org";

/// A drive that takes no file while `down` is set.
struct Refusing {
    inner: MemoryDrive,
    down: AtomicBool,
}

impl Drive for Refusing {
    fn list(&self, request: &ListRequest) -> Result<ListPage, DriveError> {
        self.inner.list(request)
    }
    fn get(&self, key: &str) -> Result<Vec<u8>, DriveError> {
        self.inner.get(key)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        self.inner.get_range(key, range)
    }
    fn put(&self, key: &str, bytes: &[u8]) -> Result<(), DriveError> {
        if self.down.load(Ordering::SeqCst) {
            return Err(DriveError::Transport(String::from("no connection")));
        }
        self.inner.put(key, bytes)
    }
    fn delete(&self, key: &str) -> Result<(), DriveError> {
        self.inner.delete(key)
    }
    fn head(&self, key: &str) -> Result<ObjectInfo, DriveError> {
        self.inner.head(key)
    }
}

/// The report that a mail did not reach someone was dropped when the drive could not be reached at
/// that moment. The program had its 250, so the sender never heard of it.
#[test]
fn a_report_waits_for_the_drive_and_is_filed_once() {
    let dir = TempDir::new("bridge-report");
    let (port, _sessions) = spawn_smtp_sink(SinkScript {
        rcpt: vec![(
            String::from("bcc@example.com"),
            String::from("550 5.1.1 no such user"),
        )],
        ..SinkScript::default()
    });
    let settings = SendSettings {
        route: SendRoute::Smtp {
            host: String::from("127.0.0.1"),
            port,
        },
        tls: TlsPolicy::Off,
        ..SendSettings::default()
    };
    let file = dir.0.join("sending.json");
    std::fs::write(&file, serde_json::to_vec(&settings).unwrap()).unwrap();
    let drive = Arc::new(Refusing {
        inner: MemoryDrive::new(),
        down: AtomicBool::new(true),
    });
    let submitter = AzMailSubmitter::new(
        dir.0.join("spool"),
        ACCOUNT,
        Some(file),
        Arc::new(MemoryKeyring::new()),
        Arc::new(DriveMailStore::new(drive.clone())),
        Arc::new(SentRegistry::new()),
    );
    let verdict = submitter.submit(&Submission {
        from: String::from(ACCOUNT),
        recipients: vec![
            String::from("ben@example.net"),
            String::from("bcc@example.com"),
        ],
        message: b"From: Ada <ada@example.org>\r\nTo: ben@example.net\r\nSubject: Hi\r\n\
            Message-ID: <r1@example.org>\r\n\r\nHello.\r\n"
            .to_vec(),
    });
    assert!(matches!(&verdict, Verdict::Accepted(_)), "{verdict:?}");
    let inbox = || -> Vec<String> {
        let keys = drive.inner.keys();
        keys.into_iter()
            .filter(|k| k.starts_with("mail/Inbox/"))
            .collect()
    };
    submitter.retry(Which::Due);
    assert!(inbox().is_empty(), "the drive takes nothing");

    drive.down.store(false, Ordering::SeqCst);
    submitter.retry(Which::Due);
    submitter.retry(Which::Due);
    let filed = inbox();
    assert_eq!(filed.len(), 1, "{filed:?}");
    let report = String::from_utf8(drive.inner.get(&filed[0]).unwrap()).unwrap();
    assert!(
        report.contains("Final-Recipient: rfc822; bcc@example.com"),
        "{report}"
    );
}

/// An account that sends through its mail server: the server is in AzMail's `account.json`, and the mailbox password of an
/// Azlin account is under the relay's name. Without both the mail was taken and never left.
#[test]
fn a_submission_has_azmails_server_and_password() {
    let dir = TempDir::new("bridge-submission");
    let azmail = dir.0.join("AzMail");
    std::fs::create_dir_all(&azmail).unwrap();
    let keyring = Arc::new(MemoryKeyring::new());
    keyring.set(&secrets::relay_entry(ACCOUNT), "of the mailbox").unwrap();
    keyring.set(&secrets::sign_in_entry(ACCOUNT), "of the account").unwrap();
    let submitter = AzMailSubmitter::new(
        dir.0.join("spool"),
        ACCOUNT,
        Some(azmail.join(send::SETTINGS_FILE)),
        keyring,
        Arc::new(DriveMailStore::new(Arc::new(MemoryDrive::new()))),
        Arc::new(SentRegistry::new()),
    );
    for (azlin_submission, password, server) in [(true, "of the mailbox", "{\"a\":1}"), (false, "of the account", "{\"a\":2}")] {
        let settings = SendSettings { route: SendRoute::Submission, azlin_submission, ..SendSettings::default() };
        std::fs::write(azmail.join(send::SETTINGS_FILE), serde_json::to_vec(&settings).unwrap()).unwrap();
        std::fs::write(azmail.join(account::ACCOUNT_FILE), server).unwrap();
        let read = submitter.settings();
        assert!(read.sign_in == Some(Secret::new(password.to_string())), "{azlin_submission}");
        let kept = std::fs::read_to_string(dir.0.join("spool").join(ACCOUNT).join(account::ACCOUNT_FILE)).unwrap();
        assert_eq!(kept, server, "as it is now");
    }
}
