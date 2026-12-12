//! The status slot's pie and the rows of the open documents, as a screen reader and the expanded sidebar say them.

use super::*;

const STATES: [DocSync; 4] = [DocSync::Saved, DocSync::Saving, DocSync::Unsaved, DocSync::Failed];

#[test]
fn the_sync_pie_is_named_for_what_it_is_and_says_the_state_in_its_text() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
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
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    for sync in STATES {
        let row = DocRow { name: String::from("Budget"), sync, collab: false, selected: true };
        let rows = doc_rows(&[row], "table_chart", "Untitled");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].tooltip.as_str(), format!("Budget, {}", t(sync.key())), "the state is in the name, marked or not");
    }
}

#[test]
fn a_saved_document_that_is_not_shared_has_no_mark() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = DocRow { name: String::from("Budget"), sync: DocSync::Saved, collab: false, selected: false };
    let rows = doc_rows(&[row], "table_chart", "Untitled");
    assert!(!rows[0].has_pie(), "no green dot for the normal case");
    assert_eq!(rows[0].collab, SidebarCollab::None, "no invitation to share on every row");
}

#[test]
fn a_document_with_news_has_its_pie_in_the_colour_of_the_news() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    for (sync, tone) in [
        (DocSync::Saving, PieTone::Busy),
        (DocSync::Unsaved, PieTone::Warning),
        (DocSync::Failed, PieTone::Danger),
    ] {
        let row = DocRow { name: String::from("Budget"), sync, collab: false, selected: false };
        let rows = doc_rows(&[row], "table_chart", "Untitled");
        assert!(rows[0].has_pie(), "{sync:?}");
        assert_eq!(rows[0].pie_tone, tone, "{sync:?}");
        assert_eq!(rows[0].pie_fraction, sync.fraction(), "{sync:?}");
    }
}

#[test]
fn a_shared_document_has_the_people_glyph_and_nothing_else() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = DocRow { name: String::from("Budget"), sync: DocSync::Saved, collab: true, selected: false };
    let rows = doc_rows(&[row], "table_chart", "Untitled");
    assert_eq!(rows[0].collab, SidebarCollab::On);
    assert!(!rows[0].has_pie(), "shared and saved: the people glyph alone");
}

#[test]
fn the_save_icon_is_named_with_the_word_of_the_state_and_what_it_means() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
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
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    for sync in STATES {
        let said = save_icon_name(sync).as_str().to_string();
        assert!(!said.contains('/') && !said.contains('\\'), "{said}");
    }
}

const _: () = assert!(SAVE_DOT_PX < SAVE_ICON_PX, "the dot is smaller than the disk");
