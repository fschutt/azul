//! The unit of the y axis: written after every y tick label, after the value in the tooltip and after the values of the text
//! summary and the table; the room the labels take; and a chart that has a unit and little else.

use super::{chart_support_test::*, *};

/// A line chart of CPU load over four months, its y axis in `unit`.
fn load(unit: &str) -> Chart {
    Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_categories(months())
        .with_y_unit(AzString::from(unit))
        .with_added_series(series("CPU", &[10.0, 40.0, 25.0, 60.0]))
}

/// The text of the y tick labels of `chart`, as it would write them without a unit.
fn bare_y_labels(chart: &Chart) -> Vec<String> {
    let ticks = chart_geometry(chart).y_ticks.expect("the chart has a y axis");
    let format = TickFormat::of(&ticks);
    ticks.values().iter().map(|v| format.format(*v)).collect()
}

/// The tick labels of the built `chart` that are not the names of a category.
fn y_labels(chart: Chart) -> Vec<String> {
    let names = ["Jan", "Feb", "Mar", "Apr"];
    tick_texts(&chart.dom()).into_iter().filter(|t| !names.contains(&t.as_str())).collect()
}

// ---- the tick labels ----

#[test]
fn every_y_tick_is_written_with_the_unit_after_it() {
    let want: Vec<String> = bare_y_labels(&load("%")).iter().map(|t| format!("{t}%")).collect();
    assert!(want.len() >= 3);
    assert_eq!(y_labels(load("%")), want);
}

#[test]
fn a_unit_is_written_as_the_app_gave_it_with_its_space_and_its_non_ascii_letters() {
    for unit in [" ms", " MB/s", "\u{b0}C", "\u{b5}s", " requests per second"] {
        let want: Vec<String> = bare_y_labels(&load(unit)).iter().map(|t| format!("{t}{unit}")).collect();
        assert_eq!(y_labels(load(unit)), want, "unit {unit:?}");
    }
}

#[test]
fn without_a_unit_the_labels_and_the_gutter_are_what_they_were() {
    let chart = load("");
    assert_eq!(y_labels(chart.clone()), bare_y_labels(&chart));
    assert!((chart_geometry(&chart).plot_left - Y_GUTTER).abs() < 0.001);
}

#[test]
fn the_unit_is_not_written_after_the_x_ticks() {
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_y_unit(AzString::from("%"))
        .with_added_series(series("CPU", &[10.0, 40.0, 25.0, 60.0]));
    let ticks = tick_texts(&chart.clone().dom());
    let y = chart_geometry(&chart).y_ticks.expect("a y axis").values().len();
    assert_eq!(ticks.iter().filter(|t| t.ends_with('%')).count(), y, "{ticks:?}");
}

#[test]
fn a_chart_with_a_unit_and_no_series_still_has_a_labelled_y_axis() {
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0).with_y_unit(AzString::from(" MB"));
    let labels = tick_texts(&chart.dom());
    assert!(!labels.is_empty() && labels.iter().any(|t| t.ends_with(" MB")), "{labels:?}");
}

#[test]
fn every_chart_with_axes_wears_the_unit_and_a_pie_has_no_axis_to_wear_it() {
    for kind in [ChartKind::Line, ChartKind::Area, ChartKind::Bar, ChartKind::StackedBar, ChartKind::Scatter] {
        let chart = Chart::create(kind, 480.0, 280.0)
            .with_categories(months())
            .with_y_unit(AzString::from("%"))
            .with_added_series(series("a", &[1.0, 2.0, 3.0, 4.0]));
        assert!(y_labels(chart).iter().all(|t| t.ends_with('%')), "{kind:?}");
    }
    for kind in [ChartKind::Pie, ChartKind::Donut] {
        let chart = Chart::create(kind, 400.0, 300.0)
            .with_categories(months())
            .with_y_unit(AzString::from("%"))
            .with_added_series(series("a", &[1.0, 2.0, 3.0, 4.0]));
        assert!(with_class(&chart.dom(), TICK_CLASS).is_empty(), "{kind:?}");
    }
}

// ---- the room the labels take ----

#[test]
fn a_long_unit_widens_the_gutter_a_short_one_does_not() {
    let short = chart_geometry(&load("%"));
    assert!((short.plot_left - Y_GUTTER).abs() < 0.001, "{}", short.plot_left);
    let long = chart_geometry(&load(" requests per second"));
    assert!(long.plot_left > Y_GUTTER, "{}", long.plot_left);
    assert!(long.frame.width < short.frame.width, "the plot gave the room");
    assert!(long.plot_left <= 640.0 * 0.4 + 0.001, "at most two fifths of the chart");
}

#[test]
fn an_absurd_unit_takes_two_fifths_of_the_chart_and_leaves_a_plot() {
    let junk: String = "m".repeat(10_000);
    let g = chart_geometry(&load(&junk));
    assert!((g.plot_left - 640.0 * 0.4).abs() < 0.01, "{}", g.plot_left);
    assert!(g.frame.width >= MIN_PLOT_PX && g.frame.width.is_finite());
    let _ = load(&junk).dom();
}

#[test]
fn a_small_chart_keeps_its_gutter_whatever_the_unit() {
    let chart = Chart::create(ChartKind::Line, 100.0, 100.0)
        .with_y_unit(AzString::from(" requests per second"))
        .with_added_series(series("a", &[1.0, 2.0]));
    let g = chart_geometry(&chart);
    assert!(g.plot_left >= Y_GUTTER, "{}", g.plot_left);
    assert!(g.frame.width >= MIN_PLOT_PX && g.frame.width.is_finite());
}

// ---- the value in the tooltip ----

#[test]
fn the_tooltip_writes_the_unit_after_the_value() {
    with_state(load("%"), |st| {
        assert_eq!(st.tooltip_text(0, 1, "Other"), "CPU, Feb: 40%");
    });
    with_state(load(" ms"), |st| {
        assert_eq!(st.tooltip_text(0, 3, "Other"), "CPU, Apr: 60 ms");
    });
    with_state(load(""), |st| {
        assert_eq!(st.tooltip_text(0, 3, "Other"), "CPU, Apr: 60");
    });
}

#[test]
fn the_tooltip_of_a_number_axis_and_of_bars_and_of_a_time_axis_writes_the_unit_too() {
    let numbers = Chart::create(ChartKind::Scatter, 640.0, 320.0)
        .with_y_unit(AzString::from("%"))
        .with_added_series(series("CPU", &[10.0, 40.0]));
    with_state(numbers, |st| assert_eq!(st.tooltip_text(0, 1, "Other"), "CPU, 1: 40%"));
    let mut bars = load("kg");
    bars.kind = ChartKind::Bar;
    with_state(bars, |st| assert_eq!(st.tooltip_text(0, 0, "Other"), "CPU, Jan: 10kg"));
    let time = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_x_time(true)
        .with_y_unit(AzString::from("%"))
        .with_added_series(series_xy("CPU", &[(1_796_826_720.0, 10.0), (1_796_826_780.0, 20.0)]));
    with_state(time, |st| assert_eq!(st.tooltip_text(0, 0, "Other"), "CPU, 2026-12-09 14:32: 10%"));
}

#[test]
fn the_tooltip_of_a_pie_writes_the_unit_after_the_slice_value_and_before_the_share() {
    let pie = Chart::create(ChartKind::Pie, 400.0, 300.0)
        .with_categories(months())
        .with_y_unit(AzString::from("kg"))
        .with_added_series(series("Share", &[1.0, 2.0, 3.0, 4.0]));
    with_state(pie, |st| assert_eq!(st.tooltip_text(0, 2, "Other"), "Mar: 3kg (30%)"));
}

// ---- the text of the summary and the table ----

#[test]
fn the_summary_writes_the_unit_after_every_value_that_is_a_y() {
    let text = load(" %").with_added_series(ChartSeries::guide(AzString::from("Limit"), 90.0)).summary();
    assert!(text.as_str().contains("CPU: 4 points, lowest 10 %, highest 60 %, last 60 %"), "{}", text.as_str());
    assert!(text.as_str().ends_with(". guide Limit at 90 %."), "{}", text.as_str());
    let pie = Chart::create(ChartKind::Pie, 400.0, 300.0)
        .with_categories(months())
        .with_y_unit(AzString::from("kg"))
        .with_added_series(series("Share", &[1.0, 2.0, 3.0, 4.0]));
    assert!(pie.summary().as_str().contains(". Mar: 3kg (30%)"), "{}", pie.summary().as_str());
}

#[test]
fn the_table_writes_the_unit_after_every_value_that_is_a_y() {
    let (_, rows) = table_rows(&load("%").with_show_table(true));
    assert_eq!(rows[0], vec!["Jan", "10%"]);
    assert_eq!(rows[3], vec!["Apr", "60%"]);
    let points = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_y_unit(AzString::from("%"))
        .with_added_series(series("a", &[1.0, 2.0]));
    let (_, rows) = table_rows(&points);
    assert_eq!(rows[1], vec!["a", "1", "2%"], "the x is not a y");
    let many: Vec<f64> = (0..=MAX_TABLE_ROWS).map(|i| i as f64).collect();
    let big = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_y_unit(AzString::from("%"))
        .with_added_series(series("a", &many));
    let (head, rows) = table_rows(&big);
    assert_eq!(crate::engine_words::in_english(&head[2]), "Lowest");
    assert_eq!(rows[0][1], "101", "a count of points has no unit");
    assert_eq!(rows[0][2], "0%");
    assert!(rows[0][3].ends_with('%') && rows[0][4].ends_with('%') && rows[0][5].ends_with('%'), "{:?}", rows[0]);
}

#[test]
fn a_value_that_is_not_a_number_has_no_unit_and_a_gap_in_the_table_stays_a_dash() {
    assert_eq!(format_with_unit(5.0, "%"), "5%");
    assert_eq!(format_with_unit(0.0, "%"), "0%");
    assert_eq!(format_with_unit(f64::NAN, "%"), "-");
    assert_eq!(format_with_unit(f64::INFINITY, "%"), "-");
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_categories(months())
        .with_y_unit(AzString::from("%"))
        .with_added_series(series_xy("a", &[(0.0, 1.0), (2.0, f64::NAN)]));
    let (_, rows) = table_rows(&chart);
    assert_eq!(rows[0], vec!["Jan", "1%"]);
    assert_eq!(rows[1], vec!["Feb", "-"], "no point");
    assert_eq!(rows[2], vec!["Mar", "-"], "a point that is not a number");
}
