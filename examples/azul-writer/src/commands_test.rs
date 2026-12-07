//! What the commands do to the state that needs no window: importing, which documents are open and
//! where a new one goes, the cap, the word count sentence.

use super::*;
use crate::app::View;

fn state() -> AppState {
    AppState::new(RefAny::new(()), std::path::PathBuf::from("data"), false)
}

fn saved(id: &str, markdown: &str) -> DocumentModel {
    let mut doc = DocumentModel::from_markdown(id.to_string(), markdown);
    doc.saved = doc.markdown();
    doc
}

#[test]
fn the_answer_of_an_import_read_is_a_document_or_a_sentence() {
    crate::l10n::in_english();
    let doc = imported("notes.md", Ok(Some(b"# Hello\n\nworld\n".to_vec()))).expect("markdown").doc;
    assert_eq!(crate::model::title_of(&doc), "Hello");
    let docx = include_bytes!("../testdata/sample.docx").to_vec();
    let doc = imported("Report.docx", Ok(Some(docx))).expect("word").doc;
    assert_eq!(crate::model::title_of(&doc), "A Real Heading");
    assert_eq!(
        imported("gone.md", Ok(None)).err().as_deref(),
        Some("gone.md is gone.")
    );
    assert_eq!(
        imported("locked.md", Err("permission denied".to_string())).err().as_deref(),
        Some("locked.md could not be read: permission denied")
    );
    let broken = imported("broken.docx", Ok(Some(b"not a zip".to_vec()))).expect_err("not Word");
    assert!(broken.starts_with("broken.docx could not be imported: "), "{broken}");
}

#[test]
fn an_import_reads_word_by_name_and_markdown_otherwise() {
    let doc = import_bytes("notes.md", b"# Hello\n\nworld\n").expect("markdown").doc;
    assert_eq!(crate::model::title_of(&doc), "Hello");
    let docx = include_bytes!("../testdata/sample.docx");
    let doc = import_bytes("Report.DOCX", docx).expect("word").doc;
    assert_eq!(crate::model::title_of(&doc), "A Real Heading");
}

#[test]
fn a_blank_document_nobody_saved_is_pristine_and_typed_or_saved_ones_are_not() {
    assert!(is_pristine(&DocumentModel::untitled("a".to_string())));
    assert!(!is_pristine(&saved("b", "# Words\n")));
    let typed = DocumentModel::from_doc(
        "c".to_string(),
        azul::widgets::RichTextDoc::create_from_markdown("typed\n"),
        String::new(),
    );
    assert!(!is_pristine(&typed));
}

#[test]
fn opening_a_document_replaces_the_untouched_blank_one() {
    let mut st = state();
    st.open.push(DocumentModel::untitled("blank".to_string()));
    assert!(show_document(&mut st, saved("a", "# Alpha\n")));
    assert_eq!(st.open.len(), 1, "no empty tab is left behind");
    assert_eq!(st.doc().map(|d| d.id.as_str()), Some("a"));
}

#[test]
fn a_blank_document_somebody_typed_in_stays_open() {
    let mut st = state();
    st.open.push(DocumentModel::from_doc(
        "typed".to_string(),
        azul::widgets::RichTextDoc::create_from_markdown("typed words\n"),
        String::new(),
    ));
    assert!(show_document(&mut st, saved("a", "# Alpha\n")));
    assert_eq!(st.open.len(), 2);
}

#[test]
fn a_new_document_opens_right_after_the_shown_one_and_takes_the_screen() {
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(saved("b", "# Beta\n"));
    st.active = 0;
    assert!(show_document(&mut st, saved("c", "# Gamma\n")));
    let ids: Vec<&str> = st.open.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, vec!["a", "c", "b"]);
    assert_eq!(st.active, 1);
    assert_eq!(st.screen, Screen::Editor);
    assert!(st.sheet_doc.is_none());
}

#[test]
fn a_document_that_is_open_already_is_shown_again_not_opened_twice() {
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(saved("b", "# Beta\n"));
    st.active = 0;
    assert!(show_document(&mut st, saved("b", "# Beta, read again\n")));
    assert_eq!(st.open.len(), 2);
    assert_eq!(st.active, 1);
    assert_eq!(st.open[1].title(), "Beta, read again");
}

#[test]
fn one_document_more_than_the_most_is_refused_with_a_notice_and_nothing_opens() {
    crate::l10n::in_english();
    let mut st = state();
    for i in 0..docs::MAX_OPEN_DOCS {
        assert!(show_document(&mut st, saved(&format!("d{i}"), &format!("# Document {i}\n"))));
    }
    assert_eq!(st.open.len(), docs::MAX_OPEN_DOCS);
    let shown = st.active;
    assert!(!show_document(&mut st, saved("extra", "# One too many\n")));
    assert_eq!(st.open.len(), docs::MAX_OPEN_DOCS);
    assert_eq!(st.active, shown, "the shown document stays shown");
    assert!(st.notice.contains(&docs::MAX_OPEN_DOCS.to_string()), "{}", st.notice);
}

#[test]
fn the_word_count_sentence_names_words_characters_and_pages() {
    crate::l10n::in_english();
    let doc = saved("a", "# Hi\n\nthere you\n");
    let said = word_count_notice(&doc);
    assert!(said.contains("3 words"), "{said}");
    assert!(said.contains("11 characters"), "{said}");
    assert!(said.contains("1 page"), "{said}");
}

#[test]
fn the_views_are_the_flow_and_the_page_layout() {
    // `Command::View` carries the layout; the flow is the default
    assert_eq!(View::default(), View::Flow);
    assert_ne!(Command::View(View::Flow), Command::View(View::Pages));
}

// a 3 MiB file works, and a Word file unpacks to several times its size: no more than the kit's cap (checked when the crate compiles)
const _: () = assert!(OPEN_CAP_BYTES >= 3 << 20);
const _: () = assert!(OPEN_CAP_BYTES <= azul_appkit::docs::MAX_OPEN_BYTES);

#[test]
fn a_file_above_the_cap_is_refused_with_a_sentence_that_names_both_sizes() {
    crate::l10n::in_english();
    let dir = std::env::temp_dir().join(format!("azwriter-cap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder");
    let big = dir.join("big.md");
    let file = std::fs::File::create(&big).expect("a file");
    // sparse: the file is as long as the cap and one byte, no data is written
    file.set_len(OPEN_CAP_BYTES + 1).expect("set the length");
    let said = azul_appkit::share::open_refusal_at(&big, OPEN_CAP_BYTES).expect("refused");
    assert!(said.contains("33 MiB") && said.contains("32 MiB"), "{said}");
    assert_eq!(azul_appkit::share::open_refusal_at(&dir.join("missing.md"), OPEN_CAP_BYTES), None, "the read itself says what is wrong");
    drop(file);
    std::fs::remove_file(&big).expect("the test's file");
    std::fs::remove_dir(&dir).expect("the test's folder");
}

#[test]
fn a_document_made_from_a_word_file_is_saved_as_that_file_until_it_changes() {
    crate::l10n::in_english();
    let bytes = include_bytes!("../e2e_files/marlow_review.docx").to_vec();
    let imported = crate::docx::from_docx_bytes(&bytes).expect("the file opens");
    assert_eq!(imported.original.as_deref(), Some(bytes.as_slice()), "a Word package is kept as it came");
    let mut model = DocumentModel::from_doc(String::from("d1"), imported.doc, String::new());
    model.docx_origin = imported.original.map(|original| crate::model::DocxOrigin { bytes: std::sync::Arc::new(original), doc: model.doc().clone() });
    let (same, how) = word_file(&model).expect("saved");
    assert_eq!((same, how), (bytes.clone(), Word::Same), "unchanged: the file it came from");
    // another document: written from the document
    let mut edited = model.clone();
    edited.editor.doc = azul::widgets::RichTextDoc::create_from_markdown(String::from("# Another\n"));
    let (written, how) = word_file(&edited).expect("saved");
    assert_eq!(how, Word::Rewritten);
    assert_ne!(written, bytes);
    assert!(written.starts_with(b"PK"));
}

#[test]
fn a_typed_change_of_text_is_made_in_the_word_file_and_nothing_else_of_it_changes() {
    crate::l10n::in_english();
    let bytes = include_bytes!("../e2e_files/marlow_review.docx").to_vec();
    let imported = crate::docx::from_docx_bytes(&bytes).expect("the file opens");
    let mut model = DocumentModel::from_doc(String::from("d1"), imported.doc, String::new());
    model.docx_origin = imported.original.map(|original| crate::model::DocxOrigin { bytes: std::sync::Arc::new(original), doc: model.doc().clone() });
    // type a word at the end of the first run of the first block that has text
    let mut edited = model.clone();
    let run = edited.editor.doc.blocks.iter_mut().find_map(|b| b.runs.iter_mut().next().filter(|r| !r.text.as_str().is_empty())).expect("a block with text");
    let text = format!("{} extra", run.text.as_str());
    run.text = text.into();
    let (patched, how) = word_file(&edited).expect("saved");
    assert_eq!(how, Word::Patched, "a typed change is a patch");
    let cmp = azoffice::patch::compare(&bytes, &patched).expect("both are packages");
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    assert!(cmp.missing.is_empty() && cmp.new.is_empty());
    let back = crate::docx::from_docx_bytes(&patched).expect("the patched file opens");
    assert!(back.doc.blocks.as_slice().iter().any(|b| b.get_text().as_str().contains(" extra")));
}
