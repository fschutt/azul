//! What the writing of a Word file decides, without a window. The thread and the dialog are shown by the app's own runs.

use azoffice::{docx_read, package::STANDARD};
use azul_appkit::job::Board;

use super::*;

fn word() -> w::Document {
    w::Document {
        title: "Report".into(),
        blocks: vec![w::Block::new(w::Kind::Heading(1), vec![w::Run::plain("Report")]), w::Block::paragraph("The text of the report.")],
        ..w::Document::default()
    }
}

#[test]
fn a_copy_is_packed_on_the_thread_and_comes_back_as_the_bytes_of_a_word_file() {
    let _words = crate::l10n::in_english();
    let goes = Goes::Copy { name: "Report.docx".into() };
    match write_word(Plan::written(word()), goes, std::path::Path::new("."), &Token::free()).unwrap() {
        Written::Packed { name, bytes, note } => {
            assert_eq!(name, "Report.docx");
            assert_eq!(note.sentence(), None, "a document made here came from no file");
            let read = docx_read::read(&bytes, &STANDARD).expect("a Word file");
            let texts: Vec<String> = read.document.blocks.iter().map(w::Block::text).collect();
            assert_eq!(texts, vec!["Report".to_string(), "The text of the report.".to_string()]);
        }
        other @ Written::Exported { .. } => panic!("{other:?}"),
    }
}

#[test]
fn a_job_that_was_cancelled_writes_nothing() {
    let _words = crate::l10n::in_english();
    let board = Board::default();
    let (job, token) = board.start("kit-job-exporting", "Report.docx", None);
    assert!(board.cancel(job));
    let goes = Goes::Export { key: "writer/exports/Report.docx".into() };
    let outcome = write_word(Plan::written(word()), goes, std::path::Path::new("."), &token);
    assert_eq!(outcome.unwrap_err(), Failure::Stopped(Stop::Cancelled));
}

#[test]
fn the_status_line_names_the_file_the_job_writes() {
    let _words = crate::l10n::in_english();
    assert_eq!(Goes::Export { key: "writer/exports/My Report.docx".into() }.subject(), "My Report.docx");
    assert_eq!(Goes::Copy { name: "Report.docx".into() }.subject(), "Report.docx");
}

#[test]
fn only_the_jobs_of_exports_are_told_of_a_stop() {
    let _words = crate::l10n::in_english();
    let st_board = Board::default();
    let (job, _) = st_board.start("kit-job-exporting", "Report.docx", None);
    let (other, _) = st_board.start("kit-job-opening", "big.docx", None);
    let mut st = AppState::new(RefAny::new(()), std::path::PathBuf::from("data"), false);
    st.exporting.push(job);
    assert!(stopped(&mut st, job, Stop::Cancelled));
    assert!(!stopped(&mut st, other, Stop::Cancelled), "the job of an opening is the opening's");
}

#[test]
fn a_document_made_from_a_word_file_is_saved_as_that_file_until_it_changes() {
    let _words = crate::l10n::in_english();
    let bytes = include_bytes!("../e2e_files/marlow_review.docx").to_vec();
    let imported = crate::docx::from_docx_bytes(&bytes).expect("the file opens");
    assert_eq!(imported.original.as_deref(), Some(bytes.as_slice()), "a Word package is kept as it came");
    let mut model = DocumentModel::from_doc(String::from("d1"), imported.doc, String::new());
    model.docx_origin = imported.original.map(|original| crate::model::DocxOrigin { bytes: std::sync::Arc::new(original), doc: Some(model.doc().clone()) });
    let same = plan(&model).pack(&Token::free()).expect("saved");
    assert_eq!((same.bytes, same.how), (bytes.clone(), Word::Same), "unchanged: the file it came from");
    // every word of it replaced: still the package of the file, with its styles and its picture
    let mut edited = model.clone();
    edited.editor.doc = azul::widgets::RichTextDoc::create_from_markdown(String::from("# Another\n"));
    let written = plan(&edited).pack(&Token::free()).expect("saved");
    assert_eq!(written.how, Word::Patched);
    let cmp = azoffice::patch::compare(&bytes, &written.bytes).expect("both are packages");
    assert!(cmp.missing.is_empty(), "{cmp:?}");
    let back = crate::docx::from_docx_bytes(&written.bytes).expect("it opens");
    assert_eq!(texts_of(&back.doc), ["Another"]);
}

#[test]
fn a_typed_change_of_text_is_made_in_the_word_file_and_nothing_else_of_it_changes() {
    let _words = crate::l10n::in_english();
    let bytes = include_bytes!("../e2e_files/marlow_review.docx").to_vec();
    let imported = crate::docx::from_docx_bytes(&bytes).expect("the file opens");
    let mut model = DocumentModel::from_doc(String::from("d1"), imported.doc, String::new());
    model.docx_origin = imported.original.map(|original| crate::model::DocxOrigin { bytes: std::sync::Arc::new(original), doc: Some(model.doc().clone()) });
    // type a word at the end of the first run of the first block that has text
    let mut edited = model.clone();
    let run = edited.editor.doc.blocks.iter_mut().find_map(|b| b.runs.iter_mut().next().filter(|r| !r.text.as_str().is_empty())).expect("a block with text");
    let text = format!("{} extra", run.text.as_str());
    run.text = text.into();
    let Packed { bytes: patched, how, lost, .. } = plan(&edited).pack(&Token::free()).expect("saved");
    assert!(lost.is_empty(), "{lost:?}");
    assert_eq!(how, Word::Patched, "a typed change is a patch");
    let cmp = azoffice::patch::compare(&bytes, &patched).expect("both are packages");
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    assert!(cmp.missing.is_empty() && cmp.new.is_empty());
    let back = crate::docx::from_docx_bytes(&patched).expect("the patched file opens");
    assert!(back.doc.blocks.as_slice().iter().any(|b| b.get_text().as_str().contains(" extra")));
}

#[test]
fn the_person_is_told_what_the_new_file_has_less_and_nothing_when_it_has_all() {
    let _words = crate::l10n::in_english();
    let (_, mut model) = marlow();
    let blocks: Vec<_> = blocks_of(&model).into_iter().filter(|b| !matches!(b.kind, azul::widgets::RichBlockKind::Image(_))).collect();
    assert!(blocks.len() < blocks_of(&model).len(), "the review has a picture");
    model.editor.doc = azul::widgets::RichTextDoc::create_from_blocks(azul::vec::RichBlockVec::from_vec(blocks));
    match write_word(plan(&model), Goes::Copy { name: "Marlow.docx".into() }, std::path::Path::new("."), &Token::free()).unwrap() {
        Written::Packed { note, .. } => assert_eq!(note.behind(String::from("Saved.")), "Saved. Not kept from this file: 1 picture."),
        other @ Written::Exported { .. } => panic!("{other:?}"),
    }
    assert_eq!(Note::default().behind(String::from("Saved.")), "Saved.");
    // a document whose Word file is not here says so, whatever it is written from
    let mut alone = DocumentModel::from_markdown(String::from("d2"), "# Report\n");
    alone.docx_missing = true;
    match write_word(plan(&alone), Goes::Copy { name: "Report.docx".into() }, std::path::Path::new("."), &Token::free()).unwrap() {
        Written::Packed { note, .. } => assert!(note.sentence().is_some_and(|s| s.contains("not on this device"))),
        other @ Written::Exported { .. } => panic!("{other:?}"),
    }
}

#[test]
fn two_exports_of_one_title_are_two_files() {
    let _words = crate::l10n::in_english();
    let root = std::env::temp_dir().join(format!("azwriter-exports-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("a folder");
    let export = |text: &str| {
        let word = w::Document { blocks: vec![w::Block::paragraph(text)], ..w::Document::default() };
        match write_word(Plan::written(word), Goes::Export { key: "writer/exports/Report.docx".into() }, &root, &Token::free()).expect("written") {
            Written::Exported { key, .. } => key,
            other @ Written::Packed { .. } => panic!("{other:?}"),
        }
    };
    assert_eq!(export("one"), "writer/exports/Report.docx");
    assert_eq!(export("two"), "writer/exports/Report (2).docx");
    assert_eq!(named("writer/exports/Report.docx", "docm"), "writer/exports/Report.docm");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_document_opened_another_day_still_changes_its_word_file() {
    let _words = crate::l10n::in_english();
    let (bytes, model) = marlow();
    // what is kept in the data folder: the document and, beside it, the file and the document as it was imported
    let origin = model.docx_origin.as_ref().expect("the file");
    let (saved, imported) = (model.markdown(), origin.doc.as_ref().expect("the document").to_markdown().as_str().to_string());
    let mut again = DocumentModel::from_markdown(String::from("d1"), &saved);
    again.docx_origin = Some(crate::model::DocxOrigin { bytes: Arc::clone(&origin.bytes), doc: Some(azul::widgets::RichTextDoc::create_from_markdown(imported)) });
    assert_eq!(plan(&again).pack(&Token::free()).expect("saved").how, Word::Same, "nothing was changed");
    let mut blocks = blocks_of(&again);
    let at = blocks.iter().position(|b| matches!(b.kind, azul::widgets::RichBlockKind::Paragraph) && b.runs.as_slice().len() == 1).expect("a paragraph");
    let run = blocks[at].runs.iter_mut().next().expect("a run");
    run.text = format!("{} Typed the day after.", run.text.as_str()).into();
    again.editor.doc = azul::widgets::RichTextDoc::create_from_blocks(azul::vec::RichBlockVec::from_vec(blocks));
    let packed = plan(&again).pack(&Token::free()).expect("saved");
    assert_eq!(packed.how, Word::Patched);
    assert!(packed.lost.is_empty(), "{:?}", packed.lost);
    let cmp = azoffice::patch::compare(&bytes, &packed.bytes).expect("both are packages");
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    // only the Word file has arrived from the other device: it is read again
    if let Some(origin) = &mut again.docx_origin {
        origin.doc = None;
    }
    let packed = plan(&again).pack(&Token::free()).expect("saved");
    assert_eq!(packed.how, Word::Patched);
    let back = crate::docx::from_docx_bytes(&packed.bytes).expect("it opens");
    assert!(texts_of(&back.doc).iter().any(|t| t.contains("Typed the day after.")));
}

/// The model of the Marlow review as the app has it after opening it.
fn marlow() -> (Vec<u8>, DocumentModel) {
    let bytes = include_bytes!("../e2e_files/marlow_review.docx").to_vec();
    let imported = crate::docx::from_docx_bytes(&bytes).expect("the file opens");
    let mut model = DocumentModel::from_doc(String::from("d1"), imported.doc, String::new());
    model.docx_origin = imported.original.map(|original| crate::model::DocxOrigin { bytes: Arc::new(original), doc: Some(model.doc().clone()) });
    (bytes, model)
}

fn blocks_of(model: &DocumentModel) -> Vec<azul::widgets::RichBlock> {
    model.doc().blocks.as_slice().to_vec()
}

fn texts_of(doc: &azul::widgets::RichTextDoc) -> Vec<String> {
    doc.blocks.as_slice().iter().map(|b| b.get_text().as_str().to_string()).collect()
}

#[test]
fn enter_at_the_end_of_a_list_item_adds_an_item_to_the_file_and_nothing_else_of_it_changes() {
    let _words = crate::l10n::in_english();
    use azul::{vec::{RichBlockVec, RichRunVec}, widgets::{RichBlockKind, RichRun, RichTextDoc}};
    let (bytes, model) = marlow();
    let mut blocks = blocks_of(&model);
    let at = blocks.iter().position(|b| matches!(b.kind, RichBlockKind::Bullet(_))).expect("the review has a list");
    let mut item = blocks[at].clone();
    item.runs = RichRunVec::from_vec(vec![RichRun::plain("A brand new item")]);
    blocks.insert(at + 1, item);
    let mut edited = model.clone();
    edited.editor.doc = RichTextDoc::create_from_blocks(RichBlockVec::from_vec(blocks));
    let Packed { bytes: patched, how, lost, .. } = plan(&edited).pack(&Token::free()).expect("saved");
    assert!(lost.is_empty(), "{lost:?}");
    assert_eq!(how, Word::Patched, "a new paragraph is a patch");
    let cmp = azoffice::patch::compare(&bytes, &patched).expect("both are packages");
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()], "the styles, the numbering and the picture are the file's own");
    assert!(cmp.missing.is_empty() && cmp.new.is_empty());
    let back = crate::docx::from_docx_bytes(&patched).expect("the patched file opens");
    assert_eq!(back.doc.blocks.as_slice()[at + 1].kind, model.doc().blocks.as_slice()[at].kind, "the new item is an item of the same list");
    assert_eq!(texts_of(&back.doc), texts_of(edited.doc()));
}

#[test]
fn a_deleted_paragraph_is_gone_from_the_file_and_the_others_are_as_they_were() {
    let _words = crate::l10n::in_english();
    use azul::{vec::RichBlockVec, widgets::{RichBlockKind, RichTextDoc}};
    let (bytes, model) = marlow();
    let mut blocks = blocks_of(&model);
    let at = blocks.iter().rposition(|b| matches!(b.kind, RichBlockKind::Bullet(_))).expect("the review has a list");
    blocks.remove(at);
    let mut edited = model.clone();
    edited.editor.doc = RichTextDoc::create_from_blocks(RichBlockVec::from_vec(blocks));
    let Packed { bytes: patched, how, lost, .. } = plan(&edited).pack(&Token::free()).expect("saved");
    assert!(lost.is_empty(), "{lost:?}");
    assert_eq!(how, Word::Patched);
    let cmp = azoffice::patch::compare(&bytes, &patched).expect("both are packages");
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    let back = crate::docx::from_docx_bytes(&patched).expect("the patched file opens");
    assert_eq!(texts_of(&back.doc), texts_of(edited.doc()));
}

#[test]
fn a_word_made_bold_is_written_into_the_run_it_is_in() {
    let _words = crate::l10n::in_english();
    use azul::{vec::{RichBlockVec, RichRunVec}, widgets::{RichRun, RichTextDoc}};
    let (bytes, model) = marlow();
    let mut blocks = blocks_of(&model);
    // the first block with one plain run of some length: its first word becomes bold
    let at = blocks.iter().position(|b| b.runs.as_slice().len() == 1 && b.runs.as_slice()[0].text.as_str().contains(' ') && !b.runs.as_slice()[0].formats.bold && b.runs.as_slice()[0].link.is_none()).expect("a block of one run");
    let run = blocks[at].runs.as_slice()[0].clone();
    let text = run.text.as_str().to_string();
    let (first, rest) = text.split_once(' ').expect("a space");
    let mut bold = RichRun { text: first.into(), ..run.clone() };
    bold.formats.bold = true;
    let tail = RichRun { text: format!(" {rest}").into(), ..run };
    blocks[at].runs = RichRunVec::from_vec(vec![bold, tail]);
    let mut edited = model.clone();
    edited.editor.doc = RichTextDoc::create_from_blocks(RichBlockVec::from_vec(blocks));
    let Packed { bytes: patched, how, lost, .. } = plan(&edited).pack(&Token::free()).expect("saved");
    assert!(lost.is_empty(), "{lost:?}");
    assert_eq!(how, Word::Patched, "a format is a patch");
    let cmp = azoffice::patch::compare(&bytes, &patched).expect("both are packages");
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    let back = crate::docx::from_docx_bytes(&patched).expect("the patched file opens");
    let runs = back.doc.blocks.as_slice()[at].runs.as_slice();
    assert!(runs[0].formats.bold && runs[0].text.as_str() == first, "{runs:?}");
    assert_eq!(texts_of(&back.doc), texts_of(edited.doc()));
}

#[test]
fn text_put_before_a_link_leaves_the_link_and_the_rest_of_the_file() {
    let _words = crate::l10n::in_english();
    use azul::{vec::{RichBlockVec, RichRunVec}, widgets::{RichRun, RichTextDoc}};
    let (bytes, model) = marlow();
    let mut blocks = blocks_of(&model);
    let at = blocks.iter().position(|b| b.runs.as_slice().iter().any(|r| r.link.is_some())).expect("the review has a link");
    let mut runs = blocks[at].runs.as_slice().to_vec();
    let mut prefix = RichRun::plain("Look: ");
    prefix.formats.bold = true;
    runs.insert(0, prefix);
    blocks[at].runs = RichRunVec::from_vec(runs);
    let mut edited = model.clone();
    edited.editor.doc = RichTextDoc::create_from_blocks(RichBlockVec::from_vec(blocks));
    let packed = plan(&edited).pack(&Token::free()).expect("saved");
    assert_eq!(packed.how, Word::Patched);
    let cmp = azoffice::patch::compare(&bytes, &packed.bytes).expect("both are packages");
    assert_eq!(cmp.changed, vec!["word/document.xml".to_string()]);
    let back = crate::docx::from_docx_bytes(&packed.bytes).expect("the file opens");
    let runs = back.doc.blocks.as_slice()[at].runs.as_slice().to_vec();
    assert!(runs[0].formats.bold && runs[0].text.as_str() == "Look: " && runs.iter().any(|r| r.link.is_some()), "{runs:?}");
}
