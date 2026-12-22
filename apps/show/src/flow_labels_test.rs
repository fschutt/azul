//! The words and the grouping of the flow's small labels.

use super::*;
use crate::model::{Frame, Paragraph, ShapeKind, TextBody};

fn body(text: &str) -> TextBody {
    TextBody { paragraphs: text.lines().map(Paragraph::plain).collect(), ..TextBody::default() }
}

#[test]
fn shapes_without_words_are_one_label_and_the_ones_with_words_stay() {
    let (shape, words) = (Some(false), Some(true));
    assert_eq!(looks(&[]), []);
    assert_eq!(looks(&[None, shape, None]), [Look::Own; 3], "one shape says its name");
    assert_eq!(
        looks(&[None, shape, words, shape, shape, None, shape, shape]),
        [
            Look::Own,
            Look::Shapes(3),
            Look::Own,
            Look::Hidden,
            Look::Hidden,
            Look::Own,
            Look::Shapes(2),
            Look::Hidden,
        ],
        "a title or a line between two slides ends the count"
    );
}

#[test]
fn a_setting_is_said_in_words_and_its_colours_are_shown() {
    let _words = crate::l10n::in_english();
    assert_eq!(setting("section", "The festival").text, "The festival");
    assert_eq!(setting("layout", "section-header").text, "Section Header");
    assert_eq!(setting("transition", "fade 500").text, "Fade");
    assert_eq!(setting("hidden", "true").text, "Hidden");
    let ground = setting("background", "#0d2b45 #1a6a82");
    assert_eq!((ground.text.as_str(), ground.colors.len()), ("Background", 2));
    assert_eq!(setting("background", "#ffffff").colors.len(), 1);
    assert!(setting("background", "media/bg.png cover").colors.is_empty());
    assert_eq!(setting("section", "\"Q1: results\"").text, "Q1: results", "without the quotes of the file");
    assert_eq!(setting("hidden", "false").text, "hidden: false", "the slide is shown");
    assert_eq!(setting("mood", "calm").text, "mood: calm", "one the app does not know keeps what was written");
    assert_eq!((tab_of("layout"), tab_of("background"), tab_of("hidden")), (START_TAB, 3, 4));
}

#[test]
fn a_text_box_shows_its_words_and_a_long_one_is_cut_at_a_letter() {
    let text = |t: &str| Element::new(1, Frame::new(0.0, 0.0, 10.0, 10.0), ElementKind::Text { body: body(t) });
    assert_eq!(words_of(&text("  \n ")), None);
    assert_eq!(words_of(&text("5 to 7 June")).as_deref(), Some("5 to 7 June"));
    let shape = ElementKind::Shape { shape: ShapeKind::Ellipse, fill: None, stroke: None, stroke_width: 0.0, body: body("+12 %") };
    assert_eq!(words_of(&Element::new(2, Frame::new(0.0, 0.0, 10.0, 10.0), shape)).as_deref(), Some("+12 %"));
    assert!(fits_a_label("Harbor Quay") && !fits_a_label("two\nlines") && !fits_a_label(&"ä".repeat(LABEL_CHARS + 1)));
    let long = card_text(&"ä".repeat(CARD_CHARS + 50));
    assert_eq!(long.chars().count(), CARD_CHARS + 1);
    assert!(long.ends_with('…'));
    assert_eq!(card_text("short"), "short");
}
