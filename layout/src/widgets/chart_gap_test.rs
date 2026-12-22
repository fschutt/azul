//! The gaps of a line: a value that is not a number is a time nobody measured, and nothing is drawn across it.

use super::{chart_support_test::*, *};

const NONE: f64 = f64::NAN;

/// The first and the last x of every ring of a line, in px of a plot in which one step of x is `step` px wide.
fn spans(values: &[f64], width: f32) -> Vec<(f32, f32)> {
    let chart = Chart::create(ChartKind::Line, width, 200.0).with_added_series(series("Speed", values));
    let frame = chart_geometry(&chart).frame;
    let points = chart.series.as_slice()[0].points.as_slice();
    let shape = line_shape(points, &decimate_line(points, &frame), &frame);
    shape
        .rings
        .as_slice()
        .iter()
        .map(|ring| {
            let xs: Vec<f32> = ring
                .items
                .as_slice()
                .iter()
                .flat_map(|item| match item {
                    SvgPathElement::Line(line) => [line.start.x, line.end.x],
                    other => panic!("a line has straight parts only: {other:?}"),
                })
                .collect();
            (xs[0], xs[xs.len() - 1])
        })
        .collect()
}

#[test]
fn a_line_stops_before_a_gap_and_begins_again_after_it() {
    let whole = spans(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 400.0);
    assert_eq!(whole.len(), 1);
    let parts = spans(&[1.0, 2.0, NONE, 4.0, 5.0, 6.0], 400.0);
    assert_eq!(parts.len(), 2);
    let step = (whole[0].1 - whole[0].0) / 5.0;
    assert!((parts[0].1 - parts[0].0 - step).abs() < 0.01, "from the first point to the second: {parts:?}");
    assert!((parts[1].0 - parts[0].1 - 2.0 * step).abs() < 0.01, "nothing between the second and the fourth: {parts:?}");
}

#[test]
fn a_point_between_two_gaps_is_a_dash_and_gaps_at_the_ends_draw_nothing() {
    let parts = spans(&[NONE, NONE, 3.0, NONE, 4.0, 5.0, NONE], 400.0);
    assert_eq!(parts.len(), 2);
    assert!((parts[0].1 - parts[0].0 - 2.0 * LONE_POINT_PX).abs() < 0.01, "{parts:?}");
    assert_eq!(spans(&[NONE, NONE], 400.0), []);
}

#[test]
fn a_long_line_that_is_thinned_out_keeps_its_gaps() {
    let mut values: Vec<f64> = (0..50_000).map(|at| f64::from(at % 97)).collect();
    values[20_000..30_000].fill(NONE);
    let parts = spans(&values, 400.0);
    assert_eq!(parts.len(), 2);
    let width = parts[1].1 - parts[0].0;
    let gap = (parts[1].0 - parts[0].1) / width;
    assert!((0.19..0.21).contains(&gap), "a fifth of the time is missing: {gap}");
}

#[test]
fn an_area_is_closed_on_both_sides_of_a_gap() {
    let points: Vec<ChartPoint> = [1.0, 2.0, NONE, 4.0, 5.0].iter().enumerate().map(|(at, y)| ChartPoint::create(at as f64, *y)).collect();
    let chart = Chart::create(ChartKind::Area, 400.0, 200.0).with_added_series(ChartSeries::create(AzString::from("Speed"), ChartPointVec::from_vec(points.clone())));
    let frame = chart_geometry(&chart).frame;
    let shape = area_shape(&points, &decimate_line(&points, &frame), &frame, frame.height);
    assert_eq!(shape.rings.as_slice().len(), 2);
    for ring in shape.rings.as_slice() {
        // Two points on the line, two on the baseline, and back.
        assert_eq!(ring.items.as_slice().len(), 4);
    }
}
