//! The time axis of a chart: the calendar arithmetic, the round ticks, the labels, and what a built chart does with `x_time`
//! (its ticks, its tooltip, its summary and its table).

use super::{chart_support_test::*, *};

/// 2026-12-09 14:32:00, in seconds since 1970.
const T0: f64 = 1_796_826_720.0;
/// 2026-12-09 00:00:00.
const DAY0: f64 = 1_796_774_400.0;
const DAY: f64 = 86_400.0;

fn labels(ticks: &TimeTicks) -> Vec<String> {
    ticks.values.iter().map(|v| format_time(*v, ticks.format)).collect()
}

// ---- the calendar ----

#[test]
fn a_time_is_written_in_every_format_without_a_language_or_a_zone() {
    assert_eq!(format_time(T0, TimeFormat::Full), "2026-12-09 14:32");
    assert_eq!(format_time(T0, TimeFormat::Clock), "14:32");
    assert_eq!(format_time(T0 + 5.0, TimeFormat::ClockSeconds), "14:32:05");
    assert_eq!(format_time(T0, TimeFormat::MonthDay), "12-09");
    assert_eq!(format_time(T0, TimeFormat::YearMonth), "2026-12");
    assert_eq!(format_time(0.0, TimeFormat::Full), "1970-01-01 00:00");
}

#[test]
fn a_second_before_1970_is_the_last_minute_of_1969() {
    assert_eq!(format_time(-1.0, TimeFormat::Full), "1969-12-31 23:59");
    assert_eq!(format_time(-0.5, TimeFormat::Full), "1969-12-31 23:59", "a fraction counts down");
    assert_eq!(format_time(59.9, TimeFormat::Full), "1970-01-01 00:00", "a fraction counts down");
    assert_eq!(format_time(86_399.0, TimeFormat::Full), "1970-01-01 23:59");
    assert_eq!(format_time(86_400.0, TimeFormat::Full), "1970-01-02 00:00");
}

#[test]
fn a_leap_day_exists_in_2000_and_2024_and_not_in_2100() {
    // 2000-02-29 00:00:00.
    assert_eq!(format_time(951_782_400.0, TimeFormat::Full), "2000-02-29 00:00");
    assert_eq!(format_time(951_782_399.0, TimeFormat::Full), "2000-02-28 23:59");
    assert_eq!(format_time(951_782_400.0 + DAY, TimeFormat::Full), "2000-03-01 00:00");
    // 2024-03-01 00:00:00: the day before is the 29th.
    assert_eq!(format_time(1_709_251_200.0, TimeFormat::MonthDay), "03-01");
    assert_eq!(format_time(1_709_251_200.0 - 1.0, TimeFormat::MonthDay), "02-29");
    // 2100-03-01 00:00:00: 2100 is not a leap year, the day before is the 28th.
    assert_eq!(format_time(4_107_542_400.0, TimeFormat::Full), "2100-03-01 00:00");
    assert_eq!(format_time(4_107_542_400.0 - 1.0, TimeFormat::Full), "2100-02-28 23:59");
    assert_eq!(days_from_civil(2024, 3, 1) - days_from_civil(2024, 2, 1), 29);
    assert_eq!(days_from_civil(2023, 3, 1) - days_from_civil(2023, 2, 1), 28);
    assert_eq!(days_from_civil(2100, 3, 1) - days_from_civil(2100, 2, 1), 28);
    assert_eq!(days_from_civil(2000, 3, 1) - days_from_civil(2000, 2, 1), 29);
}

#[test]
fn the_calendar_round_trips_over_two_hundred_years() {
    for day in -40_000..=40_000i64 {
        let (year, month, d) = civil_from_days(day);
        assert!((1..=12).contains(&month) && (1..=31).contains(&d), "{year}-{month}-{d} for day {day}");
        assert_eq!(days_from_civil(year, month, d), day, "{year}-{month}-{d}");
    }
}

#[test]
fn a_value_that_is_not_a_time_is_written_as_a_dash_and_a_huge_one_does_not_panic() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(format_time(v, TimeFormat::Full), "-");
    }
    for v in [1e300, -1e300, 1e15, -1e15] {
        assert!(!format_time(v, TimeFormat::Full).is_empty());
        assert!(!format_time(v, TimeFormat::YearMonth).is_empty());
    }
}

// ---- the ticks ----

#[test]
fn a_span_of_one_minute_has_ticks_every_fifteen_seconds_written_with_seconds() {
    let t = nice_time_ticks(T0, T0 + 60.0, 8);
    assert_eq!(t.step, TimeStep::Seconds(15));
    assert_eq!(t.values, vec![T0, T0 + 15.0, T0 + 30.0, T0 + 45.0, T0 + 60.0]);
    assert_eq!(labels(&t), vec!["14:32:00", "14:32:15", "14:32:30", "14:32:45", "14:33:00"]);
    // A range that starts between two ticks starts at the next one.
    let t = nice_time_ticks(T0 + 1.0, T0 + 61.0, 8);
    assert_eq!(t.values, vec![T0 + 15.0, T0 + 30.0, T0 + 45.0, T0 + 60.0]);
}

#[test]
fn a_day_has_ticks_every_three_hours_written_as_a_clock() {
    let t = nice_time_ticks(DAY0, DAY0 + DAY, 8);
    assert_eq!(t.step, TimeStep::Seconds(3 * 3600));
    assert_eq!(t.format, TimeFormat::Clock);
    let expected: Vec<f64> = (0..=8).map(|i| DAY0 + f64::from(i) * 10_800.0).collect();
    assert_eq!(t.values, expected);
    assert_eq!(
        labels(&t),
        vec!["00:00", "03:00", "06:00", "09:00", "12:00", "15:00", "18:00", "21:00", "00:00"]
    );
}

#[test]
fn a_span_of_two_days_is_still_a_clock_and_three_days_are_days() {
    let two = nice_time_ticks(DAY0 - DAY, DAY0 + DAY, 8);
    assert_eq!(two.format, TimeFormat::Clock);
    assert_eq!(two.step, TimeStep::Seconds(6 * 3600));
    assert_eq!(labels(&two), vec!["00:00", "06:00", "12:00", "18:00", "00:00", "06:00", "12:00", "18:00", "00:00"]);

    let three = nice_time_ticks(DAY0 - DAY, DAY0 + 2.0 * DAY, 8);
    assert_eq!(three.format, TimeFormat::MonthDay);
    assert_eq!(three.step, TimeStep::Seconds(86_400), "no two labels of a day format read the same");
    assert_eq!(labels(&three), vec!["12-08", "12-09", "12-10", "12-11"]);
}

#[test]
fn a_week_starts_on_a_monday() {
    // 2026-12-07 is a Monday.
    let t = nice_time_ticks(DAY0 - 2.0 * DAY, DAY0 + 40.0 * DAY, 8);
    assert_eq!(t.step, TimeStep::Week);
    assert_eq!(t.values[0], DAY0 - 2.0 * DAY, "2026-12-07");
    assert_eq!(labels(&t)[..3], ["12-07", "12-14", "12-21"]);
    assert!(t.values.windows(2).all(|w| w[1] - w[0] == 7.0 * DAY));
}

#[test]
fn months_start_on_the_first_and_february_of_a_leap_year_has_29_days() {
    // 2024-01-01 to 2024-07-01.
    let t = nice_time_ticks(1_704_067_200.0, 1_719_792_000.0, 8);
    assert_eq!(t.step, TimeStep::Months(1));
    assert_eq!(t.format, TimeFormat::MonthDay);
    assert_eq!(
        t.values,
        vec![
            1_704_067_200.0,
            1_706_745_600.0,
            1_709_251_200.0,
            1_711_929_600.0,
            1_714_521_600.0,
            1_717_200_000.0,
            1_719_792_000.0
        ]
    );
    assert_eq!(t.values[2] - t.values[1], 29.0 * DAY, "February 2024");
    assert_eq!(labels(&t), vec!["01-01", "02-01", "03-01", "04-01", "05-01", "06-01", "07-01"]);
}

#[test]
fn month_ticks_cross_the_year_boundary() {
    // 2026-11-01 to 2027-03-01.
    let t = nice_time_ticks(1_793_491_200.0, 1_803_859_200.0, 8);
    assert_eq!(t.step, TimeStep::Months(1));
    assert_eq!(
        t.values,
        vec![1_793_491_200.0, 1_796_083_200.0, 1_798_761_600.0, 1_801_440_000.0, 1_803_859_200.0]
    );
    assert_eq!(labels(&t), vec!["11-01", "12-01", "01-01", "02-01", "03-01"]);
}

#[test]
fn a_span_over_a_year_is_labelled_with_year_and_month() {
    // 2025-06-15 to 2026-12-09: quarters.
    let t = nice_time_ticks(1_749_945_600.0, 1_796_774_400.0, 8);
    assert_eq!(t.step, TimeStep::Months(3));
    assert_eq!(t.format, TimeFormat::YearMonth);
    assert_eq!(labels(&t), vec!["2025-07", "2025-10", "2026-01", "2026-04", "2026-07", "2026-10"]);
}

#[test]
fn a_span_of_ten_years_has_ticks_every_second_year_on_the_first_of_january() {
    // 2016-01-01 to 2026-01-01.
    let t = nice_time_ticks(1_451_606_400.0, 1_767_225_600.0, 8);
    assert_eq!(t.step, TimeStep::Months(24));
    assert_eq!(
        t.values,
        vec![
            1_451_606_400.0,
            1_514_764_800.0,
            1_577_836_800.0,
            1_640_995_200.0,
            1_704_067_200.0,
            1_767_225_600.0
        ]
    );
    assert_eq!(labels(&t), vec!["2016-01", "2018-01", "2020-01", "2022-01", "2024-01", "2026-01"]);
}

#[test]
fn a_span_of_a_century_has_ticks_every_twenty_years() {
    // 1970-01-01 to 2070-01-01.
    let t = nice_time_ticks(0.0, 3_155_760_000.0, 8);
    assert_eq!(t.step, TimeStep::Months(240));
    assert_eq!(
        t.values,
        vec![315_532_800.0, 946_684_800.0, 1_577_836_800.0, 2_208_988_800.0, 2_840_140_800.0]
    );
}

#[test]
fn an_empty_or_backwards_range_has_a_tick_or_the_ticks_of_the_forward_range() {
    let one = nice_time_ticks(100.0, 100.0, 8);
    assert_eq!(one.values, vec![100.0], "one tick, at the value");
    assert_eq!(nice_time_ticks(T0 + 900.0, T0, 8), nice_time_ticks(T0, T0 + 900.0, 8));
    let none = nice_time_ticks(f64::NAN, f64::NAN, 8);
    assert_eq!(none.values, vec![0.0], "a value that is not a number reads as 0");
    let half = nice_time_ticks(5.0, f64::INFINITY, 8);
    assert!(half.values.len() <= 9);
    assert!(half.values.iter().all(|v| v.is_finite()));
}

#[test]
fn a_range_of_absurd_size_is_held_and_has_a_few_ticks() {
    for (lo, hi) in [(-1e300, 1e300), (-1e18, 1e18), (0.0, 1e15)] {
        let t = nice_time_ticks(lo, hi, 8);
        assert!(!t.values.is_empty() && t.values.len() <= 9, "{} ticks", t.values.len());
        assert!(t.values.iter().all(|v| v.is_finite()));
        assert!(!labels(&t).iter().any(String::is_empty));
    }
}

#[test]
fn no_width_makes_a_tick_storm() {
    for max in [0, 1, usize::MAX] {
        let t = nice_time_ticks(0.0, 1e9, max);
        assert!(t.values.len() <= MAX_TIME_TICKS, "{} ticks for {max}", t.values.len());
    }
    let t = nice_time_ticks(0.0, 1e9, 0);
    assert!(t.values.len() <= 2, "no room for more than one label: {} ticks", t.values.len());
}

#[test]
fn the_ticks_stay_inside_the_range_in_order_and_never_closer_than_the_least_distance() {
    let mut span = 1.0;
    while span < 1e10 {
        for lo in [-1.5e9, -12_345.5, 0.0, 1_700_000_001.25] {
            for max in [1usize, 2, 5, 8, 13, 40] {
                let t = nice_time_ticks(lo, lo + span, max);
                assert!(t.values.len() <= max + 1, "span {span}, max {max}: {} ticks", t.values.len());
                assert!(
                    t.values.iter().all(|v| *v >= lo && *v <= lo + span),
                    "span {span}, max {max}: a tick outside the range"
                );
                for w in t.values.windows(2) {
                    assert!(w[1] > w[0], "span {span}, max {max}: not in order");
                    assert!(
                        w[1] - w[0] >= span / max as f64 * (1.0 - 1e-9),
                        "span {span}, max {max}: ticks {} s apart",
                        w[1] - w[0]
                    );
                }
            }
        }
        span *= 3.7;
    }
}

#[test]
fn no_two_labels_of_one_axis_read_the_same_unless_the_clock_comes_round() {
    // A clock label has no date: from a day on, the clock can come round to a time it has shown.
    let mut span = 100.0;
    while span < 1e10 {
        if !(80_000.0..181_440.0).contains(&span) {
            let t = nice_time_ticks(T0, T0 + span, 8);
            let l = labels(&t);
            let mut sorted = l.clone();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted.len(), l.len(), "span {span}: {l:?}");
        }
        span *= 1.9;
    }
}

// ---- a built chart ----

/// 14:32 to 14:41, a point a minute.
fn cpu_over_ten_minutes() -> Chart {
    let points: Vec<(f64, f64)> =
        (0..10).map(|i| (T0 + 60.0 * f64::from(i), 10.0 * f64::from(i + 1))).collect();
    Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_x_time(true)
        .with_added_series(series_xy("CPU", &points))
}

#[test]
fn a_time_chart_has_round_time_ticks_and_no_number_ticks() {
    let g = chart_geometry(&cpu_over_ten_minutes());
    assert!(g.x_ticks.is_none());
    let t = g.time_ticks.expect("the chart has a time axis");
    assert_eq!(t.values, vec![T0 + 180.0, T0 + 480.0], "14:35 and 14:40");
    assert_eq!(t.format, TimeFormat::Clock);
}

#[test]
fn the_x_labels_of_a_time_chart_are_clock_times() {
    let dom = cpu_over_ten_minutes().dom();
    let ticks = tick_texts(&dom);
    for want in ["14:35", "14:40"] {
        assert!(ticks.iter().any(|t| t == want), "{want} missing from {ticks:?}");
    }
    assert!(!ticks.iter().any(|t| t.starts_with("1,796")), "no raw seconds: {ticks:?}");
}

#[test]
fn the_tooltip_of_a_time_chart_writes_the_whole_time_before_the_value() {
    with_state(cpu_over_ten_minutes(), |st| {
        assert_eq!(st.tooltip_text(0, 3, "Other"), "CPU, 2026-12-09 14:35: 40");
        assert_eq!(st.tooltip_text(0, 0, "Other"), "CPU, 2026-12-09 14:32: 10");
    });
    let plain = cpu_over_ten_minutes().with_x_time(false);
    with_state(plain, |st| {
        assert_eq!(st.tooltip_text(0, 3, "Other"), "CPU, 1,796,826,900: 40", "without x_time the number as it was");
    });
}

#[test]
fn the_tooltip_of_a_time_chart_still_follows_the_pointer_to_the_nearest_point() {
    with_state(cpu_over_ten_minutes(), |st| {
        let (x, y) = st.point_px(0, 6).expect("drawn");
        assert_eq!(st.hit(x + 2.0, y), Some((0, 6)));
    });
}

#[test]
fn a_chart_with_categories_has_no_time_axis_whatever_x_time_says() {
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_categories(months())
        .with_x_time(true)
        .with_added_series(series("CPU", &[1.0, 2.0, 3.0, 4.0]));
    let g = chart_geometry(&chart);
    assert!(g.time_ticks.is_none());
    with_state(chart, |st| assert_eq!(st.tooltip_text(0, 2, "Other"), "CPU, Mar: 3"));
}

#[test]
fn every_kind_of_chart_builds_with_x_time_on() {
    for kind in [
        ChartKind::Line,
        ChartKind::Area,
        ChartKind::Bar,
        ChartKind::StackedBar,
        ChartKind::Scatter,
        ChartKind::Pie,
        ChartKind::Donut,
    ] {
        let _ = Chart::create(kind, 400.0, 240.0)
            .with_x_time(true)
            .with_added_series(series_xy("a", &[(T0, 1.0), (T0 + 3600.0, 2.0)]))
            .dom();
        let _ = Chart::create(kind, 400.0, 240.0).with_x_time(true).dom();
    }
    assert!(chart_geometry(&Chart::create(ChartKind::Scatter, 400.0, 240.0).with_x_time(true)).time_ticks.is_some());
}

#[test]
fn a_time_chart_of_one_instant_or_of_bad_times_builds() {
    let one = Chart::create(ChartKind::Line, 400.0, 240.0)
        .with_x_time(true)
        .with_added_series(series_xy("a", &[(T0, 1.0)]));
    let t = chart_geometry(&one).time_ticks.expect("a time axis");
    assert!(!t.values.is_empty());
    let bad = Chart::create(ChartKind::Line, 400.0, 240.0).with_x_time(true).with_added_series(series_xy(
        "a",
        &[(f64::NAN, 1.0), (T0, 2.0), (f64::INFINITY, 3.0), (T0 + 120.0, 4.0), (-1e300, 5.0)],
    ));
    let dom = bad.dom();
    assert!(!tick_texts(&dom).is_empty());
}

#[test]
fn the_summary_and_the_table_of_a_time_chart_write_times() {
    let chart = cpu_over_ten_minutes();
    let summary = chart.summary();
    assert!(
        summary.as_str().contains("x from 2026-12-09 14:32 to 2026-12-09 14:41"),
        "{}",
        summary.as_str()
    );
    let (head, rows) = table_rows(&chart.with_show_table(true));
    assert_eq!(head.iter().map(crate::engine_words::in_english).collect::<Vec<_>>(), vec!["Series", "x", "y"]);
    assert_eq!(rows[0], vec!["CPU", "2026-12-09 14:32", "10"]);
    assert_eq!(rows.len(), 10);
}

#[test]
fn a_large_time_series_is_drawn_decimated_like_any_other() {
    let points: Vec<ChartPoint> =
        (0..500_000).map(|i| ChartPoint::create(T0 + f64::from(i), (f64::from(i) * 0.01).sin())).collect();
    let chart = Chart::create(ChartKind::Line, 800.0, 300.0)
        .with_x_time(true)
        .with_added_series(ChartSeries::create(AzString::from("Signal"), ChartPointVec::from_vec(points)));
    let width = chart_geometry(&chart).frame.width;
    let dom = chart.dom();
    let line = with_class(&dom, SERIES_CLASS)[0];
    let drawn = segments(line).len();
    assert!(drawn <= 4 * (width as usize + 2), "{drawn} segments drawn for {width} px");
}
