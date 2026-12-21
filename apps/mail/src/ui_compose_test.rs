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
    let open = |c: Compose, account: &str, uid| is_being_written(&[c], account, uid);
    assert!(!open(compose(), "ada", None), "never saved");
    c.draft_uid = Some(7);
    assert!(open(c, "ada", Some(7)));
    let mut other = compose();
    other.draft_uid = Some(7);
    assert!(!open(other, "ben", Some(7)), "another account's draft");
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
