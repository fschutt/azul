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

#[test]
fn the_stage_ladder_names_the_stage_from_the_map_s_datacenters_and_servers() {
    assert_eq!(stage_of(1, 1).0, "azctl-capacity-stage-0", "one server: stage 0");
    assert_eq!(stage_of(1, 2).0, "azctl-capacity-stage-0-to-1", "two servers are skipped on purpose");
    assert_eq!(stage_of(1, 3).0, "azctl-capacity-stage-1");
    assert_eq!(stage_of(2, 3).0, "azctl-capacity-stage-1-to-1p");
    assert_eq!(stage_of(3, 3).0, "azctl-capacity-stage-1p");
    assert_eq!(stage_of(3, 6).0, "azctl-capacity-stage-2");
    assert_eq!(stage_of(3, 9).0, "azctl-capacity-stage-3");
    assert_eq!(stage_of(4, 12).0, "azctl-capacity-stage-4");
    assert_eq!(stage_of(0, 0).0, "azctl-capacity-stage-none", "no map places nothing yet");
    assert_eq!(stage_of(1, 1).1, "azctl-capacity-next-0", "stage 0 grows by disks, then servers");
}
