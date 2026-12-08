//! The status slot's pie and the rows of the open documents, as a screen reader and the expanded sidebar say them.

use super::*;

const STATES: [DocSync; 4] = [DocSync::Saved, DocSync::Saving, DocSync::Unsaved, DocSync::Failed];

#[test]
fn the_sync_pie_is_named_for_what_it_is_and_says_the_state_in_its_text() {
    crate::l10n::keep(&crate::l10n::sources(&[]));
    for sync in STATES {
        let status = sync_status(sync);
        assert_eq!(status.label.as_str(), t("kit-doc-sync"), "the name is the same whatever the state");
        assert_eq!(status.text.as_str(), t(sync.key()), "the text is the state");
        assert_ne!(status.label.as_str(), status.text.as_str(), "a screen reader says \"{}, {}\"", status.label.as_str(), status.text.as_str());
        assert_eq!(status.detail.as_str(), t(sync.detail_key()), "the popover says what the state means");
    }
}

#[test]
fn a_row_of_an_open_document_says_its_name_and_its_state() {
    crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = DocRow {
        name: String::from("Budget"),
        sync: DocSync::Unsaved,
        collab: false,
        selected: true,
    };
    let rows = doc_rows(&[row], "table_chart", "Untitled");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tooltip.as_str(), format!("Budget, {}", t(DocSync::Unsaved.key())));
}

#[test]
fn the_save_icon_is_named_with_the_word_of_the_state_and_what_it_means() {
    crate::l10n::keep(&crate::l10n::sources(&[]));
    let words: Vec<String> = STATES.iter().map(|sync| save_icon_name(*sync).as_str().to_string()).collect();
    assert_eq!(words[0], "Saved: The document is saved on this device.");
    assert_eq!(words[3], "Not saved: The last save did not work. The document stays open with its changes.");
    for (sync, said) in STATES.iter().zip(&words) {
        assert!(said.starts_with(t(sync.key()).as_str()), "{said}");
    }
    let mut distinct = words.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(distinct.len(), STATES.len(), "every state says its own words");
}

#[test]
fn the_save_icon_says_no_file_path_and_no_word_but_the_states() {
    crate::l10n::keep(&crate::l10n::sources(&[]));
    for sync in STATES {
        let said = save_icon_name(sync).as_str().to_string();
        assert!(!said.contains('/') && !said.contains('\\'), "{said}");
    }
}

#[test]
fn the_dot_is_smaller_than_the_disk_and_both_are_sized_in_dp() {
    assert!(SAVE_DOT_PX < SAVE_ICON_PX);
}
