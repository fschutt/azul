//! One CSS length is held at 2^25 px (`MAX_LENGTH_PX`): in block layout, in flex and grid, for a box a little above the limit and for a
//! line. A list whose rows are taller than that together keeps every row at its place, since its spacers are built of several boxes.

use azul_core::{
    dom::{Dom, DomId, DomNodeId, DomVec, NodeId},
    geom::{LogicalRect, LogicalSize},
    resources::RendererResources,
    styled_dom::NodeHierarchyItemId,
};
use azul_css::{props::basic::pixel::MAX_LENGTH_PX, AzString, StringVec};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::{
        list_view::{ListView, ListViewRow, ListViewRowVec},
        summary_list::{SummaryList, SummaryRow, SummaryRowVec},
        themes::UiTheme,
    },
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

fn laid_out(dom: Dom) -> LayoutWindow {
    let mut lw = LayoutWindow::new(FcFontCache::default()).expect("a layout window");
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let styled = lw.style_user_dom_for(dom, &ws);
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the page lays out");
    lw
}

/// The boxes of the nodes of `class`, in document order.
fn boxes(lw: &LayoutWindow, class: &str) -> Vec<LogicalRect> {
    let nodes = &lw.layout_results[&DomId::ROOT_ID].styled_dom.node_data;
    (0..nodes.as_ref().len())
        .map(NodeId::new)
        .filter(|n| nodes.as_container()[*n].has_class(class))
        .map(|n| {
            lw.get_node_layout_rect(DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(n)),
            })
            .unwrap_or_else(|| panic!(".{class} has no box"))
        })
        .collect()
}

/// The box of `.t` in a `.p` with these styles.
fn child_of(parent: &str, child: &str) -> LogicalRect {
    let t = Dom::create_div().with_class(AzString::from("t")).with_css(child);
    let p = Dom::create_div().with_class(AzString::from("p")).with_css(parent).with_child(t);
    let lw = laid_out(Dom::create_body().with_css("margin: 0px;").with_child(p));
    boxes(&lw, "t")[0]
}

/// The limit, and room for the box above and for the steps of an f32 there (4 px).
const WITHIN: f32 = MAX_LENGTH_PX + 1000.0;

#[test]
fn a_huge_length_is_held_whatever_lays_the_box_out() {
    let huge = "99999999999999999999";
    for parent in [
        "display: block; position: relative; height: 300px;",
        "display: flex; position: relative; height: 300px;",
        "display: grid; position: relative; height: 300px;",
    ] {
        for child in [
            format!("position: absolute; top: {huge}%;"),
            format!("position: absolute; left: {huge}em; height: 10px;"),
            format!("height: {huge}em; font-size: 40px;"),
            format!("height: {huge}rem;"),
            format!("height: {huge}%;"),
            format!("min-height: {huge}%;"),
            String::from("height: 100000%;"),
            format!("width: {huge}%; height: 10px;"),
            format!("margin-top: {huge}px; height: 10px;"),
            format!("min-height: {huge}px;"),
        ] {
            let at = child_of(parent, &child);
            for (what, px) in [("x", at.origin.x), ("y", at.origin.y), ("width", at.size.width), ("height", at.size.height)] {
                assert!(px.is_finite() && px.abs() <= WITHIN, "`{child}` in `{parent}`: {what} is {px}");
            }
        }
    }
}

#[test]
fn a_box_at_the_limit_with_its_padding_opens_no_way_past_it() {
    let at = child_of(
        "position: relative; height: 1e30px; padding: 10px;",
        "position: absolute; top: 1e30%; height: 10px;",
    );
    assert!(at.origin.y.abs() <= 2.0 * WITHIN, "{at:?}");
}

#[test]
fn a_line_is_held_too() {
    for line in ["99999999999999999999", "99999999999999999999%", "99999999999999999999em"] {
        let p = Dom::create_p_with_text("x").with_class(AzString::from("t")).with_css(&format!("margin: 0px; line-height: {line};"));
        let lw = laid_out(Dom::create_body().with_css("margin: 0px;").with_child(p));
        let height = boxes(&lw, "t")[0].size.height;
        assert!(height >= MAX_LENGTH_PX / 2.0 && height <= WITHIN, "line-height: {line} makes a line of {height} px");
    }
}

/// Two million rows of 24 px are 48 million px. The window that begins at row 1,800,000 stands at 43.2 million, and the box that scrolls
/// is as tall as the whole list.
#[test]
fn the_rows_of_a_list_of_two_million_stand_where_they_belong() {
    const FIRST: usize = 1_800_000;
    const TOTAL: usize = 2_000_000;
    let rows = (0..60)
        .map(|i| ListViewRow {
            cells: DomVec::from_vec(vec![Dom::create_p_with_text(format!("row {i}")).with_css("margin: 0px;")]),
            height: None.into(),
        })
        .collect::<Vec<_>>();
    let list = ListView::create(StringVec::from_vec(vec![AzString::from("name")]))
        .with_rows(ListViewRowVec::from_vec(rows))
        .with_window(FIRST, TOTAL, 24)
        .with_theme(UiTheme::Flat)
        .dom();
    let lw = laid_out(Dom::create_body().with_css("margin: 0px; height: 300px;").with_child(list));
    let rows = boxes(&lw, "__azul_native-list-rows-row");
    assert_eq!(rows.len(), 60);
    let above = (FIRST * 24) as f32;
    // the header stands over the rows; an f32 steps by 4 px up here
    assert!(rows[0].origin.y >= above && rows[0].origin.y < above + 100.0, "the first row is at {}", rows[0].origin.y);
    let step = (rows[59].origin.y - rows[0].origin.y) / 59.0;
    assert!((step - 24.0).abs() < 0.5, "a row each {step} px");
}

/// AzMail's list: a million messages of 64 px at the user's text size, the rows it does not draw stood in for in `rem`.
#[test]
fn the_messages_of_a_list_of_a_million_stand_where_they_belong() {
    const FIRST: usize = 900_000;
    const TOTAL: usize = 1_000_000;
    let rows = (0..20)
        .map(|i| SummaryRow::create(i, AzString::from("Alice"), AzString::from("Subject")))
        .collect::<Vec<_>>();
    let list = SummaryList::create(SummaryRowVec::from_vec(rows))
        .with_window(FIRST, TOTAL)
        .with_fixed_heights(true)
        .with_row_height(64)
        .with_header(false)
        .with_theme(UiTheme::Flat)
        .dom();
    let lw = laid_out(Dom::create_body().with_css("margin: 0px; height: 300px;").with_child(list));
    let spacers = boxes(&lw, "__azul-native-summary-list-spacer");
    assert_eq!(spacers.len(), 2, "above and below, each one child of the list");
    let (above, below) = (spacers[0].size.height, spacers[1].size.height);
    assert!((above - (FIRST * 64) as f32).abs() <= 8.0, "above: {above} px");
    assert!((below - ((TOTAL - FIRST - 20) * 64) as f32).abs() <= 8.0, "below: {below} px");
}
