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
    crate::l10n::in_english();
    let bytes = word_file(2_000);
    let peek = first_page(&bytes).expect("a first page");
    assert_eq!(peek.read.document.blocks.len(), EASY_BLOCKS);
    assert!(peek.more, "the file has more blocks than the page holds");
    assert!(first_page(&bytes[..bytes.len() / 2]).is_none(), "a file that is cut off has no first page, and the whole file's job says why");
    assert!(first_page(b"not a zip").is_none());
}

#[test]
fn a_small_file_opens_in_one_job_and_a_big_one_gets_a_first_page() {
    crate::l10n::in_english();
    assert!(!wants_first_page(0));
    assert!(!wants_first_page(EASY_FROM_BYTES - 1));
    assert!(wants_first_page(EASY_FROM_BYTES));
    assert!(wants_first_page(50 << 20));
}

#[test]
fn the_outline_of_the_first_page_is_the_headings_of_its_blocks() {
    crate::l10n::in_english();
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
    crate::l10n::in_english();
    assert!(first_page_is_wanted(true, false, false));
    assert!(!first_page_is_wanted(false, false, false), "the whole file got there first");
    assert!(!first_page_is_wanted(false, true, false), "its blocks are being made");
    assert!(!first_page_is_wanted(true, false, true), "a first page is shown already");
}

#[test]
fn the_caret_stays_in_its_block_when_the_whole_file_replaces_the_page() {
    crate::l10n::in_english();
    assert_eq!(kept_caret((5, 3), 100), (5, 3));
    assert_eq!(kept_caret((0, 0), 1), (0, 0));
    assert_eq!(kept_caret((99, 7), 100), (99, 7));
    assert_eq!(kept_caret((100, 7), 100), (0, 0), "a block the file does not have: the start");
}

#[test]
fn the_blocks_of_the_whole_file_are_made_in_slices_and_are_the_blocks_of_the_one_go() {
    crate::l10n::in_english();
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
    crate::l10n::in_english();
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
    crate::l10n::in_english();
    for cmd in [
        Command::Rich(RichTextCommand::Undo),
        Command::Save,
        Command::ExportPdf,
        Command::ExportMarkdown,
        Command::ExportWord,
        Command::SaveCopyWord,
        Command::ExportOf(0, crate::app::Export::Pdf),
        Command::DeleteDocument,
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
    crate::l10n::in_english();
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
    crate::l10n::in_english();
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
    crate::l10n::in_english();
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
