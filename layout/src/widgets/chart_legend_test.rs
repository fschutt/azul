//! A series that is hidden, and the legend that shows and toggles it: what a hidden series leaves out (its marks, the y fit,
//! the keys, the pointer), what it keeps (its colour slot, its place in the legend, the x axis), how an entry looks and is
//! named, and what a click or a key on an entry tells the app.

use std::sync::{Arc, Mutex};

use azul_core::{styled_dom::StyledDom, window::VirtualKeyCode as K};
use azul_css::props::{property::CssPropertyType, style::StyleTextDecoration};

use super::{chart_support_test::*, *};
use crate::widgets::roving::test_support as rv;

/// Three series of four values; the series at the indices in `hidden` are hidden.
fn trio_hiding(hidden: &[usize]) -> Chart {
    Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_added_series(series("North", &[10.0, 40.0, 25.0, 60.0]).with_hidden(hidden.contains(&0)))
        .with_added_series(series("South", &[5.0, 15.0, 35.0, 30.0]).with_hidden(hidden.contains(&1)))
        .with_added_series(series("West", &[20.0, 22.0, 18.0, 24.0]).with_hidden(hidden.contains(&2)))
}

fn trio() -> Chart {
    trio_hiding(&[])
}

/// Everything `node` declares, as one text: two nodes that look the same have the same text.
fn look(node: &Dom) -> String {
    format!("{:?}", node.root.style)
}

/// The opacity `node` declares, from 0 to 1.
fn opacity_of(node: &Dom) -> Option<f32> {
    props_of(node, CssPropertyType::Opacity).iter().find_map(|p| match p {
        CssProperty::Opacity(v) => v.get_property().map(|o| o.inner.normalized()),
        _ => None,
    })
}

/// Whether `node` declares a line through its text.
fn struck(node: &Dom) -> bool {
    props_of(node, CssPropertyType::TextDecoration)
        .iter()
        .any(|p| matches!(p, CssProperty::TextDecoration(v) if matches!(v.get_property(), Some(StyleTextDecoration::LineThrough))))
}

/// The name a node tells assistive technology.
fn spoken(node: &Dom) -> Option<String> {
    node.root
        .get_accessibility_info()
        .and_then(|a| a.accessibility_name.as_ref().map(crate::engine_words::in_english))
}

type Log = Arc<Mutex<Vec<ChartSelection>>>;

/// A hook that writes what it is told to the log it was given as data.
extern "C" fn record(mut data: RefAny, _info: CallbackInfo, selection: ChartSelection) -> Update {
    if let Some(log) = data.downcast_ref::<Log>() {
        log.lock().expect("log").push(selection);
    }
    Update::RefreshDom
}

/// A hook that does nothing.
extern "C" fn nothing(_: RefAny, _: CallbackInfo, _: ChartSelection) -> Update {
    Update::DoNothing
}

/// The styled DOM of `chart` with a legend hook that logs, and the log.
fn logged(chart: Chart) -> (StyledDom, Log) {
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    let styled =
        StyledDom::create_from_dom(chart.with_on_legend(RefAny::new(log.clone()), record as ChartOnSelectCallbackType).dom());
    (styled, log)
}

fn click() -> EventFilter {
    EventFilter::Hover(HoverEventFilter::Click)
}

// ---- the fields ----

#[test]
fn a_chart_made_new_has_no_time_axis_no_unit_and_no_legend_hook() {
    let chart = Chart::create(ChartKind::Line, 400.0, 200.0);
    assert!(!chart.x_time);
    assert_eq!(chart.y_unit.as_str(), "");
    assert!(chart.on_legend.is_none());
    let s = series("a", &[1.0]);
    assert!(!s.guide && !s.hidden);
}

#[test]
fn the_setters_and_the_builders_write_the_same_fields() {
    let mut s = series("a", &[1.0]);
    s.set_hidden(true);
    assert!(s.hidden);
    s.set_hidden(false);
    assert!(!s.hidden);
    assert!(series("a", &[1.0]).with_hidden(true).hidden);
    let mut chart = Chart::create(ChartKind::Line, 400.0, 200.0);
    chart.set_on_legend(RefAny::new(0u8), nothing as ChartOnSelectCallbackType);
    assert!(chart.on_legend.is_some());
    assert!(Chart::create(ChartKind::Line, 400.0, 200.0)
        .with_on_legend(RefAny::new(0u8), nothing as ChartOnSelectCallbackType)
        .on_legend
        .is_some());
}

// ---- what a hidden series leaves out ----

#[test]
fn a_hidden_series_is_not_drawn_and_keeps_its_entry_in_the_legend() {
    let dom = trio_hiding(&[1]).dom();
    assert_eq!(with_class(&dom, SERIES_CLASS).len(), 2);
    assert_eq!(with_class(&dom, LEGEND_ITEM_CLASS).len(), 3);
    let names = texts(with_class(&dom, LEGEND_CLASS)[0]);
    assert_eq!(names, vec!["North", "South", "West"]);
}

#[test]
fn a_series_keeps_its_colour_slot_whether_the_ones_before_it_are_shown_or_hidden() {
    let shown = trio().dom();
    let hidden = trio_hiding(&[1]).dom();
    let (a, b) = (with_class(&shown, SERIES_CLASS), with_class(&hidden, SERIES_CLASS));
    assert_eq!((a.len(), b.len()), (3, 2));
    assert_eq!(look(a[0]), look(b[0]), "North stays North's colour");
    assert_eq!(look(a[2]), look(b[1]), "West stays West's colour, as the second line drawn");
    assert_ne!(look(a[1]), look(a[2]), "the slots do differ");
    let (a, b) = (with_class(&shown, SWATCH_CLASS), with_class(&hidden, SWATCH_CLASS));
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(look(x), look(y), "a swatch is the colour of its series, hidden or not");
    }
}

#[test]
fn a_hidden_series_does_not_move_the_x_axis_or_the_categories() {
    let long = |hidden: bool| {
        Chart::create(ChartKind::Line, 640.0, 320.0)
            .with_added_series(series("a", &[1.0, 2.0, 3.0]))
            .with_added_series(series("b", &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0]).with_hidden(hidden))
    };
    let (shown, hidden) = (chart_geometry(&long(false)), chart_geometry(&long(true)));
    assert_eq!((shown.frame.x_min, shown.frame.x_max), (hidden.frame.x_min, hidden.frame.x_max));
    assert_eq!(shown.x_ticks, hidden.x_ticks, "the x labels stay where they were");
    assert!(shown.x_ticks.is_some());
    let bars = |hidden: bool| {
        Chart::create(ChartKind::Bar, 640.0, 320.0)
            .with_added_series(series("a", &[1.0, 2.0, 3.0]))
            .with_added_series(series("b", &[1.0, 2.0, 3.0, 4.0, 5.0]).with_hidden(hidden))
    };
    assert_eq!(chart_geometry(&bars(false)).frame.bands, 5);
    assert_eq!(chart_geometry(&bars(true)).frame.bands, 5, "the bands are those of the longest series, hidden or not");
}

#[test]
fn a_hidden_series_does_not_stretch_the_y_axis() {
    let wide = |hidden: bool| {
        Chart::create(ChartKind::Line, 640.0, 320.0)
            .with_added_series(series("a", &[1.0, 2.0, 3.0, 4.0]))
            .with_added_series(series("b", &[100.0, 500.0, 900.0, 1000.0]).with_hidden(hidden))
    };
    assert!(chart_geometry(&wide(false)).frame.y_max >= 1000.0);
    let fit = chart_geometry(&wide(true)).frame;
    assert!(fit.y_max >= 4.0 && fit.y_max < 10.0, "{fit:?}");
}

#[test]
fn a_hidden_series_of_a_stack_is_not_stacked() {
    let stack = |hidden: bool| {
        Chart::create(ChartKind::StackedBar, 640.0, 320.0)
            .with_categories(months())
            .with_added_series(series("a", &[1.0, 2.0, 3.0, 4.0]))
            .with_added_series(series("b", &[100.0, 100.0, 100.0, 100.0]).with_hidden(hidden))
    };
    assert!(chart_geometry(&stack(false)).frame.y_max >= 100.0);
    assert!(chart_geometry(&stack(true)).frame.y_max < 10.0);
}

#[test]
fn the_bars_of_a_hidden_series_are_gone_and_the_others_take_its_room() {
    // A narrow chart: the bars are not held at their greatest thickness, so a bar that has more room is thicker.
    let bars = |hidden: bool| {
        Chart::create(ChartKind::Bar, 200.0, 320.0)
            .with_categories(months())
            .with_added_series(series("a", &[1.0, 2.0, 3.0, 4.0]))
            .with_added_series(series("b", &[4.0, 3.0, 2.0, 1.0]).with_hidden(hidden))
    };
    let width = |chart: Chart| with_state(chart, |st| (st.bars[0][0].x1 - st.bars[0][0].x0, st.bars[1].len()));
    let (both, b_bars) = width(bars(false));
    let (alone, none) = width(bars(true));
    assert_eq!(b_bars, 4);
    assert_eq!(none, 0, "no bar of the hidden series");
    assert!(alone > both + 1.0, "{alone} px alone, {both} px beside another");
    with_state(bars(true), |st| {
        assert_eq!(st.point_px(1, 0), None);
        for x in (0..=200).step_by(5) {
            if let Some((s, _)) = st.hit(x as f32, 100.0) {
                assert_eq!(s, 0, "the pointer hit a hidden series' bar");
            }
        }
    });
}

#[test]
fn every_kind_of_chart_leaves_a_hidden_series_out() {
    for (kind, parts) in [
        (ChartKind::Line, 1),
        (ChartKind::Area, 2),
        (ChartKind::Bar, 1),
        (ChartKind::StackedBar, 1),
        (ChartKind::Scatter, 1),
    ] {
        let chart = Chart::create(kind, 480.0, 280.0)
            .with_categories(months())
            .with_added_series(series("a", &[1.0, 2.0, 3.0, 4.0]))
            .with_added_series(series("b", &[4.0, 3.0, 2.0, 1.0]).with_hidden(true));
        let dom = chart.dom();
        assert_eq!(with_class(&dom, SERIES_CLASS).len(), parts, "{kind:?}: the marks of one series");
        assert_eq!(with_class(&dom, LEGEND_ITEM_CLASS).len(), 2, "{kind:?}");
    }
}

#[test]
fn a_pie_has_no_series_to_hide_and_draws_its_slices_whatever_hidden_says() {
    for kind in [ChartKind::Pie, ChartKind::Donut] {
        let chart = Chart::create(kind, 400.0, 300.0)
            .with_categories(months())
            .with_added_series(series("Share", &[1.0, 2.0, 3.0, 4.0]).with_hidden(true));
        let dom = chart.dom();
        assert_eq!(with_class(&dom, SERIES_CLASS).len(), 4, "{kind:?}");
        assert_eq!(with_class(&dom, LEGEND_ITEM_CLASS).len(), 4, "{kind:?}: an entry per slice");
    }
}

#[test]
fn the_summary_and_the_table_tell_what_is_shown_and_what_is_hidden() {
    let chart = trio_hiding(&[1]);
    let text = chart.summary();
    assert!(text.as_str().contains(". South (hidden): 4 points"), "{}", text.as_str());
    assert!(!text.as_str().contains("North (hidden)"));
    let (_, rows) = table_rows(&chart.with_show_table(true));
    assert!(rows.iter().all(|r| r[0] != "South"), "{rows:?}");
    assert_eq!(rows.len(), 8, "two series of four points");
}

// ---- the pointer and the keys ----

#[test]
fn the_pointer_and_the_keys_never_land_on_a_hidden_series() {
    with_state(trio_hiding(&[1]), |st| {
        assert_eq!(st.point_px(1, 0), None);
        assert!(st.point_px(0, 0).is_some() && st.point_px(2, 0).is_some());
        for x in (0..=640).step_by(20) {
            for y in (0..=300).step_by(30) {
                if let Some((s, _)) = st.hit(x as f32, y as f32) {
                    assert_ne!(s, 1, "the pointer found a hidden series at ({x}, {y})");
                }
            }
        }
        assert_eq!(st.step(K::Right), Some(Some((0, 0))));
        let mut at = probe(st);
        at.hovered = Some((0, 2));
        assert_eq!(at.step(K::Down), Some(Some((2, 2))), "Down passes the hidden series");
        at.hovered = Some((2, 2));
        assert_eq!(at.step(K::Up), Some(Some((0, 2))), "Up too");
    });
}

#[test]
fn the_keys_start_past_a_hidden_first_series() {
    with_state(trio_hiding(&[0]), |st| {
        assert_eq!(st.step(K::Right), Some(Some((1, 0))));
        assert_eq!(st.step(K::Down), Some(Some((1, 0))));
        assert_eq!(st.step(K::End), Some(Some((1, 3))));
    });
}

// ---- a chart with every series hidden, or none to show ----

#[test]
fn a_chart_with_every_series_hidden_builds_with_an_empty_plot_and_a_legend_to_bring_them_back() {
    let chart = trio_hiding(&[0, 1, 2]);
    let g = chart_geometry(&chart);
    assert!(g.frame.y_min.is_finite() && g.frame.y_max > g.frame.y_min, "{:?}", g.frame);
    assert!(g.y_ticks.is_some() && g.legend);
    let dom = chart.clone().dom();
    assert!(with_class(&dom, SERIES_CLASS).is_empty());
    let items = with_class(&dom, LEGEND_ITEM_CLASS);
    assert_eq!(items.len(), 3);
    assert!(items.iter().all(|i| opacity_of(i).is_some()), "every entry is dimmed");
    with_state(chart, |st| {
        for key in [K::Left, K::Right, K::Up, K::Down, K::Home, K::End] {
            assert_eq!(st.step(key), None, "{key:?}");
        }
        assert_eq!(st.hit(100.0, 100.0), None);
    });
}

#[test]
fn a_series_that_is_empty_or_all_bad_numbers_builds_hidden_or_shown() {
    let empty = ChartSeries::create(AzString::from("empty"), ChartPointVec::from_vec(Vec::new()));
    let bad = series("bad", &[f64::NAN, f64::INFINITY, f64::NEG_INFINITY]);
    for hidden in [false, true] {
        let chart = Chart::create(ChartKind::Line, 400.0, 240.0)
            .with_added_series(empty.clone().with_hidden(hidden))
            .with_added_series(bad.clone().with_hidden(hidden))
            .with_added_series(series("fine", &[1.0, 2.0]).with_hidden(hidden));
        let g = chart_geometry(&chart);
        assert!(g.frame.y_min.is_finite() && g.frame.y_max.is_finite());
        let dom = chart.dom();
        assert_eq!(with_class(&dom, LEGEND_ITEM_CLASS).len(), 3);
    }
}

#[test]
fn every_kind_of_chart_builds_with_every_series_hidden() {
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
            .with_categories(months())
            .with_added_series(series("a", &[1.0, 2.0, 3.0, 4.0]).with_hidden(true))
            .with_added_series(series("b", &[4.0, 3.0, 2.0, 1.0]).with_hidden(true))
            .dom();
    }
}

#[test]
fn a_hidden_series_of_half_a_million_points_is_not_drawn_and_sets_no_axis() {
    let points: Vec<ChartPoint> = (0..500_000).map(|i| ChartPoint::create(f64::from(i), f64::from(i % 97))).collect();
    let chart = Chart::create(ChartKind::Line, 800.0, 300.0)
        .with_added_series(ChartSeries::create(AzString::from("Big"), ChartPointVec::from_vec(points)).with_hidden(true))
        .with_added_series(series("Small", &[1.0, 2.0, 3.0]));
    let y = chart_geometry(&chart).frame.y_max;
    assert!(y < 10.0, "the hidden series' 96 does not count: {y}");
    let dom = chart.dom();
    assert_eq!(with_class(&dom, SERIES_CLASS).len(), 1, "one line drawn");
}

// ---- the legend entries ----

#[test]
fn a_hidden_entry_is_dimmed_and_struck_through_and_a_shown_one_is_neither() {
    let dom = trio_hiding(&[1]).dom();
    let items = with_class(&dom, LEGEND_ITEM_CLASS);
    let want = HIDDEN_LEGEND_OPACITY as f32 / 100.0;
    let dimmed = opacity_of(items[1]).expect("the hidden entry is dimmed");
    assert!((dimmed - want).abs() < 0.001, "{dimmed}");
    assert!(opacity_of(items[0]).is_none() && opacity_of(items[2]).is_none());
    let labels: Vec<&Dom> = items.iter().map(|i| with_class(i, LEGEND_LABEL_CLASS)[0]).collect();
    assert_eq!(labels.iter().map(|l| struck(l)).collect::<Vec<_>>(), vec![false, true, false]);
}

#[test]
fn without_a_hook_an_entry_is_plain_text_and_not_a_stop_of_the_tab_key() {
    let dom = trio_hiding(&[1]).dom();
    for item in with_class(&dom, LEGEND_ITEM_CLASS) {
        assert!(item.root.get_tab_index().is_none());
        assert!(item.root.get_callbacks().as_ref().is_empty());
        assert!(!item.root.is_activatable());
        assert!(spoken(item).is_none());
    }
    let stops = all_nodes(&dom).into_iter().filter(|n| n.root.get_tab_index().is_some()).count();
    assert_eq!(stops, 1, "the chart is ONE Tab stop");
}

#[test]
fn with_a_hook_an_entry_is_a_button_named_after_its_series_and_whether_it_is_shown() {
    let dom = trio_hiding(&[1]).with_on_legend(RefAny::new(0u8), nothing as ChartOnSelectCallbackType).dom();
    let items = with_class(&dom, LEGEND_ITEM_CLASS);
    let names: Vec<Option<String>> = items.iter().map(|i| spoken(i)).collect();
    assert_eq!(
        names,
        vec![Some("North, shown".to_string()), Some("South, hidden".to_string()), Some("West, shown".to_string())]
    );
    for item in &items {
        assert_eq!(item.root.get_accessibility_info().map(|a| a.role), Some(AccessibilityRole::PushButton));
        assert!(matches!(item.root.get_tab_index(), Some(TabIndex::Auto)));
        assert!(item.root.is_activatable(), "Enter and Space click it");
    }
    let stops = all_nodes(&dom).into_iter().filter(|n| n.root.get_tab_index().is_some()).count();
    assert_eq!(stops, 1 + 3, "the chart's own stop and one for every entry");
}

#[test]
fn the_tab_key_walks_from_the_chart_to_each_entry_in_order() {
    let (styled, _) = logged(trio());
    let items = styled_with_class(&styled, LEGEND_ITEM_CLASS);
    let walk = rv::tab_walk(&styled, None, true, 4);
    assert_eq!(walk.len(), 4);
    assert!(!items.contains(&walk[0]), "the chart's own stop comes first");
    assert_eq!(&walk[1..], &items[..]);
}

#[test]
fn a_click_on_an_entry_tells_the_app_the_index_of_the_series() {
    let (styled, log) = logged(trio());
    let items = styled_with_class(&styled, LEGEND_ITEM_CLASS);
    assert_eq!(items.len(), 3);
    let (update, _) = rv::fire(&styled, items[1], click()).expect("the entry is wired");
    assert_eq!(update, Update::RefreshDom, "the app's answer goes back to the engine");
    assert_eq!(*log.lock().expect("log"), vec![ChartSelection::create(1, 0, 0.0, 0.0)]);
    rv::fire(&styled, items[2], click()).expect("the entry is wired");
    rv::fire(&styled, items[1], click()).expect("again");
    let seen: Vec<usize> = log.lock().expect("log").iter().map(|s| s.series).collect();
    assert_eq!(seen, vec![1, 2, 1]);
}

#[test]
fn the_index_is_the_place_in_the_chart_not_the_place_in_the_legend() {
    let chart = Chart::create(ChartKind::Line, 640.0, 320.0)
        .with_added_series(ChartSeries::guide(AzString::from("Limit"), 50.0))
        .with_added_series(series("North", &[10.0, 40.0]))
        .with_added_series(series("South", &[5.0, 15.0]).with_hidden(true));
    let (styled, log) = logged(chart);
    let items = styled_with_class(&styled, LEGEND_ITEM_CLASS);
    assert_eq!(items.len(), 2, "a guide has no entry");
    rv::fire(&styled, items[0], click()).expect("wired");
    rv::fire(&styled, items[1], click()).expect("wired");
    assert_eq!(
        *log.lock().expect("log"),
        vec![ChartSelection::create(1, 0, 0.0, 0.0), ChartSelection::create(2, 0, 0.0, 0.0)],
        "a hidden series is reported the same way: the app flips it"
    );
}

#[test]
fn a_legend_click_is_not_a_point_picked_and_does_not_call_on_select() {
    let picked: Log = Arc::new(Mutex::new(Vec::new()));
    let toggled: Log = Arc::new(Mutex::new(Vec::new()));
    let chart = trio()
        .with_on_select(RefAny::new(picked.clone()), record as ChartOnSelectCallbackType)
        .with_on_legend(RefAny::new(toggled.clone()), record as ChartOnSelectCallbackType);
    let styled = StyledDom::create_from_dom(chart.dom());
    let items = styled_with_class(&styled, LEGEND_ITEM_CLASS);
    rv::fire(&styled, items[0], click()).expect("wired");
    assert!(picked.lock().expect("log").is_empty());
    assert_eq!(toggled.lock().expect("log").len(), 1);
}

#[test]
fn a_single_series_gets_a_legend_when_the_app_can_toggle_it_or_has_hidden_it() {
    let one = || Chart::create(ChartKind::Line, 640.0, 320.0).with_added_series(series("Only", &[1.0, 2.0]));
    assert!(!chart_geometry(&one()).legend, "one series, nothing to toggle");
    let hidden = Chart::create(ChartKind::Line, 640.0, 320.0).with_added_series(series("Only", &[1.0, 2.0]).with_hidden(true));
    assert!(chart_geometry(&hidden).legend, "a hidden series needs its entry to be brought back");
    assert_eq!(with_class(&hidden.dom(), LEGEND_ITEM_CLASS).len(), 1);
    let hooked = one().with_on_legend(RefAny::new(0u8), nothing as ChartOnSelectCallbackType);
    assert!(chart_geometry(&hooked).legend);
    assert_eq!(with_class(&hooked.dom(), LEGEND_ITEM_CLASS).len(), 1);
    let off = one().with_on_legend(RefAny::new(0u8), nothing as ChartOnSelectCallbackType).with_show_legend(false);
    assert!(!chart_geometry(&off).legend, "the app turned the legend off");
    assert!(with_class(&off.dom(), LEGEND_CLASS).is_empty());
}

#[test]
fn a_pie_legend_has_no_toggle_whatever_the_hook() {
    let chart = Chart::create(ChartKind::Pie, 400.0, 300.0)
        .with_categories(months())
        .with_added_series(series("Share", &[1.0, 2.0, 3.0, 4.0]));
    let (styled, _) = logged(chart);
    for item in styled_with_class(&styled, LEGEND_ITEM_CLASS) {
        assert!(rv::fire(&styled, item, click()).is_none(), "a slice is not a series");
    }
}

#[test]
fn a_hook_set_after_the_chart_was_built_with_a_hidden_series_is_the_same_hook() {
    let mut chart = trio_hiding(&[2]);
    let log: Log = Arc::new(Mutex::new(Vec::new()));
    chart.set_on_legend(RefAny::new(log.clone()), record as ChartOnSelectCallbackType);
    let styled = StyledDom::create_from_dom(chart.dom());
    let items = styled_with_class(&styled, LEGEND_ITEM_CLASS);
    rv::fire(&styled, items[2], click()).expect("wired");
    assert_eq!(*log.lock().expect("log"), vec![ChartSelection::create(2, 0, 0.0, 0.0)]);
}
