use super::*;

#[test]
fn the_numbers_are_written_short() {
    assert_eq!([time_text(400), time_text(2_340), time_text(38_900), time_text(2_150_000)], ["0.4 ms", "2.3 ms", "38 ms", "2.1 s"]);
    assert_eq!([share_text(3), share_text(1_000)], ["0.3 %", "100.0 %"]);
    assert_eq!(size_text(106 << 20), "106 MB");
    assert_eq!(clock(1_800_000_300), "08:05 UTC");
}

#[test]
fn the_charts_fit_their_page() {
    assert!(chart_width(1280.0, false, 2) * 2.0 + 40.0 <= 1280.0 - 240.0);
    // The row of symbols, twice the edge of the page, and the card around the chart.
    for width in [360.0, 412.0] {
        assert!(chart_width(width, true, 2) + 2.0 * (8.0 + 1.0) <= width - 48.0 - 2.0 * 16.0, "{width}");
    }
}
