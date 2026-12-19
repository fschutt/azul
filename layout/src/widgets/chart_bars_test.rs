//! The bars of a chart: square by default, rounded and spaced when the app asks.

use super::{chart_support_test::*, *};

/// A grouped bar chart of two series over three months.
fn bars() -> Chart {
    Chart::create(ChartKind::Bar, 480.0, 280.0)
        .with_categories(months())
        .with_added_series(series("a", &[10.0, 20.0, 5.0]))
        .with_added_series(series("b", &[3.0, 4.0, 30.0]))
}

/// How many curved elements the outlines of the chart's series have.
fn curves_in(chart: Chart) -> usize {
    let dom = chart.dom();
    with_class(&dom, SERIES_CLASS)
        .into_iter()
        .map(|node| {
            let Some(azul_core::dom::SvgNodeData::Path(shape)) = node.root.get_svg_data() else {
                return 0;
            };
            shape
                .rings
                .as_slice()
                .iter()
                .flat_map(|ring| ring.items.as_slice().iter())
                .filter(|e| !matches!(e, SvgPathElement::Line(_)))
                .count()
        })
        .sum()
}

#[test]
fn a_bar_chart_draws_square_bars_unless_the_app_asks_for_a_radius() {
    assert!((bars().bar_radius - 0.0).abs() < f32::EPSILON, "no rounding by default");
    for kind in [ChartKind::Bar, ChartKind::StackedBar] {
        assert_eq!(curves_in(bars().with_kind(kind)), 0, "{kind:?}: square corners");
        assert!(
            curves_in(bars().with_kind(kind).with_bar_radius(BAR_RADIUS_PX)) > 0,
            "{kind:?}: a radius rounds the data end"
        );
    }
}

#[test]
fn a_radius_or_a_gap_that_is_not_a_size_is_nothing() {
    for bad in [-3.0, f32::NAN, f32::INFINITY] {
        let chart = bars().with_bar_radius(bad).with_bar_gap(bad);
        assert!((chart.bar_radius - 0.0).abs() < f32::EPSILON, "radius {bad}");
        assert!((chart.bar_gap - 0.0).abs() < f32::EPSILON, "gap {bad}");
    }
    assert!((bars().bar_gap - SURFACE_GAP_PX).abs() < f32::EPSILON, "the default gap");
}

#[test]
fn the_bars_of_a_group_and_the_segments_of_a_stack_stand_a_gap_apart() {
    for gap in [0.0, 2.0, 6.0] {
        let chart = bars().with_bar_gap(gap);
        let frame = chart_geometry(&chart).frame;
        let rects = bar_rects(ChartKind::Bar, chart.series.as_slice(), &frame, chart.bar_gap);
        let (a, b) = (rects[0][1], rects[1][1]);
        assert!((b.x0 - a.x1 - gap).abs() < 1e-3, "a group's bars are {gap} px apart");

        let stacked = bar_rects(ChartKind::StackedBar, chart.series.as_slice(), &frame, chart.bar_gap);
        let (low, high) = (stacked[0][1], stacked[1][1]);
        assert!((low.top - (high.bottom + gap)).abs() < 1e-3, "a stack's segments are {gap} px apart");
    }
}
