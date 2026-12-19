#![cfg(feature = "text_layout")]
//! A list in a block parent: each cell is as tall as its row, so the rule on its right runs from the row's
//! top edge to its bottom edge and meets the rule of the row above and below, and each cell stands exactly
//! under the title of its column, so the rules of the rows meet the rules of the header.

use azul_core::{
    app_theme::ThemeScope,
    dom::{Dom, DomId, DomNodeId, NodeId},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::NodeHierarchyItemId,
    window::{DarkLightMode, OptionDarkLightMode},
};
use azul_css::AzString;
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    widgets::list_view::{ListView, ListViewRow},
    window::LayoutWindow,
    window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

const STAGE: f32 = 480.0;
const MARGIN: f32 = 8.0;

/// `(x, y, width, height)` of every node that carries `class`, in document order.
fn rects_of(lw: &LayoutWindow, class: &str) -> Vec<(f32, f32, f32, f32)> {
    let result = lw.get_layout_result(&DomId::ROOT_ID).expect("laid out");
    let nodes = result.styled_dom.node_data.as_container();
    (0..nodes.internal.len())
        .filter(|i| nodes.internal[*i].has_class(class))
        .filter_map(|i| {
            let id = DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::from_crate_internal(Some(NodeId::new(i))),
            };
            lw.get_node_layout_rect(id)
        })
        .map(|r| (r.origin.x, r.origin.y, r.size.width, r.size.height))
        .collect()
}

fn stand(theme: &str, widget: impl Fn() -> Dom) -> LayoutWindow {
    let widget = {
        let _scope = ThemeScope::enter(AzString::from(theme));
        widget()
    };
    let page = Dom::create_body()
        .with_css(&format!("margin: 0; padding: {MARGIN}px; background: system:window-background;"))
        .with_child(
            Dom::create_div()
                .with_css(&format!("position: relative; width: {STAGE}px;"))
                .with_child(widget),
        );
    let mut lw = LayoutWindow::new(FcFontCache::build()).expect("a layout window");
    lw.app_theme = AzString::from(theme);
    lw.mode = OptionDarkLightMode::Some(DarkLightMode::Light);
    let mut ws = FullWindowState { mode: DarkLightMode::Light, ..FullWindowState::default() };
    ws.size.dimensions = LogicalSize::new(STAGE + 2.0 * MARGIN, 400.0);
    lw.current_window_state = ws.clone();
    let styled = lw.style_user_dom_for(page, &ws);
    lw.layout_and_generate_display_list(
        styled,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut None,
    )
    .expect("the stage lays out");
    lw
}

fn list() -> Dom {
    let row = |a: &str, b: &str, c: &str| ListViewRow {
        cells: vec![
            Dom::create_p_with_text(a),
            Dom::create_p_with_text(b),
            Dom::create_p_with_text(c),
        ]
        .into(),
        height: None.into(),
    };
    ListView::create(
        vec![AzString::from("Name"), AzString::from("Size"), AzString::from("Modified")].into(),
    )
    .with_rows(
        vec![
            row("a.txt", "48 KB", "Dec 8"),
            row("b.txt", "212 KB", "Dec 5"),
            row("c.txt", "1.8 MB", "Dec 3"),
        ]
        .into(),
    )
    .dom()
}

#[test]
fn a_cell_is_as_tall_as_its_row_and_stands_under_its_title() {
    for theme in ["flora", "flat"] {
        let lw = stand(theme, list);
        let titles = rects_of(&lw, "__azul_native-list-header-item");
        let rows = rects_of(&lw, "__azul_native-list-rows-row");
        let cells = rects_of(&lw, "__azul_native-list-rows-row-cell");
        assert_eq!((titles.len(), rows.len(), cells.len()), (3, 3, 9), "{theme}");
        for (n, cell) in cells.iter().enumerate() {
            let (row, title) = (rows[n / 3], titles[n % 3]);
            assert!(
                (cell.1 - row.1).abs() < 0.01 && (cell.3 - row.3).abs() < 0.01,
                "{theme}: cell {n} is y {} h {} in a row at y {} h {}",
                cell.1,
                cell.3,
                row.1,
                row.3
            );
            assert!(
                (cell.0 - title.0).abs() < 0.01,
                "{theme}: cell {n} starts at x {}, its title at x {}",
                cell.0,
                title.0
            );
        }
        for pair in rows.windows(2) {
            assert!(
                (pair[1].1 - (pair[0].1 + pair[0].3)).abs() < 0.01,
                "{theme}: a row starts where the one above it ends"
            );
        }
    }
}
