use azul::widgets::RichTextDoc;

use super::*;

#[test]
fn another_document_begins_anew_and_a_change_is_looked_at_once() {
    let mut looked = Looked::default();
    assert_eq!(looked.since("a", 1), Since::Another);
    assert_eq!((looked.since("a", 1), looked.since("a", 2), looked.since("a", 2)), (Since::Same, Since::Changed, Since::Same));
    // the same generation of another text
    assert_eq!((looked.since("b", 2), looked.since("a", 2)), (Since::Another, Since::Another));
}

#[test]
fn a_file_that_is_still_opening_is_not_checked() {
    let mut st = AppState::new(RefAny::new(()), std::path::PathBuf::new(), false);
    assert!(checked(&st).is_none(), "no document");
    st.open.push(DocumentModel::from_doc(String::from("a"), RichTextDoc::create_from_markdown("Die Hausstür"), String::new()));
    assert!(checked(&st).is_some());
}
