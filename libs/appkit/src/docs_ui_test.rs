//! The rows of the open documents and their save dots, as a screen reader and the expanded sidebar say them.

use azul::widgets::SidebarCollab;

use super::*;

const STATES: [DocSync; 4] = [DocSync::Saved, DocSync::Saving, DocSync::Unsaved, DocSync::Failed];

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
fn a_document_that_is_not_shared_has_no_invitation_to_share() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = DocRow { name: String::from("Budget"), sync: DocSync::Saved, collab: false, selected: false };
    let rows = doc_rows(&[row], "table_chart", "Untitled");
    assert_eq!(rows[0].collab, SidebarCollab::None, "no invitation to share on every row");
}

#[test]
fn every_document_has_its_state_as_a_dot_in_green_yellow_or_red() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    for (sync, tone) in [
        (DocSync::Saved, PieTone::Good),
        (DocSync::Saving, PieTone::Warning),
        (DocSync::Unsaved, PieTone::Warning),
        (DocSync::Failed, PieTone::Danger),
    ] {
        let row = DocRow { name: String::from("Budget"), sync, collab: false, selected: false };
        let rows = doc_rows(&[row], "table_chart", "Untitled");
        assert!(rows[0].has_pie(), "{sync:?}: a dot on the icon, whatever the state");
        assert_eq!(rows[0].pie_tone, tone, "{sync:?}");
        assert_eq!(rows[0].pie_fraction, 1.0, "{sync:?}: a dot, not a wedge");
    }
}

#[test]
fn a_shared_document_has_the_people_glyph_besides_its_dot() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let row = DocRow { name: String::from("Budget"), sync: DocSync::Saved, collab: true, selected: false };
    let rows = doc_rows(&[row], "table_chart", "Untitled");
    assert_eq!(rows[0].collab, SidebarCollab::On);
    assert!(rows[0].has_pie(), "shared and saved: the people glyph and the green dot");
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

#[test]
fn the_state_of_a_document_is_the_dot_and_what_the_sidebar_reports_of_a_document_is_four_things() {
    use azul::widgets::SidebarState;
    let event = |kind, tag| SidebarEvent { kind, index: 0, tag, expand: true, state: SidebarState::Expanded };
    let tag = docs::doc_tag(2);
    assert_eq!(doc_event(&event(SidebarEventKind::RowClicked, tag)), Some(DocEvent::Switch(2)));
    assert_eq!(doc_event(&event(SidebarEventKind::RowClicked, docs::NEW_TAG)), Some(DocEvent::New));
    assert_eq!(doc_event(&event(SidebarEventKind::RowCollabToggled, tag)), Some(DocEvent::Collab { index: 2, on: true }));
    assert_eq!(doc_event(&event(SidebarEventKind::RowLongPressed, tag)), Some(DocEvent::Menu(2)));
    // the state is the dot (its words under the pointer and on a long press on it), not a button of its own: a status button's
    // press belongs to the app's own rows
    assert_eq!(doc_event(&event(SidebarEventKind::RowStatusClicked, tag)), None);
}

const _: () = assert!(SAVE_DOT_PX < SAVE_ICON_PX, "the dot is smaller than the disk");
