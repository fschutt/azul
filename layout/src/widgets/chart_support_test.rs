//! What the tests of the chart share: series to build charts from, the parts of a built DOM, the pointer state a built chart
//! holds, and a styled DOM to fire the chart's handlers on. (The tests themselves: `chart_time_test.rs`, `chart_guide_test.rs`,
//! `chart_legend_test.rs`.)

use azul_core::{
    dom::{Dom, DomId, DomNodeId, NodeId, NodeType},
    styled_dom::{NodeHierarchyItemId, StyledDom},
};
use azul_css::props::property::{CssProperty, CssPropertyType};

use super::*;

/// The series `name` over `ys`: point `i` is `(i, ys[i])`.
pub(super) fn series(name: &str, ys: &[f64]) -> ChartSeries {
    ChartSeries::create(
        AzString::from(name),
        ChartPointVec::from_vec(
            ys.iter()
                .enumerate()
                .map(|(i, y)| ChartPoint::create(i as f64, *y))
                .collect(),
        ),
    )
}

/// The series `name` over the points `(x, y)`.
pub(super) fn series_xy(name: &str, points: &[(f64, f64)]) -> ChartSeries {
    ChartSeries::create(
        AzString::from(name),
        ChartPointVec::from_vec(points.iter().map(|(x, y)| ChartPoint::create(*x, *y)).collect()),
    )
}

/// The month names of a category axis.
pub(super) fn months() -> StringVec {
    StringVec::from_vec(["Jan", "Feb", "Mar", "Apr"].iter().map(|s| AzString::from(*s)).collect())
}

/// Whether `dom` itself has the class `class`.
pub(super) fn has_class(dom: &Dom, class: &str) -> bool {
    dom.root.get_ids_and_classes().as_ref().iter().any(|c| c.as_class() == Some(class))
}

/// `dom` and everything under it, in document order.
pub(super) fn all_nodes(dom: &Dom) -> Vec<&Dom> {
    let mut out = vec![dom];
    for child in dom.children.as_ref() {
        out.extend(all_nodes(child));
    }
    out
}

/// The nodes of `dom` with the class `class`, in document order.
pub(super) fn with_class<'a>(dom: &'a Dom, class: &str) -> Vec<&'a Dom> {
    all_nodes(dom).into_iter().filter(|n| has_class(n, class)).collect()
}

/// The text nodes under `dom`.
pub(super) fn texts(dom: &Dom) -> Vec<String> {
    all_nodes(dom)
        .into_iter()
        .filter_map(|n| match n.root.get_node_type() {
            NodeType::Text(t) => Some(crate::engine_words::in_english(t.as_ref())),
            _ => None,
        })
        .collect()
}

/// The text of every tick label of the chart's axes.
pub(super) fn tick_texts(dom: &Dom) -> Vec<String> {
    with_class(dom, TICK_CLASS).into_iter().flat_map(texts).collect()
}

/// The `(x0, y0, x1, y1)` of every straight element of the path `node` draws.
pub(super) fn segments(node: &Dom) -> Vec<(f32, f32, f32, f32)> {
    let Some(azul_core::dom::SvgNodeData::Path(shape)) = node.root.get_svg_data() else {
        panic!("the node draws no path");
    };
    shape
        .rings
        .as_slice()
        .iter()
        .flat_map(|ring| ring.items.as_slice().iter())
        .filter_map(|e| match e {
            SvgPathElement::Line(l) => Some((l.start.x, l.start.y, l.end.x, l.end.y)),
            _ => None,
        })
        .collect()
}

/// The inline properties of `node` of the type `ty`, in order.
pub(super) fn props_of(node: &Dom, ty: CssPropertyType) -> Vec<CssProperty> {
    node.root
        .style
        .iter_inline_properties()
        .filter(|(p, _)| p.get_type() == ty)
        .map(|(p, _)| p.clone())
        .collect()
}

/// A px value of a property `node` declares: `get` picks it from the property.
pub(super) fn px_of(node: &Dom, ty: CssPropertyType, get: impl Fn(&CssProperty) -> Option<f32>) -> Option<f32> {
    props_of(node, ty).iter().find_map(get)
}

/// The state a built chart's overlay handlers hold, handed to `f`.
pub(super) fn with_state<T>(chart: Chart, f: impl FnOnce(&ChartState) -> T) -> T {
    let dom = chart.dom();
    let overlay = with_class(&dom, OVERLAY_CLASS)[0];
    let mut data = overlay.root.get_callbacks().as_ref()[0].refany.clone();
    let st = data.downcast_ref::<ChartState>().expect("the overlay holds a ChartState");
    f(&st)
}

/// A copy of `st` that nothing is shown on and that calls no hook: the state to walk the keys on.
pub(super) fn probe(st: &ChartState) -> ChartState {
    ChartState {
        kind: st.kind,
        frame: st.frame,
        series: st.series.clone(),
        sorted: st.sorted.clone(),
        categories: st.categories.clone(),
        bars: st.bars.clone(),
        slices: st.slices.clone(),
        pie: st.pie,
        markers: st.markers,
        on_select: OptionChartOnSelect::None,
        hovered: None,
        x_time: st.x_time,
        y_unit: st.y_unit.clone(),
    }
}

/// The nodes of `styled` with the class `class`, in document order.
pub(super) fn styled_with_class(styled: &StyledDom, class: &str) -> Vec<DomNodeId> {
    styled
        .node_data
        .as_ref()
        .iter()
        .enumerate()
        .filter(|(_, nd)| nd.get_ids_and_classes().as_ref().iter().any(|c| c.as_class() == Some(class)))
        .map(|(i, _)| DomNodeId {
            dom: DomId::ROOT_ID,
            node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
        })
        .collect()
}
