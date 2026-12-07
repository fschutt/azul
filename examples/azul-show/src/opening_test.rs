//! What the opening of a PowerPoint file decides, without a window: what the first slides are, the rule for edits, the replace rule,
//! the slides that are still loading, the pictures decoded a few at a time. The jobs run on threads of the window and are shown by
//! `e2e/show_open_*.json`.

use std::collections::HashMap;

use azul_appkit::job::Board;

use super::*;
use crate::{
    app::View,
    args::Args,
    model::{Deck, LayoutKind, PlaceholderRole, SlideSize, Theme},
};

/// A PowerPoint file of `slides` slides, each with a title "Slide N of M".
fn pptx_file(slides: usize) -> Vec<u8> {
    let mut deck = Deck::new("d1", "Long", Theme::office(), SlideSize::Wide);
    while deck.slides.len() < slides {
        let at = deck.slides.len();
        deck.add_slide(at, LayoutKind::TitleAndContent);
    }
    for (i, slide) in deck.slides.iter_mut().enumerate() {
        for element in &mut slide.elements {
            if element.placeholder == Some(PlaceholderRole::Title) {
                if let Some(body) = element.body_mut() {
                    body.set_text(&format!("Slide {} of {slides}", i + 1));
                }
            }
        }
    }
    azoffice::pptx::write(&office::to_office(&deck, 0, &|_| None)).unwrap()
}

fn state() -> AppState {
    AppState::new(Args::default(), PathBuf::from("data"))
}

#[test]
fn the_first_slides_are_a_deck_of_the_file_with_its_id_and_title() {
    crate::l10n::in_english();
    let easy = first_slides(&pptx_file(40), "d9", "My talk").expect("the first slides");
    assert_eq!(easy.total, 40);
    let deck = &easy.imported.deck;
    assert_eq!(deck.slides.len(), EASY_SLIDES);
    assert_eq!((deck.id.as_str(), deck.title.as_str()), ("d9", "My talk"));
    assert_eq!(deck.slides[0].title(), "Slide 1 of 40");
    assert_eq!(deck.slides[2].title(), "Slide 3 of 40");
    assert!(first_slides(b"plain text", "d9", "x").is_none(), "no first slides, and the whole file's job says why");
}

#[test]
fn the_whole_file_has_all_its_slides_and_the_first_slides_are_the_start_of_it() {
    crate::l10n::in_english();
    let file = pptx_file(40);
    let whole = storage::read_pptx(&file, "My talk".into(), "d9").expect("the whole file").imported;
    assert_eq!(whole.deck.slides.len(), 40);
    let easy = first_slides(&file, "d9", "My talk").expect("the first slides");
    for (first, all) in easy.imported.deck.slides.iter().zip(&whole.deck.slides) {
        assert_eq!(first.title(), all.title());
        assert_eq!(first.layout, all.layout);
    }
}

#[test]
fn a_file_that_is_no_powerpoint_file_fails_with_the_plain_sentence() {
    crate::l10n::in_english();
    let refused = storage::read_pptx(b"plain text", "x".into(), "d9").map(|_| ()).unwrap_err();
    assert_eq!(t_text(&refused), "This is not an Office file.");
    let missing = read_first(Path::new("/there/is/no/such/file.pptx"), "d9", "x", &Token::free());
    assert!(matches!(missing, Err(Failure::Said(_))), "a file that cannot be read says why");
}

#[test]
fn a_small_file_opens_in_one_job_and_a_big_one_gets_its_first_slides() {
    crate::l10n::in_english();
    assert!(!wants_first_slides(EASY_FROM_BYTES - 1));
    assert!(wants_first_slides(EASY_FROM_BYTES));
}

#[test]
fn the_first_slides_are_wanted_once_and_only_while_the_whole_file_is_pending() {
    crate::l10n::in_english();
    assert!(first_slides_are_wanted(true, false));
    assert!(!first_slides_are_wanted(true, true), "shown already");
    assert!(!first_slides_are_wanted(false, false), "the whole file got there first");
}

#[test]
fn the_slide_on_the_canvas_stays_when_the_whole_deck_replaces_the_first_slides() {
    crate::l10n::in_english();
    assert_eq!(kept_slide(0, 300), 0);
    assert_eq!(kept_slide(2, 300), 2);
    assert_eq!(kept_slide(5, 3), 2, "a deck with fewer slides: the last one");
    assert_eq!(kept_slide(0, 0), 0);
}

#[test]
fn the_slide_list_says_how_many_slides_are_still_loading() {
    crate::l10n::in_english();
    assert_eq!(loading_more(300, 3), 297);
    assert_eq!(loading_more(3, 3), 0);
    assert_eq!(loading_more(0, 3), 0, "a file that lists nothing leaves nothing to load");
}

#[test]
fn a_deck_that_shows_the_first_slides_is_read_only_unchanged_and_not_written() {
    crate::l10n::in_english();
    let mut st = state();
    let mut first = OpenDeck::new(Deck::new("d9", "Talk", Theme::office(), SlideSize::Wide), HashMap::new(), false);
    assert!(first.is_pristine(), "a blank deck nobody touched is replaced by the next deck that opens");
    first.opening = Some(1);
    assert!(first.is_loading());
    assert!(!first.is_pristine(), "the first slides of a file are not an untouched blank deck");
    st.open.push(first);
    assert!(st.is_frozen());
    assert!(!st.any_dirty(), "a part of a file is no change: the close question does not ask about it");
    assert_eq!(st.sync_of(0), azul_appkit::docs::DocSync::Saved);
}

#[test]
fn the_commands_that_look_are_allowed_and_every_other_waits_for_the_whole_file() {
    crate::l10n::in_english();
    for cmd in [Command::CloseDeck, Command::View(View::Sorter), Command::GoToSlide(1), Command::Zoom(10), Command::ZoomFit, Command::RibbonTab(2)] {
        assert!(!edits_the_deck(&cmd), "{cmd:?}");
    }
    for cmd in [Command::Save, Command::Delete, Command::Bold, Command::Paste, Command::NewSlide(LayoutKind::Blank), Command::StartShow { from_current: false }, Command::ExportPdf, Command::SaveCopyPptx, Command::Rename("x".into())] {
        assert!(edits_the_deck(&cmd), "{cmd:?}");
    }
}

#[test]
fn pictures_are_decoded_a_few_at_a_time_in_the_order_of_the_deck() {
    crate::l10n::in_english();
    let mut pending: Vec<(String, Vec<u8>)> = vec![("c".into(), vec![3]), ("b".into(), vec![0]), ("a".into(), vec![1, 1])];
    // `b` cannot be decoded: it is left out, and the others come in the order of the list (the last of `pending` first)
    let decode = |bytes: &[u8]| if bytes == [0] { None } else { Some(bytes.len()) };
    let first = decode_some(&mut pending, Duration::ZERO, decode);
    assert_eq!(first, vec![("a".to_string(), 2)], "a budget of nothing still decodes one picture");
    let rest = decode_some(&mut pending, Duration::from_secs(60), decode);
    assert_eq!(rest, vec![("c".to_string(), 1)], "the one that cannot be decoded is skipped");
    assert!(pending.is_empty());
    assert!(decode_some(&mut pending, SLICE, decode).is_empty());
}

#[test]
fn the_status_line_says_what_is_opened() {
    crate::l10n::in_english();
    let board = Board::default();
    let (_job, token) = board.start(VERB, "big_300.pptx", None);
    token.working("kit-job-word-unpacking");
    let line = board.line().expect("a job");
    assert_eq!(job_ui::text(&line), "Opening big_300.pptx - Unpacking");
}

#[test]
fn closing_the_first_slides_cancels_the_opening_and_the_deck_goes() {
    crate::l10n::in_english();
    let mut st = state();
    let (first, _) = st.board.start(VERB, "big.pptx", None);
    let (whole, _) = st.board.start(VERB, "big.pptx", None);
    let mut shown = OpenDeck::new(Deck::new("d9", "Talk", Theme::office(), SlideSize::Wide), HashMap::new(), false);
    shown.opening = Some(1);
    st.open.push(shown);
    st.opening.push(Opening {
        id: 1,
        name: "big.pptx".into(),
        title: "big".into(),
        deck_id: "d9".into(),
        path: PathBuf::from("big.pptx"),
        first: Some(first),
        hard: Some(whole),
        shown: true,
        total: 300,
    });
    st.pictures.push(Pictures { deck_id: "d9".into(), pending: vec![("m".into(), vec![1])], slices: 0 });
    assert!(!cancel_deck(&mut st, "nobody"), "no opening for a deck that is not a first look");
    assert!(cancel_deck(&mut st, "d9"));
    assert!(st.opening.is_empty() && st.open.is_empty() && st.pictures.is_empty());
    assert!(st.screen == Screen::Editor, "the last deck went: the editor's frame says so, with its status bar for the message");
    assert_eq!(st.board.running(), 0, "both jobs are cancelled");
    assert_eq!(st.board.detached(), 2, "their threads run on until they end, and nobody waits for them");
}
