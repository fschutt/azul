//! The title of the Home band: the range the view shows stands where a small line with the trail ("2026 / November") was before.
//! The band has no such line. The trail stays in the File tab's location, where its crumbs zoom out.

use super::*;

fn day(y: i32, m: u32, d: u32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn the_title_is_the_range_and_the_trail_stays_for_the_location() {
    let _words = crate::l10n::in_english();
    let week = nav::place_of(ViewKind::Week, day(2026, 11, 25), (day(2026, 11, 23), day(2026, 11, 29)), &Words);
    assert_eq!(week.name, "23 - 29 Nov");
    let trail: Vec<&str> = week.crumbs.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(trail, ["2026", "November"]);
}

#[test]
fn a_day_is_its_own_title() {
    let _words = crate::l10n::in_english();
    let one = nav::place_of(ViewKind::Day, day(2026, 12, 7), (day(2026, 12, 7), day(2026, 12, 7)), &Words);
    assert_eq!(one.name, "Mon 7 Dec");
}
