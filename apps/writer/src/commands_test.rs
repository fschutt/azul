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
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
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
fn the_command_collaboration_switches_it_for_the_shown_document_and_says_the_sync_kit_is_not_there() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(saved("b", "# Beta\n"));
    st.active = 1;
    assert_eq!(toggle_collab(&mut st), Update::RefreshDom);
    assert!(!st.open[0].collab && st.open[1].collab, "only the shown document");
    assert!(st.notice.contains("sync kit"), "the status says why nothing is connected: {}", st.notice);
    assert_eq!(toggle_collab(&mut st), Update::RefreshDom);
    assert!(!st.open[1].collab, "the same command switches it off again");
    assert!(st.notice.is_empty());
}

#[test]
fn the_command_collaboration_with_no_document_open_does_nothing() {
    let mut st = state();
    st.open.clear();
    assert_eq!(toggle_collab(&mut st), Update::DoNothing);
}

#[test]
fn what_is_typed_in_the_title_line_or_the_first_line_stays_with_its_document() {
    let mut st = state();
    assert!(show_document(&mut st, saved("a", "# Alpha\n")));
    assert!(show_document(&mut st, saved("b", "# Beta\n")));
    // a draft typed for the shown document and not yet taken
    st.title_draft = Some(String::from("Draft B"));
    st.jump_draft = Some(String::from("p3"));
    // another document takes the screen: the draft is not its
    assert!(show_document(&mut st, saved("c", "# Gamma\n")));
    assert_eq!((st.title_draft.clone(), st.jump_draft.clone()), (None, None), "a new document");
    st.title_draft = Some(String::from("Draft C"));
    assert!(show_document(&mut st, saved("a", "# Alpha, read again\n")));
    assert_eq!(st.title_draft, None, "a document that was open and is shown again");
}

#[test]
fn a_text_file_is_read_in_the_encoding_it_was_written_in() {
    assert_eq!(text_of("# Größe\n".as_bytes()), "# Größe\n");
    assert_eq!(text_of(b"\xEF\xBB\xBF# Title\n"), "# Title\n", "the mark of a Windows editor is no text");
    assert_eq!(text_of(b"Gr\xF6\xDFe 5 \x80"), "Größe 5 \u{20ac}", "an old Western file");
    assert_eq!(text_of(b"\xFF\xFEh\x00i\x00"), "hi");
    assert_eq!(text_of(b"\xFE\xFF\x00h\x00i"), "hi");
    assert_eq!(text_of(b""), "");
    let doc = import_bytes("notes.md", b"\xEF\xBB\xBF# Hello\n\nworld\n").expect("markdown").doc;
    assert_eq!(crate::model::title_of(&doc), "Hello");
}
