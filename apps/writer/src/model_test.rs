//! An open document: reading and writing its Markdown, when it is dirty, what a change does to its
//! pages, and what the sidebar's row says of it.

use super::*;

const SAMPLE: &str = "# Quarterly report\n\nSales grew **12%** in the *third* quarter.\n\n- North\n- South\n\n| Region | Sales |\n| --- | --- |\n| North | 120 |\n\n---\n\nThe end.\n";

#[test]
fn a_document_reads_its_markdown_and_writes_the_same_back() {
    let doc = DocumentModel::from_markdown("id".to_string(), SAMPLE);
    assert_eq!(doc.title(), "Quarterly report");
    let again = DocumentModel::from_markdown("id".to_string(), &doc.markdown());
    assert_eq!(again.doc(), doc.doc(), "Markdown -> document -> Markdown -> the same document");
    assert!(doc.word_count() >= 12);
}

#[test]
fn a_document_is_dirty_when_it_differs_from_its_file() {
    let fresh = DocumentModel::untitled("a".to_string());
    assert!(!fresh.is_dirty(), "an empty new document has nothing to save");
    assert_eq!(fresh.title(), UNTITLED);
    let mut doc = DocumentModel::from_markdown("b".to_string(), SAMPLE);
    let saved = doc.markdown();
    doc.saved = saved;
    assert!(!doc.is_dirty());
    let mut edited = doc.editor.clone();
    edited.doc = RichTextDoc::create_from_markdown("# Other\n");
    let before = doc.generation;
    doc.adopt(edited);
    assert!(doc.is_dirty());
    assert_ne!(doc.generation, before, "a change re-paginates");
    assert_eq!(doc.title(), "Other");
}

#[test]
fn a_state_that_changed_nothing_leaves_the_generation_alone() {
    let mut doc = DocumentModel::from_markdown("b".to_string(), SAMPLE);
    let before = doc.generation;
    let same = doc.editor.clone();
    doc.adopt(same);
    assert_eq!(doc.generation, before, "the caret moved, the text did not: no new pagination");
}

#[test]
fn every_document_counts_its_own_changes_from_one() {
    let mut a = DocumentModel::untitled("a".to_string());
    let b = DocumentModel::untitled("b".to_string());
    assert_eq!(a.generation, 1);
    assert_eq!(b.generation, 1, "no counter is shared between documents");
    a.touch();
    a.touch();
    assert_eq!(a.generation, 3);
    assert_eq!(b.generation, 1);
    assert_eq!(a.pages.generation, 0, "no pagination has run for it yet");
}

#[test]
fn a_new_document_is_not_collaborating_and_its_last_save_did_not_fail() {
    let doc = DocumentModel::untitled("c".to_string());
    assert!(!doc.collab);
    assert!(!doc.save_failed);
    assert!(doc.paginating.is_none());
}

#[test]
fn the_editor_of_a_document_is_named_with_the_apps_prefix() {
    let doc = DocumentModel::untitled("c".to_string());
    assert!(doc.editor.host_id.as_str().starts_with("__azwriter_"));
}

#[test]
fn a_new_document_id_is_a_uuid() {
    let id = new_document_id();
    assert_eq!(id.len(), 36, "{id}");
    assert_eq!(id.matches('-').count(), 4);
}

#[test]
fn a_title_is_cut_at_sixty_characters() {
    let long = format!("# {}\n", "w".repeat(80));
    let doc = DocumentModel::from_markdown("d".to_string(), &long);
    assert_eq!(doc.title().chars().count(), 60);
    assert!(doc.title().ends_with('\u{2026}'));
}

#[test]
fn a_new_title_is_the_text_of_the_first_heading_and_the_rest_of_the_document_stays() {
    let doc = DocumentModel::from_markdown("id".to_string(), SAMPLE);
    let next = retitled(doc.doc(), "Annual report").expect("the title changed");
    assert_eq!(title_of(&next), "Annual report");
    assert_eq!(next.blocks.as_slice().len(), doc.doc().blocks.as_slice().len(), "no block came or went");
    assert!(next.to_markdown().as_str().starts_with("# Annual report\n"), "{}", next.to_markdown().as_str());
    assert!(next.to_markdown().as_str().ends_with("The end.\n"));
}

#[test]
fn a_document_with_no_heading_gets_one_at_its_head_for_the_new_title() {
    let doc = DocumentModel::from_markdown("id".to_string(), "Just a line of text.\n");
    assert_eq!(doc.title(), "Just a line of text.");
    let next = retitled(doc.doc(), "My note").expect("the title changed");
    assert_eq!(title_of(&next), "My note");
    assert!(matches!(next.blocks.as_slice()[0].kind, RichBlockKind::Heading(1)));
    assert_eq!(next.blocks.as_slice()[1].get_text().as_str(), "Just a line of text.");
}

#[test]
fn an_empty_title_and_the_title_the_document_has_change_nothing() {
    let doc = DocumentModel::from_markdown("id".to_string(), SAMPLE);
    assert!(retitled(doc.doc(), "").is_none());
    assert!(retitled(doc.doc(), "   ").is_none());
    assert!(retitled(doc.doc(), "Quarterly report").is_none());
    assert!(retitled(doc.doc(), " Quarterly report \n second line").is_none(), "one line, trimmed");
}

#[test]
fn a_document_spelled_another_way_by_another_editor_is_clean_until_it_is_changed() {
    let doc = DocumentModel::from_markdown("e".to_string(), "Title\n=====\n\n\n\n* one\n* two\n");
    assert!(!doc.is_dirty(), "opening a file is no change of it");
    assert_eq!(doc.saved, doc.markdown());
}
