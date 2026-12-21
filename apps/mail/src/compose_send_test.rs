//! What Send asks before a mail goes, whom an answer goes to, and which draft a window has open.

use super::*;
use crate::testutil::{MailFolder, TempDir};

fn fields(subject: &str, text: &str) -> ComposeFields {
    ComposeFields {
        from: String::from("ada@example.org"),
        to: String::from("ben@example.org"),
        cc: String::new(),
        bcc: String::new(),
        subject: String::from(subject),
        body: RichTextDoc::create_from_plain_text(text, 0),
        in_reply_to: None,
        references: Vec::new(),
    }
}

#[test]
fn an_empty_subject_and_a_forgotten_attachment_are_asked_about_once_each() {
    let _words = crate::l10n::in_english();
    let mail = fields("  ", "Hi Ben,\nthe plan is attached.");
    assert_eq!(send_doubt(&mail, 0, &[]), Some(SendDoubt::NoSubject));
    assert_eq!(send_doubt(&mail, 0, &[SendDoubt::NoSubject]), Some(SendDoubt::NoAttachment));
    assert_eq!(send_doubt(&mail, 0, &[SendDoubt::NoSubject, SendDoubt::NoAttachment]), None);
    assert_eq!(send_doubt(&mail, 1, &[SendDoubt::NoSubject]), None, "it is attached");
    assert_eq!(send_doubt(&fields("Plan", "See you."), 0, &[]), None);
    let german = fields("Plan", "Im Anhang finden Sie den Plan.");
    assert_eq!(send_doubt(&german, 0, &[]), Some(SendDoubt::NoAttachment));
}

#[test]
fn the_words_of_others_ask_nothing() {
    let _words = crate::l10n::in_english();
    assert_eq!(send_doubt(&fields("Re: Plan", "Thanks!\n> The plan is attached."), 0, &[]), None, "quoted");
    assert_eq!(send_doubt(&fields("Plan", "See you.\n-- \nAttachment Ltd"), 0, &[]), None, "the signature");
}

#[test]
fn an_answer_to_a_note_to_oneself_has_a_recipient() {
    let note = MessageView {
        from: String::from("Ada <ada@example.org>"),
        to: String::from("ada@example.org"),
        ..MessageView::default()
    };
    assert_eq!(reply_fields(&note, "ada@example.org", false).to, "Ada <ada@example.org>");
    assert_eq!(reply_fields(&note, "ada@example.org", true).to, "Ada <ada@example.org>");
}

#[test]
fn a_draft_the_server_filed_under_its_own_number_is_still_the_same_draft() {
    let dir = TempDir::new("current-draft");
    let store = MailStore::new(dir.folder());
    let bytes = draft_bytes(&draft_mail(&fields("Plan", "See you."), Vec::new()), 1_790_757_720);
    let saved = save_draft(&dir.folder(), None, &bytes, 1_790_757_720).unwrap();
    assert!(!saved.message_id.is_empty());
    assert_eq!(current_draft(&store, None, &saved.message_id), None, "never saved");
    assert_eq!(current_draft(&store, Some(saved.uid), &saved.message_id), Some(saved.uid));
    // Send / Receive filed it on the server and took the server's copy, UID 7.
    let on_server = IndexEntry {
        uid: 7,
        ..saved.clone()
    };
    store
        .put(&store::index_key(DRAFTS_FOLDER), store::index_to_jsonl(&[on_server]).as_bytes())
        .unwrap();
    assert_eq!(current_draft(&store, Some(saved.uid), &saved.message_id), Some(7));
    assert_eq!(current_draft(&store, Some(saved.uid), ""), Some(saved.uid), "nothing to find it by");
}
