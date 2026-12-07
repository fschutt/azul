//! The location block's place, the first row of the Home band and the page's links.

use super::*;
use crate::model::Note;

#[test]
fn an_open_page_is_its_title_under_the_trail_of_its_notebooks() {
    let place = place_of(Some(("Release notes", "Work/Design")), &Scope::All, "All notes");
    assert_eq!(place.name, "Release notes");
    assert_eq!(
        place.trail,
        vec![("Work".to_string(), "Work".to_string()), ("Design".to_string(), "Work/Design".to_string())]
    );
}

#[test]
fn with_no_page_open_the_shown_notebook_is_the_name_under_the_ones_above_it() {
    let place = place_of(None, &Scope::Notebook("Work/Design".into()), "Design");
    assert_eq!(place.name, "Design");
    assert_eq!(place.trail, vec![("Work".to_string(), "Work".to_string())]);
    let top = place_of(None, &Scope::Notebook("Home".into()), "Home");
    assert_eq!(top.name, "Home");
    assert!(top.trail.is_empty());
}

#[test]
fn with_no_page_open_a_library_row_or_a_tag_is_the_name_with_no_trail() {
    for (scope, said) in [(Scope::All, "All notes"), (Scope::Pinned, "Pinned"), (Scope::Trash, "Trash"), (Scope::Tag("plan".into()), "#plan")] {
        let place = place_of(None, &scope, said);
        assert_eq!(place.name, said);
        assert!(place.trail.is_empty());
    }
}

#[test]
fn a_page_in_the_notebook_root_has_no_trail() {
    let place = place_of(Some(("Todo", "")), &Scope::All, "All notes");
    assert!(place.trail.is_empty());
    assert_eq!(place.name, "Todo");
}

#[test]
fn the_first_row_of_the_band_names_the_notebooks_above_the_page() {
    let place = place_of(Some(("Release notes", "Work/Design")), &Scope::All, "All notes");
    assert_eq!(where_of(&place.trail, 12), "Work \u{203a} Design");
    let one = place_of(Some(("Release notes", "Work")), &Scope::All, "All notes");
    assert_eq!(where_of(&one.trail, 12), "Work", "one notebook has no separator");
}

fn note_of(markdown: &str) -> Note {
    let mut note = Note::new("n", "Work", 1);
    note.doc = azul::widgets::RichTextDoc::create_from_markdown(markdown);
    note.refresh();
    note
}

#[test]
fn the_links_of_a_page_are_listed_once_each_in_the_order_of_the_text() {
    let note = note_of("See [the lake house](https://example.org/lake) and [again](https://example.org/lake).\n\nAlso [docs](https://example.org/docs).\n");
    assert_eq!(links_of(&note), vec!["https://example.org/lake".to_string(), "https://example.org/docs".to_string()]);
}

#[test]
fn a_page_without_links_lists_none() {
    assert!(links_of(&note_of("Just text.\n")).is_empty());
}

#[test]
fn a_page_with_more_links_than_the_limit_is_cut_one_past_it() {
    let text: String = (0..MAX_LINKS + 20).map(|i| format!("[l{i}](https://example.org/{i})\n\n")).collect();
    let links = links_of(&note_of(&text));
    assert_eq!(links.len(), MAX_LINKS + 1, "one more than it shows, so the (?) can say there are more");
}
