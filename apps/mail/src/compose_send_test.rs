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
    let now = |uid: Option<u32>, id: &str| current_draft(&store, uid, id).unwrap();
    assert_eq!(now(None, &saved.message_id), DraftNow::Never);
    assert_eq!(now(Some(saved.uid), &saved.message_id), DraftNow::Here(saved.uid));
    assert_eq!(now(Some(saved.uid), "another@example.org"), DraftNow::Away, "the number went to another draft");
    // Send / Receive filed it on the server and took the server's copy, UID 7.
    let on_server = IndexEntry {
        uid: 7,
        ..saved.clone()
    };
    store
        .put(&store::index_key(DRAFTS_FOLDER), store::index_to_jsonl(&[on_server]).as_bytes())
        .unwrap();
    assert_eq!(now(Some(saved.uid), &saved.message_id), DraftNow::Here(7));
    assert_eq!(now(Some(saved.uid), ""), DraftNow::Away, "nothing to find it by");
}

fn recipient(address: &str, state: crate::send::RecipientProgress, reason: &str) -> RecipientState {
    RecipientState {
        address: String::from(address),
        state,
        reason: String::from(reason),
        code: None,
        server: String::new(),
    }
}

#[test]
fn a_mail_opened_again_is_for_the_refused_ones_only() {
    let sent = MessageView {
        to: String::from("Ben <ben@example.org>, Cleo <cleo@example.org>"),
        cc: String::from("dan@example.org"),
        subject: String::from("Plan"),
        ..MessageView::default()
    };
    let refused = [String::from("cleo@example.org"), String::from("eve@example.org")];
    let again = again_fields(&sent, &refused);
    assert_eq!((again.to.as_str(), again.cc.as_str()), ("Cleo <cleo@example.org>", ""));
    assert_eq!(again.bcc, "eve@example.org", "no header names a Bcc");
    assert_eq!(again.subject, "Plan");
}

#[test]
fn the_window_names_who_did_not_get_it_and_why() {
    use crate::send::RecipientProgress::{Failed, Pending};
    let _words = crate::l10n::in_english();
    let refused = [recipient("ben@example.org", Failed, "550 no such user")];
    let waiting = [recipient("dan@example.org", Pending, "greylisted")];
    assert_eq!(
        refused_text(&refused, &[], 2),
        "Not delivered to ben@example.org (550 no such user). All other recipients have received it."
    );
    assert_eq!(
        refused_text(&refused, &waiting, 2),
        "Not delivered to ben@example.org (550 no such user). AzMail still tries to deliver to dan@example.org."
    );
    assert_eq!(refused_text(&refused, &[], 0), "Not delivered to ben@example.org (550 no such user).");
}

#[test]
fn a_message_of_nothing_but_the_signature_is_blank() {
    let blank = ComposeFields {
        to: String::new(),
        ..fields(" ", "\n-- \nAda")
    };
    assert!(is_blank(&blank));
    assert!(!is_blank(&fields("", "")), "a recipient");
    let written = ComposeFields {
        to: String::new(),
        ..fields("", "Hi")
    };
    assert!(!is_blank(&written));
}
