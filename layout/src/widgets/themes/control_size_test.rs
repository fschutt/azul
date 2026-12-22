//! The steps of the control scale stay in the range of a native desktop app, and fit their own words.

use super::*;

#[test]
fn the_steps_are_in_the_range_of_a_native_desktop_app() {
    assert!((20..=22).contains(&SMALL.height), "small: {}", SMALL.height);
    assert!((24..=28).contains(&NORMAL.height), "normal: {}", NORMAL.height);
    assert_eq!(PROMINENT.height, 32);
    assert!((10..=14).contains(&NORMAL.pad_x), "the room beside the words: {}", NORMAL.pad_x);
}

#[test]
fn a_step_holds_a_line_of_its_text_and_its_icon() {
    for step in [SMALL, NORMAL, PROMINENT] {
        let inner = step.height - 2 * (BORDER + step.pad_y);
        // The faces of the apps and of the desktops have lines of 1.2 to 1.31 of their size.
        assert!(step.font * 131 <= inner * 100, "{step:?}: a line of text is higher than {inner} px");
        assert!(step.icon <= inner, "{step:?}: the icon is higher than {inner} px");
    }
}

#[test]
fn an_icon_alone_is_nearly_square() {
    for step in [SMALL, NORMAL, PROMINENT] {
        let width = step.icon + 2 * (step.icon_pad_x() + BORDER);
        assert!((step.height..=step.height + 2).contains(&width), "{step:?}: {width} px wide");
    }
}
