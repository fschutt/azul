//! The selection stays on its messages while the rows move under it.

use super::*;

#[test]
fn new_mail_above_moves_the_selection_with_its_messages() {
    let rows = |uids: &[u32]| -> Vec<ListRow> {
        std::iter::once(ListRow::Group(DateGroup::Today))
            .chain(uids.iter().map(|uid| ListRow::Message(*uid)))
            .collect()
    };
    assert_eq!(rows_of(&rows(&[5, 4, 3]), &[4]), vec![2]);
    // Two new messages arrive: row 2 is another mail now, and Delete must not take that one.
    assert_eq!(rows_of(&rows(&[7, 6, 5, 4, 3]), &[4]), vec![4]);
    assert_eq!(rows_of(&rows(&[7, 5, 3]), &[4]), Vec::<u64>::new(), "gone from the list");
    assert_eq!(rows_of(&rows(&[5, 4, 3]), &[3, 5]), vec![1, 3], "ascending");
}

/// RED before: the Outbox numbers its rows anew, so after one mail went out the selection was on the next one.
#[test]
fn in_the_outbox_the_selection_and_the_open_mail_stay_when_another_one_goes_out() {
    use crate::{send, store::MailStore, testutil::{MailFolder, TempDir}};
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("outbox-selection");
    let root = dir.folder();
    let store = MailStore::new(send::outbox_dir(&root, crate::account::LOCAL_ID));
    for (n, id) in ["a", "b", "c"].into_iter().enumerate() {
        let entry = format!(
            r#"{{"format":"azmail.outbox","version":1,"id":"{id}","message_id":"{id}@x","from":"ada@example.org",
            "subject":"{id}","created":{n},"attempts":1,"last_attempt":1,"next_attempt":1,"state":"failed",
            "recipients":[{{"address":"ben@example.net","state":"failed"}}]}}"#
        );
        store.put(&format!("{id}.json"), entry.as_bytes()).unwrap();
        store.put(&format!("{id}.eml"), format!("Subject: {id}\r\n\r\nHi\r\n").as_bytes()).unwrap();
    }
    let mut s = crate::test_app(root, Vec::new());
    s.show_account(0);
    s.show_folder(OUTBOX_KEY);
    let subject_of = |s: &crate::MailApp, uid: u32| s.entries.iter().find(|e| e.uid == uid).unwrap().subject.clone();
    let b = s.entries.iter().find(|e| e.subject == "b").unwrap().uid;
    s.open_message(b);
    s.selection.select_keys(rows_of(&s.rows, &[b]));

    store.delete("a.json").unwrap();
    s.reload_messages();
    let selected = crate::ui_main::selected_uids(&s);
    assert_eq!(selected.iter().map(|uid| subject_of(&s, *uid)).collect::<Vec<_>>(), ["b"]);
    let open = s.open.as_ref().unwrap().entry.uid;
    assert_eq!(subject_of(&s, open), "b", "the reading pane shows it, and Delete takes it");

    store.delete("b.json").unwrap();
    s.reload_messages();
    assert!(crate::ui_main::selected_uids(&s).is_empty() && s.open.is_none());
}
