//! The guide lines of a chart: one dashed line across the plot at one value, named at its right end. What fits them into the y
//! axis, what the pointer and the keys do with them, and what a chart that has nothing else, or only bad values, does.

use azul_core::window::VirtualKeyCode as K;
use azul_css::props::property::CssPropertyType;

use super::{chart_support_test::*, *};

/// North: four values, 10 to 60.
fn north() -> ChartSeries {
    series("North", &[10.0, 40.0, 25.0, 60.0])
}

/// A line chart of North alone.
fn plot() -> Chart {
    Chart::create(ChartKind::Line, 640.0, 320.0).with_added_series(north())
}

/// A guide line named `name` at `y`.
fn guide(name: &str, y: f64) -> ChartSeries {
    ChartSeries::guide(AzString::from(name), y)
}

/// The value of the `stroke-dasharray` attribute of `node`.
fn dasharray(node: &Dom) -> Option<String> {
    node.root.attributes().as_ref().iter().find_map(|a| match a {
        AttributeType::Custom(nv) if nv.attr_name.as_str() == "stroke-dasharray" => Some(nv.value.as_str().to_string()),
        _ => None,
    })
}

/// The widths of the stroke `node` declares, in px (the light and the dark skin each declare one).
fn stroke_widths(node: &Dom) -> Vec<f32> {
    props_of(node, CssPropertyType::BorderTopWidth)
        .iter()
        .filter_map(|p| match p {
            CssProperty::BorderTopWidth(v) => v.get_property().and_then(|w| w.inner.to_pixels_absolute().into_option()),
            _ => None,
        })
        .collect()
}

/// The place of the first node of `dom` that has the class `class`, in document order.
fn place(dom: &Dom, class: &str) -> usize {
    all_nodes(dom).iter().position(|n| has_class(n, class)).unwrap_or_else(|| panic!("no node with the class {class}"))
}

// ---- the series that is a guide ----

#[test]
fn a_guide_is_a_series_of_one_value_that_is_marked_as_a_guide() {
    let g = guide("Limit", 90.0);
    assert!(g.guide && !g.hidden);
    assert_eq!(g.name.as_str(), "Limit");
    assert_eq!(g.points.len(), 1);
    assert_eq!(guide_value(&g), Some(90.0));
    assert!(!north().guide && !north().hidden, "a series made as data is neither");
    assert!(north().is_drawn_data() && !g.is_drawn_data());
}

#[test]
fn a_guide_reads_the_first_point_of_its_series_and_a_data_series_has_no_guide_value() {
    assert_eq!(guide_value(&north()), None);
    let mut s = north();
    s.set_guide(true);
    assert_eq!(guide_value(&s), Some(10.0), "the first point");
    s.set_guide(false);
    assert_eq!(guide_value(&s), None);
    assert_eq!(guide_value(&north().with_guide(true)), Some(10.0));
}

#[test]
fn a_guide_with_no_number_marks_nothing() {
    assert_eq!(guide_value(&guide("a", f64::NAN)), None);
    assert_eq!(guide_value(&guide("a", f64::INFINITY)), None);
    assert_eq!(guide_value(&guide("a", f64::NEG_INFINITY)), None);
    let empty = ChartSeries::create(AzString::from("a"), ChartPointVec::from_vec(Vec::new())).with_guide(true);
    assert_eq!(guide_value(&empty), None);
}

// ---- what is drawn ----

#[test]
fn a_guide_is_one_open_ring_straight_across_the_plot() {
    let shape = guide_shape(40.0, 300.0);
    let rings = shape.rings.as_slice();
    assert_eq!(rings.len(), 1);
    let items = rings[0].items.as_slice();
    assert_eq!(items.len(), 1, "one straight element, however wide the plot");
    match &items[0] {
        SvgPathElement::Line(l) => assert_eq!((l.start.x, l.start.y, l.end.x, l.end.y), (0.0, 40.0, 300.0, 40.0)),
        other => panic!("a guide is a straight line, not {other:?}"),
    }
}

#[test]
fn a_built_chart_draws_its_guide_at_its_value_dashed_and_one_and_a_half_pixels_wide() {
    let chart = plot().with_added_series(guide("Limit", 50.0));
    let frame = chart_geometry(&chart).frame;
    let dom = chart.dom();
    let guides = with_class(&dom, GUIDE_CLASS);
    assert_eq!(guides.len(), 1);
    let drawn = segments(guides[0]);
    assert_eq!(drawn.len(), 1);
    let y = frame.px_y(50.0);
    assert!((drawn[0].1 - y).abs() < 0.01 && (drawn[0].3 - y).abs() < 0.01, "{drawn:?} at {y}");
    assert_eq!((drawn[0].0, drawn[0].2), (0.0, frame.width), "from the left edge to the right one");
    assert_eq!(dasharray(guides[0]).as_deref(), Some("6 4"), "{GUIDE_DASH_PX} long, {GUIDE_GAP_PX} apart");
    let widths = stroke_widths(guides[0]);
    assert!(!widths.is_empty() && widths.iter().all(|w| (w - GUIDE_WIDTH_PX).abs() < 0.001), "{widths:?}");
    assert!(dasharray(with_class(&dom, SERIES_CLASS)[0]).is_none(), "a data line is solid");
}

#[test]
fn a_guide_is_named_above_its_right_end_in_text_and_a_nameless_one_has_no_label() {
    let dom = plot().with_added_series(guide("Limit", 50.0)).dom();
    let labels = with_class(&dom, GUIDE_LABEL_CLASS);
    assert_eq!(labels.len(), 1);
    assert_eq!(texts(labels[0]), vec!["Limit"]);
    let bare = plot().with_added_series(guide("", 50.0)).dom();
    assert_eq!(with_class(&bare, GUIDE_CLASS).len(), 1);
    assert!(with_class(&bare, GUIDE_LABEL_CLASS).is_empty());
}

#[test]
fn a_guide_goes_over_the_series_and_under_the_overlay_that_takes_the_pointer() {
    let dom = plot().with_added_series(guide("Limit", 50.0)).dom();
    assert!(place(&dom, SERIES_CLASS) < place(&dom, GUIDE_CLASS));
    assert!(place(&dom, BASELINE_CLASS) < place(&dom, GUIDE_CLASS));
    assert!(place(&dom, GUIDE_CLASS) < place(&dom, OVERLAY_CLASS));
}

#[test]
fn a_guide_is_no_entry_of_the_legend_and_no_row_of_the_table() {
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_added_series(north())
        .with_added_series(series("South", &[5.0, 15.0, 35.0, 30.0]))
        .with_added_series(guide("Limit", 50.0));
    let dom = chart.clone().dom();
    assert_eq!(with_class(&dom, LEGEND_ITEM_CLASS).len(), 2, "two series, no guide");
    let (_, rows) = table_rows(&chart.with_show_table(true));
    assert!(rows.iter().all(|r| r[0] != "Limit"), "{rows:?}");
    assert_eq!(rows.len(), 8);
}

#[test]
fn a_single_series_with_a_guide_has_no_legend() {
    let dom = plot().with_added_series(guide("Limit", 50.0)).dom();
    assert!(with_class(&dom, LEGEND_CLASS).is_empty());
    assert!(!chart_geometry(&plot().with_added_series(guide("Limit", 50.0))).legend);
}

#[test]
fn the_summary_names_a_guide_after_the_series() {
    let text = plot().with_added_series(guide("Limit", 90.0)).summary();
    assert!(text.as_str().contains("of 1 series"), "{}", text.as_str());
    assert!(text.as_str().ends_with(". guide Limit at 90."), "{}", text.as_str());
}

// ---- how the guide fits the axes ----

#[test]
fn a_guide_above_the_data_raises_the_top_of_the_plot_and_one_below_lowers_the_bottom() {
    let plain = chart_geometry(&plot()).frame;
    assert!(plain.y_max < 95.0 && plain.y_min > -25.0, "{plain:?}");
    let above = chart_geometry(&plot().with_added_series(guide("Limit", 95.0))).frame;
    assert!(above.y_max >= 95.0, "{above:?}");
    let below = chart_geometry(&plot().with_added_series(guide("Floor", -25.0))).frame;
    assert!(below.y_min <= -25.0, "{below:?}");
}

#[test]
fn a_guide_inside_the_range_of_the_data_changes_nothing() {
    let plain = chart_geometry(&plot()).frame;
    let with = chart_geometry(&plot().with_added_series(guide("Limit", 30.0))).frame;
    assert_eq!(plain, with);
}

#[test]
fn a_guide_never_widens_the_x_extent() {
    let timed = || {
        Chart::create(ChartKind::Line, 640.0, 320.0).with_added_series(series_xy("t", &[(100.0, 1.0), (103.0, 2.0)]))
    };
    let plain = chart_geometry(&timed()).frame;
    let with = chart_geometry(&timed().with_added_series(guide("Limit", 5.0))).frame;
    assert_eq!((plain.x_min, plain.x_max), (with.x_min, with.x_max));
}

#[test]
fn a_guide_that_is_hidden_or_has_no_number_neither_fits_nor_draws() {
    let plain = chart_geometry(&plot()).frame;
    for g in [guide("a", 95.0).with_hidden(true), guide("a", f64::NAN), guide("a", f64::INFINITY)] {
        let chart = plot().with_added_series(g);
        assert_eq!(chart_geometry(&chart).frame, plain);
        let dom = chart.dom();
        assert!(with_class(&dom, GUIDE_CLASS).is_empty());
        assert!(with_class(&dom, GUIDE_LABEL_CLASS).is_empty());
    }
}

#[test]
fn every_guide_of_several_is_drawn_in_its_own_place() {
    let chart = plot()
        .with_added_series(guide("Warn", 45.0))
        .with_added_series(guide("Crit", 80.0))
        .with_added_series(guide("Warn again", 45.0));
    let frame = chart_geometry(&chart).frame;
    let dom = chart.dom();
    let ys: Vec<f32> = with_class(&dom, GUIDE_CLASS).iter().map(|g| segments(g)[0].1).collect();
    assert_eq!(ys.len(), 3);
    assert!((ys[0] - frame.px_y(45.0)).abs() < 0.01);
    assert!((ys[1] - frame.px_y(80.0)).abs() < 0.01);
    assert!((ys[2] - frame.px_y(45.0)).abs() < 0.01);
    assert!(ys[1] < ys[0], "a higher value is nearer the top");
}

// ---- the pointer and the keys ----

fn walkers() -> Chart {
    Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_added_series(guide("Limit", 50.0))
        .with_added_series(north())
        .with_added_series(guide("Max", 55.0))
        .with_added_series(series("South", &[5.0, 15.0, 35.0, 30.0]))
}

#[test]
fn a_guide_has_no_point_to_land_on() {
    with_state(walkers(), |st| {
        assert_eq!(st.point_px(0, 0), None);
        assert_eq!(st.point_px(2, 0), None);
        assert!(st.point_px(1, 0).is_some() && st.point_px(3, 0).is_some());
        let y = st.frame.px_y(50.0);
        for x in [0.0, 80.0, 200.0, st.frame.width] {
            let (s, _) = st.hit(x, y).expect("a point of a data series is near");
            assert!(s == 1 || s == 3, "the pointer found series {s}");
        }
    });
}

#[test]
fn the_keys_start_on_the_first_data_series_and_skip_the_guides_between() {
    with_state(walkers(), |st| {
        assert_eq!(st.step(K::Right), Some(Some((1, 0))), "the first key shows the first data point");
        let mut at = probe(st);
        at.hovered = Some((1, 2));
        assert_eq!(at.step(K::Down), Some(Some((3, 2))), "Down passes the guide at 2");
        at.hovered = Some((3, 2));
        assert_eq!(at.step(K::Down), Some(Some((3, 2))), "and stops at the last data series");
        assert_eq!(at.step(K::Up), Some(Some((1, 2))), "Up passes it the other way");
        at.hovered = Some((1, 2));
        assert_eq!(at.step(K::Up), Some(Some((1, 2))), "and does not land on the guide at 0");
        assert_eq!(at.step(K::End), Some(Some((1, 3))));
        assert_eq!(at.step(K::Home), Some(Some((1, 0))));
    });
}

#[test]
fn a_chart_of_guides_alone_takes_no_key() {
    let only = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_added_series(guide("Warn", 20.0))
        .with_added_series(guide("Crit", 80.0));
    with_state(only, |st| {
        for key in [K::Left, K::Right, K::Up, K::Down, K::Home, K::End] {
            assert_eq!(st.step(key), None, "{key:?}");
        }
        assert_eq!(st.hit(100.0, 100.0), None);
        assert_eq!(st.markers, 2, "a marker per series, hidden until a point is shown");
    });
}

// ---- a chart that is only guides, or only bad numbers ----

#[test]
fn a_chart_of_only_guides_fits_them_and_draws_nothing_else() {
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_added_series(guide("Warn", 20.0))
        .with_added_series(guide("Crit", 80.0));
    let g = chart_geometry(&chart);
    assert!(g.y_ticks.is_some());
    assert!(g.frame.y_min <= 20.0 && g.frame.y_max >= 80.0, "{:?}", g.frame);
    assert!(!g.legend);
    let dom = chart.dom();
    assert_eq!(with_class(&dom, GUIDE_CLASS).len(), 2);
    assert!(with_class(&dom, SERIES_CLASS).is_empty());
    assert!(with_class(&dom, LEGEND_CLASS).is_empty());
}

#[test]
fn a_guide_is_drawn_on_every_chart_that_has_axes_and_on_no_pie() {
    for kind in [ChartKind::Line, ChartKind::Area, ChartKind::Bar, ChartKind::StackedBar, ChartKind::Scatter] {
        let chart = Chart::create(kind, 480.0, 280.0)
            .with_categories(months())
            .with_added_series(series("a", &[10.0, 20.0, 30.0, 40.0]))
            .with_added_series(guide("Limit", 50.0));
        let frame = chart_geometry(&chart).frame;
        let dom = chart.dom();
        let guides = with_class(&dom, GUIDE_CLASS);
        assert_eq!(guides.len(), 1, "{kind:?}");
        assert!((segments(guides[0])[0].1 - frame.px_y(50.0)).abs() < 0.01, "{kind:?}");
    }
    for kind in [ChartKind::Pie, ChartKind::Donut] {
        let chart = Chart::create(kind, 400.0, 300.0)
            .with_categories(months())
            .with_added_series(guide("Limit", 50.0))
            .with_added_series(series("Share", &[1.0, 2.0, 3.0, 4.0]));
        let dom = chart.dom();
        assert!(with_class(&dom, GUIDE_CLASS).is_empty(), "{kind:?}: a pie has no axis to mark");
        assert_eq!(with_class(&dom, SERIES_CLASS).len(), 4, "{kind:?}: the slices are those of the first data series");
    }
}

#[test]
fn a_guide_takes_no_room_in_a_group_of_bars() {
    let data = [series("a", &[1.0, 2.0, 3.0, 4.0]), series("b", &[4.0, 3.0, 2.0, 1.0])];
    let frame = chart_geometry(
        &Chart::create(ChartKind::Bar, 480.0, 280.0)
            .with_categories(months())
            .with_added_series(data[0].clone())
            .with_added_series(data[1].clone()),
    )
    .frame;
    let plain = bar_rects(ChartKind::Bar, &data, &frame, SURFACE_GAP_PX);
    let with = bar_rects(ChartKind::Bar, &[guide("Limit", 3.0), data[0].clone(), data[1].clone()], &frame, SURFACE_GAP_PX);
    assert!(with[0].is_empty(), "a guide has no bars");
    for (before, after) in plain.iter().zip(&with[1..]) {
        assert_eq!(before.len(), after.len());
        for (a, b) in before.iter().zip(after) {
            assert_eq!((a.x0, a.x1, a.top, a.bottom), (b.x0, b.x1, b.top, b.bottom));
        }
    }
}

#[test]
fn a_guide_of_a_chart_with_values_that_are_not_numbers_still_lies_where_it_says() {
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_added_series(series("a", &[f64::NAN, 2.0, f64::INFINITY, 8.0, f64::NEG_INFINITY]))
        .with_added_series(guide("Limit", 5.0));
    let frame = chart_geometry(&chart).frame;
    assert!(frame.y_min.is_finite() && frame.y_max.is_finite());
    let dom = chart.dom();
    let guides = with_class(&dom, GUIDE_CLASS);
    assert_eq!(guides.len(), 1);
    assert!((segments(guides[0])[0].1 - frame.px_y(5.0)).abs() < 0.01);
}

#[test]
fn a_guide_is_one_element_and_the_series_beside_it_is_decimated_at_half_a_million_points() {
    let points: Vec<ChartPoint> = (0..500_000).map(|i| ChartPoint::create(f64::from(i), (f64::from(i) * 0.01).sin())).collect();
    let chart = Chart::create(ChartKind::Line, 800.0, 300.0)
        .with_added_series(ChartSeries::create(AzString::from("Signal"), ChartPointVec::from_vec(points)))
        .with_added_series(guide("Limit", 0.5));
    let width = chart_geometry(&chart).frame.width;
    let dom = chart.dom();
    assert_eq!(segments(with_class(&dom, GUIDE_CLASS)[0]).len(), 1, "one element, not one per point");
    assert!(segments(with_class(&dom, SERIES_CLASS)[0]).len() <= 4 * (width as usize + 2));
}
