//! What the opening of a Word file decides, without a window: what the first page is, the rule for edits, the replace rule, the line of
//! the status bar. The jobs themselves run on threads of the window and are shown by `e2e/writer_open_*.json`.

use azoffice::docx::{write, Block, Document, Kind as WordKind, Run};
use azul::widgets::RichTextCommand;
use azul_appkit::job::Board;

use super::*;
use crate::app::View;

/// A Word file of `paragraphs` paragraphs, a heading of level 1 first and one of level 2 before every hundredth.
fn word_file(paragraphs: usize) -> Vec<u8> {
    let mut blocks = vec![Block::new(WordKind::Heading(1), vec![Run::plain("Part one")])];
    for i in 0..paragraphs {
        if i % 100 == 50 {
            blocks.push(Block::new(WordKind::Heading(2), vec![Run::plain(&format!("Section {i}"))]));
        }
        blocks.push(Block::paragraph(&format!("Paragraph {i}: the quick brown fox jumps over the lazy dog.")));
    }
    write(&Document { title: "Long".into(), blocks, ..Document::default() }).unwrap()
}

fn state() -> AppState {
    AppState::new(RefAny::new(()), std::path::PathBuf::from("data"), false)
}

#[test]
fn the_first_page_is_a_screen_of_blocks_and_not_the_file() {
    let _words = crate::l10n::in_english();
    let bytes = word_file(2_000);
    let peek = first_page(&bytes).expect("a first page");
    assert_eq!(peek.read.document.blocks.len(), EASY_BLOCKS);
    assert!(peek.more, "the file has more blocks than the page holds");
    assert!(first_page(&bytes[..bytes.len() / 2]).is_none(), "a file that is cut off has no first page, and the whole file's job says why");
    assert!(first_page(b"not a zip").is_none());
}

#[test]
fn a_small_file_opens_in_one_job_and_a_big_one_gets_a_first_page() {
    let _words = crate::l10n::in_english();
    assert!(!wants_first_page(0));
    assert!(!wants_first_page(EASY_FROM_BYTES - 1));
    assert!(wants_first_page(EASY_FROM_BYTES));
    assert!(wants_first_page(50 << 20));
}

#[test]
fn the_outline_of_the_first_page_is_the_headings_of_its_blocks() {
    let _words = crate::l10n::in_english();
    let bytes = word_file(2_000);
    let peek = first_page(&bytes).expect("a first page");
    let (doc, _) = office::from_office(&peek.read.document);
    let outline = crate::nav::outline(&doc, "Untitled");
    let neutral = docx_peek::outline(&peek.read);
    assert_eq!(outline.rows.len(), neutral.len());
    assert!(neutral.len() >= 2, "the first heading and the one at paragraph 50: {neutral:?}");
    assert_eq!(outline.rows[0].text, "Part one");
    assert_eq!(outline.rows[0].block, 0);
    assert_eq!(outline.rows[0].depth, 0);
    assert_eq!(outline.rows[1].depth, 1, "a heading of level 2 stands one deeper");
    assert_eq!(outline.hidden, 0);
}

#[test]
fn the_first_page_is_wanted_only_while_the_whole_file_is_still_pending() {
    let _words = crate::l10n::in_english();
    assert!(first_page_is_wanted(true, false, false));
    assert!(!first_page_is_wanted(false, false, false), "the whole file got there first");
    assert!(!first_page_is_wanted(false, true, false), "its blocks are being made");
    assert!(!first_page_is_wanted(true, false, true), "a first page is shown already");
}

#[test]
fn the_caret_stays_in_its_block_when_the_whole_file_replaces_the_page() {
    let _words = crate::l10n::in_english();
    assert_eq!(kept_caret((5, 3), 100), (5, 3));
    assert_eq!(kept_caret((0, 0), 1), (0, 0));
    assert_eq!(kept_caret((99, 7), 100), (99, 7));
    assert_eq!(kept_caret((100, 7), 100), (0, 0), "a block the file does not have: the start");
}

#[test]
fn the_blocks_of_the_whole_file_are_made_in_slices_and_are_the_blocks_of_the_one_go() {
    let _words = crate::l10n::in_english();
    let bytes = Arc::new(word_file(1_500));
    let HardDone { read, original, legacy } = whole_file(&bytes, &Token::free()).expect("the whole file");
    assert!(original.is_some_and(|file| Arc::ptr_eq(&file, &bytes)), "a Word package is kept as it came, not copied");
    assert!(!legacy);
    let (all_at_once, _) = office::from_office(&read.document);
    let total = read.document.blocks.len();
    let mut mapping = Mapping::new(None, Token::free(), read);
    assert_eq!(mapping.progress(), (0, total));
    let mut slices = 0;
    // a budget of nothing still makes a few blocks: the slices end
    while !mapping.place_some(Duration::ZERO) {
        slices += 1;
        assert!(slices < total, "every slice makes blocks");
    }
    assert!(slices > 10, "{total} blocks in {slices} slices");
    assert_eq!(mapping.progress(), (total, total));
    assert_eq!(office::doc_of_blocks(mapping.blocks), all_at_once);
}

#[test]
fn a_page_that_is_not_the_whole_file_is_read_only_clean_and_not_saved() {
    let _words = crate::l10n::in_english();
    let mut page = DocumentModel::from_doc(
        "page".into(),
        azul::widgets::RichTextDoc::create_from_markdown("# Part one\n\ntext\n"),
        String::new(),
    );
    assert!(!page.is_read_only());
    assert!(page.is_dirty(), "an imported document has changes until it is written");
    page.opening = Some(1);
    assert!(page.is_read_only());
    assert!(!page.is_dirty(), "a part of a file is no change: the close question does not ask about it");
    let mut st = state();
    st.open.push(page);
    assert!(!st.any_dirty());
}

#[test]
fn the_commands_that_change_or_write_the_document_wait_for_the_whole_file() {
    let _words = crate::l10n::in_english();
    for cmd in [
        Command::Rich(RichTextCommand::Undo),
        Command::Save,
        Command::ExportPdf,
        Command::ExportMarkdown,
        Command::ExportWord,
        Command::SaveCopyWord,
        Command::ExportOf(0, crate::app::Export::Pdf),
        Command::DeleteDocument,
        Command::DeleteConfirmed,
        // a jump by page or heading asks the pages of the whole file: while it opens, the answer is the notice that says why
        Command::Jump(String::from("p3")),
    ] {
        assert!(needs_whole_document(&cmd), "{cmd:?}");
    }
    for cmd in [
        Command::Zoom(10),
        Command::View(View::Pages),
        Command::WordCount,
        Command::NewDocument,
        Command::CloseDocument,
        Command::Switch(0),
        Command::RibbonTab(1),
        Command::About,
    ] {
        assert!(!needs_whole_document(&cmd), "{cmd:?}");
    }
}

#[test]
fn the_status_line_says_what_is_opened_and_how_far_it_is() {
    let _words = crate::l10n::in_english();
    let board = Board::default();
    let (_job, token) = board.start(VERB, "big_50k.docx", None);
    let line = board.line().expect("a job");
    assert_eq!(job_ui::text(&line), "Opening big_50k.docx");
    token.progress(0.25, PLACING);
    let line = board.line().expect("a job");
    assert_eq!(job_ui::text(&line), "Opening big_50k.docx - Placing the text 25 %");
    assert!(line.can_cancel, "an opening can be cancelled");
}

#[test]
fn a_file_that_is_no_word_file_fails_with_the_plain_sentence_and_a_cancelled_job_stops() {
    let _words = crate::l10n::in_english();
    match whole_file(&Arc::new(b"plain text".to_vec()), &Token::free()) {
        Err(Failure::Said(text)) => assert_eq!(t_text(&text), "This is not an Office file."),
        other => panic!("{:?}", other.map(|_| ())),
    }
    let board = Board::default();
    let (job, token) = board.start(VERB, "x.docx", None);
    assert!(board.cancel(job));
    match whole_file(&Arc::new(word_file(10)), &token) {
        Err(failure) => assert_eq!(failure, Failure::Stopped(Stop::Cancelled)),
        Ok(_) => panic!("a cancelled job does not read the file"),
    }
}

#[test]
fn closing_the_first_page_cancels_its_opening_and_the_page_goes() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    let board = st.board.clone();
    let (easy, _) = board.start(VERB, "big.docx", None);
    let (hard, _) = board.start(VERB, "big.docx", None);
    let mut page = DocumentModel::from_doc("page".into(), azul::widgets::RichTextDoc::create_from_markdown("first\n"), String::new());
    page.opening = Some(1);
    st.open.push(DocumentModel::untitled("other".into()));
    st.open.push(page);
    st.active = 1;
    st.opening.push(Opening { id: 1, name: "big.docx".into(), doc_id: "page".into(), easy: Some(easy), hard: Some(hard), shown: true, mapping: None });
    assert!(!cancel_document(&mut st, "nobody"), "no opening for a document that is not a first page");
    assert!(cancel_document(&mut st, "page"));
    assert!(st.opening.is_empty());
    assert_eq!(st.open.len(), 1, "the first page is gone");
    assert_eq!(st.open[0].id, "other");
    assert_eq!(st.active, 0);
    assert_eq!(st.board.running(), 0, "both jobs are cancelled");
    assert_eq!(st.board.detached(), 2, "their threads run on until they end, and nobody waits for them");
}

/// `e2e_files/marlow_review.docx`, protected with the password `open-sesame` (Office's own form, so the test reads what Word writes).
const LOCKED: &[u8] = include_bytes!("../e2e_files/locked.docx");
const PASSWORD: &str = "open-sesame";

#[test]
fn a_protected_file_is_a_question_and_the_right_password_opens_it() {
    let _words = crate::l10n::in_english();
    let bytes = Arc::new(LOCKED.to_vec());
    match whole_file_with(&bytes, None, &Token::free()) {
        Ok(Whole::Asks { refusal, bytes: back }) => {
            assert_eq!(refusal, Refusal::Encrypted);
            assert_eq!(back.len(), LOCKED.len(), "the file comes back, so the disk is not read twice");
        }
        _ => panic!("a protected file is a question"),
    }
    match whole_file_with(&bytes, Some("not-it"), &Token::free()) {
        Ok(Whole::Asks { refusal, .. }) => assert_eq!(refusal, Refusal::WrongPassword),
        _ => panic!("a wrong password asks again"),
    }
    match whole_file_with(&bytes, Some(PASSWORD), &Token::free()) {
        Ok(Whole::Read { done, .. }) => {
            assert!(!done.read.document.blocks.is_empty());
            let package = done.original.expect("the package that was in the file is kept: changes are made in it");
            assert!(package.starts_with(b"PK") && package.as_slice() != LOCKED);
        }
        _ => panic!("the right password opens the file"),
    }
    // without the password the plain entry still says a sentence, never a panic
    match whole_file(&bytes, &Token::free()) {
        Err(Failure::Said(text)) => assert!(t_text(&text).contains("protected with a password"), "{}", t_text(&text)),
        other => panic!("{:?}", other.map(|_| ())),
    }
    // a file that is damaged is a failure with its sentence, not a question
    assert!(matches!(whole_file_with(&Arc::new(b"plain text".to_vec()), None, &Token::free()), Err(Failure::Said(_))));
}

#[test]
fn only_a_protected_file_is_a_question() {
    assert!(asks_for_a_password(&Refusal::Encrypted));
    assert!(asks_for_a_password(&Refusal::WrongPassword));
    for other in [Refusal::NotAZip, Refusal::Unreadable("x".into()), Refusal::Unsupported { what: "a thing".into() }] {
        assert!(!asks_for_a_password(&other), "{other:?}");
    }
}

#[test]
fn the_question_is_asked_once_and_a_second_protected_file_says_to_answer_the_first() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    ask_for_password(&mut st, &Refusal::Encrypted, "one.docx".into(), Arc::new(vec![1]));
    let ask = st.password_ask.as_ref().expect("the dialog is open");
    assert_eq!((ask.name(), ask.is_wrong()), ("one.docx", false));
    ask_for_password(&mut st, &Refusal::Encrypted, "two.docx".into(), Arc::new(vec![2]));
    assert_eq!(st.password_ask.as_ref().map(PasswordAsk::name), Some("one.docx"), "the first question stays");
    assert_eq!(st.notice, "two.docx is protected with a password too. Answer the question about the other file first, then open this one again.");
    st.password_ask = None;
    ask_for_password(&mut st, &Refusal::WrongPassword, "one.docx".into(), Arc::new(vec![1]));
    assert!(st.password_ask.as_ref().is_some_and(PasswordAsk::is_wrong), "a wrong password asks again, with its note");
    st.password_ask = None;
    ask_for_password(&mut st, &Refusal::NotAZip, "one.docx".into(), Arc::new(vec![1]));
    assert!(st.password_ask.is_none(), "a refusal that is no question opens no dialog");
}

#[test]
fn a_file_whose_end_is_missing_opens_with_the_parts_that_are_whole_and_says_so() {
    let _words = crate::l10n::in_english();
    let bytes = word_file(30);
    // the list of the parts at the end of the zip is cut: every part itself is whole
    let cut = Arc::new(bytes[..bytes.len() - 30].to_vec());
    let Ok(Whole::Read { done, recovered }) = whole_file_with(&cut, None, &Token::free()) else {
        panic!("a file with its end missing opens");
    };
    assert!(recovered);
    assert!(done.original.is_none(), "a damaged file is not kept as the file a save gives back");
    assert!(!done.legacy);
    assert!(!done.read.document.blocks.is_empty());
    let note = azul_appkit::office::origin_note(Mapping::new(None, Token::free(), done.read).recovered(recovered).origin());
    assert_eq!(note, Some(azul_appkit::office::recovered_note()));
    // a whole file is no recovery, and says nothing
    let Ok(Whole::Read { done, recovered }) = whole_file_with(&Arc::new(bytes), None, &Token::free()) else {
        panic!("a whole file opens");
    };
    assert!(!recovered && done.original.is_some());
    assert_eq!(azul_appkit::office::origin_note(Mapping::new(None, Token::free(), done.read).recovered(recovered).origin()), None);
}


const MEMO_ODT: &[u8] = include_bytes!("../e2e_files/memo.odt");

#[test]
fn an_opendocument_text_file_opens_as_a_word_document_and_says_it_was_converted() {
    let _words = crate::l10n::in_english();
    let Ok(Whole::Read { done, recovered }) = whole_file_with(&Arc::new(MEMO_ODT.to_vec()), None, &Token::free()) else {
        panic!("an OpenDocument text file opens");
    };
    assert!(!recovered);
    assert!(done.legacy, "it was written again as a Word package");
    assert!(done.original.is_none(), "a save writes the converted document, not the file the person has");
    let texts: Vec<String> = done.read.document.blocks.iter().map(Block::text).collect();
    assert!(texts.iter().any(|t| t == "Harbour memo"), "{texts:?}");
    assert!(texts.iter().any(|t| t.contains("The ferry timetable changes on 1 March")), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Evening crossing"), "{texts:?}");
    let note = azul_appkit::office::origin_note(Mapping::new(None, Token::free(), done.read).of_file(None, true).origin());
    assert_eq!(note, Some(azul_appkit::office::legacy_note()));
}

#[test]
fn the_extensions_the_app_takes_include_the_opendocument_text_files() {
    let _words = crate::l10n::in_english();
    for name in ["memo.odt", "Memo.ODT", "form.ott"] {
        assert!(crate::commands::is_word(name, b"text"), "{name}");
    }
    assert!(!crate::commands::is_word("sheet.ods", b"text"));
    assert!(crate::commands::import_bytes("memo.odt", MEMO_ODT).is_ok(), "the whole file opens on the calling thread too");
}

#[test]
fn the_page_that_leaves_the_screen_takes_what_was_typed_for_it_along() {
    let mut st = state();
    for id in ["a", "b"] {
        let mut doc = crate::model::DocumentModel::from_markdown(id.to_string(), &format!("# {id}\n"));
        doc.saved = doc.markdown();
        assert!(crate::commands::show_document(&mut st, doc));
    }
    st.title_draft = Some(String::from("Draft B"));
    st.jump_draft = Some(String::from("p3"));
    remove_page(&mut st, "b");
    assert_eq!((st.title_draft.clone(), st.jump_draft.clone()), (None, None), "the neighbour is shown: the drafts were not its");
}
