//! What a message window keeps: what is typed is saved, sent or asked about, never lost.

use super::{tests::compose, *};

#[test]
fn a_close_while_the_draft_is_saved_waits_and_what_is_typed_meanwhile_is_asked_about() {
    let mut c = compose();
    c.status = ComposeStatus::Saving;
    assert!(c.close_waits(), "a save that fails needs a window to say so");
    assert!(!c.close_asks());
    c.edited = true;
    assert!(!c.close_waits());
    assert!(c.close_asks(), "typed after Save: not in the draft");
    c.close_after_save = true;
    assert!(!c.closes_for_quit(true), "it closes once it is saved");
}

#[test]
fn a_new_message_starts_in_to_and_an_answer_in_its_text() {
    let mut c = compose();
    assert!(!c.starts_at_to(), "a reply");
    c.kind = ComposeKind::New;
    assert!(!c.starts_at_to(), "a link that names the recipient");
    c.to.clear();
    assert!(c.starts_at_to());
    c.kind = ComposeKind::Forward;
    assert!(c.starts_at_to());
}

#[test]
fn a_draft_open_in_one_window_is_not_opened_in_a_second() {
    let mut c = compose();
    let open = |c: Compose, account: &str, uid| is_being_written(&[c], account, uid, "");
    assert!(!open(compose(), "ada", None), "never saved");
    c.draft_uid = Some(7);
    assert!(open(c, "ada", Some(7)));
    let mut other = compose();
    other.draft_uid = Some(7);
    assert!(!open(other, "ben", Some(7)), "another account's draft");
}

#[test]
fn a_draft_the_server_renumbered_is_still_open_in_its_window() {
    let mut c = compose();
    c.draft_uid = Some(send::LOCAL_UID_FLOOR);
    c.draft_message_id = String::from("d1@example.org");
    let open = |c: &Compose, id: &str| is_being_written(std::slice::from_ref(c), "ada", Some(7), id);
    assert!(open(&c, "d1@example.org"), "filed on the server as number 7");
    assert!(!open(&c, "d2@example.org"));
    assert!(!open(&c, ""), "a draft without an ID is only known by its number");
    let same_number = |id: &str| is_being_written(std::slice::from_ref(&c), "ada", c.draft_uid, id);
    assert!(same_number("d1@example.org") && same_number(""));
    assert!(!same_number("d2@example.org"), "the next draft got the number");
}

#[test]
fn the_copy_for_a_crash_is_written_when_something_changed_since_the_last_one() {
    let mut c = compose();
    assert!(c.unkept().is_none(), "untouched");
    c.edited = true;
    c.to_typed = String::from("cleo@exam");
    let first = c.unkept();
    assert!(first.as_ref().is_some_and(|(fields, _)| fields.to.contains("cleo@exam")), "typed, no token yet");
    c.recovered = first;
    assert!(c.unkept().is_none(), "nothing new");
    c.subject.push_str(" plan");
    assert!(c.unkept().is_some());
    c.status = ComposeStatus::Queued(String::from("no route"));
    assert!(c.unkept().is_none(), "the Outbox has it");
}

#[test]
fn discard_asks_about_a_saved_draft_and_about_what_was_written_and_not_about_nothing() {
    let mut c = compose();
    assert_eq!(c.discard_asks(), None, "opened and not touched");
    c.edited = true;
    assert_eq!(c.discard_asks(), Some(DiscardQuestion::SaveChanges));
    c.to.clear();
    c.subject.clear();
    assert_eq!(c.discard_asks(), None, "typed and taken out again: nothing is lost");
    c.draft_uid = Some(7);
    assert_eq!(c.discard_asks(), Some(DiscardQuestion::DeleteDraft));
    c.edited = false;
    assert_eq!(c.discard_asks(), Some(DiscardQuestion::DeleteDraft), "saved as it is");
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_not_left_out_in_silence() {
    let dir = crate::testutil::TempDir::new("attachable");
    let plan = dir.0.join("plan.txt");
    std::fs::write(&plan, b"plan").unwrap();
    let (files, unread) = attachable([plan, dir.0.join("gone.pdf"), dir.0.clone()].into_iter());
    assert_eq!(files.iter().map(|f| (f.name.as_str(), f.size)).collect::<Vec<_>>(), [("plan.txt", 4)]);
    assert_eq!(unread.len(), 2, "a file that is gone and a folder: {unread:?}");
    assert_eq!(unread[0], "gone.pdf");
}

/// The thread's job for `c` in Local Folders under `root`.
fn job(c: &Compose, root: &DriveFolder, step: OutgoingStep) -> OutgoingJob {
    OutgoingJob {
        compose_id: c.id,
        window_id: c.window_id.clone(),
        root: root.clone(),
        account_id: String::from(account::LOCAL_ID),
        store_root: account::account_dir(root, account::LOCAL_ID),
        fields: c.fields(),
        attachments: Vec::new(),
        draft_uid: c.draft_uid,
        draft_message_id: c.draft_message_id.clone(),
        step,
        resend: c.resend.as_ref().map(|r| r.again.clone()),
        seal: None,
        keep: ui_crypt::Keep::Plain,
        recovery: Recovery::create(root, account::LOCAL_ID, "test", c.id),
        dkim_key: None,
        relay_key: None,
        sign_in: None,
        azlin: None,
        tls_memory: azmail_core::tls::TlsMemory::default(),
    }
}

fn save(c: &mut Compose, root: &DriveFolder) {
    match run_outgoing(&job(c, root, OutgoingStep::Save)) {
        OutgoingDone::DraftSaved { uid, message_id, .. } => {
            c.draft_uid = Some(uid);
            c.draft_message_id = message_id;
        }
        _ => panic!("the draft is not saved"),
    }
}

fn drafts(root: &DriveFolder) -> usize {
    let store = MailStore::new(account::account_dir(root, account::LOCAL_ID));
    crate::read_index(&store, compose::DRAFTS_FOLDER).len()
}

/// Sends through a server on this computer that refuses `refused`; who it was asked for.
fn send_to_sink(c: &Compose, root: &DriveFolder, refused: &str) -> (send::SendStatus, Vec<String>) {
    use azmail_core::testutil::{spawn_smtp_sink, SinkScript};
    let (port, seen) = spawn_smtp_sink(SinkScript {
        rcpt: vec![(String::from(refused), String::from("550 5.1.1 no such user"))],
        ..SinkScript::default()
    });
    let settings = send::SendSettings {
        route: send::SendRoute::Smtp { host: String::from("127.0.0.1"), port },
        tls: send::TlsPolicy::Off,
        ..send::SendSettings::default()
    };
    settings.save(root, account::LOCAL_ID).unwrap();
    let OutgoingDone::Sent(status) = run_outgoing(&job(c, root, OutgoingStep::Send)) else {
        panic!("not sent");
    };
    let asked = seen
        .recv()
        .unwrap()
        .commands
        .iter()
        .filter_map(|line| line.strip_prefix("RCPT TO:<")?.split('>').next().map(str::to_string))
        .collect();
    (status, asked)
}

#[test]
fn send_again_in_the_window_reaches_only_who_did_not_get_it() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("window-send-again");
    let root = {
        use crate::testutil::MailFolder;
        dir.folder()
    };
    let mut c = compose();
    c.to = String::from("Ben <ben@example.org>, Cleo <cleo@example.org>");
    c.bcc = String::from("dan@example.org");
    save(&mut c, &root);
    assert_eq!(drafts(&root), 1);

    let (status, asked) = send_to_sink(&c, &root, "cleo@example.org");
    assert_eq!(asked.len(), 3, "{asked:?}");
    assert_eq!(drafts(&root), 0, "the draft of a mail two people have would send it to them again");
    assert!(!c.closes_after_send(&status), "the window says who did not get it");
    let send::SendStatus::Undelivered(delivery) = status else {
        panic!("{status:?}");
    };
    c.recovered = Some((c.fields(), 0));
    c.keep_only_refused(&delivery);
    assert_eq!((c.to.as_str(), c.bcc.as_str()), ("Cleo <cleo@example.org>", ""));
    let said = c.resend.as_ref().map(|r| r.said.clone()).unwrap_or_default();
    assert!(said.contains("cleo@example.org") && !said.contains("ben@example.org"), "{said}");
    assert!(!c.close_asks(), "the Outbox has it");

    // The program is started again: the Outbox row opens for the same one.
    let entries = send::outbox_entries(&root, account::LOCAL_ID);
    assert_eq!(resend_of(&entries[0]), c.resend);

    let (status, asked) = send_to_sink(&c, &root, "nobody@example.org");
    assert_eq!(asked, ["cleo@example.org"]);
    assert!(matches!(status, send::SendStatus::Sent { .. }), "{status:?}");
    assert!(send::outbox_entries(&root, account::LOCAL_ID).is_empty());
}

#[test]
fn a_draft_saved_for_the_refused_ones_takes_them_out_of_the_outbox() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("window-draft-again");
    let root = {
        use crate::testutil::MailFolder;
        dir.folder()
    };
    let mut c = compose();
    let (status, _) = send_to_sink(&c, &root, "ben@example.org");
    let send::SendStatus::Undelivered(delivery) = status else {
        panic!("{status:?}");
    };
    c.keep_only_refused(&delivery);
    save(&mut c, &root);
    assert_eq!(drafts(&root), 1);
    assert!(send::outbox_entries(&root, account::LOCAL_ID).is_empty(), "it is in one place");

    assert!(matches!(run_outgoing(&job(&c, &root, OutgoingStep::Discard)), OutgoingDone::Discarded));
    assert_eq!(drafts(&root), 0);
}

#[test]
fn what_is_typed_while_the_mail_is_sent_is_asked_about_when_some_refused_it() {
    let _words = crate::l10n::in_english();
    let delivery = send::Delivery {
        entry: String::from("e1"),
        refused: vec![serde_json::from_str(r#"{"address":"ben@example.org","state":"failed"}"#).unwrap()],
        ..send::Delivery::default()
    };
    let mut c = compose();
    c.recovered = Some((c.fields(), 0));
    c.subject.push_str(" and more");
    c.keep_only_refused(&delivery);
    assert!(c.close_asks(), "the words are in no mail");
}

/// RED before: until the mail was in the Outbox it was on no disk, and a running Send/Receive can keep it waiting
/// for minutes.
#[test]
fn a_mail_that_waits_for_the_outbox_is_on_disk() {
    use crate::testutil::MailFolder;
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("window-waits");
    let root = dir.folder();
    let c = compose();
    let mut job = job(&c, &root, OutgoingStep::Send);
    // Nothing can be put into the Outbox: what is left is what a stop before it leaves.
    let outbox = send::outbox_dir(&root, account::LOCAL_ID).path();
    std::fs::create_dir_all(outbox.parent().unwrap()).unwrap();
    std::fs::write(&outbox, b"a file where the folder belongs").unwrap();
    job.fields.subject = String::from("Written in a hurry");
    let OutgoingDone::Sent(send::SendStatus::Failed { .. }) = run_outgoing(&job) else {
        panic!("it cannot be sent");
    };
    let store_root = account::account_dir(&root, account::LOCAL_ID);
    assert_eq!(recovery::restore(&root, account::LOCAL_ID, &store_root, 1_790_757_720), 1);
    let drafts = crate::read_index(&MailStore::new(store_root), compose::DRAFTS_FOLDER);
    assert_eq!(drafts[0].subject, "Written in a hurry");
}

/// RED before: the local number of a draft that a Send/Receive has filed goes to the next draft, and Send, Save and
/// Discard in the first one's window deleted that one, the only copy.
#[test]
fn a_window_whose_draft_was_filed_leaves_the_next_draft_alone() {
    use crate::testutil::MailFolder;
    let _words = crate::l10n::in_english();
    for step in [OutgoingStep::Send, OutgoingStep::Save, OutgoingStep::Discard] {
        let dir = crate::testutil::TempDir::new("window-filed");
        let root = dir.folder();
        let store_root = account::account_dir(&root, "ada");
        let store = MailStore::new(store_root.clone());
        let file = |n: u32| {
            let bytes = format!("Message-ID: <d{n}@example.org>\r\nSubject: Draft {n}\r\n\r\nHi\r\n");
            send::file_message(&store_root, compose::DRAFTS_FOLDER, bytes.as_bytes(), &[], 1).unwrap()
        };
        let first = file(1);
        crate::imap_actions::drop_local(&store, compose::DRAFTS_FOLDER, &[first.uid]).unwrap();
        let second = file(2);
        assert_eq!(second.uid, first.uid, "the premise");
        // Every server refuses the connection at once: the mail waits in the Outbox, which is enough here.
        let settings = send::SendSettings {
            route: send::SendRoute::Smtp { host: String::from("127.0.0.1"), port: 9 },
            tls: send::TlsPolicy::Off,
            ..send::SendSettings::default()
        };
        settings.save(&root, "ada").unwrap();
        let c = compose();
        let done = run_outgoing(&OutgoingJob {
            account_id: String::from("ada"),
            store_root: store_root.clone(),
            draft_uid: Some(first.uid),
            draft_message_id: first.message_id.clone(),
            ..job(&c, &root, step)
        });
        assert!(!matches!(done, OutgoingDone::Problem(_)), "{step:?}");
        let left = crate::read_index(&store, compose::DRAFTS_FOLDER);
        let second_left = left.iter().find(|entry| entry.message_id == second.message_id).expect("the next draft");
        assert!(store.get(&second_left.path).is_ok(), "{step:?}: with its text");
        assert_eq!(left.len(), if step == OutgoingStep::Save { 2 } else { 1 }, "{step:?}");
        let noted = store.get("mail/drafts/server-deletes.json").expect("the server's copy is to go");
        assert!(String::from_utf8(noted).unwrap().contains("d1@example.org"), "{step:?}");
    }
}

/// RED before: the draft was looked up before the wait for the Outbox, and what had its number afterwards was
/// deleted.
#[test]
fn a_draft_that_is_filed_while_send_waits_for_the_outbox_goes_and_the_next_one_stays() {
    use crate::testutil::MailFolder;
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("window-filed-waiting");
    let root = dir.folder();
    let store_root = account::account_dir(&root, "ada");
    let store = MailStore::new(store_root.clone());
    let settings = send::SendSettings {
        route: send::SendRoute::Smtp { host: String::from("127.0.0.1"), port: 9 },
        tls: send::TlsPolicy::Off,
        ..send::SendSettings::default()
    };
    settings.save(&root, "ada").unwrap();
    let bytes = b"Message-ID: <d1@example.org>\r\nSubject: Draft 1\r\n\r\nHi\r\n";
    let first = send::file_message(&store_root, compose::DRAFTS_FOLDER, bytes, &[], 1).unwrap();
    let c = compose();
    let job = OutgoingJob {
        account_id: String::from("ada"),
        store_root: store_root.clone(),
        draft_uid: Some(first.uid),
        draft_message_id: first.message_id.clone(),
        ..job(&c, &root, OutgoingStep::Send)
    };
    // The Send/Receive: it has the Outbox, files the draft while the mail waits, and another draft is saved.
    let (has_the_outbox, wait) = std::sync::mpsc::channel();
    let send_receive = std::thread::spawn({
        let (store, store_root, number) = (store.clone(), store_root.clone(), first.uid);
        let copies = MailStore::new(account::account_dir(&root, account::LOCAL_ID));
        move || {
            let _outbox = send::lock_outbox();
            has_the_outbox.send(()).unwrap();
            // The copy a crash leaves is written before the wait: from then on the mail is at the Outbox or close to it.
            let started = Instant::now();
            while copies.keys(recovery::RECOVERY_DIR).is_empty() {
                assert!(started.elapsed().as_secs() < 60, "the mail never came to the Outbox");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
            crate::imap_actions::drop_local(&store, compose::DRAFTS_FOLDER, &[number]).unwrap();
            let bytes = b"Message-ID: <d2@example.org>\r\nSubject: Draft 2\r\n\r\nHi\r\n";
            send::file_message(&store_root, compose::DRAFTS_FOLDER, bytes, &[], 1).unwrap()
        }
    });
    wait.recv().unwrap();
    assert!(matches!(run_outgoing(&job), OutgoingDone::Sent(_)));
    let second = send_receive.join().unwrap();
    assert_eq!(second.uid, first.uid, "the premise");

    let left = crate::read_index(&store, compose::DRAFTS_FOLDER);
    assert_eq!(left.iter().map(|entry| entry.message_id.as_str()).collect::<Vec<_>>(), [second.message_id.as_str()]);
    assert!(store.get(&left[0].path).is_ok(), "with its text");
    let noted = String::from_utf8(store.get("mail/drafts/server-deletes.json").unwrap()).unwrap();
    assert!(noted.contains("d1@example.org"), "{noted}");
}

#[test]
fn the_servers_copy_of_a_draft_is_named_by_its_number_or_its_message_id() {
    use crate::testutil::MailFolder;
    let dir = crate::testutil::TempDir::new("window-server-draft");
    let mut c = compose();
    c.draft_message_id = String::from("d1@example.org");
    let mut job = job(&c, &dir.folder(), OutgoingStep::Discard);
    assert!(matches!(server_draft(&job, DraftNow::Here(7)), ServerDraft::None), "Local Folders have no server");
    job.account_id = String::from("ada");
    assert!(matches!(server_draft(&job, DraftNow::Here(7)), ServerDraft::Uid(7)));
    assert!(matches!(server_draft(&job, DraftNow::Here(send::LOCAL_UID_FLOOR)), ServerDraft::None), "never filed");
    assert!(matches!(server_draft(&job, DraftNow::Away), ServerDraft::Filed(id) if id == "d1@example.org"));
    assert!(matches!(server_draft(&job, DraftNow::Never), ServerDraft::None));
}

/// RED before: a draft saved anew while the drive was away named the version before nowhere, and the next
/// Send/Receive fetched that one as a draft of its own - after the mail had been sent.
#[test]
fn the_old_version_of_a_draft_waits_to_go_when_the_drive_is_away() {
    use crate::testutil::MailFolder;
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("window-drive-away");
    let root = dir.folder();
    let account = Account {
        id: String::from("ada"),
        azlin: Some(account::AzlinLink { at: account::DriveAt::Bucket, token_url: String::new(), drive_id: String::from("d_1") }),
        ..crate::sample::sample_account()
    };
    let store_root = account::account_dir(&root, "ada");
    let store = MailStore::new(store_root.clone());
    // A draft of the drive.
    let in_drive = |key: &str| {
        let mut entry = send::file_message(&store_root, compose::DRAFTS_FOLDER, b"Message-ID: <d1@x>\r\n\r\nHi\r\n", &[], 1).unwrap();
        entry.remote = String::from(key);
        let index = crate::store::index_key(compose::DRAFTS_FOLDER);
        store.put(&index, crate::store::index_to_jsonl(&[entry.clone()]).as_bytes()).unwrap();
        entry.uid
    };
    let keyring: std::sync::Arc<dyn azul_storage::keyring::KeyringStore> = std::sync::Arc::new(azul_storage::keyring::MemoryKeyring::new());
    let context = crate::AzlinContext {
        account,
        // No credentials: the drive cannot be opened, and nothing is asked on the network.
        session: crate::account::Secret::new(String::new()),
        endpoints: crate::azlin::Endpoints::default(),
        store_root: store_root.clone(),
        place: crate::space_mail::Place::of(&root, "ada", keyring.clone()),
        mailboxes: crate::space_mail::Mailboxes::default(),
        keyring,
    };
    let c = compose();
    let away = |uid: u32, step: OutgoingStep| OutgoingJob {
        account_id: String::from("ada"),
        store_root: store_root.clone(),
        draft_uid: Some(uid),
        azlin: Some(context.clone()),
        ..job(&c, &root, step)
    };
    let waiting = || crate::azlin_gone::waiting(&store).unwrap().into_iter().collect::<Vec<_>>();

    let saved = run_outgoing(&away(in_drive("mail/Drafts/one.eml"), OutgoingStep::Save));
    let OutgoingDone::DraftSaved { uid, uploaded: Some(Err(_)), .. } = saved else {
        panic!("saved here, not in the drive");
    };
    assert_eq!(waiting(), ["mail/Drafts/one.eml"]);
    assert!(matches!(run_outgoing(&away(uid, OutgoingStep::Discard)), OutgoingDone::Discarded));
    assert_eq!(waiting(), ["mail/Drafts/one.eml"], "the new version was never in the drive");

    let uid = in_drive("mail/Drafts/two.eml");
    assert!(matches!(run_outgoing(&away(uid, OutgoingStep::Discard)), OutgoingDone::Discarded));
    assert_eq!(waiting(), ["mail/Drafts/one.eml", "mail/Drafts/two.eml"]);
    assert!(crate::read_index(&store, compose::DRAFTS_FOLDER).is_empty());
}
