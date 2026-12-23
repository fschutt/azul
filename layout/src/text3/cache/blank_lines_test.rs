//! A caret alone on its line stands where a character would.

use super::{
    super::{AvailableSpace, BidiDirection, TextAlign, UnifiedConstraints},
    *,
};

/// Lines 201 px wide: 200 px beside a caret.
fn lines(align: TextAlign, direction: BidiDirection) -> UnifiedConstraints {
    UnifiedConstraints {
        available_width: AvailableSpace::Definite(201.0),
        text_align: align,
        direction: Some(direction),
        ..UnifiedConstraints::default()
    }
}

#[test]
fn an_empty_line_begins_where_its_text_will() {
    use BidiDirection::{Ltr, Rtl};
    for (align, direction, start) in [
        (TextAlign::Left, Ltr, 0.0),
        (TextAlign::Start, Ltr, 0.0),
        (TextAlign::Justify, Ltr, 0.0),
        (TextAlign::Center, Ltr, 100.0),
        (TextAlign::Right, Ltr, 200.0),
        (TextAlign::End, Ltr, 200.0),
        (TextAlign::Start, Rtl, 200.0),
        (TextAlign::End, Rtl, 0.0),
        (TextAlign::Center, Rtl, 100.0),
    ] {
        let starts = BlankLineStarts::of(&lines(align, direction));
        for line in [0, 1, 5] {
            assert!((starts.at(line) - start).abs() < 0.01, "{align:?} {direction:?} line {line}: {starts:?}");
        }
    }
}

#[test]
fn only_the_first_line_is_indented() {
    let indented = UnifiedConstraints { text_indent: 30.0, ..lines(TextAlign::Left, BidiDirection::Ltr) };
    let starts = BlankLineStarts::of(&indented);
    assert_eq!((starts.at(0), starts.at(1)), (30.0, 0.0));
}

#[test]
fn a_width_that_is_not_known_leaves_the_caret_at_the_edge() {
    let measured = UnifiedConstraints {
        available_width: AvailableSpace::MaxContent,
        ..lines(TextAlign::Center, BidiDirection::Ltr)
    };
    assert_eq!(BlankLineStarts::of(&measured), BlankLineStarts::default());
}
