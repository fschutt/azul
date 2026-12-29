//! Where the submission port's mail goes: AzMail's own sending path (azlin-mail-core's
//! `send::send_prepared`) - the outbox, a DKIM signature per attempt, direct delivery to the
//! recipients' mail servers or the account's relay, the per-domain policy list - and the copy
//! that went out into the drive's Sent mailbox.
//!
//! The bridge keeps a spool of its own, laid out as an AzMail folder with one account (never
//! AzMail's own folder: two processes must not write one outbox or one index). A mail goes
//! out of the spool's outbox; when it went, AzMail's path files it in the spool's local Sent,
//! and [`AzMailSubmitter::drain`] moves every copy from there into the drive's Sent mailbox
//! (read, under its Azlin name) - right after the attempt, and after every retry of a queued
//! mail ([`AzMailSubmitter::retry`]). A copy filed in the drive is remembered by Message-ID,
//! so the mail program's own APPEND of it to Sent is not filed a second time.
//!
//! The sending settings are the account's `sending.json` (AzMail's format: the route, TLS,
//! DKIM); the DKIM private key and a submission password are read from the bridge's secret
//! store under AzMail's keyring names.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
};

use azmail_core::{
    account::{self, Secret},
    folders::Role,
    send::{self, OutboxEntry, PreparedMail, RecipientProgress, SendRoute, SendSettings, SendStatus},
    store::{self as local, DriveFolder},
};
use azul_storage::time::parse_iso8601;

use crate::{
    bounce::{self, Failure},
    secrets::{self, KeyringStore},
    sent::{self, SentRegistry},
    smtp::{Submission, Submitter, Verdict},
    store::{MailStore, Marks, StoreError},
};

/// The folder of the spool where delivery reports wait for the drive.
pub(crate) const REPORTS_DIR: &str = "reports";

/// The local Sent folder AzMail's path files a sent copy in (`mail/sent/...`).
fn local_sent() -> &'static str {
    Role::Sent.key().unwrap_or("sent")
}

/// Hands submitted mail to AzMail's sending path and files what went out in the drive.
pub struct AzMailSubmitter {
    spool: DriveFolder,
    account_id: String,
    settings_file: Option<PathBuf>,
    secrets: Arc<dyn KeyringStore>,
    store: Arc<dyn MailStore>,
    sent: Arc<SentRegistry>,
    drain_lock: Mutex<()>,
    /// The roots the mail's connections trust (the shared config's set); `None`: the Mozilla
    /// roots ([`AzMailSubmitter::trusting`]).
    trusted_roots: azmail_core::tls::TrustedRoots,
    /// The key exchange group each mail host took in the last connection: one memory for the
    /// life of the submitter, so the second send to a host does not pay the retry again.
    tls_memory: azmail_core::tls::TlsMemory,
}

impl std::fmt::Debug for AzMailSubmitter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzMailSubmitter")
            .field("spool", &self.spool)
            .field("account_id", &self.account_id)
            .finish_non_exhaustive()
    }
}

/// Which queued mail is tried again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// That whose time has come.
    Due,
    /// All of it: the bridge is to end when it is sent.
    All,
}

impl AzMailSubmitter {
    /// A submitter whose spool is the folder `spool` (made when needed), sending as the
    /// account `account_id` (the name of its keyring entries), with the settings of
    /// `settings_file` (else the spool account's `sending.json`, else AzMail's defaults:
    /// direct delivery).
    #[must_use]
    pub fn new(
        spool: PathBuf,
        account_id: &str,
        settings_file: Option<PathBuf>,
        secrets: Arc<dyn KeyringStore>,
        store: Arc<dyn MailStore>,
        sent: Arc<SentRegistry>,
    ) -> AzMailSubmitter {
        AzMailSubmitter {
            spool: DriveFolder::outside(spool),
            account_id: account_id.to_string(),
            settings_file,
            secrets,
            store,
            sent,
            drain_lock: Mutex::new(()),
            trusted_roots: None,
            tls_memory: azmail_core::tls::TlsMemory::new(),
        }
    }

    /// The submitter whose relay, direct delivery and submission trust exactly `roots` (PEM).
    #[must_use]
    pub fn trusting(mut self, roots: Vec<String>) -> AzMailSubmitter {
        self.trusted_roots = Some(roots);
        self
    }

    /// The sending settings now, with the secrets they need in memory.
    #[must_use]
    pub fn settings(&self) -> SendSettings {
        // A settings file that cannot be read is no "defaults": the mail waits (the settings say
        // `unreadable`), it does not leave by a default route or without its DKIM key (X-APPS2-1).
        let mut settings = match &self.settings_file {
            Some(path) => SendSettings::from_read(std::fs::read(path)),
            None => SendSettings::load(&self.spool, &self.account_id),
        };
        settings.trusted_roots = self.trusted_roots.clone();
        settings.tls_memory = self.tls_memory.clone();
        let wants_key = settings
            .dkim
            .as_ref()
            .is_some_and(|dkim| dkim.key_file.is_none());
        if wants_key {
            settings.dkim_key = self
                .secrets
                .get(&secrets::dkim_entry(&self.account_id))
                .ok()
                .flatten()
                .map(Secret::new);
        }
        if settings.route == SendRoute::Submission {
            self.follow_account();
            // The mailbox password of an Azlin account's mail server is under AzMail's other name.
            let entry = if settings.azlin_submission { secrets::relay_entry } else { secrets::sign_in_entry };
            settings.sign_in = self
                .secrets
                .get(&entry(&self.account_id))
                .ok()
                .flatten()
                .map(Secret::new);
        }
        if matches!(settings.route, SendRoute::Relay { .. }) {
            settings.relay_secret = self
                .secrets
                .get(&secrets::relay_entry(&self.account_id))
                .ok()
                .flatten()
                .map(Secret::new);
        }
        settings
    }

    /// The server of a submission is in AzMail's `account.json`, beside its `sending.json`: the spool gets it as it is now,
    /// where the mail's path looks for it.
    fn follow_account(&self) {
        let Some(theirs) = self.settings_file.as_ref().map(|file| file.with_file_name(account::ACCOUNT_FILE)) else { return };
        let Ok(bytes) = std::fs::read(&theirs) else { return };
        let ours = account::account_dir(&self.spool, &self.account_id).path().join(account::ACCOUNT_FILE);
        if std::fs::read(&ours).is_ok_and(|kept| kept == bytes) {
            return;
        }
        if let Err(why) = azul_storage::durable::replace(&ours, &bytes, azul_storage::durable::Mode::Private) {
            eprintln!("[azul-bridge] the mail account's settings were not taken over: {why}");
        }
    }

    /// Moves every copy AzMail's path filed in the spool's Sent into the drive's Sent mailbox
    /// (read, oldest first) and forgets it in the spool; how many moved. A copy the drive
    /// refuses stays for the next drain.
    pub fn drain(&self) -> usize {
        let _one_at_a_time = self
            .drain_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = account::account_dir(&self.spool, &self.account_id);
        let spool = local::MailStore::new(folder);
        let index_key = local::index_key(local_sent());
        let Ok(text) = spool.get(&index_key) else {
            return 0;
        };
        let entries = local::index_from_jsonl(&String::from_utf8_lossy(&text));
        if entries.is_empty() {
            return 0;
        }
        let Some(sent_box) = self
            .store
            .mailboxes()
            .ok()
            .and_then(|boxes| boxes.into_iter().find(|b| b.role == Role::Sent))
        else {
            return 0;
        };
        // The lines that leave the index: copies moved into the drive, and lines whose file is
        // verifiably gone. Every other line stays.
        let mut taken: HashSet<String> = HashSet::new();
        let mut moved = 0;
        for entry in entries {
            let bytes = match spool.get(&entry.path) {
                Ok(bytes) => bytes,
                // The file is verifiably gone: the entry has nothing to move, and goes.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    taken.insert(entry.path);
                    continue;
                }
                // Any other failure (a scanner holds the file, a failing disk) is an unknown, not
                // "gone": the entry stays and the next drain moves the copy (X-DELTA-SYNC6-9).
                Err(e) => {
                    eprintln!(
                        "[azul-bridge] the Sent copy {} cannot be read yet: {e}",
                        entry.path
                    );
                    continue;
                }
            };
            let arrived = parse_iso8601(&entry.date).unwrap_or_else(crate::store::now);
            let marks = Marks {
                seen: true,
                ..Marks::default()
            };
            // A copy the drive refuses stays for the next drain.
            if let Ok(stored) = self.store.append(&sent_box.path, &bytes, arrived, marks) {
                if let Some(id) = sent::message_id_of(&bytes) {
                    self.sent.remember(&id, &sent_box.path, &stored.name);
                }
                // ARCH30-4: Why::Superseded (the copy is in the drive's Sent).
                // collapse-ok: a spool file that stays is garbage; its line leaves below.
                let _ = spool.delete(&entry.path);
                taken.insert(entry.path);
                moved += 1;
            }
        }
        if taken.is_empty() {
            return moved;
        }
        // The index is written back from what is in it NOW, minus what left: the bridge's
        // submission files its own Sent copy into this index under another lock while a drain
        // appends to the drive, and a line filed after this drain's snapshot is not in it. Writing
        // the snapshot's remainder over the file dropped that line, its message file stayed in the
        // spool for ever and never reached the drive (X-DELTA-APPS3-8). The one lock every writer
        // of the spool's files takes is held for this short read-modify-write only.
        let _spool = send::lock_outbox();
        match spool.get(&index_key) {
            Ok(text) => {
                let now: Vec<local::IndexEntry> =
                    local::index_from_jsonl(&String::from_utf8_lossy(&text))
                        .into_iter()
                        .filter(|entry| !taken.contains(&entry.path))
                        .collect();
                // collapse-ok: a write that fails leaves the lines of copies that are in the
                // drive already: the next drain moves them again, a duplicate, never a loss.
                let _ = spool.put(&index_key, local::index_to_jsonl(&now).as_bytes());
            }
            // Not read: every line stays, with the same duplicate as the only cost.
            Err(e) => eprintln!("[azul-bridge] the spool's Sent index cannot be read: {e}"),
        }
        moved
    }

    /// Tries the queued mail of `which` again, files what went out, and puts a
    /// report into the Inbox for every recipient that will never get a mail now (the mail
    /// program had its 250 long ago).
    pub fn retry(&self, which: Which) {
        let settings = self.settings();
        let spool = local::MailStore::new(account::account_dir(&self.spool, &self.account_id));
        let before: HashMap<String, (OutboxEntry, Vec<u8>)> =
            send::outbox_entries(&self.spool, &self.account_id)
                .into_iter()
                .map(|entry| {
                    let eml = spool
                        .get(&format!("{}/{}.eml", send::OUTBOX_DIR, entry.id))
                        .unwrap_or_default();
                    (entry.id.clone(), (entry, eml))
                })
                .collect();
        self.file_reports();
        let results = send::retry_outbox(&self.spool, &self.account_id, &settings, which == Which::All);
        let after: HashMap<String, OutboxEntry> = send::outbox_entries(&self.spool, &self.account_id)
            .into_iter()
            .map(|entry| (entry.id.clone(), entry))
            .collect();
        // The reports are written down before the drive is asked anything: the outbox says "failed" already,
        // and what is not in the spool when the bridge ends now is never said.
        for (id, status) in results {
            let Some(reason) = status.failure() else {
                continue;
            };
            let Some((old, eml)) = before.get(&id) else {
                continue;
            };
            let failed_before: HashSet<&str> = old
                .recipients
                .iter()
                .filter(|r| r.state == RecipientProgress::Failed)
                .map(|r| r.address.as_str())
                .collect();
            let failures: Vec<Failure> = match after.get(&id) {
                // Still in the outbox: its recipients say who failed this time.
                Some(entry) => entry
                    .recipients
                    .iter()
                    .filter(|r| {
                        r.state == RecipientProgress::Failed
                            && !failed_before.contains(r.address.as_str())
                    })
                    .map(|r| Failure {
                        address: r.address.clone(),
                        code: r.code,
                        reason: r.reason.clone(),
                    })
                    .collect(),
                // Gone into Sent (some got it): the status names the ones who did not.
                None => old
                    .recipients
                    .iter()
                    .filter(|r| r.state == RecipientProgress::Pending && reason.contains(&r.address))
                    .map(|r| Failure {
                        address: r.address.clone(),
                        code: None,
                        reason: reason.clone(),
                    })
                    .collect(),
            };
            if failures.is_empty() {
                continue;
            }
            let others = after.get(&id).is_none_or(|entry| {
                entry
                    .recipients
                    .iter()
                    .any(|r| r.state == RecipientProgress::Sent)
            });
            self.keep_report(&old.from, eml, &failures, others);
        }
        self.drain();
        self.file_reports();
    }

    /// Keeps a delivery report for the mail `original` of `sender` in the spool, for the drive's Inbox
    /// ([`AzMailSubmitter::file_reports`]); never sends it anywhere.
    fn keep_report(&self, sender: &str, original: &[u8], failures: &[Failure], others_got_it: bool) {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let now = crate::store::now();
        let token = format!("{now:x}{:x}", COUNTER.fetch_add(1, Ordering::SeqCst));
        let bytes = bounce::report(
            sender,
            original,
            failures,
            others_got_it,
            i64::try_from(now).unwrap_or(0),
            &token,
        );
        // A drive that cannot be reached is often why the mail did not go either, and the report is the
        // only word the user ever gets of it.
        let spool = local::MailStore::new(account::account_dir(&self.spool, &self.account_id));
        if let Err(e) = spool.put(&format!("{REPORTS_DIR}/{now:012}-{token}.eml"), &bytes) {
            eprintln!("[azul-bridge] a delivery report cannot be kept: {e}");
            let _ = self.append_report(&bytes, now);
        }
    }

    /// Puts the reports that wait in the spool into the Inbox, oldest first; one the drive does not
    /// take waits for the next try.
    fn file_reports(&self) {
        let _one_at_a_time = self
            .drain_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let spool = local::MailStore::new(account::account_dir(&self.spool, &self.account_id));
        for key in spool.keys(REPORTS_DIR) {
            let Ok(bytes) = spool.get(&key) else {
                continue;
            };
            if self.append_report(&bytes, crate::store::now()).is_err() {
                return;
            }
            // collapse-ok: a report that stays is filed again, twice in the Inbox and never lost.
            let _ = spool.delete(&key);
        }
    }

    fn append_report(&self, bytes: &[u8], arrived: u64) -> Result<(), StoreError> {
        let inbox = self
            .store
            .mailboxes()?
            .into_iter()
            .find(|b| b.role == Role::Inbox)
            .map_or_else(|| String::from("Inbox"), |b| b.path);
        self.store.append(&inbox, bytes, arrived, Marks::default()).map(drop)
    }
}

impl Submitter for AzMailSubmitter {
    fn submit(&self, submission: &Submission) -> Verdict {
        let settings = self.settings();
        let mail = PreparedMail {
            from: submission.from.clone(),
            recipients: submission.recipients.clone(),
            bytes: submission.message.clone(),
        };
        let outcome = send::send_prepared(&self.spool, &self.account_id, &settings, &mail);
        // Taken with failures (some got it, or some still wait): the sender learns who will
        // never get it from a report in the Inbox, as from any mail server.
        let taken = outcome.delivered > 0 || outcome.pending > 0;
        if taken && !outcome.failures.is_empty() {
            let failures: Vec<Failure> = outcome
                .failures
                .iter()
                .map(|r| Failure {
                    address: r.address.clone(),
                    code: r.code,
                    reason: r.reason.clone(),
                })
                .collect();
            self.keep_report(&submission.from, &submission.message, &failures, outcome.delivered > 0);
        }
        self.drain();
        self.file_reports();
        match outcome.status {
            SendStatus::Sent { .. } => Verdict::Accepted(String::from("Sent")),
            SendStatus::Queued { reason } => {
                Verdict::Accepted(format!("Queued, tried again later: {reason}"))
            }
            // Some recipients got it, or it waits for some: the mail is not refused (the
            // program must not send it again to the ones who have it).
            SendStatus::Undelivered(delivery) if taken => {
                Verdict::Accepted(format!("Partly delivered: {}", delivery.text()))
            }
            SendStatus::Undelivered(delivery) => Verdict::Refused(delivery.text()),
            SendStatus::Failed { reason } => Verdict::Refused(reason),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use azmail_core::{
        send::TlsPolicy,
        testutil::{spawn_smtp_sink, SinkScript},
    };
    use azul_storage::{keyring::MemoryKeyring, testing::TempDir, Drive};

    use super::*;
    use crate::{memory::MemoryDrive, store::DriveMailStore};

    const ACCOUNT: &str = "ada@example.org";
    const MESSAGE: &str = "From: Ada <ada@example.org>\r\nTo: ben@example.net\r\n\
        Subject: From the bridge\r\nMessage-ID: <b1@example.org>\r\n\
        Date: Thu, 01 Oct 2026 08:30:00 +0000\r\n\r\nHello Ben.\r\n";

    /// A submitter whose route is the sink on `port` (no TLS), over a drive in memory.
    fn submitter(dir: &TempDir, port: u16) -> (AzMailSubmitter, Arc<MemoryDrive>, Arc<SentRegistry>) {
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
        let drive = Arc::new(MemoryDrive::new());
        let registry = Arc::new(SentRegistry::new());
        let submitter = AzMailSubmitter::new(
            dir.0.join("spool"),
            ACCOUNT,
            Some(file),
            Arc::new(MemoryKeyring::new()),
            Arc::new(DriveMailStore::new(drive.clone())),
            registry.clone(),
        );
        (submitter, drive, registry)
    }

    fn submission() -> Submission {
        Submission {
            from: String::from(ACCOUNT),
            recipients: vec![String::from("ben@example.net"), String::from("bcc@example.com")],
            message: MESSAGE.as_bytes().to_vec(),
        }
    }

    #[test]
    fn a_submitted_mail_goes_out_through_azmails_path_and_its_copy_into_the_drives_sent() {
        let dir = TempDir::new("bridge-send");
        let (port, sessions) = spawn_smtp_sink(SinkScript::default());
        let (submitter, drive, registry) = submitter(&dir, port);
        let verdict = submitter.submit(&submission());
        assert_eq!(verdict, Verdict::Accepted(String::from("Sent")));
        let session = sessions
            .recv_timeout(Duration::from_secs(30))
            .expect("the sink saw a session");
        assert!(session.commands.iter().any(|c| c == "RCPT TO:<bcc@example.com>"));
        assert_eq!(session.message, MESSAGE);
        let sent: Vec<String> = drive
            .keys()
            .into_iter()
            .filter(|k| k.starts_with("mail/Sent/"))
            .collect();
        assert_eq!(sent.len(), 1, "{:?}", drive.keys());
        assert_eq!(drive.get(&sent[0]).unwrap(), MESSAGE.as_bytes());
        let id = azmail_core::azlin::message_id(&sent[0]).unwrap();
        assert!(drive.keys().contains(&format!("mail/.state/{id}/seen")));
        assert!(registry.find("b1@example.org").is_some());
        // Nothing stays in the spool: the outbox and its Sent are empty.
        assert_eq!(submitter.drain(), 0);
        let outbox = dir.0.join("spool").join(ACCOUNT).join("outbox");
        let left = std::fs::read_dir(outbox).map(|d| d.count()).unwrap_or(0);
        assert_eq!(left, 0);
    }

    #[test]
    fn a_mail_some_recipients_never_get_leaves_a_report_in_the_inbox() {
        let dir = TempDir::new("bridge-send");
        let script = SinkScript {
            rcpt: vec![(String::from("bcc@example.com"), String::from("550 5.1.1 no such user"))],
            ..SinkScript::default()
        };
        let (port, _sessions) = spawn_smtp_sink(script);
        let (submitter, drive, _) = submitter(&dir, port);
        let verdict = submitter.submit(&submission());
        assert!(matches!(&verdict, Verdict::Accepted(text) if text.starts_with("Partly")), "{verdict:?}");
        assert_eq!(drive.keys().iter().filter(|k| k.starts_with("mail/Sent/")).count(), 1);
        let inbox: Vec<String> = drive
            .keys()
            .into_iter()
            .filter(|k| k.starts_with("mail/Inbox/"))
            .collect();
        assert_eq!(inbox.len(), 1, "{:?}", drive.keys());
        let report = String::from_utf8(drive.get(&inbox[0]).unwrap()).unwrap();
        assert!(report.contains("Subject: Undelivered mail: From the bridge\r\n"), "{report}");
        assert!(report.contains("Final-Recipient: rfc822; bcc@example.com\r\n"), "{report}");
        assert!(report.contains("Status: 5.1.1\r\n"), "{report}");
        assert!(report.contains("The other recipients got it."), "{report}");
        assert!(!report.contains("Final-Recipient: rfc822; ben@example.net"), "{report}");
        // Unread: no seen marker for it.
        let id = azmail_core::azlin::message_id(&inbox[0]).unwrap();
        assert!(!drive.keys().contains(&format!("mail/.state/{id}/seen")));
    }

    #[test]
    fn a_mail_nobody_takes_is_refused_and_not_filed() {
        let dir = TempDir::new("bridge-send");
        let script = SinkScript {
            rcpt: vec![
                (String::from("ben@example.net"), String::from("550 5.1.1 no such user")),
                (String::from("bcc@example.com"), String::from("550 5.1.1 no such user")),
            ],
            ..SinkScript::default()
        };
        let (port, _sessions) = spawn_smtp_sink(script);
        let (submitter, drive, _) = submitter(&dir, port);
        let verdict = submitter.submit(&submission());
        assert!(matches!(verdict, Verdict::Refused(_)), "{verdict:?}");
        assert!(!drive.keys().iter().any(|k| k.starts_with("mail/Sent/")));
    }

    #[test]
    fn the_dkim_key_comes_from_the_secret_store_under_azmails_name() {
        let dir = TempDir::new("bridge-send");
        let settings = SendSettings {
            dkim: Some(send::DkimSettings {
                domain: String::from("example.org"),
                selector: String::from("s1"),
                key_file: None,
                public_key: String::new(),
            }),
            ..SendSettings::default()
        };
        let file = dir.0.join("sending.json");
        std::fs::write(&file, serde_json::to_vec(&settings).unwrap()).unwrap();
        let store = Arc::new(MemoryKeyring::new());
        store
            .set(&secrets::dkim_entry(ACCOUNT), "-----BEGIN PRIVATE KEY-----")
            .unwrap();
        let submitter = AzMailSubmitter::new(
            dir.0.join("spool"),
            ACCOUNT,
            Some(file),
            store,
            Arc::new(DriveMailStore::new(Arc::new(MemoryDrive::new()))),
            Arc::new(SentRegistry::new()),
        );
        let loaded = submitter.settings();
        assert_eq!(
            loaded.dkim_key.as_ref().map(Secret::expose),
            Some("-----BEGIN PRIVATE KEY-----")
        );
        assert!(loaded.sign_in.is_none());
    }

    #[test]
    fn the_relay_key_comes_from_the_secret_store_under_azmails_name() {
        let dir = TempDir::new("bridge-relay");
        let settings = SendSettings {
            route: SendRoute::Relay {
                preset: String::from("resend"),
                region: String::new(),
                login: String::new(),
            },
            ..SendSettings::default()
        };
        let file = dir.0.join("sending.json");
        std::fs::write(&file, serde_json::to_vec(&settings).unwrap()).unwrap();
        let store = Arc::new(MemoryKeyring::new());
        store.set(&secrets::relay_entry(ACCOUNT), "re_fake_key_for_the_test").unwrap();
        let submitter = AzMailSubmitter::new(
            dir.0.join("spool"),
            ACCOUNT,
            Some(file),
            store,
            Arc::new(DriveMailStore::new(Arc::new(MemoryDrive::new()))),
            Arc::new(SentRegistry::new()),
        );
        let loaded = submitter.settings();
        assert_eq!(
            loaded.relay_secret.as_ref().map(Secret::expose),
            Some("re_fake_key_for_the_test")
        );
        assert!(loaded.sign_in.is_none(), "a relay does not sign in with the account's password");
    }

    /// A Sent copy whose file cannot be READ (a scanner holds it, a failing disk) is not one that
    /// is gone: its line stays and the next drain moves it (X-DELTA-SYNC6-9). RED on the code
    /// before: the line was dropped on any read error and the index rewritten without it, so the
    /// copy never reached the drive and its file was left in the spool.
    #[test]
    fn x_delta_sync6_9_a_sent_copy_that_cannot_be_read_keeps_its_line_and_the_next_drain_moves_it()
    {
        let dir = TempDir::new("bridge-drain");
        let (submitter, drive, _) = submitter(&dir, 0);
        let sent_root = account::account_dir(&DriveFolder::outside(dir.0.join("spool")), ACCOUNT);
        let entry = send::file_message(
            &sent_root,
            local_sent(),
            MESSAGE.as_bytes(),
            &[String::from("\\Seen")],
            1_790_843_400,
        )
        .unwrap();
        let spool = local::MailStore::new(sent_root.clone());
        let file = sent_root.path().join(&entry.path);
        let bytes = std::fs::read(&file).unwrap();
        // No permission to read it (a scanner holds the file, a failing disk): the read fails, and
        // the failure is no "not found" - asserted.
        azmail_core::testutil::make_unreadable(&file);
        let failure = spool
            .get(&entry.path)
            .expect_err("no permission to read it");
        assert_ne!(
            failure.kind(),
            std::io::ErrorKind::NotFound,
            "the premise of the test: {failure}"
        );
        assert_eq!(submitter.drain(), 0, "nothing could be moved");
        let index = local::index_from_jsonl(
            &String::from_utf8(spool.get(&local::index_key(local_sent())).unwrap()).unwrap(),
        );
        assert_eq!(index.len(), 1, "the line stays: {index:?}");
        assert!(
            !drive.keys().iter().any(|k| k.starts_with("mail/Sent/")),
            "{:?}",
            drive.keys()
        );
        // The file can be read again: the next drain moves the copy and forgets the line.
        azmail_core::testutil::make_readable(&file);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert_eq!(submitter.drain(), 1);
        assert_eq!(
            drive
                .keys()
                .iter()
                .filter(|k| k.starts_with("mail/Sent/"))
                .count(),
            1
        );
        let index = local::index_from_jsonl(
            &String::from_utf8(spool.get(&local::index_key(local_sent())).unwrap()).unwrap(),
        );
        assert!(index.is_empty(), "{index:?}");
    }

    /// A file that is verifiably gone leaves a line with nothing to move: the line goes (the
    /// arm that was right before, pinned).
    #[test]
    fn x_delta_sync6_9_a_sent_copy_whose_file_is_gone_is_dropped_from_the_spool() {
        let dir = TempDir::new("bridge-drain");
        let (submitter, drive, _) = submitter(&dir, 0);
        let sent_root = account::account_dir(&DriveFolder::outside(dir.0.join("spool")), ACCOUNT);
        let entry = send::file_message(
            &sent_root,
            local_sent(),
            MESSAGE.as_bytes(),
            &[String::from("\\Seen")],
            1_790_843_400,
        )
        .unwrap();
        std::fs::remove_file(sent_root.path().join(&entry.path)).unwrap();
        assert_eq!(submitter.drain(), 0);
        let spool = local::MailStore::new(sent_root);
        let index = local::index_from_jsonl(
            &String::from_utf8(spool.get(&local::index_key(local_sent())).unwrap()).unwrap(),
        );
        assert!(index.is_empty(), "{index:?}");
        assert!(!drive.keys().iter().any(|k| k.starts_with("mail/Sent/")));
    }

    /// A drive that runs `once` when the first object is put into its Sent folder: another thread
    /// of the bridge filing the Sent copy of its own mail into the spool while a drain appends.
    struct Racing {
        inner: Arc<MemoryDrive>,
        once: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Drive for Racing {
        fn list(
            &self,
            request: &azul_storage::ListRequest,
        ) -> Result<azul_storage::ListPage, azul_storage::DriveError> {
            self.inner.list(request)
        }
        fn get(&self, key: &str) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.inner.get(key)
        }
        fn get_range(
            &self,
            key: &str,
            range: azul_storage::ByteRange,
        ) -> Result<Vec<u8>, azul_storage::DriveError> {
            self.inner.get_range(key, range)
        }
        fn put(&self, key: &str, bytes: &[u8]) -> Result<(), azul_storage::DriveError> {
            if key.starts_with("mail/Sent/") {
                let race = self
                    .once
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                if let Some(race) = race {
                    race();
                }
            }
            self.inner.put(key, bytes)
        }
        fn delete(&self, key: &str) -> Result<(), azul_storage::DriveError> {
            self.inner.delete(key)
        }
        fn head(&self, key: &str) -> Result<azul_storage::ObjectInfo, azul_storage::DriveError> {
            self.inner.head(key)
        }
    }

    /// X-DELTA-APPS3-8, RED on the code before: `drain` wrote the spool's Sent index back from the
    /// snapshot it read at its start, while the bridge's submission - another thread, another lock -
    /// filed the Sent copy of a second mail into it: the second mail's line was dropped, its file
    /// stayed in the spool for ever and never reached the drive. The race is made at the exact
    /// moment: the drive's first put of the drain is where the second copy is filed.
    #[test]
    fn x_delta_apps3_8_a_sent_copy_filed_while_a_drain_runs_is_not_lost_from_the_index() {
        let dir = TempDir::new("bridge-drain-race");
        let sent_root = account::account_dir(&DriveFolder::outside(dir.0.join("spool")), ACCOUNT);
        let drive = Arc::new(MemoryDrive::new());
        let racing = Arc::new(Racing {
            inner: drive.clone(),
            once: Mutex::new(None),
        });
        let submitter = AzMailSubmitter::new(
            dir.0.join("spool"),
            ACCOUNT,
            None,
            Arc::new(MemoryKeyring::new()),
            Arc::new(DriveMailStore::new(racing.clone())),
            Arc::new(SentRegistry::new()),
        );
        let seen = [String::from("\\Seen")];
        send::file_message(
            &sent_root,
            local_sent(),
            MESSAGE.as_bytes(),
            &seen,
            1_790_843_400,
        )
        .unwrap();
        let second = MESSAGE
            .replace("b1@example.org", "b2@example.org")
            .replace("From the bridge", "Second");
        let filer = sent_root.clone();
        *racing.once.lock().unwrap() = Some(Box::new(move || {
            send::file_message(
                &filer,
                local_sent(),
                second.as_bytes(),
                &seen,
                1_790_843_500,
            )
            .unwrap();
        }));
        assert_eq!(submitter.drain(), 1, "the first copy moved");
        let spool = local::MailStore::new(sent_root.clone());
        let lines = |spool: &local::MailStore| {
            local::index_from_jsonl(
                &String::from_utf8(spool.get(&local::index_key(local_sent())).unwrap()).unwrap(),
            )
        };
        let index = lines(&spool);
        assert_eq!(index.len(), 1, "the second copy's line survives: {index:?}");
        assert_eq!(index[0].subject, "Second");
        assert!(
            sent_root.path().join(&index[0].path).is_file(),
            "and so does its file"
        );
        // The next drain moves it.
        assert_eq!(submitter.drain(), 1);
        assert_eq!(
            drive
                .keys()
                .iter()
                .filter(|k| k.starts_with("mail/Sent/"))
                .count(),
            2,
            "{:?}",
            drive.keys()
        );
        assert!(lines(&spool).is_empty());
    }
}

#[cfg(test)]
#[path = "sender_test.rs"]
mod sender_test;
