//! The line a run prints about the pages of a chapter.

use super::*;

#[test]
fn the_spans_are_each_pages_top_and_height_in_order() {
    // breaks at 600 and 1200 in a column of 1500: three pages
    let pages = PageMap::from_breaks(&[600.0, 1200.0], 1500.0);
    assert_eq!(pages.spans_text(), "0.0:600.0;600.0:600.0;1200.0:300.0");
}

#[test]
fn a_column_with_no_break_is_one_page_and_an_empty_one_is_a_page_of_nothing() {
    assert_eq!(PageMap::from_breaks(&[], 420.5).spans_text(), "0.0:420.5");
    assert_eq!(PageMap::from_breaks(&[], 0.0).spans_text(), "0.0:0.0");
}

#[test]
fn the_column_report_sets_the_screens_height_beside_the_paginations() {
    let pages = PageMap::from_breaks(&[600.0], 1000.0);
    assert_eq!(pages.column_report(1000.0), "screen=1000.0 pagination=1000.0 delta=0.0");
    assert_eq!(pages.column_report(1054.5), "screen=1054.5 pagination=1000.0 delta=54.5");
    assert_eq!(pages.column_report(940.0), "screen=940.0 pagination=1000.0 delta=-60.0");
}
