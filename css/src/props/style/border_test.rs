//! Tests for `currentcolor` in the border shorthand.
//!
//! The keyword names no colour: the side is drawn in the text colour as it is when painted. Before it
//! was read as an unknown token and the whole declaration was dropped, so a box with
//! `border: 4px solid currentColor` had no border at all.

#[cfg(feature = "parser")]
use super::*;

#[cfg(feature = "parser")]
#[test]
fn currentcolor_in_the_shorthand_names_no_colour_of_its_own() {
    let side = parse_border_side("4px solid currentColor").unwrap();
    assert_eq!(side.border_width, PixelValue::px(4.0));
    assert_eq!(side.border_style, BorderStyle::Solid);
    assert!(!side.color_given, "the side follows the text colour");
}

#[cfg(feature = "parser")]
#[test]
fn currentcolor_is_a_keyword_in_any_case_and_at_any_place() {
    for input in ["currentcolor solid 2px", "SOLID CURRENTCOLOR 2px", "2px CurrentColor solid"] {
        let side = parse_border_side(input).unwrap();
        assert_eq!(side.border_width, PixelValue::px(2.0), "{input}");
        assert_eq!(side.border_style, BorderStyle::Solid, "{input}");
        assert!(!side.color_given, "{input}");
    }
}

#[cfg(feature = "parser")]
#[test]
fn currentcolor_and_a_colour_together_are_no_declaration() {
    for input in ["1px solid currentcolor red", "1px solid red currentcolor", "currentcolor currentcolor"] {
        assert!(parse_border_side(input).is_err(), "{input}");
    }
}

#[cfg(feature = "parser")]
#[test]
fn a_named_colour_in_the_shorthand_is_still_a_given_colour() {
    let side = parse_border_side("1px solid blue").unwrap();
    assert!(side.color_given);
    assert_eq!(side.border_color, ColorU::BLUE);
}
