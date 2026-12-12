//! The column's alignment: justified where a line is long enough, flush left where it is not.

use super::*;

#[test]
fn a_column_that_holds_a_long_line_is_justified_when_the_setting_says_so() {
    // the default type, 18 px: a phone's column of 330 px is 18 em, a desktop's of 600 px is 33 em
    assert!(is_justified(true, 330.0, 18));
    assert!(is_justified(true, 600.0, 18));
    assert!(!is_justified(false, 600.0, 18), "the setting says left");
}

#[test]
fn a_narrow_column_is_set_flush_left_whatever_the_setting_says() {
    // the same phone column at the system's text size 2.0 (36 px type) is 9 em: about 23 characters to a line, where justification makes rivers
    assert!(!is_justified(true, 330.0, 36));
    // the edge: exactly JUSTIFY_MIN_EM em is justified, a pixel less is not
    let em = 20_u32;
    #[allow(clippy::cast_precision_loss)]
    let edge = JUSTIFY_MIN_EM * em as f32;
    assert!(is_justified(true, edge, em));
    assert!(!is_justified(true, edge - 1.0, em));
}

#[test]
fn the_column_css_follows_it() {
    let s = ReadingSettings::default();
    assert!(s.column_css(500.0, false).contains("text-align: justify;"));
    let big = ReadingSettings { font_px: 36, ..s };
    assert!(big.column_css(330.0, false).contains("text-align: left;"));
    let left = ReadingSettings { justify: false, ..s };
    assert!(left.column_css(500.0, false).contains("text-align: left;"));
}
