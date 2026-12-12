use azworkspace_core::{admin_model::sample, checks::Level, dns_records::{Need, State}};

use super::*;

fn records() -> Vec<azworkspace_core::dns_records::Expected> {
    sample().domains[0].records.clone()
}

#[test]
fn a_found_line_is_green_and_a_missing_required_line_is_red() {
    assert_eq!(judge(Need::Required, &State::Found), (Level::Ok, "azworkspace-row-ok"));
    assert_eq!(judge(Need::Required, &State::Missing), (Level::Fail, "azworkspace-row-missing"));
}

#[test]
fn a_missing_advised_line_only_warns_and_says_optional() {
    assert_eq!(judge(Need::Advised, &State::Missing), (Level::Warn, "azworkspace-row-optional"));
    assert_eq!(judge(Need::Advised, &State::CouldNotAsk).0, Level::Warn);
}

#[test]
fn a_line_with_another_value_needs_a_change_and_shows_what_was_found() {
    let mut all = records();
    all[0].state = State::Wrong("198.51.100.1".to_string());
    let shown = rows(&all);
    assert_eq!(shown[0].state, "azworkspace-row-change");
    assert_eq!(shown[0].found.as_deref(), Some("198.51.100.1"));
    assert_eq!(shown[0].level, Level::Fail);
}

#[test]
fn one_row_is_four_columns_and_all_rows_are_one_line_each() {
    let all = records();
    assert_eq!(row_text(&all[0]).split('\t').count(), 4);
    assert_eq!(table_text("example.org", &all).lines().count(), all.len());
}

#[test]
fn the_zone_file_starts_with_the_origin_and_holds_every_line() {
    let all = records();
    let text = zone_file("example.org", &all);
    assert!(text.starts_with("$ORIGIN example.org.\n$TTL 3600\n"));
    assert_eq!(text.lines().count(), all.len() + 2);
}

#[test]
fn the_tally_counts_the_right_lines() {
    let mut all = records();
    let total = all.len();
    assert_eq!(tally(&all), (total, total));
    all[1].state = State::Missing;
    assert_eq!(tally(&all), (total - 1, total));
}
