//! No azul types here: the tables' viewports, computed from the window.

use super::*;

#[test]
fn the_disks_table_is_as_wide_as_its_card_however_wide_the_window() {
    let (width, height) = disks_table_viewport(1276.0, 3);
    assert_eq!(width, 1252.0, "the card's width less its padding, not capped at 860");
    assert_eq!(height, 120.0, "three rows: the smallest table");
    assert_eq!(disks_table_viewport(600.0, 40).1, 340.0, "forty rows: a screen's worth, scrolled");
}

#[test]
fn the_events_table_takes_the_page_under_the_filters() {
    let alone = logs_table_height(900.0, 0, false, false);
    assert!(
        alone >= 660.0,
        "{alone}: the page head, the filters, the card's band and the status bar take under 240 px"
    );
    assert!(logs_table_height(900.0, 2, false, false) < alone, "the rollups card takes its share");
    assert!(logs_table_height(900.0, 0, true, true) < alone, "the capped line and a follow error too");
    assert_eq!(logs_table_height(300.0, 0, false, false), 220.0, "never under a few rows");
}
