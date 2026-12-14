//! The category axis of a bar chart: how many labels it writes under the bars, whatever the number of categories.

use super::{chart_support_test::*, *};

/// A bar chart of `n` categories named `c0`, `c1`, ..., 640 px wide.
fn bars(n: usize) -> Chart {
    Chart::create(ChartKind::Bar, 640.0, 320.0)
        .with_categories(StringVec::from_vec((0..n).map(|i| AzString::from(format!("c{i}"))).collect()))
        .with_added_series(series("Counts", &(0..n).map(|i| (i % 7) as f64).collect::<Vec<_>>()))
}

/// The tick labels that name a category (the y ticks are numbers).
fn category_labels(chart: Chart) -> usize {
    tick_texts(&chart.dom()).iter().filter(|t| t.starts_with('c')).count()
}

#[test]
fn the_labels_under_the_bars_are_a_label_width_apart_however_many_categories_there_are() {
    let width = chart_geometry(&bars(10)).frame.width;
    let room = (width / CATEGORY_LABEL_PX) as usize + 1;
    // fewer bands than pixels: one label for every CATEGORY_LABEL_PX of the axis (the first of
    // every few bands), as before
    for n in [10, 100, 500] {
        let labels = category_labels(bars(n));
        assert!(labels <= room, "{n} categories: {labels} labels, room for {room}");
    }
    // more bands than pixels: a band is a fraction of a pixel and a label still takes its width
    for n in [2_000, 20_000, 200_000] {
        let labels = category_labels(bars(n));
        assert!(
            (1..=room).contains(&labels),
            "{n} categories: {labels} labels, room for {room} (they overlapped when every 56th band got one)"
        );
    }
}

#[test]
fn a_bar_chart_of_a_hundred_thousand_categories_builds_a_few_hundred_nodes_not_thousands() {
    let dom = bars(100_000).dom();
    let nodes = all_nodes(&dom).len();
    assert!(nodes < 400, "{nodes} nodes");
}
