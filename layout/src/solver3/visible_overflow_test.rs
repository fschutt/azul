//! The arithmetic of [`ContentSpan`]; what a layout makes of it is in
//! tests/a_scroll_box_reaches_what_overflows_out_of_its_children.rs.

use azul_core::geom::LogicalSize;

use super::ContentSpan;
use crate::solver3::geometry::{BoxProps, EdgeSizes};

fn edges(px: f32) -> EdgeSizes {
    EdgeSizes { top: px, right: px, bottom: px, left: px }
}

fn padded(px: f32) -> BoxProps {
    BoxProps { padding: edges(px), ..BoxProps::default() }
}

#[test]
fn what_reaches_into_the_end_padding_asks_for_no_bar() {
    let flow = LogicalSize::new(200.0, 40.0);
    let span = ContentSpan::of(flow, LogicalSize::new(208.0, 30.0), &padded(10.0), false);
    assert_eq!(span.whole, LogicalSize::new(208.0, 40.0));
    assert_eq!(span.for_bars, flow);
}

#[test]
fn a_reach_within_the_flow_changes_nothing() {
    let flow = LogicalSize::new(200.0, 40.0);
    let span = ContentSpan::of(flow, LogicalSize::new(180.0, 40.0), &padded(0.0), false);
    assert_eq!(span, ContentSpan { whole: flow, for_bars: flow });
}

#[test]
fn the_viewport_counts_from_the_corner_of_the_window() {
    let props = BoxProps { margin: edges(8.0), border: edges(1.0), padding: edges(5.0), ..BoxProps::default() };
    let span = ContentSpan::of(LogicalSize::new(100.0, 50.0), LogicalSize::new(300.0, 20.0), &props, true);
    assert_eq!(span.whole, LogicalSize::new(314.0, 50.0));
    assert_eq!(span.for_bars, span.whole);
}
